import Security
import SelfwareCoreBridge
import SwiftUI
#if canImport(PhotosUI)
import PhotosUI
#endif
#if canImport(UIKit)
import UIKit
#endif

/// Observable state & offline orchestrator for the MedGemma 2 4B (E4B) First-Interaction
/// Private Health & Self-Diagnostics surface. Enforces `0 B` cloud egress, honest
/// `NEURAL LIVE` vs. `DETERMINISTIC FALLBACK` telemetry, immediate offline red-flag escalation,
/// ephemeral burn vs. encrypted timeline storage, and single-action cryptographic panic-wipe.
@MainActor
public final class HealthDiagnosticsViewModel: ObservableObject {
    @Published public var capability: HealthCapabilityReport?
    @Published public var persistenceMode: HealthPersistenceMode = .ephemeralBurn
    @Published public var calibration: HealthCalibrationProfile = HealthCalibrationProfile()
    @Published public var interviewSkipped: Bool = false

    @Published public var promptText: String = ""
    @Published public var hasImageAttachment: Bool = false
    @Published public var imageSoftTokensCount: Int = 280
    @Published public var hasAudioAttachment: Bool = false
    @Published public var audioDurationMs: UInt32 = 10_000
    @Published public var enableThinking: Bool = false

    @Published public var lastResponse: HealthInteractResponse?
    @Published public var failedUrgentEscalation: UrgentEscalation?
    @Published public var lastBurnReceipt: HealthBurnResponse?
    @Published public var timelineRecords: [HealthTimelineRecord] = []
    @Published public var overviewResponse: HealthOverviewResponse?
    @Published public var lastWipeReceipt: HealthWipeResponse?

    @Published public var pqRecoveryKeyHex: String = ""
    @Published public var exportedSnapshotResponse: HealthExportSnapshotResponse?
    @Published public var restoreSnapshotInput: String = ""
    @Published public var lastRestoreResponse: HealthRestoreSnapshotResponse?
    @Published public var clinicalMathResult: ClinicalMathResponse?
    @Published public var pediatricWeightKgText: String = "14.0"
    @Published public var pediatricAgeMonthsText: String = "36"
    @Published public var pediatricMedication: String = "acetaminophen"

    @Published public var statusBanner: String?
    @Published public var errorMessage: String?
    @Published public var isBusy: Bool = false
    @Published public var isPanicWipeConfirmationPresented: Bool = false
    @Published public private(set) var livePrivacyLedger: PrivacyLedger?
    public private(set) var isNativeLedgerBacked: Bool
    private var explicitNativeLedgerBackedOverride: Bool?
    private var osSocketPostureOverrideForTesting: String? = nil
    private var txAccountingBasisOverrideForTesting: String? = nil
    private var ledgerDegradedOverrideForTesting: Bool? = nil

    private let client: SelfwareCoreClient?
    private let privacyLedgerProvider: (() throws -> PrivacyLedger)?
    private let biometricGate: (any BiometricAuthenticating)?
    private let onTimelineMutated: (() -> Void)?

    public init(
        client: SelfwareCoreClient?,
        privacyLedgerProvider: (() throws -> PrivacyLedger)? = nil,
        isNativeLedgerBacked: Bool? = nil,
        biometricGate: (any BiometricAuthenticating)? = AppleBiometricGateService(),
        onTimelineMutated: (() -> Void)? = nil
    ) {
        self.client = client
        self.privacyLedgerProvider = privacyLedgerProvider
        self.explicitNativeLedgerBackedOverride = isNativeLedgerBacked
        self.isNativeLedgerBacked = isNativeLedgerBacked ?? (client != nil)
        self.biometricGate = biometricGate
        self.onTimelineMutated = onTimelineMutated
    }

    public var biometricModalityDisplayName: String {
        biometricGate?.availableModality.displayName ?? "Biometrics"
    }

    /// Strict 3-flag witness check for `"Wipe verified"` (`M8` / `P1 #10`, `AGENTS.md` Rule 3).
    public nonisolated static func isWipeStrictlyVerified(_ wipe: HealthWipeResponse) -> Bool {
        wipe.ok && wipe.keyZeroized && wipe.kvZeroized
    }

    /// Resolves honest wipe status badge & detail copy (`M8` / `P1 #10`):
    /// renders green `.verified` / `"Wipe verified: ..."` ONLY when `wipe.ok && wipe.keyZeroized && wipe.kvZeroized`.
    public nonisolated static func resolveWipeVerificationDisplay(
        _ wipe: HealthWipeResponse
    ) -> (badgeLabel: String, badgeLevel: HonestStatusBadge.Level, detailText: String, isVerified: Bool) {
        if isWipeStrictlyVerified(wipe) {
            return (
                badgeLabel: "WIPE VERIFIED",
                badgeLevel: .verified,
                detailText: "Wipe verified: files_wiped=\(wipe.filesWiped), key_zeroized=true, kv_zeroized=true, egress=\(wipe.egressCloudBytes) B. \(wipe.offlinePqKeyNotice)",
                isVerified: true
            )
        }
        let label = !wipe.ok ? "WIPE FAILED · BLOCKED" : "WIPE INCOMPLETE · BLOCKED"
        return (
            badgeLabel: label,
            badgeLevel: .blocked,
            detailText: "Wipe incomplete (NOT verified): ok=\(wipe.ok ? "true" : "false"), files_wiped=\(wipe.filesWiped), key_zeroized=\(wipe.keyZeroized ? "true" : "false"), kv_zeroized=\(wipe.kvZeroized ? "true" : "false"), egress=\(wipe.egressCloudBytes) B.",
            isVerified: false
        )
    }

    public func setPrivacyLedgerForTesting(
        _ ledger: PrivacyLedger?,
        isNativeLedgerBacked: Bool? = nil,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool? = nil
    ) {
        self.livePrivacyLedger = ledger
        if let isNativeLedgerBacked {
            self.explicitNativeLedgerBackedOverride = isNativeLedgerBacked
            self.isNativeLedgerBacked = isNativeLedgerBacked
        } else if let explicit = self.explicitNativeLedgerBackedOverride {
            self.isNativeLedgerBacked = explicit
        } else {
            self.isNativeLedgerBacked = (self.client != nil && ledger != nil)
        }
        self.osSocketPostureOverrideForTesting = osSocketPosture
        self.txAccountingBasisOverrideForTesting = txAccountingBasis
        self.ledgerDegradedOverrideForTesting = ledgerDegraded
    }

    private func refreshLivePrivacyLedger() {
        if let privacyLedgerProvider {
            let fetched = try? privacyLedgerProvider()
            self.livePrivacyLedger = fetched
            self.isNativeLedgerBacked = explicitNativeLedgerBackedOverride ?? (client != nil && fetched != nil)
        } else if let client {
            let fetched = try? client.privacyLedger()
            self.livePrivacyLedger = fetched
            self.isNativeLedgerBacked = explicitNativeLedgerBackedOverride ?? (fetched != nil && !(fetched?.isFailClosedBlocked ?? true))
        } else {
            self.livePrivacyLedger = nil
            self.isNativeLedgerBacked = explicitNativeLedgerBackedOverride ?? false
        }
    }

    public var isUrgentRedFlagActive: Bool {
        calibration.urgency == "urgent_warning_signs"
            || (lastResponse?.urgentEscalation.triggered == true)
            || (failedUrgentEscalation?.triggered == true)
    }

    /// True strictly when a real native Privacy Ledger receipt (`isNativeLedgerBacked == true`) confirms
    /// `osSocketPosture == "measured_zero"`, `txAccountingBasis == "measured"`, `!ledgerDegraded`,
    /// complete non-blocked telemetry schema, and `0 B` actual cloud egress (`P0 #2`, `AGENTS.md` Rules 3 & 4).
    /// Never inferred from `capability != nil`, mock unbacked ledgers, or unmeasured iOS sandbox socket posture.
    public var hasMeasuredEgressReceipt: Bool {
        guard isNativeLedgerBacked, let ledger = livePrivacyLedger else { return false }
        return SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
            ledger: ledger,
            isNativeLedgerBacked: isNativeLedgerBacked,
            osSocketPostureOverride: osSocketPostureOverrideForTesting,
            txAccountingBasisOverride: txAccountingBasisOverrideForTesting,
            ledgerDegradedOverride: ledgerDegradedOverrideForTesting
        ) && totalEgressCloudBytes == 0
    }

    /// True when outbound cloud egress > 0 or an explicit fail-closed / violation-blocked ledger was observed.
    public var isEgressFailClosedBlocked: Bool {
        if totalEgressCloudBytes > 0 {
            return true
        }
        guard let ledger = livePrivacyLedger else {
            return false
        }
        return ledger.isFailClosedBlocked
            || ledger.securityStatus == .unknownBlocked
            || ledger.securityStatus == .violationBlocked
    }

    /// Resolves the authoritative header egress badge (`Task 5`): NEVER claims `"AIR-GAP"` or `.verified`
    /// unless `airGapHardLock == true`, `livePrivacyLedger?.airGapLocked == true`, AND `hasMeasuredEgressReceipt == true` (all 5 witness conditions).
    public func resolveHeaderEgressBadge(
        airGapHardLock: Bool
    ) -> (label: String, level: HonestStatusBadge.Level) {
        if totalEgressCloudBytes > 0 || livePrivacyLedger?.securityStatus == .violationBlocked {
            return ("EGRESS DETECTED", .blocked)
        }
        if isEgressFailClosedBlocked {
            return ("UNKNOWN / BLOCKED", .blocked)
        }
        if hasMeasuredEgressReceipt {
            if airGapHardLock && livePrivacyLedger?.airGapLocked == true {
                return ("AIR-GAP · MEASURED 0 B", .verified)
            }
            return ("LAN · MEASURED 0 B", .info)
        }
        return (honestHeaderEgressBadgeLabel, .partial)
    }

    /// Resolves the authoritative capability-card egress badge with identical 5-condition witness gating.
    public func resolveCardEgressBadge(
        airGapHardLock: Bool
    ) -> (label: String, level: HonestStatusBadge.Level) {
        if totalEgressCloudBytes > 0 || livePrivacyLedger?.securityStatus == .violationBlocked {
            return ("EGRESS · \(totalEgressCloudBytes) B", .blocked)
        }
        if isEgressFailClosedBlocked {
            return ("UNKNOWN / BLOCKED", .blocked)
        }
        if hasMeasuredEgressReceipt {
            if airGapHardLock && livePrivacyLedger?.airGapLocked == true {
                return ("MEASURED 0 B CLOUD", .verified)
            }
            return ("LAN · MEASURED 0 B", .info)
        }
        return (honestCardEgressBadgeLabel, .partial)
    }

    /// Honest header egress badge label (`P0 #2`): renders `"CORE GATE 0 B · OS SOCKET UNMEASURED"` /
    /// `"UNMEASURED (iOS Sandbox)"` whenever `osSocketPosture` is `"unmeasured"`.
    public var honestHeaderEgressBadgeLabel: String {
        if totalEgressCloudBytes > 0 || livePrivacyLedger?.securityStatus == .violationBlocked {
            return "EGRESS DETECTED"
        }
        if isEgressFailClosedBlocked {
            return "UNKNOWN / BLOCKED"
        }
        if hasMeasuredEgressReceipt {
            return livePrivacyLedger?.airGapLocked == true ? "AIR-GAP · MEASURED 0 B" : "LAN · MEASURED 0 B"
        }
        if isNativeLedgerBacked,
           let ledger = livePrivacyLedger,
           !ledger.isFailClosedBlocked,
           !SovereignOsSocketEgressEvaluator.extractLedgerDegraded(
               from: ledger,
               explicitOverride: ledgerDegradedOverrideForTesting
           ),
           ledger.cloudBytesMeasured,
           ledger.cloudBytesSent == 0,
           SovereignOsSocketEgressEvaluator.extractOsSocketPosture(
               from: ledger,
               explicitOverride: osSocketPostureOverrideForTesting
           ) == "unmeasured"
        {
            return SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge
        }
        return SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge
    }

    /// Honest capability-card egress badge label (`P0 #2`).
    public var honestCardEgressBadgeLabel: String {
        if totalEgressCloudBytes > 0 || livePrivacyLedger?.securityStatus == .violationBlocked {
            return "EGRESS · \(totalEgressCloudBytes) B"
        }
        if isEgressFailClosedBlocked {
            return "UNKNOWN / BLOCKED"
        }
        if hasMeasuredEgressReceipt {
            return "MEASURED 0 B CLOUD"
        }
        if isNativeLedgerBacked,
           let ledger = livePrivacyLedger,
           !ledger.isFailClosedBlocked,
           !SovereignOsSocketEgressEvaluator.extractLedgerDegraded(
               from: ledger,
               explicitOverride: ledgerDegradedOverrideForTesting
           ),
           ledger.cloudBytesMeasured,
           ledger.cloudBytesSent == 0,
           SovereignOsSocketEgressEvaluator.extractOsSocketPosture(
               from: ledger,
               explicitOverride: osSocketPostureOverrideForTesting
           ) == "unmeasured"
        {
            return SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge
        }
        return SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge
    }

    public var totalEgressCloudBytes: UInt64 {
        var maxBytes: UInt64 = 0
        maxBytes = max(maxBytes, livePrivacyLedger?.cloudBytesSent ?? 0)
        maxBytes = max(maxBytes, capability?.egressCloudBytes ?? 0)
        maxBytes = max(maxBytes, lastResponse?.egressCloudBytes ?? 0)
        maxBytes = max(maxBytes, overviewResponse?.egressCloudBytes ?? 0)
        maxBytes = max(maxBytes, lastWipeReceipt?.egressCloudBytes ?? 0)
        maxBytes = max(maxBytes, lastBurnReceipt?.egressCloudBytes ?? 0)
        maxBytes = max(maxBytes, exportedSnapshotResponse?.egressCloudBytes ?? 0)
        maxBytes = max(maxBytes, lastRestoreResponse?.egressCloudBytes ?? 0)
        return maxBytes
    }

    public var activeInferenceMode: HealthInferenceMode {
        lastResponse?.inferenceMode
            ?? overviewResponse?.inferenceMode
            ?? capability?.inferenceMode
            ?? .deterministicFallback
    }

    public func refreshCapabilityAndRecords() {
        guard let client else {
            refreshLivePrivacyLedger()
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            capability = try client.healthCapability()
            let listResp = try client.healthListRecords()
            timelineRecords = listResp.records
            refreshLivePrivacyLedger()
        } catch {
            refreshLivePrivacyLedger()
            errorMessage = error.localizedDescription
        }
    }

    public func selectPersistenceMode(_ mode: HealthPersistenceMode) {
        persistenceMode = mode
        errorMessage = nil
    }

    public func skipAllInterview() {
        interviewSkipped = true
        calibration = .skippedDefault
    }

    public func resumeInterview() {
        interviewSkipped = false
        calibration.skippedAll = false
    }

    public func togglePrimaryGoal(_ goal: String) {
        calibration.skippedAll = false
        if let idx = calibration.primaryGoals.firstIndex(of: goal) {
            calibration.primaryGoals.remove(at: idx)
        } else {
            calibration.primaryGoals.append(goal)
        }
    }

    public func toggleBaselineContext(_ item: String) {
        calibration.skippedAll = false
        if let idx = calibration.baselineContext.firstIndex(of: item) {
            calibration.baselineContext.remove(at: idx)
        } else {
            if item == "no_chronic_conditions" {
                calibration.baselineContext = ["no_chronic_conditions"]
            } else {
                calibration.baselineContext.removeAll { $0 == "no_chronic_conditions" }
                calibration.baselineContext.append(item)
            }
        }
    }

    public func handlePhotoPickerSelectionChanged(hasSelection: Bool) {
        hasImageAttachment = hasSelection
        errorMessage = nil
    }

    public func runInteraction() {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        statusBanner = nil
        failedUrgentEscalation = nil
        isBusy = true
        defer { isBusy = false }

        let effectiveCalibration: HealthCalibrationProfile = interviewSkipped ? .skippedDefault : calibration
        let req = HealthInteractRequest(
            persistenceMode: persistenceMode,
            calibration: effectiveCalibration,
            prompt: promptText,
            hasImage: hasImageAttachment,
            imageSoftTokensCount: hasImageAttachment ? imageSoftTokensCount : nil,
            audioSampleRateHz: hasAudioAttachment ? HealthCalibrationProfile.requiredAudioSampleRateHz : nil,
            audioDurationMs: hasAudioAttachment ? min(audioDurationMs, HealthCalibrationProfile.maxAudioDurationMs) : nil,
            enableThinking: enableThinking
        )

        do {
            let response = try client.healthInteract(req)
            lastResponse = response
            failedUrgentEscalation = nil
            lastWipeReceipt = nil
            if response.persistenceMode == .ephemeralBurn {
                lastBurnReceipt = nil
                statusBanner = "Ephemeral session burned after response (KV zeroized: \(response.kvZeroized ? "yes" : "no"))."
            } else {
                timelineRecords = try client.healthListRecords().records
                statusBanner = "Saved compact deterministic record \(response.recordId ?? "") to encrypted local timeline."
                onTimelineMutated?()
            }
            refreshLivePrivacyLedger()
            if response.urgentEscalation.triggered {
                SelfwareVoiceOverAnnouncer.announce("Urgent medical warning signs detected. Seek emergency clinical care immediately.")
            }
        } catch let SelfwareCoreError.healthBackendError(message, urgent) {
            failedUrgentEscalation = urgent
            errorMessage = message
            refreshLivePrivacyLedger()
            if urgent.triggered {
                SelfwareVoiceOverAnnouncer.announce("Urgent medical warning signs detected. Seek emergency clinical care immediately.")
            }
        } catch {
            errorMessage = error.localizedDescription
            refreshLivePrivacyLedger()
        }
    }

    public func burnEphemeralSession() {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let receipt = try client.healthBurnEphemeral()
            _ = try? client.clinicalMath(requestJson: #"{"op":"burn_confidant_session","burn_now":true}"#)
            lastBurnReceipt = receipt
            lastResponse = nil
            failedUrgentEscalation = nil
            clinicalMathResult = nil
            promptText = ""
            hasImageAttachment = false
            hasAudioAttachment = false
            calibration = HealthCalibrationProfile()
            interviewSkipped = false
            statusBanner = "Ephemeral session burned · RAM & KV zeroized (\(receipt.vaultEntriesRemaining) encrypted timeline record(s) untouched)."
            refreshLivePrivacyLedger()
            SelfwareVoiceOverAnnouncer.announce("Ephemeral health session burned and memory zeroized.")
        } catch {
            errorMessage = error.localizedDescription
            refreshLivePrivacyLedger()
        }
    }

    public func runPediatricFeverMathCheck() {
        guard let client else {
            clinicalMathResult = nil
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil

        let trimmedWeight = pediatricWeightKgText.trimmingCharacters(in: .whitespacesAndNewlines)
        let lowerWeight = trimmedWeight.lowercased()
        guard !trimmedWeight.isEmpty,
              !lowerWeight.hasPrefix("0x"),
              !lowerWeight.hasPrefix("+0x"),
              !lowerWeight.hasPrefix("-0x"),
              let weight = Double(trimmedWeight),
              weight.isFinite,
              weight > 0
        else {
            clinicalMathResult = nil
            errorMessage = "Enter a valid positive weight in kg (e.g., 14.0)."
            return
        }

        let trimmedAge = pediatricAgeMonthsText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedAge.isEmpty,
              trimmedAge.allSatisfy({ $0.isASCII && $0.isNumber }),
              let ageMonths = UInt16(trimmedAge)
        else {
            clinicalMathResult = nil
            errorMessage = "Enter a valid whole-number age in months (e.g., 36)."
            return
        }

        let payload: [String: Any] = [
            "op": "pediatric_fever_guidance",
            "weight_kg": weight,
            "age_months": Int(ageMonths),
            "medication": pediatricMedication,
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let reqJson = String(data: data, encoding: .utf8)
        else {
            clinicalMathResult = nil
            errorMessage = "Failed to encode pediatric fever check request."
            return
        }
        do {
            clinicalMathResult = try client.clinicalMath(requestJson: reqJson)
        } catch {
            clinicalMathResult = nil
            errorMessage = error.localizedDescription
        }
    }

    public func runPolypharmacyLockoutCheck() {
        guard let client else {
            clinicalMathResult = nil
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        let nowS = Int(Date().timeIntervalSince1970)
        let payload: [String: Any] = [
            "op": "polypharmacy_lockout",
            "regimen_events": [
                ["medication": "levothyroxine", "taken_epoch_s": nowS - 3600]
            ],
            "candidate_med": "calcium_carbonate",
            "now_epoch_s": nowS,
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let reqJson = String(data: data, encoding: .utf8)
        else {
            clinicalMathResult = nil
            errorMessage = "Failed to encode polypharmacy lockout request."
            return
        }
        do {
            clinicalMathResult = try client.clinicalMath(requestJson: reqJson)
        } catch {
            clinicalMathResult = nil
            errorMessage = error.localizedDescription
        }
    }

    public func deleteRecord(recordId: String) {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let del = try client.healthDeleteRecord(recordId: recordId)
            timelineRecords = try client.healthListRecords().records
            overviewResponse = nil
            statusBanner = del.deleted
                ? "Deleted record \(recordId). \(del.remainingCount) record(s) remaining."
                : "Record \(recordId) was already absent."
            refreshLivePrivacyLedger()
            onTimelineMutated?()
        } catch {
            errorMessage = error.localizedDescription
            refreshLivePrivacyLedger()
        }
    }

    public func regenerateDeterministicOverview() {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let overview = try client.healthRegenerateOverview()
            overviewResponse = overview
            statusBanner = "Regenerated deterministic overview across \(overview.recordIdsIncluded.count) record(s) in \(String(format: "%.2f", overview.latencyMs)) ms."
            refreshLivePrivacyLedger()
        } catch {
            errorMessage = error.localizedDescription
            refreshLivePrivacyLedger()
        }
    }

    public func presentPanicWipeConfirmation() {
        errorMessage = nil
        isPanicWipeConfirmationPresented = true
    }

    /// Executes cryptographic panic-wipe strictly after explicit user confirmation (`userConfirmed == true`)
    /// and live `BiometricAuthenticating` / Face ID authentication (`requireBiometricVerification == true` default, `M8` parity).
    /// Fails closed without wiping if `!userConfirmed`, `biometricGate == nil`, or biometric authentication cancels/fails.
    public func cryptographicPanicWipe(
        userConfirmed: Bool = false,
        requireBiometricVerification: Bool = true
    ) async {
        isPanicWipeConfirmationPresented = false
        guard userConfirmed else {
            let msg = "Explicit destructive panic-wipe confirmation is required before wiping health evidence."
            errorMessage = msg
            SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed: \(msg)")
            return
        }
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        if requireBiometricVerification {
            guard let biometricGate else {
                let msg = "Biometric verification required before cryptographic panic-wipe (biometric gate unavailable)."
                errorMessage = msg
                SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed: \(msg)")
                return
            }
            let challengeNonce = "health_panic_wipe_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased())"
            let intentSummary = "Cryptographic Panic-Wipe of all encrypted health records and hardware keys"
            do {
                let proof = try await biometricGate.authenticate(
                    nonce: challengeNonce,
                    intentSummary: intentSummary,
                    localizedReason: "Authenticate to permanently shred all encrypted health records and delete hardware vault keys",
                    allowPasscodeFallback: false
                )
                try proof.verifyCryptographicSignature(
                    expectedChallengeNonce: challengeNonce,
                    expectedIntentSummary: intentSummary
                )
            } catch {
                let msg = "Biometric verification failed — panic-wipe refused fail-closed: \(error.localizedDescription)"
                errorMessage = msg
                refreshLivePrivacyLedger()
                SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed: \(error.localizedDescription)")
                return
            }
        }
        errorMessage = nil
        do {
            let receipt = try client.healthWipeAll()
            lastWipeReceipt = receipt
            let wipeDisplay = Self.resolveWipeVerificationDisplay(receipt)
            if wipeDisplay.isVerified {
                lastResponse = nil
                failedUrgentEscalation = nil
                lastBurnReceipt = nil
                overviewResponse = nil
                clinicalMathResult = nil
                exportedSnapshotResponse = nil
                lastRestoreResponse = nil
                restoreSnapshotInput = ""
                pqRecoveryKeyHex = ""
                timelineRecords = []
                promptText = ""
                hasImageAttachment = false
                hasAudioAttachment = false
                calibration = HealthCalibrationProfile()
                interviewSkipped = false
                statusBanner = "Cryptographic panic-wipe verified: \(receipt.filesWiped) file(s) shredded, vault key & hardware Keychain deleted."
                refreshLivePrivacyLedger()
                onTimelineMutated?()
                SelfwareVoiceOverAnnouncer.announce(
                    "Cryptographic panic wipe complete. \(receipt.filesWiped) files shredded and vault key zeroized."
                )
            } else {
                statusBanner = nil
                errorMessage = wipeDisplay.detailText
                refreshLivePrivacyLedger()
                SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe incomplete: \(wipeDisplay.badgeLabel)")
            }
        } catch {
            errorMessage = error.localizedDescription
            refreshLivePrivacyLedger()
            SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed: \(error.localizedDescription)")
        }
    }

    public func generateOfflinePqRecoveryKey() {
        var bytes = [UInt8](repeating: 0, count: 32)
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        if status == errSecSuccess {
            pqRecoveryKeyHex = bytes.map { String(format: "%02x", $0) }.joined()
            statusBanner = "Generated 256-bit offline PQ recovery key locally (0 B cloud escrow). Copy and store safely offline."
        } else {
            errorMessage = "SecRandomCopyBytes failed with OSStatus \(status)."
        }
    }

    public func exportPqSnapshot() {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let resp = try client.healthExportSnapshot(recoveryKeyHex: pqRecoveryKeyHex)
            exportedSnapshotResponse = resp
            restoreSnapshotInput = resp.snapshot
            statusBanner = "Exported encrypted snapshot (\(resp.recordCount) record(s), cloud_escrow=\(resp.cloudEscrow ? "true" : "false"))."
            refreshLivePrivacyLedger()
        } catch {
            errorMessage = error.localizedDescription
            refreshLivePrivacyLedger()
        }
    }

    public func restorePqSnapshot() {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let resp = try client.healthRestoreSnapshot(
                snapshotJson: restoreSnapshotInput,
                recoveryKeyHex: pqRecoveryKeyHex
            )
            lastRestoreResponse = resp
            timelineRecords = try client.healthListRecords().records
            overviewResponse = nil
            statusBanner = "Restored \(resp.restoredCount) encrypted record(s) locally (0 B cloud egress)."
            refreshLivePrivacyLedger()
            onTimelineMutated?()
        } catch {
            errorMessage = error.localizedDescription
            refreshLivePrivacyLedger()
        }
    }
}

/// First-interaction MedGemma 2 4B (E4B) Private Health & Self-Diagnostics sheet view.
public struct HealthDiagnosticsView: View {
    @StateObject private var viewModel: HealthDiagnosticsViewModel
    public let airGapHardLock: Bool
    public let onClose: (() -> Void)?

    @Environment(\.scenePhase) private var scenePhase
    @State private var isClinicalMathExpanded: Bool = false

    #if canImport(PhotosUI) && !os(macOS)
    @State private var selectedPhotoItem: PhotosPickerItem?
    #endif

    public init(
        client: SelfwareCoreClient?,
        airGapHardLock: Bool,
        isNativeLedgerBacked: Bool? = nil,
        biometricGate: (any BiometricAuthenticating)? = AppleBiometricGateService(),
        onTimelineMutated: (() -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self._viewModel = StateObject(
            wrappedValue: HealthDiagnosticsViewModel(
                client: client,
                isNativeLedgerBacked: isNativeLedgerBacked,
                biometricGate: biometricGate,
                onTimelineMutated: onTimelineMutated
            )
        )
        self.airGapHardLock = airGapHardLock
        self.onClose = onClose
    }

    public var body: some View {
        VStack(spacing: 0) {
            headerBar
            Divider().background(SelfwarePalette.hairline)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    statusAndCapabilityCard
                    haiDefDisclaimerBanner
                    if viewModel.isUrgentRedFlagActive {
                        urgentRedFlagCard
                    }
                    persistenceSelectorCard
                    calibrationInterviewCard
                    promptAndMultimodalCard
                    if let response = viewModel.lastResponse {
                        responseResultCard(response)
                    }
                    compiledClinicalMathCard
                    evidenceDestructionCard
                    encryptedTimelineAndOverviewCard
                    dualCustodyPqRecoveryCard
                    if let status = viewModel.statusBanner {
                        bannerBox(status, isError: false)
                    }
                    if let error = viewModel.errorMessage {
                        bannerBox(error, isError: true)
                    }
                }
                .padding(16)
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .onAppear {
            viewModel.refreshCapabilityAndRecords()
        }
        .onDisappear {
            if viewModel.persistenceMode == .ephemeralBurn {
                viewModel.burnEphemeralSession()
            }
        }
        .onChangeCompat(of: scenePhase) { newPhase in
            if newPhase == .background && viewModel.persistenceMode == .ephemeralBurn {
                viewModel.burnEphemeralSession()
            }
        }
        #if canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification)) { _ in
            if viewModel.persistenceMode == .ephemeralBurn {
                viewModel.burnEphemeralSession()
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
            if viewModel.persistenceMode == .ephemeralBurn {
                viewModel.burnEphemeralSession()
            }
        }
        #endif
        #if canImport(PhotosUI) && !os(macOS)
        .onChangeCompat(of: selectedPhotoItem) { newItem in
            viewModel.handlePhotoPickerSelectionChanged(hasSelection: newItem != nil)
        }
        .onChangeCompat(of: viewModel.hasImageAttachment) { isAttached in
            if !isAttached {
                selectedPhotoItem = nil
            }
        }
        #endif
    }

    // MARK: - Header & Status

    private var headerBar: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Private Health & Self-Diagnostics")
                    .font(.headline.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .lineLimit(2)
                Text("MedGemma 2 4B (E4B) · On-Device")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .lineLimit(1)
            }
            Spacer(minLength: 4)
            let headerBadge = viewModel.resolveHeaderEgressBadge(airGapHardLock: airGapHardLock)
            HonestStatusBadge(
                headerBadge.label,
                level: headerBadge.level
            )
            .fixedSize(horizontal: true, vertical: false)
            .accessibilityLabel("Health diagnostics outbound cloud egress status")
            .accessibilityValue(
                viewModel.totalEgressCloudBytes > 0
                    ? "Egress detected: \(viewModel.totalEgressCloudBytes) bytes"
                    : (viewModel.hasMeasuredEgressReceipt ? "Measured zero bytes" : "Core gate zero bytes, OS socket unmeasured in iOS sandbox")
            )
            if let onClose {
                Button("Done", action: onClose)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .fixedSize(horizontal: true, vertical: false)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(SelfwarePalette.panel)
    }

    private var statusAndCapabilityCard: some View {
        let mode = viewModel.activeInferenceMode
        let modeLevel: HonestStatusBadge.Level = mode.isNeuralLive ? .verified : .info
        let cardBadge = viewModel.resolveCardEgressBadge(airGapHardLock: airGapHardLock)
        return cardContainer {
            HStack(spacing: 8) {
                HonestStatusBadge(
                    cardBadge.label,
                    level: cardBadge.level
                )
                HonestStatusBadge(mode.displayBadge, level: modeLevel)
                Spacer()
            }

            if let cap = viewModel.capability {
                HStack(spacing: 8) {
                    HonestStatusBadge(
                        cap.medgemmaE4bSupported ? "E4B CAPABILITY READY" : "RAM GATE: FALLBACK",
                        level: cap.medgemmaE4bSupported ? .verified : .partial
                    )
                    Text("\(cap.residencyPolicy) · \(cap.availableRamMb)/\(cap.totalRamMb) MB RAM")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Text(cap.reason)
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text("Probing local RAM capability gate...")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
        }
    }

    private var haiDefDisclaimerBanner: some View {
        let notice = viewModel.capability?.haiDefNotice
            ?? "Preliminary educational self-diagnostics information only under HAI-DEF terms; not a medical diagnosis or prescription. Consult a licensed clinician."
        return HStack(alignment: .top, spacing: 10) {
            Image(systemName: "cross.case.fill")
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .font(.callout)
            VStack(alignment: .leading, spacing: 3) {
                Text("HAI-DEF PRELIMINARY INFORMATION NOTICE")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                Text(notice)
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var urgentRedFlagCard: some View {
        let activeEscalation = (viewModel.lastResponse?.urgentEscalation.triggered == true)
            ? viewModel.lastResponse?.urgentEscalation
            : viewModel.failedUrgentEscalation
        let guidance = activeEscalation?.guidance.isEmpty == false
            ? (activeEscalation?.guidance ?? [])
            : [
                "If experiencing chest pain, severe shortness of breath, sudden weakness/numbness, confusion, or uncontrolled bleeding, call local emergency services (e.g. 911 / 112) immediately.",
                "Do not wait for automated software summaries during urgent or rapidly worsening symptoms.",
                "This guidance is generated 100% offline with 0 B cloud traffic.",
            ]
        let bannerText = activeEscalation?.banner.isEmpty == false
            ? (activeEscalation?.banner ?? "")
            : "URGENT RED-FLAG GUIDANCE (OFFLINE · 0 B CLOUD)"

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                Text(bannerText)
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
            }
            ForEach(guidance, id: \.self) { line in
                Text("• \(line)")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.statusBlocked.opacity(0.10))
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.55), lineWidth: 1.25)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    // MARK: - 1-Tap Persistence Mode Choice First

    private var persistenceSelectorCard: some View {
        cardContainer {
            HStack {
                Text("1. CHOOSE PRIVACY PERSISTENCE MODE")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge("1-TAP CHOICE", level: .info)
            }

            HStack(spacing: 10) {
                ForEach(HealthPersistenceMode.allCases, id: \.self) { mode in
                    let selected = viewModel.persistenceMode == mode
                    Button {
                        viewModel.selectPersistenceMode(mode)
                    } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(mode.title)
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Spacer(minLength: 0)
                                Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                                    .foregroundStyle(
                                        selected ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.textMuted
                                    )
                            }
                            Text(mode.subtitle)
                                .font(.caption2)
                                .foregroundStyle(SelfwarePalette.textSecondary)
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(selected ? SelfwarePalette.statusVerified.opacity(0.10) : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .strokeBorder(
                                    selected ? SelfwarePalette.statusVerified : SelfwarePalette.hairline,
                                    lineWidth: selected ? 1.5 : 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    // MARK: - Optional Zero-Typing Calibration Interview

    private var calibrationInterviewCard: some View {
        cardContainer {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("2. OPTIONAL CALIBRATION INTERVIEW")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Text("Zero-typing chips calibrate ranges deterministically. Skip any card or all.")
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Spacer()
                if viewModel.interviewSkipped {
                    Button("Resume") {
                        viewModel.resumeInterview()
                    }
                    .font(.caption.weight(.semibold))
                    .buttonStyle(.bordered)
                } else {
                    Button("Skip Interview") {
                        viewModel.skipAllInterview()
                    }
                    .font(.caption.weight(.semibold))
                    .buttonStyle(.bordered)
                }
            }

            if viewModel.interviewSkipped {
                Text("Interview skipped (`skipped_all = true`). Responses remain calibrated to neutral defaults and can still be burned or wiped anytime.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            } else {
                singleSelectChipSection(
                    title: "Age Group",
                    options: HealthCalibrationProfile.ageGroupOptions,
                    selection: viewModel.calibration.ageGroup,
                    labelFor: Self.displayLabel(forAgeGroup:),
                    onSelect: { value in
                        viewModel.calibration.skippedAll = false
                        viewModel.calibration.ageGroup = value
                    }
                )

                singleSelectChipSection(
                    title: "Physiological Reference",
                    options: HealthCalibrationProfile.physiologicalContextOptions,
                    selection: viewModel.calibration.physiologicalContext,
                    labelFor: Self.displayLabel(forPhysiological:),
                    onSelect: { value in
                        viewModel.calibration.skippedAll = false
                        viewModel.calibration.physiologicalContext = value
                    }
                )

                multiSelectChipSection(
                    title: "Primary Goal (multi-select)",
                    options: HealthCalibrationProfile.primaryGoalOptions,
                    selected: viewModel.calibration.primaryGoals,
                    labelFor: Self.displayLabel(forGoal:),
                    onToggle: { viewModel.togglePrimaryGoal($0) },
                    onSkip: { viewModel.calibration.primaryGoals = [] }
                )

                singleSelectChipSection(
                    title: "Urgency / Red-Flag Check",
                    options: HealthCalibrationProfile.urgencyOptions,
                    selection: viewModel.calibration.urgency,
                    labelFor: Self.displayLabel(forUrgency:),
                    onSelect: { value in
                        viewModel.calibration.skippedAll = false
                        viewModel.calibration.urgency = value
                    }
                )

                multiSelectChipSection(
                    title: "Baseline Context (multi-select)",
                    options: HealthCalibrationProfile.baselineContextOptions,
                    selected: viewModel.calibration.baselineContext,
                    labelFor: Self.displayLabel(forBaseline:),
                    onToggle: { viewModel.toggleBaselineContext($0) },
                    onSkip: { viewModel.calibration.baselineContext = [] }
                )
            }
        }
    }

    // MARK: - Prompt & Supplied Multimodal Controls

    private var promptAndMultimodalCard: some View {
        cardContainer {
            Text("3. SELF-DIAGNOSTICS PROMPT & SUPPLIED ATTACHMENTS")
                .font(.caption.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)

            TextField(
                "Describe symptoms, lab values, or medication questions (stays 100% offline)...",
                text: $viewModel.promptText,
                axis: .vertical
            )
            .lineLimit(3...6)
            .padding(10)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 10))

            // Supplied image / lab-PDF selector (serialized BEFORE text)
            Toggle(isOn: $viewModel.hasImageAttachment) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Attach Supplied Photo / Lab-PDF (before text)")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Image soft tokens serialized before text per Gemma 4 multimodal contract.")
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .tint(SelfwarePalette.chromeAccent)

            if viewModel.hasImageAttachment {
                HStack(spacing: 6) {
                    Text("Soft tokens:")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                    ForEach(HealthCalibrationProfile.allowedImageSoftTokenTiers, id: \.self) { tier in
                        chipButton(
                            label: "\(tier)",
                            selected: viewModel.imageSoftTokensCount == tier
                        ) {
                            viewModel.imageSoftTokensCount = tier
                        }
                    }
                }
                #if canImport(PhotosUI) && !os(macOS)
                PhotosPicker(selection: $selectedPhotoItem, matching: .images) {
                    Label("Pick Local Photo (0 B Cloud)", systemImage: "photo.on.rectangle")
                        .font(.caption.weight(.semibold))
                }
                .buttonStyle(.bordered)
                #endif
            }

            // Supplied audio selector (16 kHz <= 30s, serialized AFTER text, zero ambient capture)
            Toggle(isOn: $viewModel.hasAudioAttachment) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Attach Supplied 16 kHz Audio Clip (after text)")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Supplied audio only (<= 30s, 16 kHz PCM). Zero ambient microphone capture.")
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .tint(SelfwarePalette.chromeAccent)

            if viewModel.hasAudioAttachment {
                HStack(spacing: 8) {
                    Text("Duration:")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                    ForEach([UInt32(5_000), UInt32(15_000), UInt32(30_000)], id: \.self) { ms in
                        chipButton(
                            label: "\(ms / 1000)s (16 kHz)",
                            selected: viewModel.audioDurationMs == ms
                        ) {
                            viewModel.audioDurationMs = ms
                        }
                    }
                }
            }

            Toggle(isOn: $viewModel.enableThinking) {
                Text("Enable `<|think|>` trace (off by default for boring deterministic output)")
                    .font(.caption2)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            .tint(SelfwarePalette.chromeAccent)

            Button {
                viewModel.runInteraction()
            } label: {
                HStack {
                    Image(systemName: viewModel.persistenceMode == .ephemeralBurn ? "flame.fill" : "lock.doc.fill")
                    Text(
                        viewModel.persistenceMode == .ephemeralBurn
                            ? "Run Ephemeral Private Check (Auto-Burn)"
                            : "Run & Save to Encrypted Timeline"
                    )
                    .font(.subheadline.weight(.semibold))
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 10)
            }
            .buttonStyle(.borderedProminent)
            .tint(SelfwarePalette.chromeAccent)
            .disabled(viewModel.isBusy)
        }
    }

    // MARK: - Response & Biomedical Evidence Cards

    private func responseResultCard(_ response: HealthInteractResponse) -> some View {
        cardContainer {
            HStack {
                Text("LOCAL RESPONSE")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(
                    response.burned ? "BURNED · KV ZEROIZED" : "ENCRYPTED TIMELINE SAVED",
                    level: response.burned ? .verified : .info
                )
            }

            Text(response.canonicalHeader)
                .font(.caption2.monospaced())
                .foregroundStyle(SelfwarePalette.textMuted)

            Text(response.responseText)
                .font(.callout)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            Text(
                "Mode: \(response.inferenceMode.displayBadge) · prefill \(String(format: "%.1f", response.prefillTps)) tok/s · decode \(String(format: "%.1f", response.decodeTps)) tok/s · \(response.egressCloudBytes) B cloud"
            )
            .font(.caption2.monospaced())
            .foregroundStyle(SelfwarePalette.textSecondary)

            if !response.evidenceItems.isEmpty {
                Divider().background(SelfwarePalette.hairline)
                Text("CITATION-GROUNDED BIOMEDICAL EVIDENCE (EDUCATIONAL PREP)")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                ForEach(Array(response.evidenceItems.enumerated()), id: \.offset) { _, item in
                    evidenceItemView(item)
                }
            }
        }
    }

    // MARK: - Compiled Deterministic Clinical Math Check

    private var compiledClinicalMathCard: some View {
        cardContainer {
            DisclosureGroup("Compiled Clinical Math Check", isExpanded: $isClinicalMathExpanded) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Educational reference ranges & spacing lockouts computed strictly in compiled Rust code (never LLM-generated).")
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.textSecondary)

                    HStack(spacing: 8) {
                        TextField("Weight (kg)", text: $viewModel.pediatricWeightKgText)
                            .textFieldStyle(.roundedBorder)
                            .font(.caption.monospaced())
                        TextField("Age (months)", text: $viewModel.pediatricAgeMonthsText)
                            .textFieldStyle(.roundedBorder)
                            .font(.caption.monospaced())
                    }

                    HStack(spacing: 8) {
                        chipButton(label: "Acetaminophen", selected: viewModel.pediatricMedication == "acetaminophen") {
                            viewModel.pediatricMedication = "acetaminophen"
                        }
                        chipButton(label: "Ibuprofen", selected: viewModel.pediatricMedication == "ibuprofen") {
                            viewModel.pediatricMedication = "ibuprofen"
                        }
                    }

                    HStack(spacing: 8) {
                        Button("Pediatric Fever Check") {
                            viewModel.runPediatricFeverMathCheck()
                        }
                        .font(.caption.weight(.semibold))
                        .buttonStyle(.bordered)
                        .tint(SelfwarePalette.chromeAccentInk)

                        Button("Polypharmacy Lockout") {
                            viewModel.runPolypharmacyLockoutCheck()
                        }
                        .font(.caption.weight(.semibold))
                        .buttonStyle(.bordered)
                        .tint(SelfwarePalette.chromeAccentInk)
                    }

                    if let res = viewModel.clinicalMathResult {
                        let strictZeroWitness = viewModel.hasMeasuredEgressReceipt
                            && airGapHardLock
                            && viewModel.livePrivacyLedger?.airGapLocked == true
                        VStack(alignment: .leading, spacing: 4) {
                            HonestStatusBadge(
                                res.ok
                                    ? (strictZeroWitness ? "COMPILED MATH · MEASURED 0 B" : "COMPILED MATH · LOCAL RUST")
                                    : (res.errorCode ?? "SAFETY GUARD").uppercased(),
                                level: res.ok ? (strictZeroWitness ? .verified : .info) : .blocked
                            )
                            if let range = res.referenceRangeMg, range.count == 2 {
                                Text(String(format: "Reference range: %.1f–%.1f mg every %llu min", range[0], range[1], res.intervalMin ?? 0))
                                    .font(.caption.monospaced())
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                            }
                            if let locked = res.locked {
                                Text("Lockout: \(locked ? "LOCKED" : "CLEAR") · remaining=\(res.lockoutRemainingMin ?? 0) min\(res.blockingMed.map { " (blocked by \($0))" } ?? "")")
                                    .font(.caption.monospaced())
                                    .foregroundStyle(locked ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusVerifiedInk)
                            }
                            if let err = res.error, !err.isEmpty {
                                Text(err)
                                    .font(.caption)
                                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                            }
                            if !res.haiDefDisclaimer.isEmpty {
                                Text(res.haiDefDisclaimer)
                                    .font(.caption2)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                        }
                        .padding(8)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                    }
                }
                .padding(.top, 8)
            }
            .font(.caption.monospaced().weight(.bold))
            .foregroundStyle(SelfwarePalette.chromeAccentInk)
        }
    }

    // MARK: - 1-Action Evidence Destruction (Burn / Wipe)

    private var evidenceDestructionCard: some View {
        cardContainer {
            HStack {
                Text("EVIDENCE DESTRUCTION")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                Spacer()
                HonestStatusBadge("1-ACTION WIPE", level: .blocked)
            }

            Text("Burn ephemeral session RAM/KV buffers immediately, or execute a single decisive cryptographic panic-wipe of all encrypted records, vault ciphertexts, and iOS Keychain/simulator keys.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 10) {
                Button {
                    viewModel.burnEphemeralSession()
                } label: {
                    Label("Burn Session", systemImage: "flame")
                        .font(.caption.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.statusPartialInk)
                .accessibilityLabel("Burn ephemeral health session")
                .accessibilityValue(viewModel.lastBurnReceipt != nil ? "Last session burned" : "Ready")
                .accessibilityHint("Zeroizes ephemeral RAM and KV cache buffers immediately without deleting encrypted timeline records.")

                Button(role: .destructive) {
                    viewModel.presentPanicWipeConfirmation()
                } label: {
                    Label("Cryptographic Panic-Wipe", systemImage: "trash.slash.fill")
                        .font(.caption.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                }
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.statusBlocked)
                .accessibilityLabel("Cryptographic panic wipe all health evidence")
                .accessibilityValue("\(viewModel.timelineRecords.count) stored records")
                .accessibilityHint("Destructive action. Requires explicit confirmation and biometric verification before shredding encrypted health records and Keychain hardware keys.")
                .confirmationDialog(
                    "Confirm Cryptographic Panic-Wipe?",
                    isPresented: $viewModel.isPanicWipeConfirmationPresented,
                    titleVisibility: .visible
                ) {
                    Button(
                        "Authenticate with \(viewModel.biometricModalityDisplayName) & Panic-Wipe",
                        role: .destructive
                    ) {
                        Task {
                            await viewModel.cryptographicPanicWipe(userConfirmed: true)
                        }
                    }
                    Button("Cancel", role: .cancel) {
                        viewModel.isPanicWipeConfirmationPresented = false
                    }
                } message: {
                    Text("Permanently shreds all encrypted health records, vault ciphertexts, KV cache buffers, and iOS Keychain / Secure Enclave keys.")
                }
            }

            if let wipe = viewModel.lastWipeReceipt {
                let wipeDisplay = HealthDiagnosticsViewModel.resolveWipeVerificationDisplay(wipe)
                VStack(alignment: .leading, spacing: 6) {
                    HonestStatusBadge(wipeDisplay.badgeLabel, level: wipeDisplay.badgeLevel)
                        .accessibilityIdentifier("health_wipe_verification_badge")
                    Text(wipeDisplay.detailText)
                        .font(.caption2.monospaced())
                        .foregroundStyle(wipeDisplay.isVerified ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusBlockedInk)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("health_wipe_verification_detail")
                }
            }
        }
    }

    // MARK: - Encrypted Timeline & Deterministic Boring Overview

    private var encryptedTimelineAndOverviewCard: some View {
        cardContainer {
            HStack {
                Text("ENCRYPTED TIMELINE & BORING OVERVIEW")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                Button("Regenerate Overview") {
                    viewModel.regenerateDeterministicOverview()
                }
                .font(.caption.weight(.semibold))
                .buttonStyle(.bordered)
            }

            if viewModel.timelineRecords.isEmpty {
                Text("0 encrypted timeline records stored.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            } else {
                ForEach(viewModel.timelineRecords) { rec in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text("#\(rec.seq) · \(rec.recordId)")
                                .font(.caption.monospaced().weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                            Spacer()
                            Button("Delete", role: .destructive) {
                                viewModel.deleteRecord(recordId: rec.recordId)
                            }
                            .font(.caption2.weight(.semibold))
                            .buttonStyle(.bordered)
                        }
                        Text(rec.promptSummary)
                            .font(.caption)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Text("sha256: \(rec.inputSha256)")
                            .font(.caption2.monospaced())
                            .foregroundStyle(SelfwarePalette.textMuted)
                    }
                    .padding(10)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                }
            }

            if let overview = viewModel.overviewResponse {
                Divider().background(SelfwarePalette.hairline)
                Text("DETERMINISTIC BORING OVERVIEW")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                Text(overview.overviewText)
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Text(
                    "canonical_input_sha256: \(overview.canonicalInputSha256)\nprefill: \(String(format: "%.1f", overview.prefillTps)) tok/s · decode: \(String(format: "%.1f", overview.decodeTps)) tok/s · latency: \(String(format: "%.2f", overview.latencyMs)) ms · \(overview.egressCloudBytes) B cloud"
                )
                .font(.caption2.monospaced())
                .foregroundStyle(SelfwarePalette.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                ForEach(Array(overview.evidenceItems.enumerated()), id: \.offset) { _, item in
                    evidenceItemView(item)
                }
            }
        }
    }

    // MARK: - Dual-Custody Offline PQ Recovery Key

    private var dualCustodyPqRecoveryCard: some View {
        let strictZeroWitness = viewModel.hasMeasuredEgressReceipt
            && airGapHardLock
            && viewModel.livePrivacyLedger?.airGapLocked == true
        return cardContainer {
            HStack {
                Text("DUAL-CUSTODY OFFLINE PQ RECOVERY")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                if viewModel.totalEgressCloudBytes > 0 || viewModel.isEgressFailClosedBlocked {
                    HonestStatusBadge("EGRESS / BLOCKED", level: .blocked)
                } else if strictZeroWitness {
                    HonestStatusBadge("NO CLOUD ESCROW · MEASURED 0 B", level: .verified)
                } else {
                    HonestStatusBadge("OFFLINE KEY · NO ESCROW", level: .info)
                }
            }

            Text("Export or restore encrypted timeline snapshots using a user-held offline 256-bit (64-hex) recovery key. Zero cloud key escrow.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 8) {
                TextField("64+ hex offline recovery key", text: $viewModel.pqRecoveryKeyHex)
                    .font(.caption.monospaced())
                    .padding(8)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                Button("Generate Key") {
                    viewModel.generateOfflinePqRecoveryKey()
                }
                .font(.caption.weight(.semibold))
                .buttonStyle(.bordered)
            }

            HStack(spacing: 8) {
                Button("Export Snapshot") {
                    viewModel.exportPqSnapshot()
                }
                .font(.caption.weight(.semibold))
                .buttonStyle(.bordered)
                .disabled(viewModel.pqRecoveryKeyHex.isEmpty)

                Button("Restore Snapshot") {
                    viewModel.restorePqSnapshot()
                }
                .font(.caption.weight(.semibold))
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.chromeAccent)
                .disabled(viewModel.pqRecoveryKeyHex.isEmpty || viewModel.restoreSnapshotInput.isEmpty)
            }

            TextField("Paste SWPQ1:... encrypted snapshot", text: $viewModel.restoreSnapshotInput, axis: .vertical)
                .font(.caption2.monospaced())
                .lineLimit(2...4)
                .padding(8)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 8))

            if let exp = viewModel.exportedSnapshotResponse {
                Text("\(exp.providerDescriptor) · cloud_escrow=\(exp.cloudEscrow ? "true" : "false") · records=\(exp.recordCount)")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
            }
            if let rst = viewModel.lastRestoreResponse {
                Text("Restored \(rst.restoredCount) record(s) · sha256=\(rst.canonicalInputSha256)")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
            }
        }
    }

    // MARK: - Subviews & Helpers

    private func evidenceItemView(_ item: BiomedicalEvidenceItem) -> some View {
        let level: HonestStatusBadge.Level = {
            switch item.regulatoryStatus {
            case .fdaApproved: return .verified
            case .clinicalTrialPhase: return .info
            case .preclinicalOnly: return .partial
            case .unverified: return .blocked
            }
        }()

        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                HonestStatusBadge(item.regulatoryStatus.displayLabel, level: level)
                if let pmid = item.pmid, !pmid.isEmpty {
                    Text(pmid)
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                if let nct = item.nctId, !nct.isEmpty {
                    Text(nct)
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
            }
            Text(item.claim)
                .font(.caption.weight(.medium))
                .foregroundStyle(SelfwarePalette.textPrimary)
            if let guideline = item.guidelineCitation, !guideline.isEmpty {
                Text("Guideline: \(guideline)")
                    .font(.caption2)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            Text(item.educationalDiscussionNote)
                .font(.caption2)
                .foregroundStyle(SelfwarePalette.textSecondary)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }

    private func singleSelectChipSection(
        title: String,
        options: [String],
        selection: String?,
        labelFor: @escaping (String) -> String,
        onSelect: @escaping (String?) -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(SelfwarePalette.textPrimary)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    ForEach(options, id: \.self) { option in
                        chipButton(
                            label: labelFor(option),
                            selected: selection == option
                        ) {
                            onSelect(selection == option ? nil : option)
                        }
                    }
                    chipButton(label: "Skip", selected: selection == nil) {
                        onSelect(nil)
                    }
                }
            }
        }
    }

    private func multiSelectChipSection(
        title: String,
        options: [String],
        selected: [String],
        labelFor: @escaping (String) -> String,
        onToggle: @escaping (String) -> Void,
        onSkip: @escaping () -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(SelfwarePalette.textPrimary)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    ForEach(options, id: \.self) { option in
                        chipButton(
                            label: labelFor(option),
                            selected: selected.contains(option)
                        ) {
                            onToggle(option)
                        }
                    }
                    chipButton(label: "Skip", selected: selected.isEmpty) {
                        onSkip()
                    }
                }
            }
        }
    }

    private func chipButton(label: String, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(label)
                .font(.caption2.weight(selected ? .semibold : .regular))
                .foregroundStyle(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textSecondary)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(selected ? SelfwarePalette.chromeAccent.opacity(0.14) : SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .strokeBorder(
                            selected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                            lineWidth: selected ? 1.25 : 1
                        )
                )
                .clipShape(RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
    }

    private func cardContainer<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            content()
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    private func bannerBox(_ text: String, isError: Bool) -> some View {
        Text(text)
            .font(.caption.monospaced())
            .foregroundStyle(isError ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusVerifiedInk)
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background((isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.10))
            .clipShape(RoundedRectangle(cornerRadius: 10))
    }

    private static func displayLabel(forAgeGroup raw: String) -> String {
        switch raw {
        case "pediatric_caregiver": return "Pediatric / Caregiver (under 18)"
        default: return raw
        }
    }

    private static func displayLabel(forPhysiological raw: String) -> String {
        switch raw {
        case "female": return "Female"
        case "male": return "Male"
        case "pregnant_postpartum": return "Pregnant / Postpartum"
        default: return raw
        }
    }

    private static func displayLabel(forGoal raw: String) -> String {
        switch raw {
        case "new_symptom_check": return "New symptom check"
        case "explain_lab_report": return "Explain lab report / PDF"
        case "medication_interaction_review": return "Medication / interaction review"
        case "track_recurring_timeline": return "Track recurring timeline"
        case "photo_skin_image_check": return "Photo / skin / image check"
        case "preventive_wellness": return "Preventive / wellness"
        default: return raw
        }
    }

    private static func displayLabel(forUrgency raw: String) -> String {
        switch raw {
        case "calm_routine": return "Calm / routine"
        case "worsening_hours_days": return "Worsening over hours or days"
        case "urgent_warning_signs": return "Urgent / severe warning signs"
        default: return raw
        }
    }

    private static func displayLabel(forBaseline raw: String) -> String {
        switch raw {
        case "no_chronic_conditions": return "No chronic conditions / meds"
        case "cardiovascular_bp": return "Cardiovascular / BP"
        case "metabolic_diabetes": return "Metabolic / Diabetes"
        case "respiratory_asthma": return "Respiratory / Asthma"
        case "migraine_neuro": return "Migraine / Neuro"
        case "allergies_other": return "Allergies / Other"
        default: return raw
        }
    }
}
