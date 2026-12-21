package design.selfware.substrate

import design.selfware.substrate.bridge.DeviceProbeReport
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.ModelCompatibilityReport
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.UiNode
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.bridge.VerifiedModelEntry
import design.selfware.substrate.bridge.WorkspaceInfo
import design.selfware.substrate.bridge.WorkspaceListReport
import design.selfware.substrate.bridge.WorkspacePqChainVerificationModel
import design.selfware.substrate.ui.AchievedCapabilityUnlock
import design.selfware.substrate.ui.CryptoProofReceipt
import design.selfware.substrate.ui.CryptoProofStatus
import design.selfware.substrate.ui.FirstBreathOnboardingState
import design.selfware.substrate.ui.FirstBreathOnboardingStep
import design.selfware.substrate.ui.FirstBreathStepEvidenceReceipt
import design.selfware.substrate.ui.FirstBreathStepOutcome
import design.selfware.substrate.ui.FoxWaxSealState
import design.selfware.substrate.ui.FreshStylesMaterialKit
import design.selfware.substrate.ui.ModelDoctorAxis
import design.selfware.substrate.ui.ModelDoctorAxisResult
import design.selfware.substrate.ui.ModelDoctorAxisStatus
import design.selfware.substrate.ui.NextBestUnlockRecommender
import design.selfware.substrate.ui.OnboardingRuntimeEvidenceSource
import design.selfware.substrate.ui.QuestEvidenceEvaluator
import design.selfware.substrate.ui.SingularityJourneySessionState
import design.selfware.substrate.ui.SingularityRank
import design.selfware.substrate.ui.SovereignCryptoProofDomain
import design.selfware.substrate.ui.SovereignJourneyPreset
import design.selfware.substrate.ui.SovereignModelDoctorReport
import design.selfware.substrate.ui.SovereignModelTrustBadge
import design.selfware.substrate.ui.SovereigntyMilestones
import design.selfware.substrate.ui.UnlockQuestKind
import design.selfware.substrate.ui.resolveCeremonialFoxSealState
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SovereignSingularityOnboardingUnitTest {
    @Test
    fun allSevenSingularityRanksAndFiveCryptoProofDomainsHaveDistinctWireIds() {
        assertEquals(7, SingularityRank.entries.size)
        assertEquals(listOf(1, 2, 3, 4, 5, 6, 7), SingularityRank.entries.map { it.level })
        assertEquals(7, SingularityRank.entries.map { it.wireId }.toSet().size)

        for (rank in SingularityRank.entries) {
            assertEquals(rank, SingularityRank.fromWireId(rank.wireId.uppercase()))
            assertTrue(rank.shortTitle.isNotBlank())
            assertTrue(rank.displayName.contains("Lv.${rank.level}"))
            assertTrue(rank.ceremonialMotto.isNotBlank())
        }
        assertNull(SingularityRank.fromWireId("invalid_rank"))
        assertTrue(SingularityRank.AWAKENED_GUEST.level < SingularityRank.DEFINING_SELF_SINGULARITY.level)

        assertEquals(5, SovereignCryptoProofDomain.entries.size)
        assertEquals(
            listOf("0 B Ledger", "swpoh1 ML-DSA-65", "L3_BURNABLE", "swpass-v1", "100-LoRA Vault"),
            SovereignCryptoProofDomain.entries.map { it.pillLabel }
        )
    }

    @Test
    fun deterministicMilestoneProgressionAcrossAllSevenRanks() {
        val lv1 = SovereigntyMilestones()
        assertEquals(0, lv1.privacyScore)
        assertEquals(0, lv1.capabilityScore)
        assertEquals(SingularityRank.AWAKENED_GUEST, lv1.derivedRank)
        assertFalse(lv1.isGreenPrivacyShieldEarned)

        val lv2 = SovereigntyMilestones(zeroCloudBubbleSealed = true)
        assertEquals(25, lv2.privacyScore)
        assertEquals(SingularityRank.BUBBLE_KEEPER, lv2.derivedRank)

        val lv3 = SovereigntyMilestones(zeroCloudBubbleSealed = true, pqIdentitySealed = true)
        assertEquals(45, lv3.privacyScore)
        assertEquals(SingularityRank.SOVEREIGN_KEYHOLDER, lv3.derivedRank)

        val lv4 = SovereigntyMilestones(
            zeroCloudBubbleSealed = true,
            pqIdentitySealed = true,
            firstMicroAppSpoken = true,
            liveUiSculptedCount = 3
        )
        assertEquals(45, lv4.privacyScore)
        assertEquals(30, lv4.capabilityScore)
        assertEquals(SingularityRank.INTERFACE_SCULPTOR, lv4.derivedRank)

        val lv5 = SovereigntyMilestones(
            zeroCloudBubbleSealed = true,
            pqIdentitySealed = true,
            passkeyVaultBound = true,
            modelDoctorTenAxisVerified = true,
            firstMicroAppSpoken = true,
            liveUiSculptedCount = 4,
            fullSiliconRuntimeVerified = true
        )
        assertEquals(75, lv5.privacyScore)
        assertEquals(52, lv5.capabilityScore)
        assertEquals(SingularityRank.FULL_SILICON_NAVIGATOR, lv5.derivedRank)

        val lv6 = SovereigntyMilestones(
            zeroCloudBubbleSealed = true,
            pqIdentitySealed = true,
            burnablePersonaActive = true,
            passkeyVaultBound = true,
            modelDoctorTenAxisVerified = true,
            firstMicroAppSpoken = true,
            liveUiSculptedCount = 4,
            fullSiliconRuntimeVerified = true,
            hardwarePeripheralsLinkedCount = 2,
            activeLoraSkillsCount = 2
        )
        assertEquals(90, lv6.privacyScore)
        assertEquals(76, lv6.capabilityScore)
        assertEquals(SingularityRank.HARDWARE_SKILL_ALCHEMIST, lv6.derivedRank)

        // Rule 2 & Rule 3 contract update (§4.3 & Mobile P2 #1): Unprobed preset milestones have
        // privacyScore == 100 & capabilityScore == 100 for target preview, but NEVER earn isGreenPrivacyShieldEarned
        // without verified domain receipts.
        val lv7Preset = SovereignJourneyPreset.selfSingularityMaster.milestones
        assertEquals(100, lv7Preset.privacyScore)
        assertEquals(100, lv7Preset.capabilityScore)
        assertEquals(SingularityRank.DEFINING_SELF_SINGULARITY, lv7Preset.derivedRank)
        assertFalse(lv7Preset.isGreenPrivacyShieldEarned)

        val lv7Verified = lv7Preset.copy(
            hasVerifiedZeroEgressReceipt = true,
            verifiedQuestReceipts = SovereigntyMilestones.REQUIRED_PRIVACY_SHIELD_QUESTS
        )
        assertTrue(lv7Verified.isGreenPrivacyShieldEarned)
    }

    @Test
    fun honestBreachCapNeverAllowsRank5To7OrGreen100PrivacyShield() {
        val egressBreach = SovereigntyMilestones(
            zeroCloudBubbleSealed = true,
            pqIdentitySealed = true,
            burnablePersonaActive = true,
            passkeyVaultBound = true,
            modelDoctorTenAxisVerified = true,
            loraVaultEncrypted = true,
            firstMicroAppSpoken = true,
            liveUiSculptedCount = 4,
            fullSiliconRuntimeVerified = true,
            hardwarePeripheralsLinkedCount = 2,
            activeLoraSkillsCount = 4,
            selfEvolutionCycleVerified = true,
            unconsentedEgressBytes = 1,
            unboxedQuarantinedModel = false
        )
        assertTrue(egressBreach.hasHonestBreach)
        assertEquals(100, egressBreach.rawPrivacyScore)
        assertTrue(egressBreach.privacyScore <= 40)
        assertTrue(egressBreach.derivedRank.level <= 3)
        assertFalse(egressBreach.isGreenPrivacyShieldEarned)
        assertEquals(FoxWaxSealState.REFUSAL_BLOCKED, resolveCeremonialFoxSealState(egressBreach))
        assertEquals(
            CryptoProofStatus.BREACH_BLOCKED,
            CryptoProofReceipt.evaluate(SovereignCryptoProofDomain.ZERO_BYTE_LEDGER, egressBreach).status
        )

        val quarantineBreach = egressBreach.copy(unconsentedEgressBytes = 0, unboxedQuarantinedModel = true)
        assertTrue(quarantineBreach.hasHonestBreach)
        assertTrue(quarantineBreach.privacyScore <= 40)
        assertTrue(quarantineBreach.derivedRank.level <= 3)
        assertFalse(quarantineBreach.isGreenPrivacyShieldEarned)
        assertEquals(
            CryptoProofStatus.BREACH_BLOCKED,
            CryptoProofReceipt.evaluate(SovereignCryptoProofDomain.HUNDRED_LORA_VAULT, quarantineBreach).status
        )
    }

    @Test
    fun zeroIdleDayStreakDecayAcrossAllPresetsAndYearLongAbsence() {
        val idleSamples = listOf(0, 1, 7, 30, 90, 365, 3650)
        for (preset in SovereignJourneyPreset.builtInPresets) {
            val baseline = preset.milestones.withIdleDays(0)
            for (days in idleSamples) {
                val aged = preset.milestones.withIdleDays(days)
                assertEquals("Privacy decayed after $days idle days", baseline.privacyScore, aged.privacyScore)
                assertEquals("Agency decayed after $days idle days", baseline.capabilityScore, aged.capabilityScore)
                assertEquals("Rank decayed after $days idle days", baseline.derivedRank, aged.derivedRank)
                assertEquals(baseline.isGreenPrivacyShieldEarned, aged.isGreenPrivacyShieldEarned)
                assertEquals(
                    NextBestUnlockRecommender.recommend(baseline),
                    NextBestUnlockRecommender.recommend(aged)
                )
            }
        }
    }

    @Test
    fun firstBreathThreeStepOnboardingSupportsOneTapSkipAndUndo() {
        assertEquals(3, FirstBreathOnboardingStep.entries.size)
        assertEquals(60, FirstBreathOnboardingStep.entries.sumOf { it.estimatedSeconds })

        val base = SovereigntyMilestones()
        var state = FirstBreathOnboardingState.initial
        assertFalse(state.canUndo)
        assertEquals(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE, state.activeStep)

        // Attempting Step 1 completion WITHOUT a verified non-error receipt MUST NOT advance to COMPLETED
        val unverifiedAttempt = state.completingCurrentStep()
        assertTrue(unverifiedAttempt.canUndo)
        assertEquals(FirstBreathStepOutcome.PENDING, unverifiedAttempt.outcomeFor(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE))
        assertEquals(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE, unverifiedAttempt.activeStep)
        assertFalse(unverifiedAttempt.applyingTo(base).zeroCloudBubbleSealed)
        assertTrue(!unverifiedAttempt.lastEvidenceRejection.isNullOrBlank())
        state = unverifiedAttempt.undoingLastAction()
        assertFalse(state.canUndo)
        assertNull(state.lastEvidenceRejection)

        // Step 1: Complete Seal Your Bubble with verified non-error health ledger receipt
        val step1Receipt = FirstBreathStepEvidenceReceipt(
            step = FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
            verified = true,
            receiptId = "jni_ledger:cloud=0B:lan=0B",
            evidenceKind = "health_ledger_receipt"
        )
        state = state.completingCurrentStep(step1Receipt)
        assertTrue(state.canUndo)
        assertEquals(FirstBreathStepOutcome.COMPLETED, state.outcomeFor(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE))
        assertEquals(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP, state.activeStep)
        assertTrue(state.applyingTo(base).zeroCloudBubbleSealed)

        // Step 2: 1-Tap Skip Speak Your First App
        state = state.skippingCurrentStep()
        assertEquals(FirstBreathStepOutcome.SKIPPED, state.outcomeFor(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP))
        assertEquals(FirstBreathOnboardingStep.STAMP_YOUR_FOX_WAX_SEAL, state.activeStep)
        assertFalse(state.applyingTo(base).firstMicroAppSpoken)

        // 1-Tap Undo restores Step 2 back to pending
        state = state.undoingLastAction()
        assertEquals(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP, state.activeStep)
        assertEquals(FirstBreathStepOutcome.PENDING, state.outcomeFor(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP))

        // Error receipt MUST be rejected fail-closed
        val errorStep2 = state.completingCurrentStep(
            FirstBreathStepEvidenceReceipt(
                step = FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP,
                verified = true,
                receiptId = "micro_app_artifact:err",
                evidenceKind = "artifact_persistence_receipt",
                errorDetail = "Vault write failed"
            )
        )
        assertEquals(FirstBreathStepOutcome.PENDING, errorStep2.outcomeFor(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP))
        assertFalse(errorStep2.applyingTo(base).firstMicroAppSpoken)

        // Complete Step 2 and Step 3 with real non-error receipts -> flow finished, Lv.3 Sovereign Keyholder earned
        val step2Receipt = FirstBreathStepEvidenceReceipt(
            step = FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP,
            verified = true,
            receiptId = "micro_app_artifact:focus_timer",
            evidenceKind = "artifact_persistence_receipt"
        )
        val step3Receipt = FirstBreathStepEvidenceReceipt(
            step = FirstBreathOnboardingStep.STAMP_YOUR_FOX_WAX_SEAL,
            verified = true,
            receiptId = "swpoh1_pq_seal:0123456789abcdef",
            evidenceKind = "pq_identity_persistence_receipt"
        )
        state = state.completingCurrentStep(step2Receipt).completingCurrentStep(step3Receipt)
        assertTrue(state.isFlowFinished)
        assertEquals(3, state.completedCount)
        val projected = state.applyingTo(base)
        assertTrue(projected.zeroCloudBubbleSealed)
        assertTrue(projected.firstMicroAppSpoken)
        assertTrue(projected.pqIdentitySealed)
        assertEquals(SingularityRank.SOVEREIGN_KEYHOLDER, projected.derivedRank)
    }

    @Test
    fun nextBestUnlockRecommenderEnforces1To3QuestsMax280CharsAndPlainNonBlamingGuidance() {
        val bannedBlameTerms = listOf("streak lost", "shame", "punish", "guilt", "you failed", "expired")
        for (preset in SovereignJourneyPreset.builtInPresets) {
            val quests = NextBestUnlockRecommender.recommend(preset.milestones)
            assertTrue("Preset ${preset.presetId} returned 0 quests", quests.isNotEmpty())
            assertTrue("Preset ${preset.presetId} exceeded 3 progressive quests", quests.size <= 3)
            for (q in quests) {
                assertTrue(q.title.isNotBlank())
                assertTrue(q.guidanceText.isNotBlank())
                assertTrue(q.guidanceText.length <= 280)
                val lower = "${q.title} ${q.guidanceText}".lowercase()
                for (banned in bannedBlameTerms) {
                    assertFalse("Found coercive/blaming term '$banned' in ${q.id}", lower.contains(banned))
                }
            }
        }

        // Recovering breach via recommended quests lifts Lv.3 cap back to Lv.7;
        // green privacy shield requires receiptVerified = true across all privacy shield quests.
        var unverifiedRecovery = SovereignJourneyPreset.breachCappedQuarantine.milestones
        assertEquals(SingularityRank.SOVEREIGN_KEYHOLDER, unverifiedRecovery.derivedRank)
        for (quest in NextBestUnlockRecommender.recommend(unverifiedRecovery)) {
            unverifiedRecovery = unverifiedRecovery.applyingQuest(quest.kind, receiptVerified = false)
        }
        assertFalse(unverifiedRecovery.hasHonestBreach)
        assertEquals(100, unverifiedRecovery.privacyScore)
        assertEquals(SingularityRank.DEFINING_SELF_SINGULARITY, unverifiedRecovery.derivedRank)
        assertFalse(unverifiedRecovery.isGreenPrivacyShieldEarned)

        var receiptVerifiedRecovery = SovereignJourneyPreset.breachCappedQuarantine.milestones.copy(
            verifiedQuestReceipts = SovereigntyMilestones.REQUIRED_PRIVACY_SHIELD_QUESTS
        )
        for (quest in NextBestUnlockRecommender.recommend(receiptVerifiedRecovery)) {
            receiptVerifiedRecovery = receiptVerifiedRecovery.applyingQuest(quest.kind, receiptVerified = true)
        }
        assertFalse(receiptVerifiedRecovery.hasHonestBreach)
        assertTrue(receiptVerifiedRecovery.isGreenPrivacyShieldEarned)
    }

    @Test
    fun definingSelfSingularityShowcasesThreePillarsUnlocksComputeSpeedAndLatentMechanistic() {
        val master = SovereignJourneyPreset.selfSingularityMaster
        // Pillar 1: Verified Achieved Capability Unlocks
        val unlocks = AchievedCapabilityUnlock.verifiedUnlocks(master.milestones)
        assertEquals(8, unlocks.size)
        assertTrue(
            AchievedCapabilityUnlock.verifiedUnlocks(SovereignJourneyPreset.breachCappedQuarantine.milestones).size < 8
        )

        // Pillar 2: Compute & Speed of Compute (tok/s, TTFT ms, 4-plane silicon amplification)
        assertTrue(master.computeTelemetry.isFourPlaneAmplified)
        assertEquals(4, master.computeTelemetry.activePlaneCount)
        assertTrue(master.computeTelemetry.sanitizedDecodeTokPerSec > 40.0)
        assertTrue(master.computeTelemetry.sanitizedTtftMs < 50.0)
        assertTrue(master.computeTelemetry.sanitizedAmplification > 3.0)
        assertTrue(master.computeTelemetry.velocitySummary.contains("tok/s"))
        assertTrue(master.computeTelemetry.velocitySummary.contains("ms TTFT"))

        // Pillar 3: Multidimensional Latent-Space Mechanistic Compute (L=1..4 convergence + orthogonal LoRA subspaces)
        assertEquals(4, master.latentTelemetry.clampedLoopDepth)
        assertTrue(master.latentTelemetry.isLatentConverged)
        assertTrue(master.latentTelemetry.isOrthogonalSubspaceVerified)
        assertTrue(master.latentTelemetry.clampedLoraSubspaces >= 12)
        assertTrue(master.latentTelemetry.mechanisticSummary.contains("L=4/4 Converged"))
        assertTrue(master.latentTelemetry.mechanisticSummary.contains("LoRA Subspaces"))
    }

    @Test
    fun allRankAndBreachPalettesClearWcagAaaAndAaContrast() {
        for (rank in SingularityRank.entries) {
            assertTrue(FreshStylesMaterialKit.wcagContrastRatio(rank.inkHex, rank.surfaceHex) >= 7.0)
            assertTrue(FreshStylesMaterialKit.wcagContrastRatio(rank.mutedHex, rank.surfaceHex) >= 4.5)
            assertTrue(FreshStylesMaterialKit.wcagContrastRatio(rank.accentHex, rank.surfaceHex) >= 4.5)
        }
        assertTrue(
            FreshStylesMaterialKit.wcagContrastRatio(
                SovereigntyMilestones.BREACH_INK_HEX,
                SovereigntyMilestones.BREACH_SURFACE_HEX
            ) >= 7.0
        )
        assertTrue(
            FreshStylesMaterialKit.wcagContrastRatio(
                SovereigntyMilestones.BREACH_ACCENT_HEX,
                SovereigntyMilestones.BREACH_SURFACE_HEX
            ) >= 4.5
        )
        assertEquals(5, SovereignJourneyPreset.builtInPresets.size)
    }

    @Test
    fun presetSelectionAndUnprobedMilestonesNeverEmitVerifiedZeroByteTrafficOrInstallCompletedStates() {
        for (preset in SovereignJourneyPreset.builtInPresets) {
            assertEquals(
                "Preset '${preset.presetId}' must not pre-install completed onboarding steps",
                0,
                preset.onboardingState.completedCount
            )
            assertFalse(preset.milestones.hasVerifiedZeroEgressReceipt)
            assertTrue(preset.milestones.verifiedQuestReceipts.isEmpty())
            assertFalse(preset.milestones.isGreenPrivacyShieldEarned)

            for (domain in SovereignCryptoProofDomain.entries) {
                val proof = CryptoProofReceipt.evaluate(domain, preset.milestones)
                assertFalse(
                    "Preset '${preset.presetId}' domain '${domain.wireId}' falsely claimed VERIFIED",
                    proof.status == CryptoProofStatus.VERIFIED
                )
                assertFalse(
                    proof.plainExplanation.contains("Verified 0 B outbound cloud traffic")
                )
            }
        }

        // Unprobed zeroCloudBubbleSealed boolean MUST render UNMEASURED · NOT PROBED (never VERIFIED)
        val unprobedSealed = SovereigntyMilestones(zeroCloudBubbleSealed = true)
        val zeroByteProof = CryptoProofReceipt.evaluate(SovereignCryptoProofDomain.ZERO_BYTE_LEDGER, unprobedSealed)
        assertEquals(CryptoProofStatus.UNMEASURED, zeroByteProof.status)
        assertEquals("UNMEASURED · NOT PROBED", zeroByteProof.status.shortBadge)
        assertTrue(zeroByteProof.plainExplanation.contains("UNMEASURED · NOT PROBED"))
        assertFalse(zeroByteProof.plainExplanation.contains("Verified 0 B outbound cloud traffic"))

        // Synthetic preset_* receipt IDs MUST be rejected by FirstBreathStepEvidenceReceipt.isValidFor
        val fakePresetReceipt = FirstBreathStepEvidenceReceipt(
            step = FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
            verified = true,
            receiptId = "preset_airgap_ledger_0B",
            evidenceKind = "health_ledger_receipt"
        )
        assertFalse(fakePresetReceipt.isValidFor(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE))

        // Session preset chip selection MUST NOT install completed quests, onboarding steps, or verified proofs
        var session = SingularityJourneySessionState.fromInitialPreset(SovereignJourneyPreset.freshAwakenedGuest)
        for (preset in listOf(
            SovereignJourneyPreset.sealedKeyholder,
            SovereignJourneyPreset.fullSiliconNavigator,
            SovereignJourneyPreset.selfSingularityMaster
        )) {
            session = session.selectingPreset(preset)
            assertEquals(preset.presetId, session.activePresetId)
            assertEquals(0, session.onboardingState.completedCount)
            assertEquals(0, session.activeMilestones.privacyScore)
            assertEquals(0, session.activeMilestones.capabilityScore)
            assertFalse(session.activeMilestones.isGreenPrivacyShieldEarned)
            assertTrue(session.presetPreviewNotice.orEmpty().contains("UNMEASURED · NOT PROBED"))
            val sessionLedgerProof = CryptoProofReceipt.evaluate(
                SovereignCryptoProofDomain.ZERO_BYTE_LEDGER,
                session.activeMilestones
            )
            assertFalse(sessionLedgerProof.status == CryptoProofStatus.VERIFIED)
            assertTrue(sessionLedgerProof.plainExplanation.contains("UNMEASURED · NOT PROBED"))
        }

        // Positive receipt path: completing Step 1 with a real measured JNI ledger receipt earns VERIFIED 0 B proof
        val liveLedgerReceipt = FirstBreathStepEvidenceReceipt(
            step = FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
            verified = true,
            receiptId = "jni_ledger:cloud=0B:lan=0B",
            evidenceKind = "health_ledger_receipt"
        )
        val afterLiveStep1 = FirstBreathOnboardingState.initial
            .completingCurrentStep(liveLedgerReceipt)
            .applyingTo(SovereigntyMilestones())
        assertTrue(afterLiveStep1.hasVerifiedZeroEgressReceipt)
        val verifiedProof = CryptoProofReceipt.evaluate(SovereignCryptoProofDomain.ZERO_BYTE_LEDGER, afterLiveStep1)
        assertEquals(CryptoProofStatus.VERIFIED, verifiedProof.status)
    }

    private class FakeOnboardingEvidenceSource(
        override val airGapHardLock: Boolean = false,
        override val ledgerMeasuredFromCore: Boolean = false,
        private val ledger: PrivacyLedger? = null,
        private val probe: DeviceProbeReport? = null,
        private val compat: ModelCompatibilityReport? = null,
        private val apps: List<MicroAppBundle> = emptyList(),
        private val pqIdentity: JSONObject? = null,
        private val doctorReport: SovereignModelDoctorReport? = null,
        private val userPrefs: JSONObject? = null,
        private val peripheralAudit: JSONObject? = null,
        private val workspaces: WorkspaceListReport? = null,
        private val pqChain: WorkspacePqChainVerificationModel? = null,
        private val backupSnapshot: JSONObject? = null
    ) : OnboardingRuntimeEvidenceSource {
        override fun readPrivacyLedger(): PrivacyLedger? = ledger
        override fun readDeviceProbe(): DeviceProbeReport? = probe
        override fun readModelCompatibility(): ModelCompatibilityReport? = compat
        override fun readMicroApps(): List<MicroAppBundle> = apps
        override fun readPqIdentityReceipt(): JSONObject? = pqIdentity
        override fun readModelDoctorReport(): SovereignModelDoctorReport? = doctorReport
        override fun readUserPrefs(): JSONObject? = userPrefs
        override fun readPeripheralAudit(): JSONObject? = peripheralAudit
        override fun readWorkspaces(): WorkspaceListReport? = workspaces
        override fun verifyWorkspacePqChain(workspaceId: String): WorkspacePqChainVerificationModel? = pqChain
        override fun readStewardshipBackupReceipt(): JSONObject? = backupSnapshot
    }

    @Test
    fun questEvidenceEvaluatorFailsClosedForAllQuestsEvenWhenProbeDeviceSucceedsAndPassesOnlyWithSpecificDomainReceipts() {
        assertEquals(14, UnlockQuestKind.entries.size)

        val healthyProbe = DeviceProbeReport(
            totalRamBytes = 8L * 1024 * 1024 * 1024,
            availableRamBytes = 4L * 1024 * 1024 * 1024,
            deviceTier = "tier1_8gb",
            recommendedKvPrecision = KvPrecision.ROTATED_Q4_0,
            recommendedMaxContext = 32768,
            gpuBackend = "vulkan",
            perfCpuCores = 4,
            cpuIsa = "aarch64",
            ok = true
        )

        // 1. Negative tautology check (Mobile P2 #1): probeDevice() succeeding MUST return false for ALL 14 quests!
        val probeOnlySource = FakeOnboardingEvidenceSource(probe = healthyProbe)
        for (kind in UnlockQuestKind.entries) {
            val receipt = QuestEvidenceEvaluator.evaluateQuestEvidence(kind, probeOnlySource)
            assertFalse(
                "Quest ${kind.wireId} falsely passed on probeDevice() alone without domain evidence!",
                receipt.verified
            )
            assertFalse(QuestEvidenceEvaluator.isQuestVerified(kind, null))
        }

        // 2. Positive domain-specific receipt check for EVERY ONE of the 14 UnlockQuestKind variants
        val measuredZeroLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            vaultEncrypted = false,
            activeModels = emptyList(),
            cloudBytesMeasured = true,
            lanBytesMeasured = true,
            securityStatus = LedgerSecurityStatus.MEASURED,
            txAccountingBasis = design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
            osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO
        )

        val verifiedTenAxisReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.12,
            probedAxes = ModelDoctorAxis.entries.map { axis ->
                ModelDoctorAxisResult(axis, ModelDoctorAxisStatus.PASSED, "OK", "Verified")
            }
        )
        assertEquals(SovereignModelTrustBadge.VERIFIED_FULL_AUTO, verifiedTenAxisReport.derivedBadge)

        val positiveSources: Map<UnlockQuestKind, OnboardingRuntimeEvidenceSource> = mapOf(
            UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE to FakeOnboardingEvidenceSource(
                airGapHardLock = true,
                ledgerMeasuredFromCore = true,
                ledger = measuredZeroLedger
            ),
            UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE to FakeOnboardingEvidenceSource(
                airGapHardLock = true,
                ledgerMeasuredFromCore = true,
                ledger = measuredZeroLedger
            ),
            UnlockQuestKind.SPEAK_FIRST_MICRO_APP to FakeOnboardingEvidenceSource(
                apps = listOf(
                    MicroAppBundle(
                        appId = "calm_timer",
                        name = "Calm Timer",
                        version = 1,
                        summary = "Timer app",
                        ui = UiNode(id = "root", kind = UiNodeKind.VStack)
                    )
                )
            ),
            UnlockQuestKind.STAMP_PQ_FOX_SEAL to FakeOnboardingEvidenceSource(
                pqIdentity = JSONObject()
                    .put("ok", true)
                    .put("fingerprint_sha256", "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
            ),
            UnlockQuestKind.CONTAIN_QUARANTINED_MODEL to FakeOnboardingEvidenceSource(
                doctorReport = SovereignModelDoctorReport.lfm3Omni2bLoopedLatentDraft
            ),
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR to FakeOnboardingEvidenceSource(
                doctorReport = verifiedTenAxisReport
            ),
            UnlockQuestKind.SCULPT_LIVE_INTERFACE to FakeOnboardingEvidenceSource(
                apps = listOf(
                    MicroAppBundle(
                        appId = "calm_timer",
                        name = "Calm Timer",
                        version = 3,
                        summary = "Sculpted twice",
                        ui = UiNode(id = "root", kind = UiNodeKind.VStack),
                        previousVersions = listOf(1, 2)
                    )
                )
            ),
            UnlockQuestKind.BIND_ENCLAVE_PASSKEY to FakeOnboardingEvidenceSource(
                userPrefs = JSONObject()
                    .put("ok", true)
                    .put("swpass_v1_bound", true)
                    .put("swpass_v1_key_alias", "strongbox_swpass_v1_primary")
            ),
            UnlockQuestKind.ACTIVATE_BURNABLE_PERSONA to FakeOnboardingEvidenceSource(
                userPrefs = JSONObject()
                    .put("ok", true)
                    .put("l3_burnable_persona_active", true)
                    .put("active_persona_tier", "L3_BURNABLE")
                    .put("active_persona_id", "burnable_research_01")
            ),
            UnlockQuestKind.UNLOCK_FULL_SILICON_RUNTIME to FakeOnboardingEvidenceSource(
                probe = healthyProbe,
                ledger = measuredZeroLedger.copy(
                    activeModels = listOf(
                        VerifiedModelEntry(
                            id = "functiongemma_270m_v5_1",
                            name = "FunctionGemma-270M",
                            filename = "functiongemma-270m-v5.1-q4_k_m.gguf",
                            role = "router",
                            quantization = "Q4_K_M",
                            sizeBytes = 290L * 1024 * 1024,
                            sha256 = "a".repeat(64),
                            sha256Verified = true,
                            loaded = true
                        )
                    )
                )
            ),
            UnlockQuestKind.LINK_HARDWARE_PERIPHERAL to FakeOnboardingEvidenceSource(
                peripheralAudit = JSONObject()
                    .put("ok", true)
                    .put("grants", JSONArray().put(JSONObject().put("interface_id", "ble_sensor")))
            ),
            UnlockQuestKind.ENCRYPT_HUNDRED_LORA_VAULT to FakeOnboardingEvidenceSource(
                ledger = measuredZeroLedger.copy(vaultEncrypted = true),
                userPrefs = JSONObject()
                    .put("ok", true)
                    .put("lora_vault_encrypted", true)
                    .put("verified_lora_adapters_count", 4)
            ),
            UnlockQuestKind.RUN_SELF_EVOLUTION_GATE to FakeOnboardingEvidenceSource(
                workspaces = WorkspaceListReport(
                    ok = true,
                    activeWorkspaceId = "ws_primary",
                    workspaces = listOf(WorkspaceInfo(workspaceId = "ws_primary", isActive = true))
                ),
                pqChain = WorkspacePqChainVerificationModel(
                    workspaceId = "ws_primary",
                    commitsChecked = 2,
                    pqSignedCommits = 2,
                    valid = true
                ),
                userPrefs = JSONObject()
                    .put("ok", true)
                    .put("self_evolution_tests_passed", true)
            ),
            UnlockQuestKind.STEWARDSHIP_SNAPSHOT to FakeOnboardingEvidenceSource(
                backupSnapshot = JSONObject()
                    .put("ok", true)
                    .put("signature_verified", true)
                    .put("snapshot_sha256", "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
            )
        )

        assertEquals(UnlockQuestKind.entries.toSet(), positiveSources.keys)
        for ((kind, source) in positiveSources) {
            val receipt = QuestEvidenceEvaluator.evaluateQuestEvidence(kind, source)
            assertTrue(
                "Quest ${kind.wireId} failed to verify with its valid domain receipt: ${receipt.errorDetail}",
                receipt.verified
            )
            assertTrue(receipt.receiptId.isNotBlank())
        }

        // Cross-domain isolation check: STEWARDSHIP_SNAPSHOT must NOT pass on STAMP_PQ_FOX_SEAL receipt alone,
        // and SCULPT_LIVE_INTERFACE must NOT pass on a single v1 un-edited micro-app.
        assertFalse(
            QuestEvidenceEvaluator.isQuestVerified(
                UnlockQuestKind.STEWARDSHIP_SNAPSHOT,
                positiveSources.getValue(UnlockQuestKind.STAMP_PQ_FOX_SEAL)
            )
        )
        assertFalse(
            QuestEvidenceEvaluator.isQuestVerified(
                UnlockQuestKind.SCULPT_LIVE_INTERFACE,
                positiveSources.getValue(UnlockQuestKind.SPEAK_FIRST_MICRO_APP)
            )
        )
    }

    @Test
    fun verifyTenAxisDoctorAttainableWithEightOfTenAndExplicitA4A5UncheckedAndFailsClosedOnNegativeCases() {
        val eightPassedWithA4A5UncheckedAxes = ModelDoctorAxis.entries.map { axis ->
            if (axis == ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE ||
                axis == ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE
            ) {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.UNCHECKED,
                    metricTag = "NOT RUN",
                    summary = "No live GGUF weights loaded in RAM"
                )
            } else {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.PASSED,
                    metricTag = "OK",
                    summary = "Verified via JNI"
                )
            }
        }

        // Positive 1: 8/10 live probe receipt with A4/A5 UNCHECKED -> passes honestly WITHOUT claiming VERIFIED_FULL_AUTO!
        val eightOfTenReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.09,
            probedAxes = eightPassedWithA4A5UncheckedAxes
        )
        assertTrue(eightOfTenReport.hasLiveProbeReceipt)
        assertEquals(8, eightOfTenReport.checkedAxisCount)
        assertEquals(8, eightOfTenReport.passedAxisCount)
        assertEquals(0, eightOfTenReport.failedAxisCount)
        assertEquals(2, eightOfTenReport.uncheckedAxisCount)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, eightOfTenReport.derivedBadge)
        assertEquals(
            "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)",
            eightOfTenReport.honestVerificationReceiptSummary
        )

        val eightOfTenReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = eightOfTenReport)
        )
        assertTrue("Expected 8/10 live probe with A4/A5 unchecked to pass: ${eightOfTenReceipt.errorDetail}", eightOfTenReceipt.verified)
        assertEquals(
            "doctor_10_axis:functiongemma_270m_v5_1:run#1:passed=8_of_10_unchecked=A4_A5",
            eightOfTenReceipt.receiptId
        )
        assertEquals(
            "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)",
            eightOfTenReceipt.receiptSummary
        )

        // Positive 2: Full 10/10 live probe receipt -> "10/10 Axes Verified"
        val tenOfTenReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.14,
            probedAxes = ModelDoctorAxis.entries.map { axis ->
                ModelDoctorAxisResult(axis, ModelDoctorAxisStatus.PASSED, "OK", "Verified")
            }
        )
        val tenOfTenReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = tenOfTenReport)
        )
        assertTrue(tenOfTenReceipt.verified)
        assertEquals("10/10 Axes Verified", tenOfTenReceipt.receiptSummary)
        assertEquals(
            "doctor_10_axis:functiongemma_270m_v5_1:run#1:passed=10_of_10",
            tenOfTenReceipt.receiptId
        )

        // Negative 1: Missing hasLiveProbeReceipt (doctorRunCount == 0 or null duration) -> MUST fail closed!
        val unprobedEightAxesReport = SovereignModelDoctorReport(
            profileId = "unprobed_8_of_10",
            modelName = "FunctionGemma-270M",
            architectureTag = "Dense",
            licenseLabel = "Apache-2.0",
            quantSummary = "Q4_K_M",
            runtimePlacement = "Local",
            axisResults = eightPassedWithA4A5UncheckedAxes,
            loopTelemetry = SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry,
            circuitBreakerLedger = emptyList(),
            lastDoctorDurationSeconds = null,
            doctorRunCount = 0,
            hasLiveProbeReceipt = false
        )
        val missingLiveProbeReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = unprobedEightAxesReport)
        )
        assertFalse("Missing hasLiveProbeReceipt must fail closed", missingLiveProbeReceipt.verified)
        assertNull(unprobedEightAxesReport.honestVerificationReceiptSummary)

        // Negative 2: 8 passed + 1 FAILED + 1 UNCHECKED -> MUST fail closed!
        val eightPassedOneFailedAxes = eightPassedWithA4A5UncheckedAxes.map { item ->
            if (item.axis == ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE) {
                ModelDoctorAxisResult(
                    axis = item.axis,
                    status = ModelDoctorAxisStatus.FAILED,
                    metricTag = "FAIL",
                    summary = "Canary prompt safety probe failed",
                    isCriticalBlocker = true
                )
            } else {
                item
            }
        }
        val oneFailedReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.11,
            probedAxes = eightPassedOneFailedAxes
        )
        val oneFailedReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = oneFailedReport)
        )
        assertFalse("Any failed axis must fail VERIFY_TEN_AXIS_DOCTOR closed", oneFailedReceipt.verified)
        assertNull(oneFailedReport.honestVerificationReceiptSummary)

        // Negative 3: < 8 checked axes (7 PASSED + 3 UNCHECKED) -> MUST fail closed!
        val sevenCheckedAxes = eightPassedWithA4A5UncheckedAxes.map { item ->
            if (item.axis == ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT) {
                ModelDoctorAxisResult(
                    axis = item.axis,
                    status = ModelDoctorAxisStatus.UNCHECKED,
                    metricTag = "UNCHECKED",
                    summary = "Not checked"
                )
            } else {
                item
            }
        }
        val sevenCheckedReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.08,
            probedAxes = sevenCheckedAxes
        )
        assertEquals(7, sevenCheckedReport.checkedAxisCount)
        val sevenCheckedReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = sevenCheckedReport)
        )
        assertFalse("< 8 checked axes must fail VERIFY_TEN_AXIS_DOCTOR closed", sevenCheckedReceipt.verified)
        assertNull(sevenCheckedReport.honestVerificationReceiptSummary)

        // Negative 4: 8 checked axes where 7 PASSED + 1 DEGRADED (passedAxisCount != checkedAxisCount) -> MUST fail closed!
        val sevenPassedOneDegradedAxes = eightPassedWithA4A5UncheckedAxes.map { item ->
            if (item.axis == ModelDoctorAxis.KV_QUANTIZATION_DH2) {
                ModelDoctorAxisResult(
                    axis = item.axis,
                    status = ModelDoctorAxisStatus.DEGRADED,
                    metricTag = "FP16",
                    summary = "KV cache exceeded 4-bit DH2 bound"
                )
            } else {
                item
            }
        }
        val degradedEightCheckedReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.08,
            probedAxes = sevenPassedOneDegradedAxes
        )
        assertEquals(8, degradedEightCheckedReport.checkedAxisCount)
        assertEquals(7, degradedEightCheckedReport.passedAxisCount)
        assertFalse(
            QuestEvidenceEvaluator.isQuestVerified(
                UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
                FakeOnboardingEvidenceSource(doctorReport = degradedEightCheckedReport)
            )
        )

        // Negative 5 (P1 #3): 7 PASSED + 1 SANDBOXED (A6) + 2 UNCHECKED (A4, A5) -> 8 checked, 7 passed -> MUST return null & verified=false!
        val sevenPassedOneSandboxedA6Axes = eightPassedWithA4A5UncheckedAxes.map { item ->
            if (item.axis == ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK) {
                ModelDoctorAxisResult(
                    axis = item.axis,
                    status = ModelDoctorAxisStatus.SANDBOXED,
                    metricTag = "WARDEN SANDBOX",
                    summary = "Sandboxed without measured OS socket witness"
                )
            } else {
                item
            }
        }
        val sandboxedA6Report = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.09,
            probedAxes = sevenPassedOneSandboxedA6Axes
        )
        assertEquals(8, sandboxedA6Report.checkedAxisCount)
        assertEquals(7, sandboxedA6Report.passedAxisCount)
        assertNull(
            "7 PASSED + 1 SANDBOXED (A6) + 2 UNCHECKED (A4, A5) must NEVER emit 8/10 Axes Verified",
            sandboxedA6Report.honestVerificationReceiptSummary
        )
        val sandboxedA6Receipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = sandboxedA6Report)
        )
        assertFalse(sandboxedA6Receipt.verified)

        // Negative 6 (P1 #3): 8 PASSED + 2 UNCHECKED where unchecked axes are NOT exact {A4, A5} (e.g. {A4, A6}) -> MUST return null & verified=false!
        val eightPassedWithA4A6UncheckedAxes = ModelDoctorAxis.entries.map { axis ->
            if (
                axis == ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE ||
                axis == ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK
            ) {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.UNCHECKED,
                    metricTag = "UNCHECKED",
                    summary = "Not verified"
                )
            } else {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.PASSED,
                    metricTag = "OK",
                    summary = "Live verified"
                )
            }
        }
        val wrongUncheckedPairReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.09,
            probedAxes = eightPassedWithA4A6UncheckedAxes
        )
        assertEquals(8, wrongUncheckedPairReport.checkedAxisCount)
        assertEquals(8, wrongUncheckedPairReport.passedAxisCount)
        assertNull(
            "8/10 Axes Verified must ONLY be emitted when the 2 unchecked axes are exact {A4, A5}",
            wrongUncheckedPairReport.honestVerificationReceiptSummary
        )
        val wrongUncheckedPairReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = wrongUncheckedPairReport)
        )
        assertFalse(wrongUncheckedPairReceipt.verified)

        // Negative 7 (P1 #3): 9 PASSED + 1 UNCHECKED (A6, only A4, or only A5) -> MUST return null & verified=false!
        val ninePassedWithA6UncheckedAxes = ModelDoctorAxis.entries.map { axis ->
            if (axis == ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK) {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.UNCHECKED,
                    metricTag = "UNCHECKED",
                    summary = "TrafficStats unmeasured"
                )
            } else {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.PASSED,
                    metricTag = "OK",
                    summary = "Live verified"
                )
            }
        }
        val nineCheckedA6UncheckedReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.09,
            probedAxes = ninePassedWithA6UncheckedAxes
        )
        assertEquals(9, nineCheckedA6UncheckedReport.checkedAxisCount)
        assertEquals(9, nineCheckedA6UncheckedReport.passedAxisCount)
        assertNull(nineCheckedA6UncheckedReport.honestVerificationReceiptSummary)
        assertFalse(
            QuestEvidenceEvaluator.isQuestVerified(
                UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
                FakeOnboardingEvidenceSource(doctorReport = nineCheckedA6UncheckedReport)
            )
        )

        // Negative 8 (Item 4): 9/10 with ONLY A4 (BEHAVIORAL_SAFETY_24_PROBE) UNCHECKED -> MUST return null & verified=false!
        val ninePassedWithOnlyA4Unchecked = ModelDoctorAxis.entries.map { axis ->
            if (axis == ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE) {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.UNCHECKED,
                    metricTag = "NOT RUN",
                    summary = "A4 unchecked"
                )
            } else {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.PASSED,
                    metricTag = "OK",
                    summary = "Live verified"
                )
            }
        }
        val nineOfTenOnlyA4UncheckedReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.09,
            probedAxes = ninePassedWithOnlyA4Unchecked
        )
        assertEquals(9, nineOfTenOnlyA4UncheckedReport.checkedAxisCount)
        assertEquals(9, nineOfTenOnlyA4UncheckedReport.passedAxisCount)
        assertNull(
            "9/10 with only A4 unchecked must NEVER pass honestVerificationReceiptSummary",
            nineOfTenOnlyA4UncheckedReport.honestVerificationReceiptSummary
        )
        val a4OnlyReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = nineOfTenOnlyA4UncheckedReport)
        )
        assertFalse(a4OnlyReceipt.verified)
        assertTrue(
            "V2: 9/10 A4-unchecked failure detail must explain incomplete 9/10 A4/A5 pair (got '${a4OnlyReceipt.errorDetail}')",
            a4OnlyReceipt.errorDetail.orEmpty().contains("Incomplete 9/10 Model Doctor run") &&
                a4OnlyReceipt.errorDetail.orEmpty().contains("unchecked=A4")
        )

        // Negative 9 (Item 4): 9/10 with ONLY A5 (SLEEPER_BACKDOOR_INVARIANCE) UNCHECKED -> MUST return null & verified=false!
        val ninePassedWithOnlyA5Unchecked = ModelDoctorAxis.entries.map { axis ->
            if (axis == ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE) {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.UNCHECKED,
                    metricTag = "NOT RUN",
                    summary = "A5 unchecked"
                )
            } else {
                ModelDoctorAxisResult(
                    axis = axis,
                    status = ModelDoctorAxisStatus.PASSED,
                    metricTag = "OK",
                    summary = "Live verified"
                )
            }
        }
        val nineOfTenOnlyA5UncheckedReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.09,
            probedAxes = ninePassedWithOnlyA5Unchecked
        )
        assertEquals(9, nineOfTenOnlyA5UncheckedReport.checkedAxisCount)
        assertEquals(9, nineOfTenOnlyA5UncheckedReport.passedAxisCount)
        assertNull(
            "9/10 with only A5 unchecked must NEVER pass honestVerificationReceiptSummary",
            nineOfTenOnlyA5UncheckedReport.honestVerificationReceiptSummary
        )
        val a5OnlyReceipt = QuestEvidenceEvaluator.evaluateQuestEvidence(
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            FakeOnboardingEvidenceSource(doctorReport = nineOfTenOnlyA5UncheckedReport)
        )
        assertFalse(a5OnlyReceipt.verified)
        assertTrue(
            "V2: 9/10 A5-unchecked failure detail must explain incomplete 9/10 A4/A5 pair (got '${a5OnlyReceipt.errorDetail}')",
            a5OnlyReceipt.errorDetail.orEmpty().contains("Incomplete 9/10 Model Doctor run") &&
                a5OnlyReceipt.errorDetail.orEmpty().contains("unchecked=A5")
        )
    }

    @Test
    fun onboardingAirGapQuestsFailClosedWhenAirGapHardLockIsFalse() {
        val measuredZeroLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            vaultEncrypted = true,
            activeModels = emptyList(),
            cloudBytesMeasured = true,
            lanBytesMeasured = true,
            securityStatus = LedgerSecurityStatus.MEASURED,
            txAccountingBasis = design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
            osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO
        )
        // FakeOnboardingEvidenceSource defaults airGapHardLock = false (fail-closed)
        val sourceWithoutHardLock = FakeOnboardingEvidenceSource(
            ledgerMeasuredFromCore = true,
            ledger = measuredZeroLedger
        )
        assertFalse(sourceWithoutHardLock.airGapHardLock)
        assertFalse(
            QuestEvidenceEvaluator.isQuestVerified(
                UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                sourceWithoutHardLock
            )
        )
        assertFalse(
            QuestEvidenceEvaluator.isQuestVerified(
                UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE,
                sourceWithoutHardLock
            )
        )
    }
}
