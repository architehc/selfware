package design.selfware.substrate

import design.selfware.substrate.ui.AchievedCapabilityUnlock
import design.selfware.substrate.ui.CryptoProofReceipt
import design.selfware.substrate.ui.CryptoProofStatus
import design.selfware.substrate.ui.FirstBreathOnboardingState
import design.selfware.substrate.ui.FirstBreathOnboardingStep
import design.selfware.substrate.ui.FirstBreathStepOutcome
import design.selfware.substrate.ui.FoxWaxSealState
import design.selfware.substrate.ui.FreshStylesMaterialKit
import design.selfware.substrate.ui.NextBestUnlockRecommender
import design.selfware.substrate.ui.SingularityRank
import design.selfware.substrate.ui.SovereignCryptoProofDomain
import design.selfware.substrate.ui.SovereignJourneyPreset
import design.selfware.substrate.ui.SovereigntyMilestones
import design.selfware.substrate.ui.resolveCeremonialFoxSealState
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

        val lv7 = SovereignJourneyPreset.selfSingularityMaster.milestones
        assertEquals(100, lv7.privacyScore)
        assertEquals(100, lv7.capabilityScore)
        assertEquals(SingularityRank.DEFINING_SELF_SINGULARITY, lv7.derivedRank)
        assertTrue(lv7.isGreenPrivacyShieldEarned)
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

        // Step 1: Complete Seal Your Bubble
        state = state.completingCurrentStep()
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

        // Complete Step 2 and Step 3 -> flow finished, Lv.3 Sovereign Keyholder earned
        state = state.completingCurrentStep().completingCurrentStep()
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

        // Recovering breach via recommended quests lifts Lv.3 cap back to Lv.7
        var current = SovereignJourneyPreset.breachCappedQuarantine.milestones
        assertEquals(SingularityRank.SOVEREIGN_KEYHOLDER, current.derivedRank)
        for (quest in NextBestUnlockRecommender.recommend(current)) {
            current = current.applyingQuest(quest.kind)
        }
        assertFalse(current.hasHonestBreach)
        assertEquals(100, current.privacyScore)
        assertEquals(SingularityRank.DEFINING_SELF_SINGULARITY, current.derivedRank)
        assertTrue(current.isGreenPrivacyShieldEarned)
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
}
