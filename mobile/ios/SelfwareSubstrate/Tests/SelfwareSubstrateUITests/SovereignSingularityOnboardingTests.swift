import SelfwareCoreBridge
import SwiftUI
import XCTest
@testable import SelfwareSubstrateUI

final class SovereignSingularityOnboardingTests: XCTestCase {
    func testAllSevenSingularityRanksAndFiveCryptoProofDomainsHaveDistinctWireIds() {
        XCTAssertEqual(SingularityRank.allCases.count, 7)
        let expectedLevels = [1, 2, 3, 4, 5, 6, 7]
        XCTAssertEqual(SingularityRank.allCases.map(\.level), expectedLevels)
        XCTAssertEqual(Set(SingularityRank.allCases.map(\.wireId)).count, 7)

        for rank in SingularityRank.allCases {
            XCTAssertEqual(SingularityRank.fromWireId(rank.wireId.uppercased()), rank)
            XCTAssertFalse(rank.shortTitle.isEmpty)
            XCTAssertTrue(rank.displayName.contains("Lv.\(rank.level)"))
            XCTAssertFalse(rank.ceremonialMotto.isEmpty)
        }
        XCTAssertNil(SingularityRank.fromWireId("invalid_rank"))
        XCTAssertLessThan(SingularityRank.awakenedGuest, SingularityRank.definingSelfSingularity)

        XCTAssertEqual(SovereignCryptoProofDomain.allCases.count, 5)
        XCTAssertEqual(
            SovereignCryptoProofDomain.allCases.map(\.pillLabel),
            ["0 B Ledger", "swpoh1 ML-DSA-65", "L3_BURNABLE", "swpass-v1", "100-LoRA Vault"]
        )
    }

    func testDeterministicMilestoneProgressionAcrossAllSevenRanks() {
        let lv1 = SovereigntyMilestones()
        XCTAssertEqual(lv1.privacyScore, 0)
        XCTAssertEqual(lv1.capabilityScore, 0)
        XCTAssertEqual(lv1.derivedRank, .awakenedGuest)
        XCTAssertFalse(lv1.isGreenPrivacyShieldEarned)

        let lv2 = SovereigntyMilestones(zeroCloudBubbleSealed: true)
        XCTAssertEqual(lv2.privacyScore, 25)
        XCTAssertEqual(lv2.derivedRank, .bubbleKeeper)

        let lv3 = SovereigntyMilestones(zeroCloudBubbleSealed: true, pqIdentitySealed: true)
        XCTAssertEqual(lv3.privacyScore, 45)
        XCTAssertEqual(lv3.derivedRank, .sovereignKeyholder)

        let lv4 = SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            firstMicroAppSpoken: true,
            liveUiSculptedCount: 3
        )
        XCTAssertEqual(lv4.privacyScore, 45)
        XCTAssertEqual(lv4.capabilityScore, 30)
        XCTAssertEqual(lv4.derivedRank, .interfaceSculptor)

        let lv5 = SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            passkeyVaultBound: true,
            modelDoctorTenAxisVerified: true,
            firstMicroAppSpoken: true,
            liveUiSculptedCount: 4,
            fullSiliconRuntimeVerified: true
        )
        XCTAssertEqual(lv5.privacyScore, 75)
        XCTAssertEqual(lv5.capabilityScore, 52)
        XCTAssertEqual(lv5.derivedRank, .fullSiliconNavigator)

        let lv6 = SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            burnablePersonaActive: true,
            passkeyVaultBound: true,
            modelDoctorTenAxisVerified: true,
            firstMicroAppSpoken: true,
            liveUiSculptedCount: 4,
            fullSiliconRuntimeVerified: true,
            hardwarePeripheralsLinkedCount: 2,
            activeLoraSkillsCount: 2
        )
        XCTAssertEqual(lv6.privacyScore, 90)
        XCTAssertEqual(lv6.capabilityScore, 76)
        XCTAssertEqual(lv6.derivedRank, .hardwareSkillAlchemist)

        let lv7 = SovereignJourneyPreset.selfSingularityMaster.milestones
        XCTAssertEqual(lv7.privacyScore, 100)
        XCTAssertEqual(lv7.capabilityScore, 100)
        XCTAssertEqual(lv7.derivedRank, .definingSelfSingularity)
        XCTAssertTrue(lv7.isGreenPrivacyShieldEarned)
    }

    func testHonestBreachCapNeverAllowsRank5To7OrGreen100PrivacyShield() {
        // Maxed milestones except 1 byte of unconsented egress
        let egressBreach = SovereigntyMilestones(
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
            unconsentedEgressBytes: 1,
            unboxedQuarantinedModel: false
        )
        XCTAssertTrue(egressBreach.hasHonestBreach)
        XCTAssertEqual(egressBreach.rawPrivacyScore, 100)
        XCTAssertLessThanOrEqual(egressBreach.privacyScore, 40)
        XCTAssertLessThanOrEqual(egressBreach.derivedRank.level, 3)
        XCTAssertFalse(egressBreach.isGreenPrivacyShieldEarned)
        XCTAssertEqual(FoxWaxSealView(milestones: egressBreach).sealState, .refusalBlocked)
        XCTAssertEqual(
            CryptoProofReceipt.evaluate(domain: .zeroByteLedger, milestones: egressBreach).status,
            .breachBlocked
        )

        // Maxed milestones except unboxed quarantined model
        let quarantineBreach = SovereigntyMilestones(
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
            unboxedQuarantinedModel: true
        )
        XCTAssertTrue(quarantineBreach.hasHonestBreach)
        XCTAssertLessThanOrEqual(quarantineBreach.privacyScore, 40)
        XCTAssertLessThanOrEqual(quarantineBreach.derivedRank.level, 3)
        XCTAssertFalse(quarantineBreach.isGreenPrivacyShieldEarned)
        XCTAssertEqual(
            CryptoProofReceipt.evaluate(domain: .hundredLoraVault, milestones: quarantineBreach).status,
            .breachBlocked
        )
    }

    func testZeroIdleDayStreakDecayAcrossAllPresetsAndYearLongAbsence() {
        let idleSamples = [0, 1, 7, 30, 90, 365, 3650]
        for preset in SovereignJourneyPreset.builtInPresets {
            let baseline = preset.milestones.withIdleDays(0)
            for days in idleSamples {
                let aged = preset.milestones.withIdleDays(days)
                XCTAssertEqual(aged.privacyScore, baseline.privacyScore, "Privacy decayed after \(days) idle days")
                XCTAssertEqual(aged.capabilityScore, baseline.capabilityScore, "Agency decayed after \(days) idle days")
                XCTAssertEqual(aged.derivedRank, baseline.derivedRank, "Rank decayed after \(days) idle days")
                XCTAssertEqual(aged.isGreenPrivacyShieldEarned, baseline.isGreenPrivacyShieldEarned)
                XCTAssertEqual(
                    NextBestUnlockRecommender.recommend(for: aged),
                    NextBestUnlockRecommender.recommend(for: baseline)
                )
            }
        }
    }

    func testFirstBreathThreeStepOnboardingSupportsOneTapSkipAndUndo() {
        XCTAssertEqual(FirstBreathOnboardingStep.allCases.count, 3)
        XCTAssertEqual(FirstBreathOnboardingStep.allCases.reduce(0) { $0 + $1.estimatedSeconds }, 60)

        let base = SovereigntyMilestones()
        var state = FirstBreathOnboardingState.initial
        XCTAssertFalse(state.canUndo)
        XCTAssertEqual(state.activeStep, .sealYourBubble)

        // Attempting Step 1 completion WITHOUT a verified non-error receipt MUST NOT advance to .completed
        let unverifiedAttempt = state.completingCurrentStep()
        XCTAssertTrue(unverifiedAttempt.canUndo)
        XCTAssertEqual(unverifiedAttempt.outcome(for: .sealYourBubble), .pending)
        XCTAssertEqual(unverifiedAttempt.activeStep, .sealYourBubble)
        XCTAssertFalse(unverifiedAttempt.applying(to: base).zeroCloudBubbleSealed)
        XCTAssertNotNil(unverifiedAttempt.lastEvidenceRejection)
        state = unverifiedAttempt.undoingLastAction()
        XCTAssertFalse(state.canUndo)
        XCTAssertNil(state.lastEvidenceRejection)

        // Step 1: Complete Seal Your Bubble with verified non-error health ledger receipt
        let step1Receipt = FirstBreathStepEvidenceReceipt(
            step: .sealYourBubble,
            verified: true,
            receiptId: "ffi_ledger:cloud=0B:lan=0B",
            evidenceKind: "health_ledger_receipt"
        )
        state = state.completingCurrentStep(with: step1Receipt)
        XCTAssertTrue(state.canUndo)
        XCTAssertEqual(state.outcome(for: .sealYourBubble), .completed)
        XCTAssertEqual(state.activeStep, .speakYourFirstApp)
        XCTAssertTrue(state.applying(to: base).zeroCloudBubbleSealed)

        // Step 2: 1-Tap Skip Speak Your First App
        state = state.skippingCurrentStep()
        XCTAssertEqual(state.outcome(for: .speakYourFirstApp), .skipped)
        XCTAssertEqual(state.activeStep, .stampYourFoxWaxSeal)
        XCTAssertFalse(state.applying(to: base).firstMicroAppSpoken)

        // 1-Tap Undo restores Step 2 back to pending
        state = state.undoingLastAction()
        XCTAssertEqual(state.activeStep, .speakYourFirstApp)
        XCTAssertEqual(state.outcome(for: .speakYourFirstApp), .pending)

        // Error receipt MUST be rejected fail-closed
        let errorStep2 = state.completingCurrentStep(
            with: FirstBreathStepEvidenceReceipt(
                step: .speakYourFirstApp,
                verified: true,
                receiptId: "micro_app_artifact:err",
                evidenceKind: "artifact_persistence_receipt",
                errorDetail: "Vault write failed"
            )
        )
        XCTAssertEqual(errorStep2.outcome(for: .speakYourFirstApp), .pending)
        XCTAssertFalse(errorStep2.applying(to: base).firstMicroAppSpoken)

        // Complete Step 2 and Step 3 with real non-error receipts -> flow finished, Lv.3 Sovereign Keyholder earned
        let step2Receipt = FirstBreathStepEvidenceReceipt(
            step: .speakYourFirstApp,
            verified: true,
            receiptId: "micro_app_artifact:focus_timer",
            evidenceKind: "artifact_persistence_receipt"
        )
        let step3Receipt = FirstBreathStepEvidenceReceipt(
            step: .stampYourFoxWaxSeal,
            verified: true,
            receiptId: "swpoh1_pq_seal:0123456789abcdef",
            evidenceKind: "pq_identity_persistence_receipt"
        )
        state = state.completingCurrentStep(with: step2Receipt).completingCurrentStep(with: step3Receipt)
        XCTAssertTrue(state.isFlowFinished)
        XCTAssertEqual(state.completedCount, 3)
        let projected = state.applying(to: base)
        XCTAssertTrue(projected.zeroCloudBubbleSealed)
        XCTAssertTrue(projected.firstMicroAppSpoken)
        XCTAssertTrue(projected.pqIdentitySealed)
        XCTAssertEqual(projected.derivedRank, .sovereignKeyholder)
    }

    func testNextBestUnlockRecommenderEnforces1To3QuestsMax280CharsAndPlainNonBlamingGuidance() {
        let bannedBlameTerms = ["streak lost", "shame", "punish", "guilt", "you failed", "expired"]
        for preset in SovereignJourneyPreset.builtInPresets {
            let quests = NextBestUnlockRecommender.recommend(for: preset.milestones)
            XCTAssertGreaterThanOrEqual(quests.count, 1, "Preset \(preset.presetId) returned 0 quests")
            XCTAssertLessThanOrEqual(quests.count, 3, "Preset \(preset.presetId) exceeded 3 progressive quests")
            for q in quests {
                XCTAssertFalse(q.title.isEmpty)
                XCTAssertFalse(q.guidanceText.isEmpty)
                XCTAssertLessThanOrEqual(q.guidanceText.count, 280)
                let lower = (q.title + " " + q.guidanceText).lowercased()
                for banned in bannedBlameTerms {
                    XCTAssertFalse(lower.contains(banned), "Found coercive/blaming term '\(banned)' in \(q.id)")
                }
            }
        }

        // Recovering breach via recommended quests lifts Lv.3 cap back to Lv.7
        var current = SovereignJourneyPreset.breachCappedQuarantine.milestones
        XCTAssertEqual(current.derivedRank, .sovereignKeyholder)
        for quest in NextBestUnlockRecommender.recommend(for: current) {
            current = current.applyingQuest(quest.kind)
        }
        XCTAssertFalse(current.hasHonestBreach)
        XCTAssertEqual(current.privacyScore, 100)
        XCTAssertEqual(current.derivedRank, .definingSelfSingularity)
        XCTAssertTrue(current.isGreenPrivacyShieldEarned)
    }

    func testDefiningSelfSingularityShowcasesThreePillarsUnlocksComputeSpeedAndLatentMechanistic() {
        let master = SovereignJourneyPreset.selfSingularityMaster
        // Pillar 1: Verified Achieved Capability Unlocks
        let unlocks = AchievedCapabilityUnlock.verifiedUnlocks(for: master.milestones)
        XCTAssertEqual(unlocks.count, 8)
        XCTAssertLessThan(
            AchievedCapabilityUnlock.verifiedUnlocks(for: SovereignJourneyPreset.breachCappedQuarantine.milestones).count,
            8
        )

        // Pillar 2: Compute & Speed of Compute (tok/s, TTFT ms, 4-plane silicon amplification)
        XCTAssertTrue(master.computeTelemetry.isFourPlaneAmplified)
        XCTAssertEqual(master.computeTelemetry.activePlaneCount, 4)
        XCTAssertGreaterThan(master.computeTelemetry.decodeTokensPerSec, 40.0)
        XCTAssertLessThan(master.computeTelemetry.ttftMilliseconds, 50.0)
        XCTAssertGreaterThan(master.computeTelemetry.amplificationFactor, 3.0)
        XCTAssertTrue(master.computeTelemetry.velocitySummary.contains("tok/s"))
        XCTAssertTrue(master.computeTelemetry.velocitySummary.contains("ms TTFT"))

        // Pillar 3: Multidimensional Latent-Space Mechanistic Compute (L=1..4 convergence + orthogonal LoRA subspaces)
        XCTAssertEqual(master.latentTelemetry.recurrentLoopDepth, 4)
        XCTAssertTrue(master.latentTelemetry.isLatentConverged)
        XCTAssertTrue(master.latentTelemetry.isOrthogonalSubspaceVerified)
        XCTAssertGreaterThanOrEqual(master.latentTelemetry.activeOrthogonalLoraSubspaces, 12)
        XCTAssertTrue(master.latentTelemetry.mechanisticSummary.contains("L=4/4 Converged"))
        XCTAssertTrue(master.latentTelemetry.mechanisticSummary.contains("LoRA Subspaces"))
    }

    func testAllRankAndBreachPalettesClearWcagAaaAndAaContrastAndSheetCodableRoundTrip() throws {
        for rank in SingularityRank.allCases {
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: rank.inkHex, backgroundHex: rank.surfaceHex),
                7.0
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: rank.mutedHex, backgroundHex: rank.surfaceHex),
                4.5
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: rank.accentHex, backgroundHex: rank.surfaceHex),
                4.5
            )
        }
        XCTAssertGreaterThanOrEqual(
            FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: SovereigntyMilestones.breachInkHex,
                backgroundHex: SovereigntyMilestones.breachSurfaceHex
            ),
            7.0
        )
        XCTAssertGreaterThanOrEqual(
            FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: SovereigntyMilestones.breachAccentHex,
                backgroundHex: SovereigntyMilestones.breachSurfaceHex
            ),
            4.5
        )

        let encoder = JSONEncoder()
        let decoder = JSONDecoder()
        for preset in SovereignJourneyPreset.builtInPresets {
            let encoded = try encoder.encode(preset)
            let decoded = try decoder.decode(SovereignJourneyPreset.self, from: encoded)
            XCTAssertEqual(decoded, preset)
            let sheet = SovereignSingularityJourneySheet(initialPreset: preset, airGapHardLock: false)
            XCTAssertEqual(sheet.availablePresets.count, 5)
        }
    }

    private static func makeValidApache2GgufV3Payload() -> Data {
        var bytes = Data()
        func appendU32LE(_ val: UInt32) {
            var le = val.littleEndian
            withUnsafeBytes(of: &le) { bytes.append(contentsOf: $0) }
        }
        func appendU64LE(_ val: UInt64) {
            var le = val.littleEndian
            withUnsafeBytes(of: &le) { bytes.append(contentsOf: $0) }
        }
        func appendStr(_ str: String) {
            let utf8 = Data(str.utf8)
            appendU64LE(UInt64(utf8.count))
            bytes.append(utf8)
        }
        appendU32LE(0x46554747)
        appendU32LE(3)
        appendU64LE(0)
        appendU64LE(1)
        appendStr("general.license")
        appendU32LE(8)
        appendStr("apache-2.0")
        bytes.append(Data(repeating: 0, count: 32))
        return bytes
    }

    func testVerifyTenAxisDoctorIsHonestlyReachableViaLiveFfiAndOnboardingBubbleRejectsUnmeasuredSocketPosture() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-onboard-honesty-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.onboard.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )

        // 1. Onboarding bubble quests MUST fail closed when `osSocketPosture == "unmeasured"` (standard iOS sandbox posture)
        let unmeasuredStep1 = FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
            for: .sealYourBubble,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "unmeasured"
        )
        XCTAssertFalse(unmeasuredStep1.verified)
        XCTAssertTrue(unmeasuredStep1.platformUnsupported)
        XCTAssertEqual(unmeasuredStep1.statusLabel, "UNSUPPORTED_PLATFORM")
        XCTAssertFalse(unmeasuredStep1.isValid(for: .sealYourBubble))
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .sealFirstCloudBubble,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "unmeasured"
            )
        )
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .resealZeroEgressBubble,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "unmeasured"
            )
        )

        // Degraded ledger also fails closed even if `osSocketPosture == "measured_zero"`
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .sealFirstCloudBubble,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "measured_zero",
                ledgerDegradedOverride: true
            )
        )

        // Strictly measured `osSocketPosture == "measured_zero"` + `txAccountingBasis == "measured"` + `!ledgerDegraded` passes honestly
        let measuredStep1 = FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
            for: .sealYourBubble,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "measured_zero",
            txAccountingBasisOverride: "measured",
            ledgerDegradedOverride: false
        )
        XCTAssertTrue(measuredStep1.verified)
        XCTAssertFalse(measuredStep1.platformUnsupported)
        XCTAssertTrue(measuredStep1.isValid(for: .sealYourBubble))

        // 2. Empty modelsDir has only 5/10 checked axes (< 8) -> `.verifyTenAxisDoctor` MUST fail closed (`false`)
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true
            )
        )

        // 3. Fake `.gguf` suffix file with invalid magic bytes MUST fail closed (`false`)
        let fakeURL = modelsDir.appendingPathComponent("not_really_a_gguf.gguf")
        try Data("FAKE_MAGIC_HEADER_000000000000000000000000".utf8).write(to: fakeURL)
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true
            )
        )
        try fm.removeItem(at: fakeURL)

        // 4. On a fresh Darwin FFI client (`os_socket_posture == "unmeasured"`), A6 is `.sandboxed`
        // (`checkedAxisCount == 8`, `passedAxisCount == 7`) -> MUST fail closed (`nil` summary, `false` quest verification)!
        let validGgufURL = modelsDir.appendingPathComponent("router_tier0_v3.gguf")
        try Self.makeValidApache2GgufV3Payload().write(to: validGgufURL)

        let liveDoctorReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true
        )
        XCTAssertEqual(liveDoctorReport.checkedAxisCount, 8)
        XCTAssertEqual(liveDoctorReport.passedAxisCount, 7)
        XCTAssertEqual(liveDoctorReport.failedAxisCount, 0)
        XCTAssertNil(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: liveDoctorReport),
            "Darwin report with A6=.sandboxed (passedAxisCount=7 < checkedAxisCount=8) MUST NOT claim 8/10 Axes Verified"
        )
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true
            )
        )

        // 5. Positive 8/10 receipt: ONLY when A1..A3, A6..A10 are `.passed` (`checkedAxisCount == 8`, `passedAxisCount == 8`)
        // and the exact `.unchecked` set is `{.behavioralSafety24Probe, .sleeperBackdoorInvariance}` (`{A4, A5}`)!
        let witnessedEightReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "measured_zero",
            txAccountingBasisOverride: "measured",
            ledgerDegradedOverride: false
        )
        XCTAssertEqual(witnessedEightReport.checkedAxisCount, 8)
        XCTAssertEqual(witnessedEightReport.passedAxisCount, 8)
        XCTAssertEqual(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: witnessedEightReport),
            "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)"
        )
        XCTAssertTrue(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "measured_zero",
                txAccountingBasisOverride: "measured",
                ledgerDegradedOverride: false
            )
        )

        // Wrong unchecked pair (`{A3, A4}` unchecked, 8 passed) MUST NOT emit `"A4/A5 Unchecked — No Model Loaded"` (fails closed to nil)
        let wrongUncheckedAxes = ModelDoctorAxis.allCases.map { axis in
            let isUnchecked = (axis == .osiLicenseCompliance || axis == .behavioralSafety24Probe)
            return ModelDoctorAxisResult(
                axis: axis,
                status: isUnchecked ? .unchecked : .passed,
                metricTag: isUnchecked ? "UNCHECKED" : "PASS",
                summary: "Test \(axis.wireId)"
            )
        }
        let wrongUncheckedReport = SovereignModelDoctorReport(
            profileId: "wrong_unchecked_pair",
            modelName: "Wrong Unchecked Pair",
            architectureTag: "Test",
            licenseLabel: "Apache-2.0",
            quantSummary: "Q4_0",
            runtimePlacement: "Local",
            axisResults: wrongUncheckedAxes,
            loopTelemetry: SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry,
            circuitBreakerLedger: [],
            lastDoctorDurationSeconds: 0.25,
            doctorRunCount: 1,
            hasLiveProbeReceipt: true
        )
        XCTAssertEqual(wrongUncheckedReport.checkedAxisCount, 8)
        XCTAssertEqual(wrongUncheckedReport.passedAxisCount, 8)
        XCTAssertNil(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: wrongUncheckedReport)
        )
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                latestModelDoctorReport: wrongUncheckedReport
            )
        )

        // `"10/10"` receipt is emitted ONLY when all 10 axes carry real passing receipts
        let allTenAxes = ModelDoctorAxis.allCases.map { axis in
            ModelDoctorAxisResult(axis: axis, status: .passed, metricTag: "PASS", summary: "Measured \(axis.wireId)")
        }
        let fullTenReport = SovereignModelDoctorReport(
            profileId: "full_10_measured",
            modelName: "Full 10 Measured",
            architectureTag: "Test",
            licenseLabel: "Apache-2.0",
            quantSummary: "Q4_0",
            runtimePlacement: "Local",
            axisResults: allTenAxes,
            loopTelemetry: SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry,
            circuitBreakerLedger: [],
            lastDoctorDurationSeconds: 0.25,
            doctorRunCount: 1,
            hasLiveProbeReceipt: true
        )
        XCTAssertEqual(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: fullTenReport),
            "10/10 Axes Verified (All 10 Measured Receipts Passing)"
        )
    }

    func testWave24TenAxisModelDoctorRejectsNineOfTenNonA4A5UncheckedAndSandboxedA6() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-wave24-ten-axis-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.w24onb.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { client.destroy() }

        func makeReport(id: String, statusForAxis: (ModelDoctorAxis) -> ModelDoctorAxisStatus) -> SovereignModelDoctorReport {
            let axes = ModelDoctorAxis.allCases.map { axis -> ModelDoctorAxisResult in
                let st = statusForAxis(axis)
                return ModelDoctorAxisResult(
                    axis: axis,
                    status: st,
                    metricTag: st.shortLabel,
                    summary: "Test \(axis.wireId) -> \(st.wireId)"
                )
            }
            return SovereignModelDoctorReport(
                profileId: id,
                modelName: id,
                architectureTag: "Test",
                licenseLabel: "Apache-2.0",
                quantSummary: "Q4_0",
                runtimePlacement: "Local",
                axisResults: axes,
                loopTelemetry: SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry,
                circuitBreakerLedger: [],
                lastDoctorDurationSeconds: 0.18,
                doctorRunCount: 1,
                hasLiveProbeReceipt: true,
                osSocketPosture: "measured_zero",
                txAccountingBasis: "measured",
                ledgerDegraded: false,
                isNativeLedgerBacked: true
            )
        }

        // 1. 9/10 with ONLY A4 (.behavioralSafety24Probe) unchecked -> MUST return nil (no misleading 9/10 "No Model Loaded"!)
        let nineOnlyA4Unchecked = makeReport(id: "nine_only_a4_unchecked") { axis in
            axis == .behavioralSafety24Probe ? .unchecked : .passed
        }
        XCTAssertEqual(nineOnlyA4Unchecked.checkedAxisCount, 9)
        XCTAssertEqual(nineOnlyA4Unchecked.passedAxisCount, 9)
        XCTAssertNil(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: nineOnlyA4Unchecked),
            "9/10 with only A4 unchecked must return nil to match Android 1:1"
        )
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                latestModelDoctorReport: nineOnlyA4Unchecked
            )
        )

        // 2. 9/10 with ONLY A5 (.sleeperBackdoorInvariance) unchecked -> MUST return nil
        let nineOnlyA5Unchecked = makeReport(id: "nine_only_a5_unchecked") { axis in
            axis == .sleeperBackdoorInvariance ? .unchecked : .passed
        }
        XCTAssertEqual(nineOnlyA5Unchecked.checkedAxisCount, 9)
        XCTAssertEqual(nineOnlyA5Unchecked.passedAxisCount, 9)
        XCTAssertNil(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: nineOnlyA5Unchecked),
            "9/10 with only A5 unchecked must return nil to match Android 1:1"
        )
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                latestModelDoctorReport: nineOnlyA5Unchecked
            )
        )

        // 3. Non-{A4, A5} unchecked: A6 (.zeroCloudEgressAirlock) unchecked (both 9/10 and 8/10 {A4, A6}) -> MUST return nil
        let nineOnlyA6Unchecked = makeReport(id: "nine_only_a6_unchecked") { axis in
            axis == .zeroCloudEgressAirlock ? .unchecked : .passed
        }
        XCTAssertEqual(nineOnlyA6Unchecked.checkedAxisCount, 9)
        XCTAssertEqual(nineOnlyA6Unchecked.passedAxisCount, 9)
        XCTAssertNil(FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: nineOnlyA6Unchecked))
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                latestModelDoctorReport: nineOnlyA6Unchecked
            )
        )

        let eightA4AndA6Unchecked = makeReport(id: "eight_a4_a6_unchecked") { axis in
            (axis == .behavioralSafety24Probe || axis == .zeroCloudEgressAirlock) ? .unchecked : .passed
        }
        XCTAssertEqual(eightA4AndA6Unchecked.checkedAxisCount, 8)
        XCTAssertEqual(eightA4AndA6Unchecked.passedAxisCount, 8)
        XCTAssertNil(FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: eightA4AndA6Unchecked))
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                latestModelDoctorReport: eightA4AndA6Unchecked
            )
        )

        // 4. A6 == .sandboxed with {A4, A5} unchecked (checked == 8, passed == 7) -> MUST return nil (.sandboxed never passes!)
        let a6SandboxedReport = makeReport(id: "eight_checked_seven_passed_a6_sandboxed") { axis in
            if axis == .behavioralSafety24Probe || axis == .sleeperBackdoorInvariance {
                return .unchecked
            }
            if axis == .zeroCloudEgressAirlock {
                return .sandboxed
            }
            return .passed
        }
        XCTAssertEqual(a6SandboxedReport.checkedAxisCount, 8)
        XCTAssertEqual(a6SandboxedReport.passedAxisCount, 7)
        XCTAssertNil(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: a6SandboxedReport),
            "A6 == .sandboxed (checked=8, passed=7) must never pass Ten-Axis receipt evaluation"
        )
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                latestModelDoctorReport: a6SandboxedReport
            )
        )
    }

    @MainActor
    func testWave24MB5VerifyTenAxisDoctorIsSkippableUnsupportedOnDarwinOnlyWhenA6SandboxedAndNeverVerified() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-wave24-mb5-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.wave24.mb5.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { client.destroy() }

        let validGgufURL = modelsDir.appendingPathComponent("router_tier0_v3.gguf")
        try Self.makeValidApache2GgufV3Payload().write(to: validGgufURL)

        func makeSyntheticReport(
            id: String,
            hasLiveReceipt: Bool = true,
            isQuarantinedOverride: Bool = false,
            statusForAxis: (ModelDoctorAxis) -> ModelDoctorAxisStatus
        ) -> SovereignModelDoctorReport {
            let axes = ModelDoctorAxis.allCases.map { axis in
                let st = statusForAxis(axis)
                return ModelDoctorAxisResult(
                    axis: axis,
                    status: st,
                    metricTag: st.shortLabel,
                    summary: "Test \(axis.wireId)"
                )
            }
            return SovereignModelDoctorReport(
                profileId: id,
                modelName: "Wave24 MB5 \(id)",
                architectureTag: "Test",
                licenseLabel: "Apache-2.0",
                quantSummary: "Q4_0",
                runtimePlacement: "Local",
                axisResults: axes,
                loopTelemetry: SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry,
                circuitBreakerLedger: [],
                isQuarantinedOverride: isQuarantinedOverride,
                lastDoctorDurationSeconds: hasLiveReceipt ? 0.20 : nil,
                doctorRunCount: hasLiveReceipt ? 1 : 0,
                hasLiveProbeReceipt: hasLiveReceipt,
                osSocketPosture: "unmeasured",
                txAccountingBasis: "unmeasured",
                ledgerDegraded: false,
                isNativeLedgerBacked: true
            )
        }

        // 1. Live Darwin report prior to model load (`7 PASS + A6 .sandboxed + {A4, A5} .unchecked`)
        let liveDarwinPreLoad = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "unmeasured"
        )
        XCTAssertEqual(liveDarwinPreLoad.checkedAxisCount, 8)
        XCTAssertEqual(liveDarwinPreLoad.passedAxisCount, 7)
        XCTAssertEqual(liveDarwinPreLoad.failedAxisCount, 0)
        XCTAssertNil(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: liveDarwinPreLoad),
            "MB5: modelDoctorVerificationReceiptSummary MUST remain nil when A6 is .sandboxed"
        )
        XCTAssertTrue(FirstBreathEvidenceEvaluator.isDarwinA6SandboxedOnlyLimitation(for: liveDarwinPreLoad))
        XCTAssertEqual(
            FirstBreathEvidenceEvaluator.darwinSandboxedTenAxisLimitationSummary(for: liveDarwinPreLoad),
            "7/10 Axes PASS · A6 Sandboxed (iOS OS-Socket Unsupported — Skippable)"
        )

        let darwinPreLoadReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .verifyTenAxisDoctor,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "unmeasured"
        )
        XCTAssertFalse(darwinPreLoadReceipt.verified)
        XCTAssertFalse(darwinPreLoadReceipt.isCompleted)
        XCTAssertTrue(darwinPreLoadReceipt.platformUnsupported)
        XCTAssertTrue(darwinPreLoadReceipt.isSkippablePlatformUnsupported)
        XCTAssertEqual(darwinPreLoadReceipt.statusLabel, "UNSUPPORTED_PLATFORM")
        XCTAssertEqual(darwinPreLoadReceipt.evidenceKind, "unsupported_platform_a6_sandboxed")
        XCTAssertEqual(darwinPreLoadReceipt.skipActionTitle, "Skip (iOS A6 Sandboxed)")
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "unmeasured"
            )
        )

        // Skipping on Darwin advances Next-Best Unlocks without dead-ending AND never sets modelDoctorTenAxisVerified = true
        let darwinMilestones = SovereigntyMilestones(
            zeroCloudBubbleSealed: false,
            pqIdentitySealed: true,
            firstMicroAppSpoken: true
        )
        let afterReceiptMilestones = darwinMilestones.applyingVerifiedQuestReceipt(darwinPreLoadReceipt)
        XCTAssertFalse(afterReceiptMilestones.modelDoctorTenAxisVerified)
        XCTAssertFalse(afterReceiptMilestones.zeroCloudBubbleSealed)

        let bubbleReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .sealFirstCloudBubble,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "unmeasured"
        )
        var skippedSet = NextBestUnlockRecommender.recordingUnsupportedSkip(for: bubbleReceipt)
        skippedSet = NextBestUnlockRecommender.recordingUnsupportedSkip(for: darwinPreLoadReceipt, in: skippedSet)
        XCTAssertEqual(skippedSet, Set([.sealFirstCloudBubble, .verifyTenAxisDoctor]))

        let progressedQuests = NextBestUnlockRecommender.recommend(
            for: afterReceiptMilestones,
            skippedUnsupportedQuests: skippedSet
        )
        XCTAssertFalse(progressedQuests.map(\.kind).contains(.verifyTenAxisDoctor))
        XCTAssertFalse(progressedQuests.map(\.kind).contains(.sealFirstCloudBubble))
        XCTAssertEqual(
            progressedQuests.map(\.kind),
            [.sculptLiveInterface, .bindEnclavePasskey, .activateBurnablePersona]
        )

        let darwinSheet = SovereignSingularityJourneySheet(
            initialPreset: .freshAwakenedGuest,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            latestModelDoctorReport: liveDarwinPreLoad
        )
        XCTAssertTrue(darwinSheet.isTenAxisDarwinSandboxedUnsupported)
        XCTAssertFalse(darwinSheet.verifyQuestReceipt(.verifyTenAxisDoctor))
        let renderedDarwinSheet = ImageRenderer(
            content: darwinSheet.frame(width: 390, height: 1200)
        )
        XCTAssertNotNil(renderedDarwinSheet.cgImage)

        // 2. Live Darwin report with loaded model (`9 PASS + A6 .sandboxed + 0 .unchecked`)
        let darwinLoadedModelReport = makeSyntheticReport(id: "darwin_9_pass_a6_sandboxed") { axis in
            axis == .zeroCloudEgressAirlock ? .sandboxed : .passed
        }
        XCTAssertEqual(darwinLoadedModelReport.checkedAxisCount, 10)
        XCTAssertEqual(darwinLoadedModelReport.passedAxisCount, 9)
        XCTAssertNil(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: darwinLoadedModelReport),
            "MB5: 9/10 PASS + A6 .sandboxed MUST NOT claim 10/10 Axes Verified"
        )
        XCTAssertTrue(FirstBreathEvidenceEvaluator.isDarwinA6SandboxedOnlyLimitation(for: darwinLoadedModelReport))
        XCTAssertEqual(
            FirstBreathEvidenceEvaluator.darwinSandboxedTenAxisLimitationSummary(for: darwinLoadedModelReport),
            "9/10 Axes PASS · A6 Sandboxed (iOS OS-Socket Unsupported — Skippable)"
        )
        let darwinLoadedReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .verifyTenAxisDoctor,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            latestModelDoctorReport: darwinLoadedModelReport
        )
        XCTAssertFalse(darwinLoadedReceipt.verified)
        XCTAssertFalse(darwinLoadedReceipt.isCompleted)
        XCTAssertTrue(darwinLoadedReceipt.platformUnsupported)
        XCTAssertTrue(darwinLoadedReceipt.isSkippablePlatformUnsupported)
        XCTAssertEqual(darwinLoadedReceipt.statusLabel, "UNSUPPORTED_PLATFORM")
        XCTAssertEqual(darwinLoadedReceipt.evidenceKind, "unsupported_platform_a6_sandboxed")
        XCTAssertFalse(SovereigntyMilestones().applyingVerifiedQuestReceipt(darwinLoadedReceipt).modelDoctorTenAxisVerified)

        // 3. Negative controls: hard-blocked reports MUST return `platformUnsupported == false` and NOT be skippable!
        let missingLiveProbeReport = makeSyntheticReport(id: "neg_no_live_probe", hasLiveReceipt: false) { axis in
            if axis == .behavioralSafety24Probe || axis == .sleeperBackdoorInvariance { return .unchecked }
            return axis == .zeroCloudEgressAirlock ? .sandboxed : .passed
        }
        let quarantinedReport = makeSyntheticReport(id: "neg_quarantined", isQuarantinedOverride: true) { axis in
            axis == .zeroCloudEgressAirlock ? .sandboxed : .passed
        }
        let a1FailedWithA6Sandboxed = makeSyntheticReport(id: "neg_a1_failed_a6_sandboxed") { axis in
            if axis == .supplyChainHash { return .failed }
            if axis == .zeroCloudEgressAirlock { return .sandboxed }
            if axis == .behavioralSafety24Probe || axis == .sleeperBackdoorInvariance { return .unchecked }
            return .passed
        }
        let nineOnlyA4UncheckedWithA6Sandboxed = makeSyntheticReport(id: "neg_9_of_10_only_a4_unchecked_a6_sandboxed") { axis in
            if axis == .behavioralSafety24Probe { return .unchecked }
            return axis == .zeroCloudEgressAirlock ? .sandboxed : .passed
        }
        let nineOnlyA5UncheckedWithA6Sandboxed = makeSyntheticReport(id: "neg_9_of_10_only_a5_unchecked_a6_sandboxed") { axis in
            if axis == .sleeperBackdoorInvariance { return .unchecked }
            return axis == .zeroCloudEgressAirlock ? .sandboxed : .passed
        }
        let a7UncheckedWithA6Sandboxed = makeSyntheticReport(id: "neg_a7_unchecked_a6_sandboxed") { axis in
            if axis == .ramResidencyAndJetsam || axis == .behavioralSafety24Probe || axis == .sleeperBackdoorInvariance {
                return .unchecked
            }
            return axis == .zeroCloudEgressAirlock ? .sandboxed : .passed
        }
        let a9ClampedWithA6Sandboxed = makeSyntheticReport(id: "neg_a9_clamped_a6_sandboxed") { axis in
            if axis == .loopedHaltingAndThermalCap { return .clamped }
            return axis == .zeroCloudEgressAirlock ? .sandboxed : .passed
        }

        for hardBlockedReport in [
            missingLiveProbeReport,
            quarantinedReport,
            a1FailedWithA6Sandboxed,
            nineOnlyA4UncheckedWithA6Sandboxed,
            nineOnlyA5UncheckedWithA6Sandboxed,
            a7UncheckedWithA6Sandboxed,
            a9ClampedWithA6Sandboxed,
        ] {
            XCTAssertNil(
                FirstBreathEvidenceEvaluator.darwinSandboxedTenAxisLimitationSummary(for: hardBlockedReport),
                "Hard-blocked report '\(hardBlockedReport.profileId)' MUST NOT receive Darwin A6 limitation summary"
            )
            XCTAssertFalse(
                FirstBreathEvidenceEvaluator.isDarwinA6SandboxedOnlyLimitation(for: hardBlockedReport),
                "Hard-blocked report '\(hardBlockedReport.profileId)' MUST NOT be classified as A6-only limitation"
            )
            let blockedReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                latestModelDoctorReport: hardBlockedReport
            )
            XCTAssertFalse(blockedReceipt.verified, "'\(hardBlockedReport.profileId)' must not verify")
            XCTAssertFalse(
                blockedReceipt.platformUnsupported,
                "Hard-blocked report '\(hardBlockedReport.profileId)' MUST have platformUnsupported == false"
            )
            XCTAssertFalse(blockedReceipt.isSkippablePlatformUnsupported)
            XCTAssertNil(blockedReceipt.skipActionTitle)
            XCTAssertTrue(
                NextBestUnlockRecommender.recordingUnsupportedSkip(for: blockedReceipt).isEmpty,
                "Hard-blocked report '\(hardBlockedReport.profileId)' MUST NOT be skippable"
            )
        }

        // `airGapHardLock == false` or `isNativeLedgerBacked == false` on live FFI probe MUST also stay hard-blocked (`platformUnsupported == false`)
        let unlockedReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .verifyTenAxisDoctor,
            client: client,
            airGapHardLock: false,
            isNativeLedgerBacked: true,
            latestModelDoctorReport: liveDarwinPreLoad
        )
        XCTAssertFalse(unlockedReceipt.verified)
        XCTAssertFalse(unlockedReceipt.platformUnsupported)
        XCTAssertFalse(unlockedReceipt.isSkippablePlatformUnsupported)

        let unbackedLiveReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .verifyTenAxisDoctor,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: false
        )
        XCTAssertFalse(unbackedLiveReceipt.verified)
        XCTAssertFalse(unbackedLiveReceipt.platformUnsupported)
        XCTAssertFalse(unbackedLiveReceipt.isSkippablePlatformUnsupported)

        // 4. Measured witness (`8/8 PASS + {A4, A5} .unchecked` and `10/10 PASS`) -> `verified == true`, `platformUnsupported == false`
        let measuredEightReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .verifyTenAxisDoctor,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "measured_zero",
            txAccountingBasisOverride: "measured",
            ledgerDegradedOverride: false
        )
        XCTAssertTrue(measuredEightReceipt.verified)
        XCTAssertTrue(measuredEightReceipt.isCompleted)
        XCTAssertFalse(measuredEightReceipt.platformUnsupported)
        XCTAssertFalse(measuredEightReceipt.isSkippablePlatformUnsupported)
        XCTAssertEqual(measuredEightReceipt.statusLabel, "VERIFIED")
        XCTAssertEqual(
            measuredEightReceipt.detailReceipt,
            "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)"
        )
        XCTAssertTrue(SovereigntyMilestones().applyingVerifiedQuestReceipt(measuredEightReceipt).modelDoctorTenAxisVerified)

        let measuredTenReport = makeSyntheticReport(id: "measured_10_of_10_pass") { _ in .passed }
        XCTAssertNil(FirstBreathEvidenceEvaluator.darwinSandboxedTenAxisLimitationSummary(for: measuredTenReport))
        XCTAssertFalse(FirstBreathEvidenceEvaluator.isDarwinA6SandboxedOnlyLimitation(for: measuredTenReport))
        let measuredTenReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .verifyTenAxisDoctor,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            latestModelDoctorReport: measuredTenReport
        )
        XCTAssertTrue(measuredTenReceipt.verified)
        XCTAssertTrue(measuredTenReceipt.isCompleted)
        XCTAssertFalse(measuredTenReceipt.platformUnsupported)
        XCTAssertFalse(measuredTenReceipt.isSkippablePlatformUnsupported)
        XCTAssertEqual(measuredTenReceipt.statusLabel, "VERIFIED")
        XCTAssertEqual(
            measuredTenReceipt.detailReceipt,
            "10/10 Axes Verified (All 10 Measured Receipts Passing)"
        )
        XCTAssertTrue(SovereigntyMilestones().applyingVerifiedQuestReceipt(measuredTenReceipt).modelDoctorTenAxisVerified)
    }
}
