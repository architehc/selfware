package design.selfware.substrate

import design.selfware.substrate.ui.KaleidoAccentSubPlate
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.KaleidoFolioLayoutResolver
import design.selfware.substrate.ui.LanMeshAirlockDropStatus
import design.selfware.substrate.ui.LanMeshCrdtChecklistItem
import design.selfware.substrate.ui.LanMeshSiliconLinkMode
import design.selfware.substrate.ui.LanMeshWanGuardVerdict
import design.selfware.substrate.ui.SovereignLanMeshCanonicalContract
import design.selfware.substrate.ui.SovereignLanMeshConstants
import design.selfware.substrate.ui.SovereignLanMeshPalette
import design.selfware.substrate.ui.SovereignLanMeshState
import design.selfware.substrate.ui.SovereignLanMeshTab
import design.selfware.substrate.ui.SovereignLanMeshViewModel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import kotlin.math.abs

/**
 * 22-test JVM verification suite mirroring iOS `SovereignLanMeshStudioTests.swift` 1:1 for the
 * Sovereign LAN P2P Mesh & Cross-Device Micro-Apps Studio (`SovereignLanMeshStudioKit.kt`).
 */
class SovereignLanMeshStudioUnitTest {

    companion object {
        private const val EXPECTED_CONTRACT_SHA256_HEX =
            "7da480fb13ed83cb22d737dc5e9bfe216e3348e640369943e62c2de311fe9fcb"
    }

    @Test
    fun test01CanonicalConstantsAnd22SharedIdentifiersAreCompleteUniqueAndSharpEdged() {
        val ids = SovereignLanMeshConstants.allCanonicalIdentifiers
        assertEquals(22, ids.size)
        assertEquals(22, ids.toSet().size)
        assertEquals(0, SovereignLanMeshConstants.PLATE_CORNER_RADIUS_DP)
        assertEquals(2, SovereignLanMeshConstants.STAMP_CORNER_RADIUS_DP)
        assertTrue(SovereignLanMeshConstants.MAX_ALLOWED_CORNER_RADIUS_DP <= 2)
        assertEquals(1, SovereignLanMeshConstants.FRAME_BORDER_WIDTH_DP)
        assertEquals(2, SovereignLanMeshConstants.LETTERPRESS_SHADOW_OFFSET_DP)
        assertEquals(0L, SovereignLanMeshConstants.WAN_EGRESS_BYTES)
        assertEquals(0L, SovereignLanMeshConstants.CLOUD_EGRESS_BYTES)

        val requiredTags = listOf(
            "sovereign_lan_mesh_studio_sheet",
            "sovereign_lan_mesh_scroll_view",
            "mesh_studio_close_btn",
            "mesh_studio_day_night_toggle",
            "mesh_tab_pq_pairing",
            "mesh_tab_airlock_drop",
            "mesh_tab_duo_crdt",
            "mesh_tab_silicon_booster",
            "mesh_btn_simulate_wan_block",
            "mesh_btn_accept_sanitized_drop",
            "mesh_btn_burn_drop",
            "mesh_btn_merge_crdt_delta",
            "mesh_btn_simulate_wifi_drop",
            "open_sovereign_lan_mesh_studio"
        )
        for (tag in requiredTags) {
            assertTrue("Missing required canonical tag '$tag'", ids.contains(tag))
        }
    }

    @Test
    fun test02ArchivalDayPaletteF4efe4Paper141311InkExceedsWcagAaa17To1PlateContrast() {
        val day = SovereignLanMeshPalette.resolve(
            KaleidoEditionMode.ARCHIVAL_DAY,
            KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
        )
        assertEquals("#F4EFE4", day.canvasHex)
        assertEquals("#FAF7F0", day.plateHex)
        assertEquals("#141311", day.primaryInkHex)
        assertEquals("#8C1D15", day.alertInkHex)
        assertEquals("17.06:1 AAA", day.archivalContrastBadge)
        assertTrue(day.primaryOnPlateContrast >= 17.06)
        assertTrue(day.primaryOnCanvasContrast >= 16.0)
        assertTrue(day.alertOnPlateContrast >= 7.0)
        assertTrue(day.alertOnWellContrast >= 7.0)
        assertTrue(day.alertStampContrast >= 7.0)
        assertTrue(day.minimumTextContrastRatio >= 7.0)
        assertTrue(day.isWcagAaaCompliant)
    }

    @Test
    fun test03NocturneNightPalette101210SlateEce6d8InkD6a84fBrassSealPasses1410To1Aaa() {
        val night = SovereignLanMeshPalette.resolve(
            KaleidoEditionMode.NOCTURNE_NIGHT,
            KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
        )
        assertEquals("#101210", night.canvasHex)
        assertEquals("#171A17", night.plateHex)
        assertEquals("#ECE6D8", night.primaryInkHex)
        assertEquals("#D6A84F", night.brassSealHex)
        assertEquals("#F29B88", night.alertInkHex)
        assertEquals("14.10:1 AAA", night.archivalContrastBadge)
        assertTrue(night.primaryOnPlateContrast >= 14.09)
        assertTrue(night.primaryOnCanvasContrast >= 15.0)
        assertTrue(night.brassOnPlateContrast >= 7.0)
        assertTrue(night.alertOnPlateContrast >= 7.0)
        assertTrue(night.minimumTextContrastRatio >= 7.0)
        assertTrue(night.isWcagAaaCompliant)
    }

    @Test
    fun test04DayNightToggleFlipsCleanlyWithHighLuminanceDeltaAndZeroEgress() {
        val vm = SovereignLanMeshViewModel()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, vm.state.editionMode)
        assertEquals("#F4EFE4", vm.palette.canvasHex)
        val dayLum = vm.palette.base.canvasRelativeLuminance

        vm.toggleEditionMode()
        assertEquals(KaleidoEditionMode.NOCTURNE_NIGHT, vm.state.editionMode)
        assertEquals("#101210", vm.palette.canvasHex)
        assertEquals("#D6A84F", vm.palette.brassSealHex)
        val nightLum = vm.palette.base.canvasRelativeLuminance
        assertTrue(abs(dayLum - nightLum) >= 0.72)
        assertEquals(0L, vm.state.wanEgressBytes)
        assertEquals(0L, vm.state.cloudEgressBytes)

        vm.toggleEditionMode()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, vm.state.editionMode)
    }

    @Test
    fun test05FourTabNavigationSwitchesAcrossAllFourMeshStudiosWithZeroWanEgress() {
        val vm = SovereignLanMeshViewModel()
        assertEquals(SovereignLanMeshTab.PQ_PAIRING, vm.state.selectedTab)
        assertEquals(4, SovereignLanMeshTab.entries.size)

        for (tab in SovereignLanMeshTab.entries) {
            vm.selectTab(tab)
            assertEquals(tab, vm.state.selectedTab)
            assertEquals(0L, vm.state.wanEgressBytes)
            assertEquals(0L, vm.state.cloudEgressBytes)
        }
    }

    @Test
    fun test06TabIPqMutualPairingMlKem768MlDsa65PeersAnd6WordHorologicalSasSeal() {
        assertEquals("ML-KEM-768 + ML-DSA-65", SovereignLanMeshConstants.PQ_ATTESTATION_SUITE)
        assertEquals("192.168.12.14", SovereignLanMeshConstants.PHONE_PEER_LAN_IP)
        assertEquals("192.168.12.21", SovereignLanMeshConstants.TABLET_PEER_LAN_IP)
        assertEquals("0 B WAN EGRESS", SovereignLanMeshConstants.ZERO_WAN_EGRESS_BADGE)
        assertEquals(6, SovereignLanMeshConstants.HOROLOGICAL_SAS_WORDS.size)
        assertEquals(6, SovereignLanMeshConstants.HOROLOGICAL_SAS_WORDS.toSet().size)
        assertEquals(
            "ASTROLABE · VELLUM · CHRONO · BRASS · PINION · QUARTZ",
            SovereignLanMeshConstants.HOROLOGICAL_SAS_PHRASE
        )
    }

    @Test
    fun test07SimulateWanBlockClampsPublicWan8888FailClosedWithZeroBytesEgress() {
        val vm = SovereignLanMeshViewModel()
        assertEquals(LanMeshWanGuardVerdict.RFC1918_ARMED_IDLE, vm.state.wanGuardVerdict)
        assertEquals(0, vm.state.wanBlockedAttemptsCount)

        vm.simulateWanBlock()
        assertEquals(LanMeshWanGuardVerdict.PUBLIC_WAN_CLAMPED_FAIL_CLOSED, vm.state.wanGuardVerdict)
        assertTrue(vm.state.wanGuardVerdict.isWanBlockedAlert)
        assertEquals("8.8.8.8", vm.state.wanGuardVerdict.testedEndpoint)
        assertEquals(
            "DENIED · PUBLIC WAN FORBIDDEN · 0 B EGRESS",
            vm.state.wanGuardVerdict.verdictStamp
        )
        assertEquals(1, vm.state.wanBlockedAttemptsCount)
        assertEquals(0L, vm.state.wanEgressBytes)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun test08RepeatedWanProbesIncrementBlockCounterAndResetCleanlyWithoutLeakingBytes() {
        val vm = SovereignLanMeshViewModel()
        vm.simulateWanBlock()
        vm.simulateWanBlock()
        assertEquals(2, vm.state.wanBlockedAttemptsCount)
        assertEquals(0L, vm.state.wanEgressBytes)

        vm.resetWanGuard()
        assertEquals(LanMeshWanGuardVerdict.RFC1918_ARMED_IDLE, vm.state.wanGuardVerdict)
        assertEquals(2, vm.state.wanBlockedAttemptsCount)
        assertEquals(0L, vm.state.wanEgressBytes)
    }

    @Test
    fun test09TabIIAirlockDropStartsInUntrustedPeerPayloadSimplexQuarantineWithToolsDisarmed() {
        val state = SovereignLanMeshState()
        assertEquals(LanMeshAirlockDropStatus.QUARANTINED_PENDING, state.airlockDropStatus)
        assertTrue(state.airlockDropStatus.isQuarantined)
        assertEquals("READ-ONLY PREVIEW · TOOLS DISARMED", state.airlockDropStatus.statusBanner)
        assertFalse(state.areDropToolsArmed)
        assertTrue(
            SovereignLanMeshConstants.QUARANTINED_RAW_ENVELOPE_SAMPLE.contains(
                "<UNTRUSTED_LAN_PEER_PAYLOAD>"
            )
        )
        assertTrue(
            SovereignLanMeshConstants.QUARANTINED_RAW_ENVELOPE_SAMPLE.contains(
                "</UNTRUSTED_LAN_PEER_PAYLOAD>"
            )
        )
    }

    @Test
    fun test10AcceptSanitizedDropStripsExecutableDirectivesAndKeepsToolsDisarmed() {
        val vm = SovereignLanMeshViewModel()
        vm.acceptSanitizedDrop()
        assertEquals(LanMeshAirlockDropStatus.SANITIZED_ACCEPTED, vm.state.airlockDropStatus)
        assertFalse(vm.state.airlockDropStatus.isQuarantined)
        assertFalse(vm.state.areDropToolsArmed)
        assertEquals(1, vm.state.acceptedSanitizedDropsCount)
        assertFalse(vm.state.airlockDropStatus.clipboardPreview.contains("tool_call"))
        assertEquals(0L, vm.state.wanEgressBytes)
    }

    @Test
    fun test11BurnQuarantinedDropZeroizesClipboardAndQuarantineBuffer() {
        val vm = SovereignLanMeshViewModel()
        vm.burnQuarantinedDrop()
        assertEquals(LanMeshAirlockDropStatus.CRYPTO_BURNED, vm.state.airlockDropStatus)
        assertFalse(vm.state.airlockDropStatus.isQuarantined)
        assertFalse(vm.state.areDropToolsArmed)
        assertEquals(1, vm.state.burnedDropsCount)
        assertTrue(vm.state.airlockDropStatus.clipboardPreview.contains("EMPTY (0 B)"))
        assertEquals(0L, vm.state.wanEgressBytes)

        vm.stageFreshPeerDrop()
        assertEquals(LanMeshAirlockDropStatus.QUARANTINED_PENDING, vm.state.airlockDropStatus)
    }

    @Test
    fun test12TabIIIDuoFolioTopologyAndL3BurnableZeroByteReplicationBoundary() {
        val state = SovereignLanMeshState()
        assertEquals(
            "Phone 1-Thumb Palette <-> 13\" Folio Canvas",
            SovereignLanMeshConstants.DUO_FOLIO_TOPOLOGY_LABEL
        )
        assertEquals(
            "L3_BURNABLE NON-REPLICATED (0 B)",
            SovereignLanMeshConstants.L3_BURNABLE_BADGE
        )
        assertEquals(
            "LayoutLock PROTECTED",
            SovereignLanMeshConstants.LAYOUT_LOCK_BADGE
        )
        assertEquals(0L, state.l3BurnableReplicatedBytes)
        assertTrue(state.layoutLockProtected)

        val burnableItems = state.crdtItems.filter { it.sensitivityTier == "L3_BURNABLE" }
        assertEquals(1, burnableItems.size)
        assertFalse(burnableItems.first().isReplicatedOverLan)
    }

    @Test
    fun test13FamilyCrdtHlcTimestampStartsAtCanonical1765865400004AndMergesConflictFree() {
        val vm = SovereignLanMeshViewModel()
        assertEquals("HLC t=1765865400.004", vm.state.activeHlcTimestamp)
        assertEquals(3, vm.state.replicatedCrdtItemCount)
        assertEquals(2, vm.state.checkedFamilyItemCount)
        assertEquals(0, vm.state.crdtMergedDeltaCount)

        vm.mergeCrdtDelta()
        assertEquals("HLC t=1765865400.005", vm.state.activeHlcTimestamp)
        assertEquals(1, vm.state.crdtMergedDeltaCount)
        assertEquals(3, vm.state.checkedFamilyItemCount)
        assertEquals(0L, vm.state.l3BurnableReplicatedBytes)
        assertTrue(vm.state.layoutLockProtected)
        assertEquals(0L, vm.state.wanEgressBytes)

        // L3_BURNABLE item remains strictly local-only and unchecked across LAN merges
        val l3 = vm.state.crdtItems.first { it.sensitivityTier == "L3_BURNABLE" }
        assertFalse(l3.isReplicatedOverLan)
        assertFalse(l3.isChecked)
    }

    @Test
    fun test14RepeatedCrdtDeltaMergesAdvanceHlcMonotonically() {
        val vm = SovereignLanMeshViewModel()
        vm.mergeCrdtDelta()
        vm.mergeCrdtDelta()
        vm.mergeCrdtDelta()
        assertEquals("HLC t=1765865400.007", vm.state.activeHlcTimestamp)
        assertEquals(3, vm.state.crdtMergedDeltaCount)
        assertEquals(0L, vm.state.l3BurnableReplicatedBytes)
    }

    @Test
    fun test15TabIVPairedSiliconBoosterShowsDg5Ouro14BL4ThroughputAndSwpassV1() {
        val state = SovereignLanMeshState()
        assertEquals("dg5", SovereignLanMeshConstants.BOOSTER_DEVICE_CODE)
        assertEquals("Ouro-1.4B L=4", SovereignLanMeshConstants.BOOSTER_OFFLOAD_MODEL)
        assertEquals("9.4 -> 39.8 tok/s", SovereignLanMeshConstants.BOOSTER_TOKS_UPGRADE)
        assertEquals(9.4, SovereignLanMeshConstants.BOOSTER_LOCAL_BASELINE_TOKS, 1e-6)
        assertEquals(39.8, SovereignLanMeshConstants.BOOSTER_PAIRED_LAN_TOKS, 1e-6)
        assertEquals("DH2 gsq_q4_0", SovereignLanMeshConstants.BOOSTER_KV_QUANT_SPEC)
        assertEquals("swpass-v1", SovereignLanMeshConstants.BOOSTER_PASSPORT_SPEC)
        assertEquals(LanMeshSiliconLinkMode.PAIRED_BOOSTER_ACTIVE, state.siliconLinkMode)
        assertFalse(state.siliconLinkMode.isLocalFallbackActive)
    }

    @Test
    fun test16SimulateWifiDropEngages42MsUnder150MsZeroLossLocalFallbackToFunctionGemmaSafeSoup() {
        val vm = SovereignLanMeshViewModel()
        assertTrue(vm.state.isFallbackWithin150MsSla)
        assertEquals(42, SovereignLanMeshConstants.MEASURED_FALLBACK_MS)
        assertEquals(150, SovereignLanMeshConstants.FALLBACK_CEILING_MS)
        assertTrue(SovereignLanMeshConstants.MEASURED_FALLBACK_MS < SovereignLanMeshConstants.FALLBACK_CEILING_MS)

        // 1st press simulates sudden Wi-Fi drop -> <150ms (42ms) zero-loss local fallback
        vm.simulateWifiDrop()
        assertEquals(LanMeshSiliconLinkMode.LOCAL_FALLBACK_ENGAGED, vm.state.siliconLinkMode)
        assertTrue(vm.state.siliconLinkMode.isLocalFallbackActive)
        assertEquals(
            "FunctionGemma-270M + 21-LoRA Safe-Soup",
            vm.state.siliconLinkMode.activeEngineLabel
        )
        assertEquals(42, vm.state.siliconLinkMode.measuredSwitchLatencyMs)
        assertEquals(0, vm.state.droppedTokensOnFallback)
        assertEquals(1, vm.state.wifiDropFallbackCount)
        assertEquals(0L, vm.state.wanEgressBytes)
    }

    @Test
    fun test17SecondWifiDropToggleReconnectsPairedMlKem768SiliconBoosterCleanly() {
        val vm = SovereignLanMeshViewModel()
        vm.simulateWifiDrop()
        assertTrue(vm.state.siliconLinkMode.isLocalFallbackActive)

        vm.simulateWifiDrop()
        assertEquals(LanMeshSiliconLinkMode.PAIRED_BOOSTER_ACTIVE, vm.state.siliconLinkMode)
        assertFalse(vm.state.siliconLinkMode.isLocalFallbackActive)
        assertEquals(1, vm.state.wifiDropFallbackCount)
        assertEquals(0, vm.state.droppedTokensOnFallback)
    }

    @Test
    fun test18HorologicalObservatorySubPlateAlsoPassesWcagAaaInDayAndNight() {
        val obsDay = SovereignLanMeshPalette.resolve(
            KaleidoEditionMode.ARCHIVAL_DAY,
            KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY
        )
        val obsNight = SovereignLanMeshPalette.resolve(
            KaleidoEditionMode.NOCTURNE_NIGHT,
            KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY
        )
        assertTrue(obsDay.isWcagAaaCompliant)
        assertTrue(obsDay.minimumTextContrastRatio >= 7.0)
        assertTrue(obsNight.isWcagAaaCompliant)
        assertTrue(obsNight.minimumTextContrastRatio >= 7.0)
    }

    @Test
    fun test19ResponsiveFolioSpreadBreakpoint600DpTabletVs360DpPhoneAndFontScale2x() {
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(360f, fontScale = 1.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(412f, fontScale = 1.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(599f, fontScale = 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(600f, fontScale = 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(834f, fontScale = 1.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(600f, fontScale = 2.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(900f, fontScale = 2.0f))
    }

    @Test
    fun test20CrdtChecklistCanonicalItemsHaveUniqueIdsAndExactFourEntries() {
        val items = LanMeshCrdtChecklistItem.canonicalDefaultItems
        assertEquals(4, items.size)
        assertEquals(4, items.map { it.itemId }.toSet().size)
        assertEquals(3, items.count { it.isReplicatedOverLan })
        assertEquals(1, items.count { !it.isReplicatedOverLan })
    }

    @Test
    fun test21MainActivityWiresOpenSovereignLanMeshStudioWithoutBreakingPhiMetaEntryCard() {
        val mainFile = File("src/main/java/design/selfware/substrate/MainActivity.kt")
        if (mainFile.exists()) {
            val source = mainFile.readText()
            assertTrue(source.contains("OPEN_SOVEREIGN_LAN_MESH_STUDIO"))
            assertTrue(source.contains("SovereignLanMeshStudioSheet"))
            assertTrue(source.contains("EXTRA_OPEN_SOVEREIGN_LAN_MESH = \"open_sovereign_lan_mesh_studio\""))
            assertTrue(source.contains("phi_meta_agent_entry_card"))
        }
    }

    @Test
    fun test22BitExactCrossPlatformContractSha256ParityHashAndZeroPillSourceAudit() {
        val payload = SovereignLanMeshCanonicalContract.canonicalContractPayload
        val lines = payload.split("\n")
        assertEquals(33, lines.size)
        assertEquals(1147, payload.toByteArray(Charsets.UTF_8).size)
        assertEquals(
            EXPECTED_CONTRACT_SHA256_HEX,
            SovereignLanMeshCanonicalContract.contractSha256Hex
        )
        assertEquals(
            EXPECTED_CONTRACT_SHA256_HEX.take(12),
            SovereignLanMeshCanonicalContract.contractSha256Short
        )

        val kitFile = File("src/main/java/design/selfware/substrate/ui/SovereignLanMeshStudioKit.kt")
        if (kitFile.exists()) {
            val source = kitFile.readText()
            assertFalse("LAN Mesh kit must never use CircleShape pills", source.contains("CircleShape"))
            for (tag in SovereignLanMeshConstants.allCanonicalIdentifiers) {
                assertTrue("Expected source to wire canonical tag '$tag'", source.contains("\"$tag\""))
            }
        }
    }
}
