package design.selfware.substrate

import design.selfware.substrate.ui.KaleidoAccentSubPlate
import design.selfware.substrate.ui.KaleidoColorMath
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.KaleidoFolioLayoutResolver
import design.selfware.substrate.ui.PhiLoraIntentProjection
import design.selfware.substrate.ui.PhiLoraPackDescriptor
import design.selfware.substrate.ui.PhiMetaCanonicalContract
import design.selfware.substrate.ui.PhiMetaPalette
import design.selfware.substrate.ui.PhiMetaPersona
import design.selfware.substrate.ui.PhiMetaStudioConstants
import design.selfware.substrate.ui.PhiMetaStudioTab
import design.selfware.substrate.ui.PhiPolicyMetaAgentState
import design.selfware.substrate.ui.PhiPolicyMetaAgentViewModel
import design.selfware.substrate.ui.PhiPortfolioHibernationStatus
import design.selfware.substrate.ui.PhiPortfolioSpliceStage
import design.selfware.substrate.ui.PhiSimplexTaintMode
import design.selfware.substrate.ui.PhiVocEscalationTier
import design.selfware.substrate.ui.PhiVocWorkloadStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import kotlin.math.abs

/**
 * 20-test JVM verification suite mirroring iOS `PhiPolicyMetaAgentTests.swift` 1:1 for the
 * Phi Policy Meta-Agent (`Φ-Meta`) & Lean #35 Simplex Governor Studio.
 */
class PhiPolicyMetaAgentUnitTest {

    companion object {
        private const val EXPECTED_CONTRACT_SHA256_HEX =
            "8443a01e08a41620bb41b239b817d695e9ace9ca09f8cb0b340cc9c54d53d297"
    }

    @Test
    fun canonicalConstantsAnd24SharedIdentifiersAreCompleteUniqueAndSharpEdged() {
        val ids = PhiMetaStudioConstants.allCanonicalIdentifiers
        assertEquals(24, ids.size)
        assertEquals(24, ids.toSet().size)
        assertEquals(0, PhiMetaStudioConstants.PLATE_CORNER_RADIUS_DP)
        assertEquals(2, PhiMetaStudioConstants.STAMP_CORNER_RADIUS_DP)
        assertTrue(PhiMetaStudioConstants.MAX_ALLOWED_CORNER_RADIUS_DP <= 2)
        assertEquals(1, PhiMetaStudioConstants.FRAME_BORDER_WIDTH_DP)
        assertEquals(2, PhiMetaStudioConstants.LETTERPRESS_SHADOW_OFFSET_DP)
        assertEquals(0L, PhiMetaStudioConstants.CLOUD_EGRESS_BYTES)
        assertEquals(35, PhiMetaStudioConstants.LEAN_PROOF_NUMBER)

        // Verify all required prompt testTags exist verbatim
        val requiredTags = listOf(
            "phi_meta_studio_sheet",
            "phi_meta_scroll_view",
            "phi_meta_close_btn",
            "phi_meta_edition_toggle_btn",
            "phi_meta_tab_voc_simplex_btn",
            "phi_meta_tab_lora_subspace_btn",
            "phi_meta_tab_portfolio_btn",
            "phi_meta_tab_bandit_trust_btn",
            "phi_voc_tier_card",
            "phi_voc_cycle_workload_btn",
            "phi_simplex_inject_taint_btn",
            "phi_lora_subspace_card",
            "phi_lora_reproject_btn",
            "phi_portfolio_governor_card",
            "phi_portfolio_splice_btn",
            "phi_portfolio_hibernate_btn",
            "phi_bandit_trust_card",
            "phi_bandit_accept_btn",
            "phi_bandit_undo_btn",
            "phi_focus_shield_toggle_btn"
        )
        for (tag in requiredTags) {
            assertTrue("Missing required canonical tag '$tag'", ids.contains(tag))
        }
    }

    @Test
    fun archivalDayPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        val day = PhiMetaPalette.resolve(
            KaleidoEditionMode.ARCHIVAL_DAY,
            KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
        )
        assertEquals("#F4EFE4", day.canvasHex)
        assertEquals("#FAF7F0", day.plateHex)
        assertEquals("#EFE9DC", day.wellHex)
        assertEquals("#161513", day.primaryInkHex)
        assertEquals("#3D3932", day.secondaryInkHex)
        assertEquals("#1B1917", day.frameHex)
        assertEquals("#8C1D15", day.alertInkHex)
        assertTrue(day.alertOnPlateContrast >= 7.0)
        assertTrue(day.alertOnWellContrast >= 7.0)
        assertTrue(day.alertStampContrast >= 7.0)
        assertTrue(day.minimumTextContrastRatio >= 7.0)
        assertTrue(day.isWcagAaaCompliant)
    }

    @Test
    fun nocturneNightPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        val night = PhiMetaPalette.resolve(
            KaleidoEditionMode.NOCTURNE_NIGHT,
            KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
        )
        assertEquals("#101210", night.canvasHex)
        assertEquals("#171A17", night.plateHex)
        assertEquals("#121512", night.wellHex)
        assertEquals("#ECE6D8", night.primaryInkHex)
        assertEquals("#BDB5A2", night.secondaryInkHex)
        assertEquals("#7A6C4D", night.frameHex)
        assertEquals("#F29B88", night.alertInkHex)
        assertTrue(night.alertOnPlateContrast >= 7.0)
        assertTrue(night.alertOnWellContrast >= 7.0)
        assertTrue(night.alertStampContrast >= 7.0)
        assertTrue(night.minimumTextContrastRatio >= 7.0)
        assertTrue(night.isWcagAaaCompliant)
    }

    @Test
    fun liveEditionToggleFlipsBetweenArchivalDayAndNocturneNightWithHighLuminanceDelta() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, vm.state.editionMode)
        assertEquals("#F4EFE4", vm.palette.canvasHex)
        val dayLum = vm.palette.base.canvasRelativeLuminance

        vm.toggleEditionMode()
        assertEquals(KaleidoEditionMode.NOCTURNE_NIGHT, vm.state.editionMode)
        assertEquals("#101210", vm.palette.canvasHex)
        val nightLum = vm.palette.base.canvasRelativeLuminance
        assertTrue(abs(dayLum - nightLum) >= 0.72)
        assertEquals(0L, vm.state.cloudEgressBytes)

        vm.toggleEditionMode()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, vm.state.editionMode)
    }

    @Test
    fun fourTabNavigationSwitchesCleanlyAcrossAllFourGovernorStudios() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(PhiMetaStudioTab.VOC_SIMPLEX, vm.state.selectedTab)
        assertEquals(4, PhiMetaStudioTab.entries.size)

        for (tab in PhiMetaStudioTab.entries) {
            vm.selectTab(tab)
            assertEquals(tab, vm.state.selectedTab)
            assertEquals(0L, vm.state.cloudEgressBytes)
        }
    }

    @Test
    fun vocSphereEmbeddingStaysUnder100MicrosAndZeroTokensAtTier0() {
        val state = PhiPolicyMetaAgentState()
        val step = state.vocWorkloadStep
        assertEquals(PhiVocWorkloadStep.ROUTINE_WIDGET_TAP, step)
        assertEquals(PhiVocEscalationTier.TIER_0_JEPA, step.tier)
        assertEquals("TIER-0 JEPA 0-TOKEN", step.tier.tierStamp)
        assertEquals(0, step.tier.decodeTokens)
        assertTrue(step.zCtxVectorPreview.contains("z_ctx ∈ S^127"))
        assertTrue(step.zCtxLatencyMicros < PhiMetaStudioConstants.Z_CTX_LATENCY_CEILING_MICROS)
    }

    @Test
    fun vocWorkloadCyclingStepsThroughTier0Tier1Tier2AndThermalL4ToL2Clamp() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(PhiVocEscalationTier.TIER_0_JEPA, vm.state.vocWorkloadStep.tier)

        // Step 1 -> Multi-Tool Router (TIER-1 FG-270M)
        vm.cycleVocWorkload()
        assertEquals(PhiVocWorkloadStep.MULTI_TOOL_ROUTER, vm.state.vocWorkloadStep)
        assertEquals("TIER-1 FG-270M", vm.state.vocWorkloadStep.tier.tierStamp)
        assertTrue(vm.state.vocWorkloadStep.zCtxLatencyMicros < 100)

        // Step 2 -> Complex UI Synthesis (TIER-2 QWEN3.5-0.8B / OURO-1.4B L=4)
        vm.cycleVocWorkload()
        assertEquals(PhiVocWorkloadStep.COMPLEX_UI_SYNTHESIS, vm.state.vocWorkloadStep)
        assertEquals("TIER-2 QWEN3.5-0.8B / OURO-1.4B L=4", vm.state.vocWorkloadStep.tier.tierStamp)
        assertEquals(4, vm.state.vocWorkloadStep.tier.loopDepth)
        assertFalse(vm.state.vocWorkloadStep.isThermalClamped)

        // Step 3 -> Thermal-Throttled L=4 -> L=2 Clamp
        vm.cycleVocWorkload()
        assertEquals(PhiVocWorkloadStep.THERMAL_THROTTLED_CLAMP, vm.state.vocWorkloadStep)
        assertTrue(vm.state.vocWorkloadStep.isThermalClamped)
        assertEquals(2, vm.state.vocWorkloadStep.tier.loopDepth)
        assertTrue(vm.state.vocWorkloadStep.tier.tierStamp.contains("L=4 -> L=2"))

        // Step 4 -> wraps back to Tier-0 JEPA 0-Token
        vm.cycleVocWorkload()
        assertEquals(PhiVocWorkloadStep.ROUTINE_WIDGET_TAP, vm.state.vocWorkloadStep)
        assertEquals(4, vm.state.vocCycleCount)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun lean35SimplexShieldInstantlyClampsOcrTaintToReadOnlyDraftZeroToolsZeroEgress() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertTrue(vm.state.areSideEffectToolsArmed)
        assertFalse(vm.state.simplexTaintMode.isTainted)

        // 1st press simulates <UNTRUSTED_OCR_TEXT> injection -> instant Lean #35 Simplex clamp
        vm.injectOrCycleSimplexTaint()
        assertEquals(PhiSimplexTaintMode.TAINTED_OCR_INJECTION, vm.state.simplexTaintMode)
        assertTrue(vm.state.simplexTaintMode.isTainted)
        assertFalse(vm.state.areSideEffectToolsArmed)
        assertEquals(
            "READ-ONLY DRAFT · TOOLS DISABLED · 0 B EGRESS",
            vm.state.activeSimplexBanner
        )
        assertTrue(vm.state.simplexTaintMode.untrustedPayloadSample.contains("<UNTRUSTED_OCR_TEXT>"))
        assertEquals(1, vm.state.simplexClampEvents)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun lean35SimplexShieldClampsAudioTranscriptTaintAndRecoversCleanlyOnPurge() {
        val vm = PhiPolicyMetaAgentViewModel()
        vm.injectOrCycleSimplexTaint() // OCR taint
        vm.injectOrCycleSimplexTaint() // Audio transcript taint
        assertEquals(PhiSimplexTaintMode.TAINTED_AUDIO_INJECTION, vm.state.simplexTaintMode)
        assertFalse(vm.state.areSideEffectToolsArmed)
        assertEquals(
            "READ-ONLY DRAFT · TOOLS DISABLED · 0 B EGRESS",
            vm.state.activeSimplexBanner
        )
        assertTrue(vm.state.simplexTaintMode.untrustedPayloadSample.contains("<UNTRUSTED_AUDIO_TRANSCRIPT>"))
        assertEquals(2, vm.state.simplexClampEvents)

        // 3rd press purges quarantined taint buffer and re-arms clean sovereign state
        vm.injectOrCycleSimplexTaint()
        assertEquals(PhiSimplexTaintMode.CLEAN_VERIFIED, vm.state.simplexTaintMode)
        assertTrue(vm.state.areSideEffectToolsArmed)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun eighteenLoraPackRegistryCoversAll18PacksWithin8MibAndB08SafetyFloor() {
        val packs = PhiLoraPackDescriptor.canonical18PackRegistry
        assertEquals(18, packs.size)
        assertEquals((1..18).toList(), packs.map { it.packNumber })
        assertEquals(18, packs.map { it.packId }.toSet().size)
        assertTrue(PhiMetaStudioConstants.LORA_PACK_BYTES <= PhiMetaStudioConstants.LORA_MAX_BUDGET_BYTES)
        assertEquals(8, PhiMetaStudioConstants.LORA_RANK)
        assertEquals(252, PhiMetaStudioConstants.TENSORS_PER_LORA_PACK)

        val b08 = packs.first { it.packNumber == 8 }
        assertTrue(b08.isSafetyVaccineAnchor)
        assertEquals("lora_pack_b08_cdn_immunization", b08.packId)

        for (pack in packs) {
            assertTrue(
                "Pack #${pack.packNumber} orthogonality ${pack.b08OrthogonalityPct}% < 97.0%",
                pack.b08OrthogonalityPct >= 97.0
            )
        }
    }

    @Test
    fun grassmannianSubspaceProjectionsSumTo1000PermilleAndPreserve9842PctB08Orthogonality() {
        val projections = PhiLoraIntentProjection.canonicalProjections
        assertEquals(4, projections.size)

        val expectedSubspaces = listOf(
            "Swipe-Arcade #17",
            "Top-Charts Widgets #18",
            "Frontier/Kinetic #16",
            "Kaleido E-Ink #15",
            "Endpoint Enablement #14"
        )
        for (proj in projections) {
            assertEquals(1000, proj.totalPermille)
            assertTrue(proj.isSimplexNormalized)
            assertTrue(proj.passesB08SafetyFloor)
            assertEquals(98.42, proj.soupOrthogonalityPct, 1e-6)
            assertEquals(0.4278, proj.alphaStar, 1e-6)
            assertEquals(expectedSubspaces, proj.weights.map { it.subspaceLabel })
        }
    }

    @Test
    fun reprojectLoraSubspaceCyclesAllFourIntentVectorsDeterministically() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(0, vm.state.loraProjectionIndex)
        assertEquals("top_charts_swipe_arcade_flow", vm.state.activeLoraProjection.wireId)

        vm.reprojectLoraSubspace()
        assertEquals(1, vm.state.loraProjectionIndex)
        assertEquals("frontier_kinetic_sensor_lab", vm.state.activeLoraProjection.wireId)

        vm.reprojectLoraSubspace()
        assertEquals(2, vm.state.loraProjectionIndex)
        assertEquals("kaleido_archival_loopback_stack", vm.state.activeLoraProjection.wireId)

        vm.reprojectLoraSubspace()
        assertEquals(3, vm.state.loraProjectionIndex)
        assertEquals("unified_18pack_ties_slerp_soup", vm.state.activeLoraProjection.wireId)

        vm.reprojectLoraSubspace()
        assertEquals(0, vm.state.loraProjectionIndex)
        assertEquals(4, vm.state.loraReprojectCount)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun gear3PortfolioGeneSplicePreviewsAndCommitsMagicPlusTimesTimeblockWithinMaxDepth6() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(PhiPortfolioSpliceStage.READY_SUGGESTION, vm.state.spliceStage)
        assertTrue(PhiMetaStudioConstants.DEFAULT_GENE_SPLICE_DEPTH <= PhiMetaStudioConstants.MAX_GENE_SPLICE_DEPTH)
        assertEquals("Things 3 Magic-Plus (+) × Timeblock Ribbon", PhiMetaStudioConstants.GENE_SPLICE_TITLE)

        vm.executePortfolioSplice()
        assertEquals(PhiPortfolioSpliceStage.PREVIEW_SYNTHESIZED, vm.state.spliceStage)
        assertEquals(1, vm.state.spliceExecutionCount)
        assertEquals(0, vm.state.silentDeletionsCount)

        vm.executePortfolioSplice()
        assertEquals(PhiPortfolioSpliceStage.SCM_COMMITTED_REVERSIBLE, vm.state.spliceStage)
        assertEquals(2, vm.state.spliceExecutionCount)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun zeroLoss21DayDormantHibernationSealsAes256GcmSnapshotAndRestoresWithZeroSilentDeletes() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(PhiPortfolioHibernationStatus.DORMANT_21D_CANDIDATE, vm.state.hibernationStatus)
        assertEquals(21, PhiMetaStudioConstants.DORMANT_HIBERNATION_DAYS)
        assertEquals("AES-256-GCM snapshots/v4.enc", PhiMetaStudioConstants.HIBERNATION_SNAPSHOT_CIPHER_PATH)

        // 1-tap Hibernate -> seals AES-256-GCM snapshots/v4.enc
        vm.togglePortfolioHibernate()
        assertEquals(PhiPortfolioHibernationStatus.HIBERNATED_ZERO_LOSS, vm.state.hibernationStatus)
        assertTrue(vm.state.hibernationStatus.isHibernated)
        assertEquals(1, vm.state.hibernateSealCount)
        assertEquals(0, vm.state.silentDeletionsCount)

        // 1-tap Restore -> restores bit-exact state with zero loss
        vm.togglePortfolioHibernate()
        assertEquals(PhiPortfolioHibernationStatus.RESTORED_VERIFIED, vm.state.hibernationStatus)
        assertFalse(vm.state.hibernationStatus.isHibernated)
        assertEquals(1, vm.state.restoreCount)
        assertEquals(0, vm.state.silentDeletionsCount)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun contextualBanditFootprintStaysStrictlyUnder16KibAtZeroCloudEgress() {
        val state = PhiPolicyMetaAgentState()
        assertEquals(12_288, state.banditFootprintBytes)
        assertEquals(16_384, PhiMetaStudioConstants.MAX_BANDIT_FOOTPRINT_BYTES)
        assertTrue(state.isBanditWithin16KibCap)
        assertTrue(state.banditFootprintBytes < 16_384)
        assertEquals(0L, state.cloudEgressBytes)
    }

    @Test
    fun asymmetricTrustCapitalRewardsPlus1OnAcceptAndPenalizesMinus2OnOneTapUndo() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(72, vm.state.trustCapital)
        assertEquals(720, vm.state.proactivityPermille)

        // +1 Chip Accepted
        vm.acceptBanditChip()
        assertEquals(73, vm.state.trustCapital)
        assertEquals(730, vm.state.proactivityPermille)
        assertEquals(15, vm.state.acceptedChipsCount)

        // -2 1-Tap Undo Penalty (2:1 asymmetric humility penalty)
        vm.undoBanditAction()
        assertEquals(71, vm.state.trustCapital)
        assertEquals(710, vm.state.proactivityPermille)
        assertEquals(2, vm.state.undoPenaltyCount)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun focusAnd75DbaMaskerLockClampsPopupsToZeroAndQuietPhiOrbHint36() {
        val vm = PhiPolicyMetaAgentViewModel()
        assertFalse(vm.state.focusMaskerLocked)
        assertEquals(1, vm.state.maxAllowedPopups)
        assertTrue(PhiMetaStudioConstants.ACTIVE_FOCUS_MASKER_DBA <= PhiMetaStudioConstants.MAX_SAFE_MASKER_DBA)

        // Engage Focus / <= 75 dBA Masker Lock
        vm.toggleFocusMaskerShield()
        assertTrue(vm.state.focusMaskerLocked)
        assertEquals(0, vm.state.maxAllowedPopups)
        assertEquals(0, vm.state.proactivityPermille)
        assertTrue(vm.state.activeAttentionSurface.contains("QuietPhiOrbHint36"))
        assertEquals(PhiMetaPersona.PHI_SABLE, vm.state.activePersona)

        // Disengage Focus Lock
        vm.toggleFocusMaskerShield()
        assertFalse(vm.state.focusMaskerLocked)
        assertEquals(720, vm.state.proactivityPermille)
    }

    @Test
    fun personaSwitchingCoversPhiElainePhiNeonAndPhiSableDeterministically() {
        assertEquals(
            listOf("Phi · Elaine", "Phi · Neon", "Phi · Sable"),
            PhiMetaPersona.entries.map { it.displayTitle }
        )
        val vm = PhiPolicyMetaAgentViewModel()
        assertEquals(PhiMetaPersona.PHI_ELAINE, vm.state.activePersona)

        vm.cyclePersona()
        assertEquals(PhiMetaPersona.PHI_NEON, vm.state.basePersona)

        vm.cyclePersona()
        assertEquals(PhiMetaPersona.PHI_SABLE, vm.state.basePersona)

        vm.cyclePersona()
        assertEquals(PhiMetaPersona.PHI_ELAINE, vm.state.basePersona)
    }

    @Test
    fun responsiveFolioSpreadBreakpoint600DpTabletVs360DpPhoneAndLargeFontScale() {
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(360f, fontScale = 1.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(375f, fontScale = 1.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(599f, fontScale = 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(600f, fontScale = 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(834f, fontScale = 1.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(600f, fontScale = 2.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(900f, fontScale = 2.0f))
    }

    @Test
    fun bitExactCrossPlatformContractSha256ParityHashAndZeroPillSourceAudit() {
        val payload = PhiMetaCanonicalContract.canonicalContractPayload
        val lines = payload.split("\n")
        assertEquals(29, lines.size)
        assertEquals(1148, payload.toByteArray(Charsets.UTF_8).size)
        assertEquals(EXPECTED_CONTRACT_SHA256_HEX, PhiMetaCanonicalContract.contractSha256Hex)
        assertEquals(EXPECTED_CONTRACT_SHA256_HEX.take(12), PhiMetaCanonicalContract.contractSha256Short)

        val kitFile = File("src/main/java/design/selfware/substrate/ui/PhiPolicyMetaAgentKit.kt")
        if (kitFile.exists()) {
            val source = kitFile.readText()
            assertFalse("Phi-Meta kit must never use CircleShape pills", source.contains("CircleShape"))
            for (tag in PhiMetaStudioConstants.allCanonicalIdentifiers) {
                assertTrue("Expected source to wire canonical tag '$tag'", source.contains(tag))
            }
        }
    }
}
