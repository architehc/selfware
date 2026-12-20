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

        // 4. Real GGUF v3 binary header (`0x46554747`, v3, `apache-2.0`) reaches `checkedAxisCount == 8` with 0 failed axes
        // and A4/A5 explicitly `UNCHECKED` -> `.verifyTenAxisDoctor` is honestly reachable (`true`) with exact `"8/10"` receipt!
        let validGgufURL = modelsDir.appendingPathComponent("router_tier0_v3.gguf")
        try Self.makeValidApache2GgufV3Payload().write(to: validGgufURL)

        let liveDoctorReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4
        )
        XCTAssertEqual(liveDoctorReport.checkedAxisCount, 8)
        XCTAssertEqual(liveDoctorReport.failedAxisCount, 0)
        XCTAssertEqual(
            FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: liveDoctorReport),
            "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)"
        )
        XCTAssertTrue(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .verifyTenAxisDoctor,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true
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
}
