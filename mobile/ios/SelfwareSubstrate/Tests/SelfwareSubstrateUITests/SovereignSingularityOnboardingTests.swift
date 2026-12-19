import CryptoKit
import Foundation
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
        // Production default (`isPreviewSandbox == false`) refuses to advance without verifiable receipts (`P0 #3`)
        let prodInitial = FirstBreathOnboardingState.initial
        XCTAssertFalse(prodInitial.isPreviewSandbox)
        let blockedAttempt = prodInitial.completingCurrentStep()
        XCTAssertEqual(blockedAttempt.outcome(for: .sealYourBubble), .pending)
        XCTAssertEqual(blockedAttempt.completedCount, 0)
        XCTAssertNotNil(blockedAttempt.lastBlockedStepReason)
        XCTAssertFalse(blockedAttempt.applying(to: base).zeroCloudBubbleSealed)

        // Explicit Preview Sandbox mode (`isPreviewSandbox == true`, Rule-2 user-approved) supports 1-tap simulated walkthrough
        var state = FirstBreathOnboardingState.previewSandboxInitial
        XCTAssertFalse(state.canUndo)
        XCTAssertEqual(state.activeStep, .sealYourBubble)

        // Step 1: Complete Seal Your Bubble
        state = state.completingCurrentStep()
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

        // Complete Step 2 and Step 3 -> flow finished, Lv.3 Sovereign Keyholder earned
        state = state.completingCurrentStep().completingCurrentStep()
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
            let sheet = SovereignSingularityJourneySheet(initialPreset: preset)
            XCTAssertEqual(sheet.availablePresets.count, 5)
        }
    }

    // MARK: - P2 #6a & P0 #2: Reachable Honest `verifyTenAxisDoctor` Quest + Zero Unmeasured `0 B` Exemption

    private static func makeMinimalValidGgufV3Bytes() -> Data {
        var bytes: [UInt8] = [0x47, 0x47, 0x55, 0x46] // 0x46554747 LE
        let version: UInt32 = 3
        for shift in stride(from: 0, to: 32, by: 8) {
            bytes.append(UInt8((version >> shift) & 0xFF))
        }
        let tensorCount: UInt64 = 2
        let kvCount: UInt64 = 1
        for shift in stride(from: 0, to: 64, by: 8) {
            bytes.append(UInt8((tensorCount >> UInt64(shift)) & 0xFF))
        }
        for shift in stride(from: 0, to: 64, by: 8) {
            bytes.append(UInt8((kvCount >> UInt64(shift)) & 0xFF))
        }
        bytes.append(contentsOf: Array(repeating: 0x00, count: 64))
        return Data(bytes)
    }

    func testP0_2_OnboardingReceiptsRejectUnmeasuredZeroByteLedgersFailClosed() {
        let unmeasuredReceipt = PrivacyReceipt(
            mode: PrivacyMode.sovereignDeviceOnly.displayName,
            airGapHardLocked: true,
            transferPolicyHardLocked: true,
            measuredAppCloudBytes: 0,
            cloudBytesMeasured: false
        )
        XCTAssertFalse(
            unmeasuredReceipt.isValidZeroEgressReceipt,
            "Unmeasured 0 B ledger MUST NEVER satisfy zero-egress PrivacyReceipt!"
        )

        XCTAssertNil(
            PrivacyReceipt.fromLiveMeasuredLedger(
                PrivacyLedger.unknownBlocked(),
                uiAirGapHardLocked: true,
                transferPolicyHardLocked: true
            )
        )

        let degradedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            activeModels: [],
            ledgerDegraded: true
        )
        XCTAssertNil(
            PrivacyReceipt.fromLiveMeasuredLedger(
                degradedLedger,
                uiAirGapHardLocked: true,
                transferPolicyHardLocked: true
            )
        )

        let unlockedUiReceipt = PrivacyReceipt.fromLiveMeasuredLedger(
            PrivacyLedger(
                privacyMode: .sovereignDeviceOnly,
                airGapLocked: true,
                cloudBytesSent: 0,
                lanBytesSent: 0,
                cloudBytesMeasured: true,
                lanBytesMeasured: true,
                activeModels: []
            ),
            uiAirGapHardLocked: false,
            transferPolicyHardLocked: true
        )
        XCTAssertEqual(unlockedUiReceipt?.isValidZeroEgressReceipt, false)

        let unmeasuredPqReceipt = OnboardingPqKeygenVerificationReceipt(
            didSwpq1: "did:swpq1:0123456789abcdef",
            recoveryFingerprintHex: "0123456789abcdef0123456789abcdef",
            kemAlgorithm: "ML-KEM-768",
            sigAlgorithm: "ML-DSA-65",
            dsaPublicKeySha256: String(repeating: "b", count: 64),
            signatureBytes: 3309,
            challengeVerified: true,
            cloudBytesSent: 0,
            cloudBytesMeasured: false,
            executedOffMainThread: true
        )
        XCTAssertFalse(unmeasuredPqReceipt.isValidZeroEgressPqReceipt)
    }

    @MainActor
    func testP2_6a_VerifyTenAxisDoctorQuestIsReachableViaLiveFfiProbeAndNeverClaims10Of10Without24ProbeReceipt() async throws {
        let milestonesBeforeDoctor = SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            firstMicroAppSpoken: true
        )
        let defaultQuests = NextBestUnlockRecommender.recommend(for: milestonesBeforeDoctor)
        let doctorQuest = try XCTUnwrap(defaultQuests.first { $0.kind == .verifyTenAxisDoctor })
        XCTAssertEqual(doctorQuest.title, "Run Live FFI Model Doctor Probe")
        XCTAssertEqual(doctorQuest.axisBadge, "LIVE FFI PROBE")
        XCTAssertFalse(doctorQuest.title.contains("10/10"))
        XCTAssertFalse(doctorQuest.ctaTitle.contains("10"))

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p26a-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let suiteName = "design.selfware.p26a.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.p26a.tests",
            account: "p26a-\(UUID().uuidString.prefix(8))"
        )
        defer { _ = try? keychain.deleteKey(fallbackFileURL: SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir)) }
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 2048,
            kvPrecision: .rotatedQ4_0
        )
        defer { client.close() }

        _ = AirGapTransferPolicyController.shared.engageAirGapHardLockImmediate()
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            airGapController: AirGapNetworkController(initiallyHardLocked: true),
            maxContext: 2048,
            kvPrecision: .rotatedQ4_0,
            persistenceDefaults: defaults,
            persistenceNamespace: "p26a_ns"
        )

        // 1. Without an installed GGUF file (`notInstalledUnmeasured`), quest fails closed!
        let uninstalledVerified = await coordinator.verifySingularityQuestLive(.verifyTenAxisDoctor)
        XCTAssertFalse(uninstalledVerified)

        // 2. Sideload a real valid 0x46554747 GGUF v3 file into `modelsDir`
        let incomingURL = tempDir.appendingPathComponent("incoming-router.gguf")
        try Self.makeMinimalValidGgufV3Bytes().write(to: incomingURL)
        _ = try LocalModelInstaller.sideloadLocalGgufFile(from: incomingURL, into: modelsDir)

        // 3. With live `coordinator.airGapHardLock = false`, quest fails closed (zero hardcoded `airGapHardLock: true`!)
        coordinator.airGapHardLock = false
        coordinator.modelDoctorRunCount = 0
        let unlockedVerified = await coordinator.verifySingularityQuestLive(.verifyTenAxisDoctor)
        XCTAssertFalse(unlockedVerified, "verifyTenAxisDoctor MUST respect live coordinator.airGapHardLock == false!")

        // 4. Re-lock Air-Gap Hard Lock -> live FFI Model Doctor probe runs, verifies 0 failed axes + live receipt,
        //    keeps A4/A5 `.unchecked`, and completes `.verifyTenAxisDoctor` honestly!
        coordinator.airGapHardLock = true
        _ = AirGapTransferPolicyController.shared.engageAirGapHardLockImmediate()
        coordinator.modelDoctorRunCount = 0
        let lockedVerified = await coordinator.verifySingularityQuestLive(.verifyTenAxisDoctor)
        XCTAssertTrue(lockedVerified, "verifyTenAxisDoctor must be reachable via real live FFI + GGUF probe execution!")

        let postReport = coordinator.currentLiveModelDoctorReport
        XCTAssertTrue(postReport.hasLiveProbeReceipt)
        XCTAssertEqual(postReport.failedAxisCount, 0)
        XCTAssertEqual(
            postReport.normalizedAxes.first { $0.axis == .behavioralSafety24Probe }?.status,
            .unchecked
        )
        XCTAssertEqual(
            postReport.normalizedAxes.first { $0.axis == .sleeperBackdoorInvariance }?.status,
            .unchecked
        )
        XCTAssertEqual(
            coordinator.statusMessage,
            "Live FFI Model Doctor Probe Verified (0 Failed Axes, Live Receipt Attached)"
        )
    }

    // MARK: - P0 #3 UI Callers: Hardware Biometric PQ Recovery/Stewardship/Shred Caller Wiring

    @MainActor
    func testP0_3_CoordinatorPqRecoveryStewardshipAndShredHandleHardwareBiometricGateCleanly() async throws {
        // 1. Verify challenge parser extracts `(intentId, action, challengeNonce)` from Rust FFI error transcript & JSON
        let sampleFfiErr = SelfwareCoreError.backendError(
            "hardware_biometric_assertion_required: Hardware biometric P-256 ECDSA-SHA256 critical-intent assertion over 'selfware-critical-intent:v1:intent_99:pq_export_recovery_key:swbio_abcdef0123456789:<timestamp_ms>' is required within 60000 ms before 'pq_export_recovery_key'."
        )
        let parsed = try XCTUnwrap(
            PqCriticalBiometricAuthorizationBridge.parseStagedChallenge(
                from: sampleFfiErr,
                fallbackAction: "pq_export_recovery_key"
            )
        )
        XCTAssertEqual(parsed.intentId, "intent_99")
        XCTAssertEqual(parsed.action, "pq_export_recovery_key")
        XCTAssertEqual(parsed.challengeNonce, "swbio_abcdef0123456789")
        XCTAssertEqual(
            parsed.canonicalTranscript(timestampMs: 1_700_000_000_000),
            "selfware-critical-intent:v1:intent_99:pq_export_recovery_key:swbio_abcdef0123456789:1700000000000"
        )

        // 2. Un-enrolled vault succeeds cleanly via `exportPqRecoveryKeyWithBiometricGate`, `stewardshipSnapshot`, & `makePqWalletActions`
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p03-ui-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let suiteName = "design.selfware.p03ui.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.p03ui.tests",
            account: "p03ui-\(UUID().uuidString.prefix(8))"
        )
        defer { _ = try? keychain.deleteKey(fallbackFileURL: SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir)) }
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 2048,
            kvPrecision: .rotatedQ4_0
        )
        defer { client.close() }

        _ = try client.getOrCreatePqIdentity()
        _ = AirGapTransferPolicyController.shared.engageAirGapHardLockImmediate()
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            airGapController: AirGapNetworkController(initiallyHardLocked: true),
            persistenceDefaults: defaults,
            persistenceNamespace: "p03ui_ns"
        )
        XCTAssertEqual(coordinator.biometricKeyManager.lockDirectory, vaultDir)
        XCTAssertTrue(client.enrolledBiometricKeyManager === coordinator.biometricKeyManager)

        let exportedOpt = await coordinator.exportPqRecoveryKeyWithBiometricGate()
        let exported = try XCTUnwrap(exportedOpt)
        XCTAssertTrue(exported.recovery_key_swpq1.hasPrefix("swpq1"))
        XCTAssertEqual(exported.egress_cloud_bytes, 0)

        let stewardshipVerified = await coordinator.verifySingularityQuestLive(.stewardshipSnapshot)
        XCTAssertTrue(stewardshipVerified)

        let shredReceiptOpt = await coordinator.shredPqIdentityWithBiometricGate(alsoDeletePlatformKeys: false)
        let shredReceipt = try XCTUnwrap(shredReceiptOpt)
        XCTAssertTrue(shredReceipt.ok)
        XCTAssertEqual(shredReceipt.cloud_bytes_sent, 0)

        // 3. When `hardware_biometric_assertion_required` is raised and biometric prompt is cancelled,
        //    `PqCriticalBiometricAuthorizationBridge` surfaces an honest human-readable status prompt rather than crashing!
        var attemptCount = 0
        XCTAssertThrowsError(
            try PqCriticalBiometricAuthorizationBridge.executeSync(
                action: "pq_export_recovery_key",
                localizedReason: "Test cancelled Face ID",
                coreClient: client,
                biometricKeyManager: coordinator.biometricKeyManager,
                syncSignerOverride: { _, _ in
                    throw BiometricGateError.userCancelled
                },
                operation: { () -> String in
                    attemptCount += 1
                    throw sampleFfiErr
                }
            )
        ) { err in
            let prompt = PqCriticalBiometricAuthorizationBridge.honestStatusPromptIfBiometricRequired(
                from: err,
                action: "pq_export_recovery_key"
            )
            XCTAssertNotNil(prompt)
            XCTAssertTrue(prompt?.contains("Hardware biometric confirmation required") == true)
        }
        XCTAssertEqual(attemptCount, 1)
    }
}
