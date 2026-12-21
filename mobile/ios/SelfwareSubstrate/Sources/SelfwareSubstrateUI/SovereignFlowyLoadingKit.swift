import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - 1. Cross-Platform Artistic Waiting Canvas Contracts

/// Six distinct, flowy generative waiting artworks mapped to every Selfware local waiting state.
public enum SovereignLoadingCanvasStyle: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case auroraSilkRibbon = "model_cold_load_hawq"
    case inkSumiBloom = "voice_thinking_morph"
    case moltenWaxPour = "pq_signing_attestation"
    case celestialOrrery = "lean4_formal_verification"
    case prismCausticWave = "vision_ocr_sensor_dsp"
    case kineticPaperFold = "app_builder_migration"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    /// Case-insensitive resolver accepting canonical wire IDs or enum display aliases.
    public static func fromWireId(_ raw: String?) -> SovereignLoadingCanvasStyle? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !trimmed.isEmpty
        else {
            return nil
        }
        if let direct = Self(rawValue: trimmed) {
            return direct
        }
        switch trimmed {
        case "aurora_silk_ribbon", "aurorasilkribbon", "aurora":
            return .auroraSilkRibbon
        case "ink_sumi_bloom", "inksumibloom", "sumi":
            return .inkSumiBloom
        case "molten_wax_pour", "moltenwaxpour", "wax":
            return .moltenWaxPour
        case "celestial_orrery", "celestialorrery", "orrery":
            return .celestialOrrery
        case "prism_caustic_wave", "prismcausticwave", "prism":
            return .prismCausticWave
        case "kinetic_paper_fold", "kineticpaperfold", "origami":
            return .kineticPaperFold
        default:
            return nil
        }
    }

    public var displayName: String {
        switch self {
        case .auroraSilkRibbon: return "Aurora Silk Ribbon"
        case .inkSumiBloom: return "Sumi-e Ink Bloom"
        case .moltenWaxPour: return "Molten Wax Pour"
        case .celestialOrrery: return "Celestial Orrery"
        case .prismCausticWave: return "Prism Caustic Wave"
        case .kineticPaperFold: return "Kinetic Paper Fold"
        }
    }

    public var defaultPhaseTitle: String {
        switch self {
        case .auroraSilkRibbon: return "Hydrating QAT-HAWQ Tensors"
        case .inkSumiBloom: return "Sculpting Micro-App from Voice"
        case .moltenWaxPour: return "Sealing ML-DSA-65 Enclave"
        case .celestialOrrery: return "Verifying Lean 4 UI Oracle"
        case .prismCausticWave: return "Running Local Vision & DSP"
        case .kineticPaperFold: return "Unfolding Sovereign Workspace"
        }
    }

    public var defaultSubtitle: String {
        switch self {
        case .auroraSilkRibbon: return "Streaming quantized weights into active RAM (<= 800 MiB budget)."
        case .inkSumiBloom: return "FunctionGemma composing calm local UI nodes from speech."
        case .moltenWaxPour: return "Swirling molten wax into the brass ring before stamping the Fox seal."
        case .celestialOrrery: return "Aligning golden-ratio harmonic proofs across Rust and Lean 4."
        case .prismCausticWave: return "Sweeping refractive light caustics across OCR, audio, and RTL-SDR buffers."
        case .kineticPaperFold: return "Unfolding translucent vellum planes into balanced Bento cards."
        }
    }

    public var telemetryTag: String {
        switch self {
        case .auroraSilkRibbon: return "RAM <= 800 MiB · QAT-HAWQ"
        case .inkSumiBloom: return "FunctionGemma · Local Voice"
        case .moltenWaxPour: return "ML-DSA-65 · Local Enclave"
        case .celestialOrrery: return "Lean 4 + Rust Oracle"
        case .prismCausticWave: return "Vision OCR / Sensor DSP"
        case .kineticPaperFold: return "Vault Migration · Local FS"
        }
    }

    public var cycleDurationSeconds: Double {
        switch self {
        case .auroraSilkRibbon: return 6.4
        case .inkSumiBloom: return 5.8
        case .moltenWaxPour: return 4.8
        case .celestialOrrery: return 7.2
        case .prismCausticWave: return 5.2
        case .kineticPaperFold: return 4.6
        }
    }

    public var surfaceHex: String {
        switch self {
        case .auroraSilkRibbon: return "#071318"
        case .inkSumiBloom: return "#0D0E16"
        case .moltenWaxPour: return "#16090F"
        case .celestialOrrery: return "#0A0F1C"
        case .prismCausticWave: return "#07111B"
        case .kineticPaperFold: return "#111214"
        }
    }

    public var inkHex: String {
        switch self {
        case .auroraSilkRibbon: return "#F0FDFA"
        case .inkSumiBloom: return "#F8FAFC"
        case .moltenWaxPour: return "#FFF1F2"
        case .celestialOrrery: return "#FEFCE8"
        case .prismCausticWave: return "#F0F9FF"
        case .kineticPaperFold: return "#FAFAF9"
        }
    }

    public var mutedHex: String {
        switch self {
        case .auroraSilkRibbon: return "#99D5CE"
        case .inkSumiBloom: return "#B8C1D9"
        case .moltenWaxPour: return "#E4B2BE"
        case .celestialOrrery: return "#C7C9D9"
        case .prismCausticWave: return "#A8CBE0"
        case .kineticPaperFold: return "#C2C4C8"
        }
    }

    public var primaryAccentHex: String {
        switch self {
        case .auroraSilkRibbon: return "#2DD4BF"
        case .inkSumiBloom: return "#A78BFA"
        case .moltenWaxPour: return "#FB7185"
        case .celestialOrrery: return "#FBBF24"
        case .prismCausticWave: return "#38BDF8"
        case .kineticPaperFold: return "#F59E0B"
        }
    }

    public var secondaryAccentHex: String {
        switch self {
        case .auroraSilkRibbon: return "#818CF8"
        case .inkSumiBloom: return "#E2E8F0"
        case .moltenWaxPour: return "#34D399"
        case .celestialOrrery: return "#60A5FA"
        case .prismCausticWave: return "#C084FC"
        case .kineticPaperFold: return "#94A3B8"
        }
    }

    public var tertiaryAccentHex: String {
        switch self {
        case .auroraSilkRibbon: return "#F472B6"
        case .inkSumiBloom: return "#38BDF8"
        case .moltenWaxPour: return "#FCD34D"
        case .celestialOrrery: return "#FEF3C7"
        case .prismCausticWave: return "#6EE7B7"
        case .kineticPaperFold: return "#34D399"
        }
    }
}

/// Honest waiting state contract: renders real measured byte progress OR explicit indeterminate status (never fake 0->99% timers),
/// and NEVER renders `"Measured 0 B"` unless `zeroEgressVerified && osSocketPosture == "measured_zero" && txAccountingBasis == "measured" && !ledgerDegraded && isNativeLedgerBacked` (`P0 #2`).
public struct SovereignWaitingContext: Equatable, Hashable, Codable, Sendable {
    public let style: SovereignLoadingCanvasStyle
    public let phaseTitle: String
    public let subtitle: String
    public let loadedMiB: Double?
    public let totalMiB: Double?
    public let elapsedSeconds: Double?
    public let zeroEgressVerified: Bool
    public let osSocketPosture: String
    public let txAccountingBasis: String
    public let ledgerDegraded: Bool
    public let isNativeLedgerBacked: Bool
    public let isCancellable: Bool

    public init(
        style: SovereignLoadingCanvasStyle,
        phaseTitle: String? = nil,
        subtitle: String? = nil,
        loadedMiB: Double? = nil,
        totalMiB: Double? = nil,
        elapsedSeconds: Double? = nil,
        zeroEgressVerified: Bool = false,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool = false,
        isNativeLedgerBacked: Bool = false,
        isCancellable: Bool = false
    ) {
        let resolvedPosture = SovereignOsSocketEgressEvaluator.normalizePosture(
            osSocketPosture ?? "unmeasured"
        )
        let cleanedBasis = (txAccountingBasis ?? "unmeasured")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let resolvedBasis = cleanedBasis.isEmpty ? "unmeasured" : cleanedBasis
        let strictlyMeasured = zeroEgressVerified
            && resolvedPosture == "measured_zero"
            && resolvedBasis == "measured"
            && !ledgerDegraded
            && isNativeLedgerBacked

        self.style = style
        self.phaseTitle = phaseTitle ?? style.defaultPhaseTitle
        self.subtitle = subtitle ?? style.defaultSubtitle
        self.loadedMiB = loadedMiB
        self.totalMiB = totalMiB
        self.elapsedSeconds = elapsedSeconds
        self.zeroEgressVerified = strictlyMeasured
        self.osSocketPosture = resolvedPosture
        self.txAccountingBasis = resolvedBasis
        self.ledgerDegraded = ledgerDegraded
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.isCancellable = isCancellable
    }

    enum CodingKeys: String, CodingKey {
        case style
        case phaseTitle
        case subtitle
        case loadedMiB
        case totalMiB
        case elapsedSeconds
        case zeroEgressVerified
        case osSocketPosture
        case txAccountingBasis
        case ledgerDegraded
        case isNativeLedgerBacked
        case isCancellable
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedStyle = try c.decode(SovereignLoadingCanvasStyle.self, forKey: .style)
        let decodedTitle = try c.decodeIfPresent(String.self, forKey: .phaseTitle)
        let decodedSubtitle = try c.decodeIfPresent(String.self, forKey: .subtitle)
        let decodedLoaded = try c.decodeIfPresent(Double.self, forKey: .loadedMiB)
        let decodedTotal = try c.decodeIfPresent(Double.self, forKey: .totalMiB)
        let decodedElapsed = try c.decodeIfPresent(Double.self, forKey: .elapsedSeconds)
        let decodedZeroVerified = try c.decodeIfPresent(Bool.self, forKey: .zeroEgressVerified) ?? false
        let decodedPosture = try c.decodeIfPresent(String.self, forKey: .osSocketPosture)
        let decodedBasis = try c.decodeIfPresent(String.self, forKey: .txAccountingBasis)
        let decodedDegraded = try c.decodeIfPresent(Bool.self, forKey: .ledgerDegraded) ?? false
        let decodedNativeBacked = try c.decodeIfPresent(Bool.self, forKey: .isNativeLedgerBacked) ?? false
        let decodedCancellable = try c.decodeIfPresent(Bool.self, forKey: .isCancellable) ?? false
        self.init(
            style: decodedStyle,
            phaseTitle: decodedTitle,
            subtitle: decodedSubtitle,
            loadedMiB: decodedLoaded,
            totalMiB: decodedTotal,
            elapsedSeconds: decodedElapsed,
            zeroEgressVerified: decodedZeroVerified,
            osSocketPosture: decodedPosture,
            txAccountingBasis: decodedBasis,
            ledgerDegraded: decodedDegraded,
            isNativeLedgerBacked: decodedNativeBacked,
            isCancellable: decodedCancellable
        )
    }

    public static func preset(
        for style: SovereignLoadingCanvasStyle,
        loadedMiB: Double? = nil,
        totalMiB: Double? = nil,
        elapsedSeconds: Double? = nil,
        zeroEgressVerified: Bool = false,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool = false,
        isNativeLedgerBacked: Bool = false,
        isCancellable: Bool = false
    ) -> SovereignWaitingContext {
        SovereignWaitingContext(
            style: style,
            loadedMiB: loadedMiB,
            totalMiB: totalMiB,
            elapsedSeconds: elapsedSeconds,
            zeroEgressVerified: zeroEgressVerified,
            osSocketPosture: osSocketPosture,
            txAccountingBasis: txAccountingBasis,
            ledgerDegraded: ledgerDegraded,
            isNativeLedgerBacked: isNativeLedgerBacked,
            isCancellable: isCancellable
        )
    }

    /// True strictly when all 5 witness conditions hold:
    /// `zeroEgressVerified && osSocketPosture == "measured_zero" && txAccountingBasis == "measured" && !ledgerDegraded && isNativeLedgerBacked`.
    public var isStrictlyMeasuredZeroEgress: Bool {
        zeroEgressVerified
            && osSocketPosture == "measured_zero"
            && txAccountingBasis == "measured"
            && !ledgerDegraded
            && isNativeLedgerBacked
    }

    /// True strictly when real non-negative `loadedMiB` and positive `totalMiB` have been measured.
    public var hasMeasuredByteProgress: Bool {
        guard let loaded = loadedMiB, let total = totalMiB else { return false }
        return loaded.isFinite && total.isFinite && loaded >= 0.0 && total > 0.0
    }

    /// Clamped `[0, 1]` ratio strictly from measured bytes, or `nil` when indeterminate.
    public var clampedProgressFraction: Double? {
        guard hasMeasuredByteProgress, let loaded = loadedMiB, let total = totalMiB else { return nil }
        return min(1.0, max(0.0, loaded / total))
    }

    /// Honest human-readable progress string without fabricated percentages.
    public var honestProgressSummary: String {
        if let fraction = clampedProgressFraction, let loaded = loadedMiB, let total = totalMiB {
            let pct = Int((fraction * 100.0).rounded())
            return String(format: "%.0f / %.0f MiB (%d%%)", min(loaded, total), total, pct)
        }
        if let elapsed = elapsedSeconds, elapsed.isFinite, elapsed >= 0.0 {
            return String(format: "In progress · %.1fs elapsed (indeterminate)", elapsed)
        }
        return "In progress · indeterminate"
    }

    /// Honest egress badge text (`P0 #2` / `IO-7`): NEVER renders `"Measured 0 B"` unless
    /// `osSocketPosture == "measured_zero"`, `txAccountingBasis == "measured"`, and `!ledgerDegraded`.
    public var egressBadgeText: String {
        if isStrictlyMeasuredZeroEgress {
            return "Measured 0 B · Local"
        }
        if ledgerDegraded {
            return "Ledger Degraded · Unverified"
        }
        return "Unmeasured · Unverified"
    }
}

// MARK: - 1b. Pure Runtime Router (`SovereignRuntimeWaitingPhase` & `SovereignLoadingRouter`)

/// Canonical live waiting/processing phases across Selfware mobile runtimes.
public enum SovereignRuntimeWaitingPhase: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case modelColdLoadHawq = "model_cold_load_hawq"
    case voiceThinkingMorph = "voice_thinking_morph"
    case pqSigningAttestation = "pq_signing_attestation"
    case lean4PrivacyAirlock = "lean4_privacy_airlock"
    case visionOcrSensorCapture = "vision_ocr_sensor_capture"
    case appBuilderMigration = "app_builder_migration"

    public var id: String { rawValue }
    public var wireId: String { rawValue }
}

/// Pure deterministic router mapping live runtime waiting states & intents to exact
/// `SovereignLoadingCanvasStyle` + honest `SovereignWaitingContext` payloads.
public enum SovereignLoadingRouter {
    /// Deterministic 1-to-1 mapping from runtime waiting phase to artistic canvas style.
    public static func style(for phase: SovereignRuntimeWaitingPhase) -> SovereignLoadingCanvasStyle {
        switch phase {
        case .modelColdLoadHawq: return .auroraSilkRibbon
        case .voiceThinkingMorph: return .inkSumiBloom
        case .pqSigningAttestation: return .moltenWaxPour
        case .lean4PrivacyAirlock: return .celestialOrrery
        case .visionOcrSensorCapture: return .prismCausticWave
        case .appBuilderMigration: return .kineticPaperFold
        }
    }

    /// Inverse mapping from canvas style back to its canonical runtime waiting phase.
    public static func phase(for style: SovereignLoadingCanvasStyle) -> SovereignRuntimeWaitingPhase {
        switch style {
        case .auroraSilkRibbon: return .modelColdLoadHawq
        case .inkSumiBloom: return .voiceThinkingMorph
        case .moltenWaxPour: return .pqSigningAttestation
        case .celestialOrrery: return .lean4PrivacyAirlock
        case .prismCausticWave: return .visionOcrSensorCapture
        case .kineticPaperFold: return .appBuilderMigration
        }
    }

    /// Builds an honest `SovereignWaitingContext` for a runtime phase.
    /// Byte progress (`loadedMiB`/`totalMiB`) is forwarded ONLY when both values are finite and valid;
    /// otherwise both are normalized to `nil` so the view honestly renders indeterminate progress.
    public static func context(
        for phase: SovereignRuntimeWaitingPhase,
        phaseTitle: String? = nil,
        subtitle: String? = nil,
        loadedMiB: Double? = nil,
        totalMiB: Double? = nil,
        elapsedSeconds: Double? = nil,
        zeroEgressVerified: Bool = false,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool = false,
        isNativeLedgerBacked: Bool = false,
        isCancellable: Bool = false
    ) -> SovereignWaitingContext {
        let resolvedStyle = style(for: phase)
        let cleanTitle = phaseTitle?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanSubtitle = subtitle?.trimmingCharacters(in: .whitespacesAndNewlines)

        let honestLoaded: Double?
        let honestTotal: Double?
        if let loaded = loadedMiB, let total = totalMiB,
           loaded.isFinite, total.isFinite, loaded >= 0.0, total > 0.0
        {
            honestLoaded = loaded
            honestTotal = total
        } else {
            honestLoaded = nil
            honestTotal = nil
        }

        let honestElapsed: Double?
        if let elapsed = elapsedSeconds, elapsed.isFinite, elapsed >= 0.0 {
            honestElapsed = elapsed
        } else {
            honestElapsed = nil
        }

        return SovereignWaitingContext(
            style: resolvedStyle,
            phaseTitle: (cleanTitle?.isEmpty == false) ? cleanTitle : resolvedStyle.defaultPhaseTitle,
            subtitle: (cleanSubtitle?.isEmpty == false) ? cleanSubtitle : resolvedStyle.defaultSubtitle,
            loadedMiB: honestLoaded,
            totalMiB: honestTotal,
            elapsedSeconds: honestElapsed,
            zeroEgressVerified: zeroEgressVerified,
            osSocketPosture: osSocketPosture,
            txAccountingBasis: txAccountingBasis,
            ledgerDegraded: ledgerDegraded,
            isNativeLedgerBacked: isNativeLedgerBacked,
            isCancellable: isCancellable
        )
    }

    /// Pure intent/action classifier mapping voice instructions, tool names, or workflow labels
    /// onto the canonical runtime waiting phase.
    public static func classifyPhase(forIntent intent: String) -> SovereignRuntimeWaitingPhase {
        let lower = intent.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !lower.isEmpty else { return .voiceThinkingMorph }

        let pqMarkers = [
            "ml-dsa", "mldsa", "pq_", "pq ", "post-quantum", "wax seal", "shamir",
            "recovery key", "export vault", "vault export", "sign", "seal", "enclave",
            "attestation", "shred", "biometric", "swbio_",
        ]
        if pqMarkers.contains(where: { lower.contains($0) }) {
            return .pqSigningAttestation
        }

        let formalAirlockMarkers = [
            "lean4", "lean 4", "formal", "oracle", "airlock", "air-gap", "airgap",
            "privacy ledger", "peripheral audit", "kill-switch", "kill switch",
            "firewall", "verify proof", "privacy_mode", "privacy mode",
        ]
        if formalAirlockMarkers.contains(where: { lower.contains($0) }) {
            return .lean4PrivacyAirlock
        }

        let visionSensorMarkers = [
            "vision", "ocr", "camera", "scan", "sensor", "rtl-sdr", "rtlsdr",
            "imu", "dsp", "spectrum", "capture", "receipt", "fast_ocr",
        ]
        if visionSensorMarkers.contains(where: { lower.contains($0) }) {
            return .visionOcrSensorCapture
        }

        let modelHydrationMarkers = [
            "hawq", "qat", "gguf", "hydrate", "hydration", "cold-load", "cold load",
            "load model", "load_models", "weights", "tensor", "onnx", "quantiz",
        ]
        if modelHydrationMarkers.contains(where: { lower.contains($0) }) {
            return .modelColdLoadHawq
        }

        let migrationBuilderMarkers = [
            "migrat", "rollback", "snapshot", "workspace", "unfold", "scaffold",
            "customize", "app builder", "import vault", "switch app", "clarification",
        ]
        if migrationBuilderMarkers.contains(where: { lower.contains($0) }) {
            return .appBuilderMigration
        }

        return .voiceThinkingMorph
    }

    /// Maps live runtime waiting booleans + optional measured telemetry to the active
    /// `SovereignWaitingContext`, or `nil` when the substrate is idle.
    public static func resolveActiveContext(
        isHydratingModels: Bool = false,
        isVoiceCommandRunning: Bool = false,
        isPqSigningOrExporting: Bool = false,
        isVerifyingFormalAirlock: Bool = false,
        isVisionOrSensorCapturing: Bool = false,
        isAppBuildingOrMigrating: Bool = false,
        activePrompt: String? = nil,
        detailSubtitle: String? = nil,
        loadedMiB: Double? = nil,
        totalMiB: Double? = nil,
        elapsedSeconds: Double? = nil,
        zeroEgressVerified: Bool = false,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool = false,
        isNativeLedgerBacked: Bool = false,
        isCancellable: Bool = false
    ) -> SovereignWaitingContext? {
        let trimmedDetail = detailSubtitle?.trimmingCharacters(in: .whitespacesAndNewlines)
        let explicitDetail = (trimmedDetail?.isEmpty == false) ? trimmedDetail : nil

        if isPqSigningOrExporting {
            return context(
                for: .pqSigningAttestation,
                subtitle: explicitDetail,
                elapsedSeconds: elapsedSeconds,
                zeroEgressVerified: zeroEgressVerified,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked,
                isCancellable: isCancellable
            )
        }
        if isVerifyingFormalAirlock {
            return context(
                for: .lean4PrivacyAirlock,
                subtitle: explicitDetail,
                elapsedSeconds: elapsedSeconds,
                zeroEgressVerified: zeroEgressVerified,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked,
                isCancellable: isCancellable
            )
        }
        if isVisionOrSensorCapturing {
            return context(
                for: .visionOcrSensorCapture,
                subtitle: explicitDetail,
                elapsedSeconds: elapsedSeconds,
                zeroEgressVerified: zeroEgressVerified,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked,
                isCancellable: isCancellable
            )
        }
        if isAppBuildingOrMigrating {
            return context(
                for: .appBuilderMigration,
                subtitle: explicitDetail,
                elapsedSeconds: elapsedSeconds,
                zeroEgressVerified: zeroEgressVerified,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked,
                isCancellable: isCancellable
            )
        }
        if isVoiceCommandRunning {
            let trimmedPrompt = activePrompt?.trimmingCharacters(in: .whitespacesAndNewlines)
            let voiceSubtitle: String?
            if let explicitDetail {
                voiceSubtitle = explicitDetail
            } else if let trimmedPrompt, !trimmedPrompt.isEmpty {
                voiceSubtitle = "Morphing \"\(trimmedPrompt)\" strictly on-device (FunctionGemma + LFM3)."
            } else {
                voiceSubtitle = nil
            }
            return context(
                for: .voiceThinkingMorph,
                subtitle: voiceSubtitle,
                elapsedSeconds: elapsedSeconds,
                zeroEgressVerified: zeroEgressVerified,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked,
                isCancellable: isCancellable
            )
        }
        if isHydratingModels {
            return context(
                for: .modelColdLoadHawq,
                subtitle: explicitDetail,
                loadedMiB: loadedMiB,
                totalMiB: totalMiB,
                elapsedSeconds: elapsedSeconds,
                zeroEgressVerified: zeroEgressVerified,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked,
                isCancellable: isCancellable
            )
        }
        return nil
    }

    /// Produces all 6 honest gallery preview contexts (measured MiB forwarded only when actually provided,
    /// and zero-egress verified ONLY when an explicit OS-socket witness + native ledger backing are supplied alongside `!ledgerDegraded`).
    public static func galleryContexts(
        measuredLoadedMiB: Double? = nil,
        measuredTotalMiB: Double? = nil,
        zeroEgressVerified: Bool = false,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool = false,
        isNativeLedgerBacked: Bool = false
    ) -> [SovereignWaitingContext] {
        SovereignRuntimeWaitingPhase.allCases.map { phase in
            context(
                for: phase,
                loadedMiB: phase == .modelColdLoadHawq ? measuredLoadedMiB : nil,
                totalMiB: phase == .modelColdLoadHawq ? measuredTotalMiB : nil,
                zeroEgressVerified: zeroEgressVerified,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked,
                isCancellable: false
            )
        }
    }
}

// MARK: - 2. Deterministic Cross-Platform Mathematical Evaluators

/// Pure-value normalized 2D point bounded inside `[0.0, 1.0]`.
public struct SovereignFlowyPoint: Equatable, Hashable, Sendable {
    public let x: Double
    public let y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

/// Pure-value 4-vertex origami vellum quad bounded inside `[0.0, 1.0]`.
public struct SovereignFlowyQuad: Equatable, Hashable, Sendable {
    public let p0: SovereignFlowyPoint
    public let p1: SovereignFlowyPoint
    public let p2: SovereignFlowyPoint
    public let p3: SovereignFlowyPoint

    public init(p0: SovereignFlowyPoint, p1: SovereignFlowyPoint, p2: SovereignFlowyPoint, p3: SovereignFlowyPoint) {
        self.p0 = p0
        self.p1 = p1
        self.p2 = p2
        self.p3 = p3
    }

    public var vertices: [SovereignFlowyPoint] { [p0, p1, p2, p3] }
}

/// Deterministic generative geometry evaluators shared bit-for-bit across iOS, Android, and Sovereign Web.
public enum SovereignFlowyMath {
    /// Serene static sculptural phase rendered whenever `reduceMotion` is enabled.
    public static let reducedMotionFrozenPhase: Double = 0.25
    public static let goldenRatio: Double = 1.6180339887498949

    private static func clampUnit(_ value: Double, minVal: Double = 0.04, maxVal: Double = 0.96) -> Double {
        min(maxVal, max(minVal, value))
    }

    /// Returns frozen `0.25` when `reduceMotion` is active, else normalized phase in `[0.0, 1.0)`.
    public static func effectivePhase(_ rawPhase: Double, reduceMotion: Bool) -> Double {
        if reduceMotion || !rawPhase.isFinite {
            return reducedMotionFrozenPhase
        }
        let wrapped = rawPhase - floor(rawPhase)
        return wrapped >= 1.0 ? 0.0 : max(0.0, wrapped)
    }

    /// 1. Flowing multi-layered OKLCH silk ribbons (`layerIndex` 0..2).
    public static func auroraSilkRibbonPoints(
        layerIndex: Int,
        phase: Double,
        reduceMotion: Bool = false,
        sampleCount: Int = 48
    ) -> [SovereignFlowyPoint] {
        let p: Double = effectivePhase(phase, reduceMotion: reduceMotion)
        let count: Int = max(8, sampleCount)
        let layer: Double = Double(max(0, layerIndex))
        let tau: Double = 2.0 * Double.pi * p
        let baseY: Double = 0.32 + layer * 0.17
        let denom: Double = Double(count - 1)
        let freq1: Double = 2.0 * Double.pi * (1.15 + 0.15 * layer)
        let phaseShift1: Double = tau + layer * 1.1
        let freq2: Double = 3.0 * Double.pi
        let phaseShift2: Double = layer * 2.0 - tau
        var points: [SovereignFlowyPoint] = []
        points.reserveCapacity(count)
        for idx in 0..<count {
            let t: Double = Double(idx) / denom
            let x: Double = 0.04 + 0.92 * t
            let angle1: Double = t * freq1 + phaseShift1
            let wave1: Double = 0.13 * sin(angle1)
            let angle2: Double = t * freq2 + phaseShift2
            let wave2: Double = 0.055 * cos(angle2)
            let y: Double = clampUnit(baseY + wave1 + wave2, minVal: 0.06, maxVal: 0.94)
            points.append(SovereignFlowyPoint(x: x, y: y))
        }
        return points
    }

    /// 2. Translucent organic sumi-e ink petals blooming calmly around `(0.5, 0.5)`.
    public static func sumiInkPetalContour(
        petalIndex: Int,
        petalCount: Int = 6,
        phase: Double,
        reduceMotion: Bool = false,
        sampleCount: Int = 40
    ) -> [SovereignFlowyPoint] {
        let p: Double = effectivePhase(phase, reduceMotion: reduceMotion)
        let total: Int = max(3, petalCount)
        let count: Int = max(12, sampleCount)
        let idxD: Double = Double(petalIndex)
        let tau: Double = 2.0 * Double.pi * p
        let angleRatio: Double = idxD / Double(total)
        let baseAngle: Double = angleRatio * 2.0 * Double.pi + 0.35 * sin(tau)
        let bloomArg: Double = tau + idxD * (Double.pi / 3.0)
        let bloom: Double = 0.80 + 0.14 * sin(bloomArg)
        let offsetDist: Double = 0.165 * bloom
        let cosA: Double = cos(baseAngle)
        let sinA: Double = sin(baseAngle)
        let cx: Double = 0.5 + offsetDist * cosA
        let cy: Double = 0.5 + offsetDist * sinA
        let countD: Double = Double(count)
        let radialScale: Double = 0.145 * bloom
        var points: [SovereignFlowyPoint] = []
        points.reserveCapacity(count)
        for i in 0..<count {
            let theta: Double = (Double(i) / countD) * 2.0 * Double.pi
            let cosTheta: Double = cos(theta)
            let sinTheta: Double = sin(theta)
            let harmonic: Double = 0.12 * sin(2.0 * theta + idxD)
            let lobe: Double = 1.0 + 0.42 * cosTheta + harmonic
            let rLocal: Double = radialScale * lobe
            let lx: Double = rLocal * cosTheta * 1.18
            let ly: Double = rLocal * sinTheta * 0.72
            let rx: Double = cx + lx * cosA - ly * sinA
            let ry: Double = cy + lx * sinA + ly * cosA
            points.append(SovereignFlowyPoint(x: clampUnit(rx), y: clampUnit(ry)))
        }
        return points
    }

    /// 3. Swirling molten sealing-wax spirals converging into the concentric brass ring (`strandIndex` 0..2).
    public static func moltenWaxSpiralPoints(
        strandIndex: Int,
        phase: Double,
        reduceMotion: Bool = false,
        sampleCount: Int = 64
    ) -> [SovereignFlowyPoint] {
        let p: Double = effectivePhase(phase, reduceMotion: reduceMotion)
        let count: Int = max(16, sampleCount)
        let strand: Double = Double(max(0, strandIndex))
        let tau: Double = 2.0 * Double.pi * p
        let turns: Double = 2.1
        let denom: Double = Double(count - 1)
        let strandOffset: Double = strand * (2.0 * Double.pi / 3.0)
        let turnSpan: Double = turns * 2.0 * Double.pi
        var points: [SovereignFlowyPoint] = []
        points.reserveCapacity(count)
        for i in 0..<count {
            let t: Double = Double(i) / denom
            let theta: Double = strandOffset + t * turnSpan - tau
            let rippleArg: Double = 6.0 * t * Double.pi + tau + strand
            let baseRadius: Double = 0.42 * (1.0 - 0.74 * t)
            let radius: Double = baseRadius + 0.018 * sin(rippleArg)
            let x: Double = clampUnit(0.5 + radius * cos(theta))
            let y: Double = clampUnit(0.5 + radius * sin(theta))
            points.append(SovereignFlowyPoint(x: x, y: y))
        }
        return points
    }

    /// 4. Golden-ratio Fibonacci Lissajous orbital filaments (`orbitIndex` 0..2).
    public static func celestialOrreryLissajousPoints(
        orbitIndex: Int,
        phase: Double,
        reduceMotion: Bool = false,
        sampleCount: Int = 72
    ) -> [SovereignFlowyPoint] {
        let p: Double = effectivePhase(phase, reduceMotion: reduceMotion)
        let count: Int = max(24, sampleCount)
        let ratios: [(Double, Double)] = [(2.0, 3.0), (3.0, 5.0), (5.0, 8.0)]
        let idx: Int = abs(orbitIndex) % ratios.count
        let (freqA, freqB) = ratios[idx]
        let amp: Double = 0.38 - Double(idx) * 0.065
        let dir: Double = (idx % 2 == 0) ? 1.0 : -1.0
        let delta: Double = (Double.pi / 4.0) + Double.pi * p * dir
        let countD: Double = Double(count)
        var points: [SovereignFlowyPoint] = []
        points.reserveCapacity(count)
        for i in 0..<count {
            let u: Double = (Double(i) / countD) * 2.0 * Double.pi
            let x: Double = clampUnit(0.5 + amp * sin(freqA * u + delta))
            let y: Double = clampUnit(0.5 + amp * sin(freqB * u))
            points.append(SovereignFlowyPoint(x: x, y: y))
        }
        return points
    }

    /// Orbital node bead gliding along a celestial Lissajous filament.
    public static func celestialOrreryNode(
        orbitIndex: Int,
        phase: Double,
        reduceMotion: Bool = false
    ) -> SovereignFlowyPoint {
        let p: Double = effectivePhase(phase, reduceMotion: reduceMotion)
        let ratios: [(Double, Double)] = [(2.0, 3.0), (3.0, 5.0), (5.0, 8.0)]
        let idx: Int = abs(orbitIndex) % ratios.count
        let (freqA, freqB) = ratios[idx]
        let amp: Double = 0.38 - Double(idx) * 0.065
        let dir: Double = (idx % 2 == 0) ? 1.0 : -1.0
        let delta: Double = (Double.pi / 4.0) + Double.pi * p * dir
        let idxShift: Double = Double(idx) * (2.0 * Double.pi / 3.0)
        let u: Double = 2.0 * Double.pi * p + idxShift
        return SovereignFlowyPoint(
            x: clampUnit(0.5 + amp * sin(freqA * u + delta)),
            y: clampUnit(0.5 + amp * sin(freqB * u))
        )
    }

    /// 5. Shimmering refractive liquid-glass light caustics (`bandIndex` 0..3).
    public static func prismCausticWavePoints(
        bandIndex: Int,
        phase: Double,
        reduceMotion: Bool = false,
        sampleCount: Int = 56
    ) -> [SovereignFlowyPoint] {
        let p: Double = effectivePhase(phase, reduceMotion: reduceMotion)
        let count: Int = max(12, sampleCount)
        let band: Double = Double(max(0, bandIndex))
        let tau: Double = 2.0 * Double.pi * p
        let centerY: Double = 0.24 + band * 0.17
        let denom: Double = Double(count - 1)
        let phaseBand1: Double = tau + band * 0.85
        let phaseBand2: Double = band * 1.4 - tau
        var points: [SovereignFlowyPoint] = []
        points.reserveCapacity(count)
        for i in 0..<count {
            let t: Double = Double(i) / denom
            let x: Double = 0.06 + 0.88 * t
            let argA: Double = t * 3.0 * Double.pi + phaseBand1
            let argB: Double = t * 1.5 * Double.pi - tau
            let caustic: Double = 0.095 * sin(argA) * cos(argB)
            let argC: Double = t * 5.0 * Double.pi + phaseBand2
            let shimmer: Double = 0.045 * sin(argC)
            let y: Double = clampUnit(centerY + caustic + shimmer, minVal: 0.06, maxVal: 0.94)
            points.append(SovereignFlowyPoint(x: x, y: y))
        }
        return points
    }

    /// 6. Four tactile origami / Dieter Rams translucent vellum planes unfolding into balanced Bento cards.
    public static func kineticPaperFoldQuads(
        phase: Double,
        reduceMotion: Bool = false
    ) -> [SovereignFlowyQuad] {
        let p: Double = effectivePhase(phase, reduceMotion: reduceMotion)
        let unfold: Double = 0.5 - 0.5 * cos(2.0 * Double.pi * p)
        let shear: Double = (1.0 - unfold) * 0.055
        let targets: [(Double, Double, Double, Double, Double)] = [
            (0.13, 0.15, 0.47, 0.46, -1.0), // Top-left Bento card
            (0.53, 0.15, 0.87, 0.46, 1.0),  // Top-right Bento card
            (0.13, 0.54, 0.47, 0.85, -1.0), // Bottom-left Bento card
            (0.53, 0.54, 0.87, 0.85, 1.0),  // Bottom-right Bento card
        ]
        var quads: [SovereignFlowyQuad] = []
        quads.reserveCapacity(targets.count)
        for (idx, rect) in targets.enumerated() {
            let (tx0, ty0, tx1, ty1, side) = rect
            let foldBiasX: Double = (idx % 2 == 0) ? -0.11 : 0.11
            let foldBiasY: Double = (idx < 2) ? -0.10 : 0.10
            let fx0: Double = 0.5 + foldBiasX - 0.12
            let fx1: Double = 0.5 + foldBiasX + 0.12
            let fy0: Double = 0.5 + foldBiasY - 0.11
            let fy1: Double = 0.5 + foldBiasY + 0.11

            let x0: Double = fx0 + (tx0 - fx0) * unfold
            let x1: Double = fx1 + (tx1 - fx1) * unfold
            let y0: Double = fy0 + (ty0 - fy0) * unfold
            let y1: Double = fy1 + (ty1 - fy1) * unfold
            let s: Double = shear * side
            let absS: Double = abs(s)
            let p0 = SovereignFlowyPoint(
                x: clampUnit(x0 + s, minVal: 0.06, maxVal: 0.94),
                y: clampUnit(y0 - absS * 0.6, minVal: 0.06, maxVal: 0.94)
            )
            let p1 = SovereignFlowyPoint(
                x: clampUnit(x1 + s * 0.4, minVal: 0.06, maxVal: 0.94),
                y: clampUnit(y0 + absS * 0.4, minVal: 0.06, maxVal: 0.94)
            )
            let p2 = SovereignFlowyPoint(
                x: clampUnit(x1 - s, minVal: 0.06, maxVal: 0.94),
                y: clampUnit(y1 + absS * 0.6, minVal: 0.06, maxVal: 0.94)
            )
            let p3 = SovereignFlowyPoint(
                x: clampUnit(x0 - s * 0.4, minVal: 0.06, maxVal: 0.94),
                y: clampUnit(y1 - absS * 0.4, minVal: 0.06, maxVal: 0.94)
            )
            quads.append(SovereignFlowyQuad(p0: p0, p1: p1, p2: p2, p3: p3))
        }
        return quads
    }

    /// Unified primary-path facade across all 6 waiting canvas styles for deterministic unit verification.
    public static func samplePrimaryPath(
        for style: SovereignLoadingCanvasStyle,
        phase: Double,
        reduceMotion: Bool = false
    ) -> [SovereignFlowyPoint] {
        switch style {
        case .auroraSilkRibbon:
            return auroraSilkRibbonPoints(layerIndex: 0, phase: phase, reduceMotion: reduceMotion)
        case .inkSumiBloom:
            return sumiInkPetalContour(petalIndex: 0, phase: phase, reduceMotion: reduceMotion)
        case .moltenWaxPour:
            return moltenWaxSpiralPoints(strandIndex: 0, phase: phase, reduceMotion: reduceMotion)
        case .celestialOrrery:
            return celestialOrreryLissajousPoints(orbitIndex: 0, phase: phase, reduceMotion: reduceMotion)
        case .prismCausticWave:
            return prismCausticWavePoints(bandIndex: 0, phase: phase, reduceMotion: reduceMotion)
        case .kineticPaperFold:
            return kineticPaperFoldQuads(phase: phase, reduceMotion: reduceMotion).flatMap { $0.vertices }
        }
    }
}

// MARK: - 3. SwiftUI 120 Hz Artistic Flowy Waiting View (`SovereignFlowyLoadingView`)

/// Accessible, zero-egress artistic waiting screen rendering 6 distinct generative artworks.
public struct SovereignFlowyLoadingView: View {
    public let context: SovereignWaitingContext
    public let compact: Bool
    public let scrollable: Bool
    public let onCancel: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    public init(
        context: SovereignWaitingContext,
        compact: Bool = false,
        scrollable: Bool? = nil,
        onCancel: (() -> Void)? = nil
    ) {
        self.context = context
        self.compact = compact
        self.scrollable = scrollable ?? !compact
        self.onCancel = onCancel
    }

    private var surfaceColor: Color {
        HexColor.parse(context.style.surfaceHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    private var inkColor: Color {
        HexColor.parse(context.style.inkHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    private var mutedColor: Color {
        HexColor.parse(context.style.mutedHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    private var primaryAccent: Color {
        HexColor.parse(context.style.primaryAccentHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    private var secondaryAccent: Color {
        HexColor.parse(context.style.secondaryAccentHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    private var tertiaryAccent: Color {
        HexColor.parse(context.style.tertiaryAccentHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    public var body: some View {
        let isAccessibilityText = dynamicTypeSize.isAccessibilitySize
        let canvasHeight: CGFloat = compact ? 136 : (isAccessibilityText ? 184 : 232)

        let cardBody = VStack(spacing: compact ? 10 : 18) {
            generativeCanvasCard(height: canvasHeight)

            VStack(spacing: compact ? 4 : 8) {
                Text(context.phaseTitle)
                    .font(compact ? .headline.weight(.semibold) : .title3.weight(.semibold))
                    .foregroundStyle(inkColor)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)

                Text(context.subtitle)
                    .font(.subheadline)
                    .foregroundStyle(mutedColor)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 8)

            honestProgressBlock

            telemetryBadgesRow(isAccessibilityText: isAccessibilityText)

            if context.isCancellable || onCancel != nil {
                Button(role: .cancel) {
                    onCancel?()
                } label: {
                    Text("Cancel")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(inkColor)
                        .padding(.horizontal, 20)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(inkColor.opacity(0.12))
                        .overlay(
                            Capsule().stroke(inkColor.opacity(0.32), lineWidth: 1.2)
                        )
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sovereign_flowy_loading_cancel_\(context.style.wireId)")
            }
        }
        .padding(.horizontal, compact ? 14 : 16)
        .padding(.vertical, compact ? 14 : 22)
        .frame(maxWidth: 560)
        .frame(maxWidth: .infinity)

        Group {
            if scrollable {
                ScrollView(.vertical, showsIndicators: false) {
                    cardBody
                }
            } else {
                cardBody
            }
        }
        .background(surfaceColor)
        .clipShape(RoundedRectangle(cornerRadius: compact ? 18 : 24, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: compact ? 18 : 24, style: .continuous)
                .stroke(primaryAccent.opacity(0.28), lineWidth: 1.2)
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sovereign_flowy_loading_\(context.style.wireId)")
    }

    @ViewBuilder
    private func generativeCanvasCard(height: CGFloat) -> some View {
        TimelineView(.animation(minimumInterval: 1.0 / 120.0, paused: reduceMotion)) { timeline in
            let rawPhase = timeline.date.timeIntervalSinceReferenceDate / context.style.cycleDurationSeconds
            let phase = SovereignFlowyMath.effectivePhase(rawPhase, reduceMotion: reduceMotion)
            Canvas { ctx, size in
                drawArtwork(ctx: &ctx, size: size, phase: phase)
            }
            .frame(maxWidth: .infinity)
            .frame(height: height)
        }
        .background(surfaceColor.opacity(0.95))
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .stroke(inkColor.opacity(0.12), lineWidth: 1.0)
        )
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(context.style.displayName) waiting artwork")
        .accessibilityValue(reduceMotion ? "Static calm artwork (Reduce Motion enabled)" : "Animated generative artwork")
    }

    @ViewBuilder
    private var honestProgressBlock: some View {
        VStack(spacing: 6) {
            if let fraction = context.clampedProgressFraction {
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(inkColor.opacity(0.14))
                        Capsule()
                            .fill(primaryAccent)
                            .frame(width: max(8, geo.size.width * CGFloat(fraction)))
                    }
                }
                .frame(height: 8)
                .accessibilityLabel("Measured byte progress")
                .accessibilityValue(context.honestProgressSummary)
            }
            Text(context.honestProgressSummary)
                .font(.caption.monospaced())
                .foregroundStyle(mutedColor)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 8)
    }

    @ViewBuilder
    private func telemetryBadgesRow(isAccessibilityText: Bool) -> some View {
        let singleLine = !isAccessibilityText
        let pills = Group {
            telemetryPill(
                text: context.style.telemetryTag,
                accent: primaryAccent,
                singleLine: singleLine
            )
            telemetryPill(
                text: context.egressBadgeText,
                accent: context.isStrictlyMeasuredZeroEgress ? secondaryAccent : tertiaryAccent,
                singleLine: singleLine
            )
            if reduceMotion {
                telemetryPill(
                    text: "Reduce Motion · Static Calm",
                    accent: tertiaryAccent,
                    singleLine: singleLine
                )
            }
        }
        if isAccessibilityText || compact || reduceMotion {
            VStack(spacing: 6) { pills }
        } else {
            HStack(spacing: 6) { pills }
        }
    }

    @ViewBuilder
    private func telemetryPill(text: String, accent: Color, singleLine: Bool = true) -> some View {
        let displayText = DeviceHardwareIdentity.withNonBreakingZeroBytes(text)
        if singleLine {
            Text(displayText)
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(inkColor)
                .lineLimit(1)
                .minimumScaleFactor(0.80)
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .background(accent.opacity(0.18))
                .overlay(Capsule().stroke(accent.opacity(0.45), lineWidth: 1.0))
                .clipShape(Capsule())
        } else {
            Text(displayText)
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(inkColor)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(accent.opacity(0.18))
                .overlay(Capsule().stroke(accent.opacity(0.45), lineWidth: 1.0))
                .clipShape(Capsule())
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func cgPoint(_ pt: SovereignFlowyPoint, in size: CGSize) -> CGPoint {
        CGPoint(x: pt.x * size.width, y: pt.y * size.height)
    }

    private func radialPoint(_ pt: SovereignFlowyPoint, in size: CGSize) -> CGPoint {
        let side = min(size.width, size.height)
        let ox = (size.width - side) * 0.5
        let oy = (size.height - side) * 0.5
        return CGPoint(x: ox + pt.x * side, y: oy + pt.y * side)
    }

    private func drawArtwork(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        switch context.style {
        case .auroraSilkRibbon:
            drawAuroraSilkRibbon(ctx: &ctx, size: size, phase: phase)
        case .inkSumiBloom:
            drawInkSumiBloom(ctx: &ctx, size: size, phase: phase)
        case .moltenWaxPour:
            drawMoltenWaxPour(ctx: &ctx, size: size, phase: phase)
        case .celestialOrrery:
            drawCelestialOrrery(ctx: &ctx, size: size, phase: phase)
        case .prismCausticWave:
            drawPrismCausticWave(ctx: &ctx, size: size, phase: phase)
        case .kineticPaperFold:
            drawKineticPaperFold(ctx: &ctx, size: size, phase: phase)
        }
    }

    private func drawAuroraSilkRibbon(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        let colors = [primaryAccent, secondaryAccent, tertiaryAccent]
        for layer in 0..<3 {
            let pts = SovereignFlowyMath.auroraSilkRibbonPoints(layerIndex: layer, phase: phase, reduceMotion: reduceMotion)
            guard let first = pts.first else { continue }
            let ribbonHalfH = size.height * (0.075 - CGFloat(layer) * 0.012)
            var band = Path()
            band.move(to: CGPoint(x: first.x * size.width, y: first.y * size.height - ribbonHalfH))
            for p in pts.dropFirst() {
                band.addLine(to: CGPoint(x: p.x * size.width, y: p.y * size.height - ribbonHalfH))
            }
            for p in pts.reversed() {
                band.addLine(to: CGPoint(x: p.x * size.width, y: p.y * size.height + ribbonHalfH))
            }
            band.closeSubpath()
            ctx.fill(
                band,
                with: .linearGradient(
                    Gradient(colors: [colors[layer].opacity(0.08), colors[layer].opacity(0.42), colors[(layer + 1) % 3].opacity(0.14)]),
                    startPoint: CGPoint(x: 0, y: size.height * 0.2),
                    endPoint: CGPoint(x: size.width, y: size.height * 0.8)
                )
            )
            var spine = Path()
            spine.move(to: cgPoint(first, in: size))
            for p in pts.dropFirst() { spine.addLine(to: cgPoint(p, in: size)) }
            ctx.stroke(
                spine,
                with: .color(colors[layer].opacity(0.88)),
                style: StrokeStyle(lineWidth: 2.2, lineCap: .round, lineJoin: .round)
            )
        }
    }

    private func drawInkSumiBloom(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        let colors = [primaryAccent, secondaryAccent, tertiaryAccent]
        for petalIdx in 0..<6 {
            let contour = SovereignFlowyMath.sumiInkPetalContour(petalIndex: petalIdx, phase: phase, reduceMotion: reduceMotion)
            guard let first = contour.first else { continue }
            var path = Path()
            path.move(to: radialPoint(first, in: size))
            for p in contour.dropFirst() { path.addLine(to: radialPoint(p, in: size)) }
            path.closeSubpath()
            let c = colors[petalIdx % colors.count]
            ctx.fill(path, with: .color(c.opacity(petalIdx % 2 == 0 ? 0.24 : 0.16)))
            ctx.stroke(path, with: .color(c.opacity(0.76)), lineWidth: 1.4)
        }
        let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)
        let coreR = min(size.width, size.height) * 0.09
        ctx.fill(
            Path(ellipseIn: CGRect(x: center.x - coreR, y: center.y - coreR, width: coreR * 2, height: coreR * 2)),
            with: .radialGradient(
                Gradient(colors: [secondaryAccent.opacity(0.85), primaryAccent.opacity(0.18)]),
                center: center,
                startRadius: 1,
                endRadius: coreR
            )
        )
    }

    private func drawMoltenWaxPour(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)
        let ringR = min(size.width, size.height) * 0.36
        let colors = [primaryAccent, secondaryAccent, tertiaryAccent]
        for strand in 0..<3 {
            let pts = SovereignFlowyMath.moltenWaxSpiralPoints(strandIndex: strand, phase: phase, reduceMotion: reduceMotion)
            guard let first = pts.first else { continue }
            var spiral = Path()
            spiral.move(to: radialPoint(first, in: size))
            for p in pts.dropFirst() { spiral.addLine(to: radialPoint(p, in: size)) }
            ctx.stroke(
                spiral,
                with: .color(colors[strand].opacity(strand == 0 ? 0.90 : 0.72)),
                style: StrokeStyle(lineWidth: strand == 0 ? 5.5 : 3.5, lineCap: .round, lineJoin: .round)
            )
        }
        let brassRect = CGRect(x: center.x - ringR, y: center.y - ringR, width: ringR * 2, height: ringR * 2)
        ctx.stroke(Path(ellipseIn: brassRect), with: .color(tertiaryAccent.opacity(0.75)), lineWidth: 2.2)

        // Subtle Fox Wax Seal silhouette preview inside the concentric brass ring
        let foxBox = min(size.width, size.height) * 0.44
        let fx0 = center.x - foxBox * 0.5
        let fy0 = center.y - foxBox * 0.5
        var foxPath = Path()
        if let f0 = FoxWaxSealGeometry.foxHeadOutline.first {
            foxPath.move(to: CGPoint(x: fx0 + f0.x * foxBox, y: fy0 + f0.y * foxBox))
            for p in FoxWaxSealGeometry.foxHeadOutline.dropFirst() {
                foxPath.addLine(to: CGPoint(x: fx0 + p.x * foxBox, y: fy0 + p.y * foxBox))
            }
            foxPath.closeSubpath()
        }
        ctx.fill(foxPath, with: .color(inkColor.opacity(0.22)))
        ctx.stroke(foxPath, with: .color(tertiaryAccent.opacity(0.85)), lineWidth: 1.4)
    }

    private func drawCelestialOrrery(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)
        let outerR = min(size.width, size.height) * 0.44
        ctx.stroke(
            Path(ellipseIn: CGRect(x: center.x - outerR, y: center.y - outerR, width: outerR * 2, height: outerR * 2)),
            with: .color(primaryAccent.opacity(0.32)),
            style: StrokeStyle(lineWidth: 1.2, dash: [4, 4])
        )
        let innerR = outerR / CGFloat(SovereignFlowyMath.goldenRatio)
        ctx.stroke(
            Path(ellipseIn: CGRect(x: center.x - innerR, y: center.y - innerR, width: innerR * 2, height: innerR * 2)),
            with: .color(tertiaryAccent.opacity(0.35)),
            lineWidth: 1.0
        )

        let colors = [primaryAccent, secondaryAccent, tertiaryAccent]
        for orbit in 0..<3 {
            let pts = SovereignFlowyMath.celestialOrreryLissajousPoints(orbitIndex: orbit, phase: phase, reduceMotion: reduceMotion)
            guard let first = pts.first else { continue }
            var loop = Path()
            loop.move(to: radialPoint(first, in: size))
            for p in pts.dropFirst() { loop.addLine(to: radialPoint(p, in: size)) }
            loop.closeSubpath()
            ctx.stroke(loop, with: .color(colors[orbit].opacity(0.74)), lineWidth: orbit == 0 ? 1.8 : 1.25)

            let node = radialPoint(SovereignFlowyMath.celestialOrreryNode(orbitIndex: orbit, phase: phase, reduceMotion: reduceMotion), in: size)
            let nr: CGFloat = orbit == 0 ? 4.8 : 3.6
            ctx.fill(
                Path(ellipseIn: CGRect(x: node.x - nr, y: node.y - nr, width: nr * 2, height: nr * 2)),
                with: .color(colors[orbit])
            )
        }
        ctx.fill(
            Path(ellipseIn: CGRect(x: center.x - 4, y: center.y - 4, width: 8, height: 8)),
            with: .color(primaryAccent)
        )
    }

    private func drawPrismCausticWave(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        let colors = [primaryAccent, secondaryAccent, tertiaryAccent, inkColor]
        let frostedRect = CGRect(x: size.width * 0.08, y: size.height * 0.14, width: size.width * 0.84, height: size.height * 0.72)
        ctx.fill(
            Path(roundedRect: frostedRect, cornerRadius: 14),
            with: .linearGradient(
                Gradient(colors: [primaryAccent.opacity(0.10), secondaryAccent.opacity(0.08), tertiaryAccent.opacity(0.10)]),
                startPoint: CGPoint(x: frostedRect.minX, y: frostedRect.minY),
                endPoint: CGPoint(x: frostedRect.maxX, y: frostedRect.maxY)
            )
        )
        ctx.stroke(Path(roundedRect: frostedRect, cornerRadius: 14), with: .color(inkColor.opacity(0.18)), lineWidth: 1.0)

        for band in 0..<4 {
            let pts = SovereignFlowyMath.prismCausticWavePoints(bandIndex: band, phase: phase, reduceMotion: reduceMotion)
            guard let first = pts.first else { continue }
            var wave = Path()
            wave.move(to: cgPoint(first, in: size))
            for p in pts.dropFirst() { wave.addLine(to: cgPoint(p, in: size)) }
            let c = colors[band % colors.count]
            ctx.stroke(wave, with: .color(c.opacity(0.24)), style: StrokeStyle(lineWidth: 9.0, lineCap: .round))
            ctx.stroke(wave, with: .color(c.opacity(0.90)), style: StrokeStyle(lineWidth: 2.0, lineCap: .round))
        }
    }

    private func drawKineticPaperFold(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        let quads = SovereignFlowyMath.kineticPaperFoldQuads(phase: phase, reduceMotion: reduceMotion)
        let tints = [primaryAccent, secondaryAccent, tertiaryAccent, primaryAccent]
        for (idx, q) in quads.enumerated() {
            var poly = Path()
            poly.move(to: cgPoint(q.p0, in: size))
            poly.addLine(to: cgPoint(q.p1, in: size))
            poly.addLine(to: cgPoint(q.p2, in: size))
            poly.addLine(to: cgPoint(q.p3, in: size))
            poly.closeSubpath()
            let tint = tints[idx % tints.count]
            ctx.fill(poly, with: .color(tint.opacity(idx == 0 ? 0.28 : 0.19)))
            ctx.stroke(poly, with: .color(inkColor.opacity(0.62)), lineWidth: 1.4)

            // Crisp Dieter Rams origami fold crease across diagonal
            var crease = Path()
            crease.move(to: cgPoint(q.p0, in: size))
            crease.addLine(to: cgPoint(q.p2, in: size))
            ctx.stroke(crease, with: .color(tint.opacity(0.55)), style: StrokeStyle(lineWidth: 1.0, dash: [3, 3]))
        }
    }
}

// MARK: - 4. All-6 Live Native Canvas Preview Gallery (`SELFWARE_SIM_SHEET=loading_gallery`)

/// Interactive live preview gallery rendering all 6 native `SovereignFlowyLoadingView` canvases
/// for real-device QA & BrowserStack screenshot capture (0 B cloud egress, HIG >= 44pt, Reduce Motion safe).
public struct SovereignFlowyLoadingGalleryView: View {
    public let zeroEgressVerified: Bool
    public let osSocketPosture: String
    public let txAccountingBasis: String
    public let ledgerDegraded: Bool
    public let isNativeLedgerBacked: Bool
    public let measuredLoadedMiB: Double?
    public let measuredTotalMiB: Double?
    public let onClose: (() -> Void)?

    @Environment(\.colorScheme) private var colorScheme
    @State private var selectedStyle: SovereignLoadingCanvasStyle?

    public init(
        initialSelectedStyle: SovereignLoadingCanvasStyle? = nil,
        zeroEgressVerified: Bool = false,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool = false,
        isNativeLedgerBacked: Bool = false,
        measuredLoadedMiB: Double? = nil,
        measuredTotalMiB: Double? = nil,
        onClose: (() -> Void)? = nil
    ) {
        let resolvedPosture = SovereignOsSocketEgressEvaluator.normalizePosture(
            osSocketPosture ?? "unmeasured"
        )
        let cleanedBasis = (txAccountingBasis ?? "unmeasured")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let resolvedBasis = cleanedBasis.isEmpty ? "unmeasured" : cleanedBasis
        let strictlyMeasured = zeroEgressVerified
            && resolvedPosture == "measured_zero"
            && resolvedBasis == "measured"
            && !ledgerDegraded
            && isNativeLedgerBacked

        self._selectedStyle = State(initialValue: initialSelectedStyle)
        self.zeroEgressVerified = strictlyMeasured
        self.osSocketPosture = resolvedPosture
        self.txAccountingBasis = resolvedBasis
        self.ledgerDegraded = ledgerDegraded
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.measuredLoadedMiB = measuredLoadedMiB
        self.measuredTotalMiB = measuredTotalMiB
        self.onClose = onClose
    }

    public var isStrictlyMeasuredZeroEgress: Bool {
        zeroEgressVerified
            && osSocketPosture == "measured_zero"
            && txAccountingBasis == "measured"
            && !ledgerDegraded
            && isNativeLedgerBacked
    }

    public var headerStatusSubtitle: String {
        if isStrictlyMeasuredZeroEgress {
            return "6 Live Native Waiting States · Measured 0\u{00A0}B Cloud"
        }
        if ledgerDegraded {
            return "6 Live Native Waiting States · LEDGER DEGRADED · UNMEASURED"
        }
        if isNativeLedgerBacked && osSocketPosture == "unmeasured" {
            return "6 Live Native Waiting States · \(SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge)"
        }
        return "6 Live Native Waiting States · \(SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)"
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Sovereign Flowy Canvases")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .accessibilityAddTraits(.isHeader)
                    Text(headerStatusSubtitle)
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Spacer(minLength: 8)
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
                    .accessibilityIdentifier("loading_gallery_close_button")
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(SelfwarePalette.panel)

            Divider().background(SelfwarePalette.hairline)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    gallerySelectorChip(
                        title: "All 6",
                        isSelected: selectedStyle == nil,
                        identifier: "loading_gallery_tab_all"
                    ) {
                        selectedStyle = nil
                    }
                    ForEach(SovereignLoadingCanvasStyle.allCases) { style in
                        gallerySelectorChip(
                            title: style.displayName,
                            isSelected: selectedStyle == style,
                            identifier: "loading_gallery_tab_\(style.wireId)"
                        ) {
                            selectedStyle = style
                        }
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
            }
            .background(SelfwarePalette.panelAlt)

            Divider().background(SelfwarePalette.hairline)

            ScrollView(.vertical, showsIndicators: true) {
                VStack(spacing: 16) {
                    if let focused = selectedStyle {
                        let phase = SovereignLoadingRouter.phase(for: focused)
                        let ctx = SovereignLoadingRouter.context(
                            for: phase,
                            loadedMiB: phase == .modelColdLoadHawq ? measuredLoadedMiB : nil,
                            totalMiB: phase == .modelColdLoadHawq ? measuredTotalMiB : nil,
                            zeroEgressVerified: zeroEgressVerified,
                            osSocketPosture: osSocketPosture,
                            txAccountingBasis: txAccountingBasis,
                            ledgerDegraded: ledgerDegraded,
                            isNativeLedgerBacked: isNativeLedgerBacked,
                            isCancellable: false
                        )
                        SovereignFlowyLoadingView(context: ctx, compact: false, scrollable: false)
                    } else {
                        ForEach(
                            SovereignLoadingRouter.galleryContexts(
                                measuredLoadedMiB: measuredLoadedMiB,
                                measuredTotalMiB: measuredTotalMiB,
                                zeroEgressVerified: zeroEgressVerified,
                                osSocketPosture: osSocketPosture,
                                txAccountingBasis: txAccountingBasis,
                                ledgerDegraded: ledgerDegraded,
                                isNativeLedgerBacked: isNativeLedgerBacked
                            ),
                            id: \.style.wireId
                        ) { ctx in
                            SovereignFlowyLoadingView(context: ctx, compact: false, scrollable: false)
                        }
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity)
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sovereign_flowy_loading_gallery")
    }

    private func gallerySelectorChip(
        title: String,
        isSelected: Bool,
        identifier: String,
        action: @escaping () -> Void
    ) -> some View {
        let selectedFg = SubstrateAppCoordinator.accessibleProminentForeground(
            forAccentHex: nil,
            colorScheme: colorScheme
        )
        return Button(action: action) {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(isSelected ? selectedFg : SelfwarePalette.textPrimary)
                .padding(.horizontal, 14)
                .frame(minWidth: 44, minHeight: 44)
                .background(isSelected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.panel)
                .overlay(
                    Capsule().strokeBorder(
                        isSelected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.hairline,
                        lineWidth: 1.0
                    )
                )
                .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
    }
}
