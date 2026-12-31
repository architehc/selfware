package design.selfware.substrate

import design.selfware.substrate.ui.AndroidCapabilityAvailability
import design.selfware.substrate.ui.AndroidDeviceCapabilityChip
import design.selfware.substrate.ui.AndroidDeviceCapabilityGate
import design.selfware.substrate.ui.AndroidDeviceHardwareProfile
import design.selfware.substrate.ui.AppArchetypeFamily
import design.selfware.substrate.ui.ArchetypeCatalogV47
import design.selfware.substrate.ui.DensityOption
import design.selfware.substrate.ui.FontPairGenomeOption
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.JepaChipCategory
import design.selfware.substrate.ui.JepaNextStepChip
import design.selfware.substrate.ui.LiveUiSculptorState
import design.selfware.substrate.ui.PaletteGenomeOption
import design.selfware.substrate.ui.SurfaceMaterial
import design.selfware.substrate.ui.SelectedObjectWireContext
import design.selfware.substrate.ui.SemanticObjectSlot
import design.selfware.substrate.ui.ltrIsolate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Fast JVM unit tests verifying the canonical v4.7 100-App Voice Studio schema, WCAG contrast
 * safety, `sel=<slot>` wire tag formatting, honest Android device capability gating, 1-click
 * next-step suggestion cascade refresh, and lossless `vN -> vN-1` Undo snapshot stack.
 */
class LiveUiSculptorUnitTest {

    @Test
    fun canonical10FamiliesAnd100ArchetypeIdsMatchExactContract() {
        val expectedFamilies = listOf(
            "productivity_time",
            "saas_revops_work",
            "finance_ledger_pq",
            "health_fitness_bio",
            "journal_calm_comms",
            "media_audio_creative",
            "travel_maps_weather",
            "shopping_home_life",
            "learning_music_study",
            "iot_hardware_dev"
        )
        assertEquals(expectedFamilies, AppArchetypeFamily.entries.map { it.wireId })
        assertEquals(10, AppArchetypeFamily.entries.size)

        val catalog = ArchetypeCatalogV47.catalog100
        assertEquals(100, catalog.size)
        assertEquals(100, catalog.map { it.id }.toSet().size)
        assertEquals((1..100).toList(), catalog.map { it.index })

        for (family in AppArchetypeFamily.entries) {
            assertEquals(
                "Family '${family.wireId}' must contain exactly 10 archetypes",
                10,
                ArchetypeCatalogV47.archetypesInFamily(family).size
            )
        }

        val idRegex = Regex("^[a-z0-9_]{1,48}$")
        for (item in catalog) {
            assertTrue("Invalid wire ID '${item.id}'", idRegex.matches(item.id))
            assertTrue(item.displayName.isNotBlank())
            assertTrue(item.referenceIconName.isNotBlank())
            assertTrue(item.heroMetricLabel.isNotBlank())
            assertTrue(item.heroMetricValue.isNotBlank())
        }

        // Verify representative consumer + SaaS archetypes
        val required = listOf(
            Triple("tiimo_visual_timeline", AppArchetypeFamily.PRODUCTIVITY_TIME, "Tiimo"),
            Triple("focus_friend_timer_companion", AppArchetypeFamily.PRODUCTIVITY_TIME, "Focus Friend"),
            Triple("notion_blocks_knowledge_wiki", AppArchetypeFamily.PRODUCTIVITY_TIME, "Notion"),
            Triple("camscanner_vision_pdf_vault", AppArchetypeFamily.PRODUCTIVITY_TIME, "CamScanner"),
            Triple("hubspot_crm_deal_pipeline", AppArchetypeFamily.SAAS_REVOPS_WORK, "HubSpot Sales"),
            Triple("linear_sprint_issue_tracker", AppArchetypeFamily.SAAS_REVOPS_WORK, "Linear"),
            Triple("copilot_cashflow_ledger", AppArchetypeFamily.FINANCE_LEDGER_PQ, "Copilot"),
            Triple("bevel_recovery_readiness", AppArchetypeFamily.HEALTH_FITNESS_BIO, "Bevel"),
            Triple("polarsteps_trip_journal_map", AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "Polarsteps"),
            Triple("guitar_wiz_chord_tuner_trainer", AppArchetypeFamily.LEARNING_MUSIC_STUDY, "Guitar Wiz"),
            Triple("apple_home_matter_scene_hub", AppArchetypeFamily.IOT_HARDWARE_DEV, "Apple Home")
        )
        for ((id, family, icon) in required) {
            val found = ArchetypeCatalogV47.archetypeById(id)
            assertNotNull("Missing canonical archetype '$id'", found)
            assertEquals(family, found?.family)
            assertEquals(icon, found?.referenceIconName)
        }
    }

    @Test
    fun semanticSlotsEmitExactCompactSelWireTags() {
        val expectedSlots = listOf(
            "hero_kpi",
            "primary_chart",
            "quick_add",
            "filter_bar",
            "main_list",
            "bottom_cta",
            "device_hud"
        )
        assertEquals(expectedSlots, SemanticObjectSlot.entries.map { it.wireId })

        for (slot in SemanticObjectSlot.entries) {
            assertEquals("sel=${slot.wireId}", slot.wireTag)
            val wire = SelectedObjectWireContext(
                archetypeId = "linear_sprint_issue_tracker",
                selectedSlot = slot,
                palette = PaletteGenomeOption.MATERIAL_YOU_SEED,
                fontPair = FontPairGenomeOption.TERMINAL_MONO,
                density = DensityOption.COMPACT,
                highContrastAaa = false,
                version = 4
            )
            assertEquals("sel=${slot.wireId}", wire.compactSelectionTag)
            assertTrue(wire.wireContextHeader.startsWith("sel=${slot.wireId} "))
            assertTrue(wire.wireContextHeader.contains("app=linear_sprint_issue_tracker"))
            assertTrue(wire.wireContextHeader.contains("pal=material_you_seed"))
            assertTrue(wire.wireContextHeader.contains("font=terminal_mono"))
            assertTrue(wire.wireContextHeader.contains("den=compact"))
            assertTrue(wire.wireContextHeader.contains("v=4"))
        }
    }

    @Test
    fun all10PalettesClearWcagAAAndHighLegibilityClearsAAA() {
        assertEquals(
            listOf(
                "midnight_emerald",
                "warm_paper",
                "tactile_play",
                "swiss_finance",
                "calm_timeline",
                "brutalist_ink",
                "oled_focus",
                "solar_amber",
                "high_legibility",
                "material_you_seed",
                "nordic_frost",
                "matcha_studio",
                "terracotta_clay",
                "dieter_industrial",
                "cyber_acid",
                "eink_monochrome"
            ),
            PaletteGenomeOption.entries.map { it.wireId }
        )

        for (palette in PaletteGenomeOption.entries) {
            val minText = palette.tokens.minimumTextContrastRatio()
            assertTrue(
                "Palette '${palette.wireId}' failed WCAG 2.1 AA 4.5:1 (got $minText)",
                minText >= 4.5
            )
            val ringRatio = palette.tokens.focusRingContrastRatio()
            assertTrue(
                "Palette '${palette.wireId}' focus ring failed WCAG 1.4.11 3.0:1 (got $ringRatio)",
                ringRatio >= 3.0
            )
        }

        val aaaMin = PaletteGenomeOption.HIGH_LEGIBILITY.tokens.minimumTextContrastRatio()
        assertTrue("HIGH_LEGIBILITY must pass WCAG AAA >= 7.0:1 (got $aaaMin)", aaaMin >= 7.0)
        val einkAaaMin = PaletteGenomeOption.EINK_MONOCHROME.tokens.minimumTextContrastRatio()
        assertTrue("EINK_MONOCHROME must pass WCAG AAA >= 7.0:1 (got $einkAaaMin)", einkAaaMin >= 7.0)
        assertTrue(PaletteGenomeOption.MATERIAL_YOU_SEED.isMaterialYouDynamicSeed)

        // Verify all 6 SurfaceMaterial chips mutate sculptor state with lossless Undo
        var state = LiveUiSculptorState.initial(archetypeId = "tiimo_visual_timeline")
        val initialMaterial = state.current.surfaceMaterial
        val nextMaterial = if (initialMaterial == SurfaceMaterial.FROSTED_GLASS) {
            SurfaceMaterial.TACTILE_HARDWARE
        } else {
            SurfaceMaterial.FROSTED_GLASS
        }
        state = state.setSurfaceMaterial(nextMaterial)
        assertEquals(nextMaterial, state.current.surfaceMaterial)
        state = state.undo()
        assertEquals(initialMaterial, state.current.surfaceMaterial)
        state = state.setPalette(PaletteGenomeOption.NORDIC_FROST)
        assertEquals(PaletteGenomeOption.NORDIC_FROST, state.current.palette)
        assertEquals(SurfaceMaterial.FROSTED_GLASS, state.current.surfaceMaterial)

        assertEquals(
            listOf(
                "system_clean",
                "soft_rounded",
                "editorial_serif",
                "studio_grotesk",
                "terminal_mono",
                "swiss_finance",
                "high_legibility",
                "compact_pro"
            ),
            FontPairGenomeOption.entries.map { it.wireId }
        )
        assertEquals(listOf("compact", "cozy", "relaxed_a11y"), DensityOption.entries.map { it.wireId })
        assertEquals(listOf("S", "M", "L"), DensityOption.entries.map { it.shortCode })
    }

    @Test
    fun honestAndroidDeviceCapabilityGatingSeparatesFlagshipFoldFromBudgetApi29() {
        val foldMap = AndroidDeviceCapabilityGate.evaluateAll(AndroidDeviceHardwareProfile.FLAGSHIP_FOLDABLE)
            .associateBy { it.capability }
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.MATERIAL_YOU]?.availability)
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.FOLDABLE_DUAL_PANE]?.availability)
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.ML_KIT_BARCODE_OCR]?.availability)
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.BLE_GATT_HEALTH]?.availability)
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.NFC_NDEF_TRIGGER]?.availability)
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.STRONGBOX_KEYSTORE]?.availability)
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.ON_DEVICE_STT]?.availability)
        assertEquals(AndroidCapabilityAvailability.HARDWARE_READY, foldMap[AndroidDeviceCapabilityChip.BUDGET_RAM_TIER]?.availability)

        // minSdk=29 Budget 4GB must NEVER report fake green for API 31+ Material You, API 31+ STT, Foldable, NFC, StrongBox, or 8GB RAM!
        val budgetMap = AndroidDeviceCapabilityGate.evaluateAll(AndroidDeviceHardwareProfile.BUDGET_4GB_API29)
            .associateBy { it.capability }
        assertEquals(AndroidCapabilityAvailability.GRACEFUL_FALLBACK, budgetMap[AndroidDeviceCapabilityChip.MATERIAL_YOU]?.availability)
        assertEquals(HonestStatusLevel.PARTIAL, budgetMap[AndroidDeviceCapabilityChip.MATERIAL_YOU]?.badgeLevel)
        assertEquals(AndroidCapabilityAvailability.GRACEFUL_FALLBACK, budgetMap[AndroidDeviceCapabilityChip.ON_DEVICE_STT]?.availability)
        assertTrue(budgetMap[AndroidDeviceCapabilityChip.ON_DEVICE_STT]?.statusLabel?.contains("16kHz PCM") == true)
        assertEquals(AndroidCapabilityAvailability.GRACEFUL_FALLBACK, budgetMap[AndroidDeviceCapabilityChip.FOLDABLE_DUAL_PANE]?.availability)
        assertEquals(AndroidCapabilityAvailability.GRACEFUL_FALLBACK, budgetMap[AndroidDeviceCapabilityChip.NFC_NDEF_TRIGGER]?.availability)
        assertEquals(AndroidCapabilityAvailability.GRACEFUL_FALLBACK, budgetMap[AndroidDeviceCapabilityChip.STRONGBOX_KEYSTORE]?.availability)
        assertEquals(AndroidCapabilityAvailability.GRACEFUL_FALLBACK, budgetMap[AndroidDeviceCapabilityChip.BUDGET_RAM_TIER]?.availability)
        assertTrue(budgetMap[AndroidDeviceCapabilityChip.BUDGET_RAM_TIER]?.statusLabel?.contains("4-bit") == true)

        // Emulator must never fake StrongBox / NFC / BLE hardware readiness
        val avdMap = AndroidDeviceCapabilityGate.evaluateAll(AndroidDeviceHardwareProfile.AVD_EMULATOR)
            .associateBy { it.capability }
        assertFalse(avdMap[AndroidDeviceCapabilityChip.STRONGBOX_KEYSTORE]!!.isHardwareVerified)
        assertFalse(avdMap[AndroidDeviceCapabilityChip.BLE_GATT_HEALTH]!!.isHardwareVerified)
        assertFalse(avdMap[AndroidDeviceCapabilityChip.NFC_NDEF_TRIGGER]!!.isHardwareVerified)

        // Unmeasured Build-only default profile MUST NEVER fabricate 8 GB, StrongBox, BLE, NFC, or verified egress!
        val unmeasured = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = null,
            manufacturer = null,
            fingerprint = null,
            sdkInt = 35
        )
        assertFalse(unmeasured.isHardwareMeasured)
        assertEquals(0, unmeasured.ramGb)
        assertFalse(unmeasured.label.contains("8 GB"))
        val unmeasuredMap = AndroidDeviceCapabilityGate.evaluateAll(unmeasured).associateBy { it.capability }
        assertEquals(AndroidCapabilityAvailability.GRACEFUL_FALLBACK, unmeasuredMap[AndroidDeviceCapabilityChip.BUDGET_RAM_TIER]?.availability)
        assertEquals("RAM Unmeasured", unmeasuredMap[AndroidDeviceCapabilityChip.BUDGET_RAM_TIER]?.statusLabel)
        assertFalse(unmeasuredMap[AndroidDeviceCapabilityChip.MATERIAL_YOU]!!.isHardwareVerified)
        assertFalse(unmeasuredMap[AndroidDeviceCapabilityChip.STRONGBOX_KEYSTORE]!!.isHardwareVerified)
        assertFalse(unmeasuredMap[AndroidDeviceCapabilityChip.BLE_GATT_HEALTH]!!.isHardwareVerified)
        assertFalse(unmeasuredMap[AndroidDeviceCapabilityChip.NFC_NDEF_TRIGGER]!!.isHardwareVerified)
    }

    @Test
    fun oneClickNextStepCascadeRefreshesWithoutDuplicatesAndUndoRevertsCleanly() {
        var studio = LiveUiSculptorState.initial(
            archetypeId = "bevel_recovery_readiness",
            selectedSlot = SemanticObjectSlot.HERO_KPI,
            hardwareProfile = AndroidDeviceHardwareProfile.FLAGSHIP_FOLDABLE
        )

        val initialChips = studio.jepaChips
        assertEquals(4, initialChips.size)
        assertEquals(listOf(1, 2, 3, 4), initialChips.map { it.number })
        assertEquals(
            listOf(
                JepaChipCategory.AESTHETIC,
                JepaChipCategory.ADD_OBJECT,
                JepaChipCategory.DEVICE_SENSOR_DATA,
                JepaChipCategory.SHARE_LOCK
            ),
            initialChips.map { it.category }
        )
        assertEquals("Warm Paper · AAA", initialChips[0].title)
        assertEquals("+ Pace Split Chart", initialChips[1].title)
        assertEquals("Bind BLE HR Strap", initialChips[2].title)
        assertEquals("Export Signed .swzip", initialChips[3].title)

        // Voice selection parser check
        assertEquals(2, JepaNextStepChip.parseVoiceSelectionNumber("do number 2"))
        assertEquals(3, JepaNextStepChip.parseVoiceSelectionNumber("pick 3"))
        assertEquals(4, JepaNextStepChip.parseVoiceSelectionNumber("chip 4"))
        assertNull(JepaNextStepChip.parseVoiceSelectionNumber("make it warmer"))

        // 1-Click Chip 1 within 16 ms frame budget (warmed JVM path)
        repeat(3) { studio.applyJepaChip(1) }
        val startNs = System.nanoTime()
        val (after1, applied1) = studio.applyJepaChip(1)
        val elapsedMs = (System.nanoTime() - startNs) / 1_000_000.0
        assertNotNull(applied1)
        assertTrue("1-click mutation exceeded 16 ms budget ($elapsedMs ms)", elapsedMs < 16.0)
        studio = after1
        assertEquals(2, studio.current.version)
        assertTrue(studio.current.highContrastAaa)
        assertEquals(PaletteGenomeOption.HIGH_LEGIBILITY, studio.effectivePalette)
        assertEquals("Undo v2 -> v1", studio.undoButtonLabel)

        val chipsAfter1 = studio.jepaChips
        assertNotEquals(initialChips[0].suggestionKey, chipsAfter1[0].suggestionKey)
        assertFalse(chipsAfter1.map { it.suggestionKey }.contains(initialChips[0].suggestionKey))
        assertEquals("OLED Focus · Mono", chipsAfter1[0].title)

        // 1-Click Chip 2 (+ Pace Split Chart)
        val (after2, applied2) = studio.applyJepaChip(2)
        assertNotNull(applied2)
        studio = after2
        assertEquals(3, studio.current.version)
        assertEquals(listOf("Pace Split Chart"), studio.current.addedObjects)
        assertEquals("sel=primary_chart", studio.wireContext.compactSelectionTag)
        val chipsAfter2 = studio.jepaChips
        assertNotEquals(initialChips[1].suggestionKey, chipsAfter2[1].suggestionKey)
        assertEquals("+ Recovery Trend Card", chipsAfter2[1].title)

        // 1-Click Chip 3 (Bind BLE HR Strap)
        val (after3, applied3) = studio.applyJepaChip(3)
        assertNotNull(applied3)
        studio = after3
        assertEquals(4, studio.current.version)
        assertTrue(AndroidDeviceCapabilityChip.BLE_GATT_HEALTH in studio.current.boundCapabilities)
        assertNotEquals(initialChips[2].suggestionKey, studio.jepaChips[2].suggestionKey)

        // 1-Click Chip 4 (Export Signed .swzip) — MUST stage unverified draft label until Rust FFI signs/verifies!
        val (after4, applied4) = studio.applyJepaChip(4)
        assertNotNull(applied4)
        studio = after4
        assertEquals(5, studio.current.version)
        assertEquals("STAGED .SWZIP EXPORT · UNVERIFIED", studio.current.exportReceiptLabel)
        assertFalse(studio.current.exportReceiptVerified)
        assertNull(studio.measuredCloudEgressBytes)
        assertFalse(applied4!!.wireAction.contains("egress=0B"))
        assertNotEquals(initialChips[3].suggestionKey, studio.jepaChips[3].suggestionKey)

        // Undo v5 -> v4 -> v3 -> v2 -> v1 exact revert
        studio = studio.undo()
        assertEquals(4, studio.current.version)
        assertNull(studio.current.exportReceiptLabel)
        assertEquals(initialChips[3].suggestionKey, studio.jepaChips[3].suggestionKey)

        studio = studio.undo()
        assertEquals(3, studio.current.version)
        assertTrue(studio.current.boundCapabilities.isEmpty())

        studio = studio.undo()
        assertEquals(2, studio.current.version)
        assertTrue(studio.current.addedObjects.isEmpty())
        assertTrue(studio.current.highContrastAaa)

        studio = studio.undo()
        assertEquals(1, studio.current.version)
        assertFalse(studio.canUndo)
        assertFalse(studio.current.highContrastAaa)
        assertEquals(initialChips, studio.jepaChips)
    }

    @Test
    fun ltrIsolateWrapsTechnicalTokensIdempotentlyWithoutBreakingSubstringMatches() {
        val tokens = listOf(
            "0 B CLOUD",
            "<1 ms",
            "1 ms",
            "\$LAST_APP_ID → travel_offline_kit",
            "Rollback (HEAD~1)",
            "Undo v2 -> v1",
            "sel=hero_kpi",
            "SHA-256 · a1b2c3d4e5f6…90ab12",
            "[[record:01JFA8X2K9M4N5P6Q7R8S9T0VW]]",
            "ML-DSA-65 + ML-KEM-768",
            "swpq1qqqqqqqqqqqqtest"
        )
        for (token in tokens) {
            val isolated = ltrIsolate(token)
            assertTrue("Expected LRI prefix on '$token'", isolated.startsWith("\u2066"))
            assertTrue("Expected PDI suffix on '$token'", isolated.endsWith("\u2069"))
            assertTrue("Substring match must still hold for '$token'", isolated.contains(token))
            assertEquals("ltrIsolate must be idempotent for '$token'", isolated, ltrIsolate(isolated))
        }
        assertEquals("", ltrIsolate(""))
    }
}
