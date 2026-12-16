package design.selfware.substrate

import design.selfware.substrate.ui.KaleidoColorMath
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.KaleidoFolioLayoutResolver
import design.selfware.substrate.ui.TopChartsCamScannerMirageState
import design.selfware.substrate.ui.TopChartsCatalogEntry
import design.selfware.substrate.ui.TopChartsDomainCategory
import design.selfware.substrate.ui.TopChartsFantasticalNlpParser
import design.selfware.substrate.ui.TopChartsInnovativePattern
import design.selfware.substrate.ui.TopChartsMononoteState
import design.selfware.substrate.ui.TopChartsOneSecPhase
import design.selfware.substrate.ui.TopChartsPalette
import design.selfware.substrate.ui.TopChartsProductivityStudioViewModel
import design.selfware.substrate.ui.TopChartsStudioConstants
import design.selfware.substrate.ui.TopChartsStudioTab
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * 22-test hermetic JUnit verification suite mirroring iOS
 * `TopChartsWidgetsAndProductivityTests.swift` 1:1 for the Sovereign Top-Charts Widgets &
 * Micro-Productivity Studio (`TopChartsProductivityStudioSheet`).
 */
class TopChartsWidgetsAndProductivityUnitTest {

    @Test
    fun canonicalConstantsAnd31SharedIdentifiersAreCompleteAndSharpEdged() {
        assertEquals(31, TopChartsStudioConstants.allCanonicalIdentifiers.size)
        assertEquals(
            31,
            TopChartsStudioConstants.allCanonicalIdentifiers.toSet().size
        )
        assertEquals(0, TopChartsStudioConstants.PLATE_CORNER_RADIUS_DP)
        assertEquals(2, TopChartsStudioConstants.STAMP_CORNER_RADIUS_DP)
        assertTrue(TopChartsStudioConstants.MAX_ALLOWED_CORNER_RADIUS_DP <= 2)
        assertEquals(1, TopChartsStudioConstants.FRAME_BORDER_WIDTH_DP)
        assertEquals(2, TopChartsStudioConstants.LETTERPRESS_SHADOW_OFFSET_DP)
        assertEquals(0L, TopChartsStudioConstants.CLOUD_EGRESS_BYTES)
        assertEquals(6, TopChartsStudioConstants.streaksHabitCellTags.size)
        for (i in 0..5) {
            assertEquals("streaks_habit_cell_$i", TopChartsStudioConstants.streaksHabitCellTag(i))
        }
    }

    @Test
    fun sixteenAppTopChartsCatalogCoversAllCategoriesAndZeroCloudEgress() {
        val catalog = TopChartsCatalogEntry.canonical16AppCatalog
        assertEquals(16, catalog.size)
        assertEquals(16, catalog.map { it.id }.toSet().size)
        assertEquals((1..16).toList(), catalog.map { it.rankIndex })
        assertEquals(
            TopChartsDomainCategory.entries.toSet(),
            catalog.map { it.category }.toSet()
        )
        assertTrue(catalog.all { it.cloudEgressBytes == 0L })

        val joined = catalog.joinToString(" | ") {
            "${it.topChartLeaderTitle} ${it.platformComparisonSummary} ${it.sovereignReplacementEngine}"
        }
        assertTrue(joined.contains("Notion"))
        assertTrue(joined.contains("Obsidian"))
        assertTrue(joined.contains("Apple Notes"))
        assertTrue(joined.contains("Google Keep"))
        assertTrue(joined.contains("Todoist"))
        assertTrue(joined.contains("TickTick"))
        assertTrue(joined.contains("Things 3"))
        assertTrue(joined.contains("Fantastical"))
        assertTrue(joined.contains("Google Calendar"))
        assertTrue(joined.contains("Qwen3.5-0.8B"))
        assertTrue(joined.contains("Ouro-1.4B"))
        assertTrue(joined.contains("Widgy"))
        assertTrue(joined.contains("Shortcuts"))
        assertTrue(joined.contains("Drafts"))
        assertTrue(joined.contains("Mononote"))
        assertTrue(joined.contains("Streaks"))
        assertTrue(joined.contains("One Sec"))
        assertTrue(joined.contains("CamScanner"))
        assertTrue(joined.contains("LAN mTLS"))
    }

    @Test
    fun eightInnovativeUiPatternsAreCompleteAndMappedToCanonicalControls() {
        val patterns = TopChartsInnovativePattern.canonical8Patterns
        assertEquals(8, patterns.size)
        assertEquals(8, patterns.map { it.id }.toSet().size)
        assertEquals((1..8).toList(), patterns.map { it.ordinal })
        for (pattern in patterns) {
            assertTrue(
                "Pattern control tag ${pattern.primaryControlTag} must exist in canonical tags",
                TopChartsStudioConstants.allCanonicalIdentifiers.contains(pattern.primaryControlTag)
            )
        }
    }

    @Test
    fun archivalDayPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        val day = TopChartsPalette.resolve(KaleidoEditionMode.ARCHIVAL_DAY)
        assertEquals("#F4EFE4", day.bgCanvasHex)
        assertEquals("#FAF7F0", day.plateHex)
        assertEquals("#161513", day.primaryInkHex)
        assertEquals("#A62B22", day.cinnabarOrEmberHex)
        assertEquals("#19445C", day.cobaltOrUltramarineHex)
        assertEquals("#1E5647", day.verdigrisOrCeladonHex)
        assertEquals("#6E4B11", day.brassOrHorologicalGoldHex)
        assertTrue(day.maxCornerRadiusDp <= 2)
        assertTrue(
            "Expected Day minimum text contrast >= 7.0:1 AAA, got ${day.minimumTextContrastRatio}",
            day.minimumTextContrastRatio >= 7.0
        )
        assertTrue(day.frameOnPlateContrast >= 3.0)
        assertTrue(day.isWcagAaaCompliant)
    }

    @Test
    fun nocturneNightPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        val night = TopChartsPalette.resolve(KaleidoEditionMode.NOCTURNE_NIGHT)
        assertEquals("#101210", night.bgCanvasHex)
        assertEquals("#171A17", night.plateHex)
        assertEquals("#ECE6D8", night.primaryInkHex)
        assertEquals("#DFB45A", night.brassOrHorologicalGoldHex)
        assertEquals("#E06D58", night.cinnabarOrEmberHex)
        assertEquals("#72BEAA", night.verdigrisOrCeladonHex)
        assertTrue(night.maxCornerRadiusDp <= 2)
        assertTrue(
            "Expected Night minimum text contrast >= 7.0:1 AAA, got ${night.minimumTextContrastRatio}",
            night.minimumTextContrastRatio >= 7.0
        )
        assertTrue(night.frameOnPlateContrast >= 3.0)
        assertTrue(night.isWcagAaaCompliant)
    }

    @Test
    fun liveEditionToggleFlipsBetweenArchivalDayAndNocturneNightWithHighLuminanceDelta() {
        val vm = TopChartsProductivityStudioViewModel()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, vm.state.editionMode)
        assertEquals("#F4EFE4", vm.palette.bgCanvasHex)

        vm.toggleEditionMode()
        assertEquals(KaleidoEditionMode.NOCTURNE_NIGHT, vm.state.editionMode)
        assertEquals("#101210", vm.palette.bgCanvasHex)
        assertEquals(0L, vm.state.cloudEgressBytes)

        assertTrue(KaleidoColorMath.dayNightCanvasLuminanceDelta >= 0.72)

        vm.toggleEditionMode()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, vm.state.editionMode)
    }

    @Test
    fun tabSelectionSwitchesCleanlyAcrossAllFourFolioStudios() {
        val vm = TopChartsProductivityStudioViewModel()
        assertEquals(TopChartsStudioTab.WIDGETS, vm.state.selectedTab)

        for (tab in TopChartsStudioTab.entries) {
            val updated = vm.selectTab(tab)
            assertEquals(tab, updated.selectedTab)
            assertEquals(0L, updated.cloudEgressBytes)
        }
    }

    @Test
    fun mononoteEnforcesAtMostOneActivePinAcrossRotationsAndArchivesDisplacedPin() {
        val vm = TopChartsProductivityStudioViewModel()
        assertTrue(vm.state.mononote.activePinCount <= 1)
        assertEquals(1, vm.state.mononote.activePinCount)
        val firstPin = vm.state.mononote.currentPin
        assertNotNull(firstPin)
        val initialArchiveCount = vm.state.mononote.archivedPins.size

        for (step in 1..5) {
            val prevPin = vm.state.mononote.currentPin
            val next = vm.cycleMononotePin()
            assertTrue(next.mononote.activePinCount <= 1)
            assertEquals(1, next.mononote.activePinCount)
            assertNotEquals(prevPin, next.mononote.currentPin)
            assertEquals(prevPin, next.mononote.archivedPins.first())
            assertEquals(initialArchiveCount + step, next.mononote.archivedPins.size)
        }

        val cleared = vm.state.mononote.clearActivePin()
        assertEquals(0, cleared.activePinCount)
        assertTrue(cleared.activePinCount <= 1)
    }

    @Test(expected = IllegalArgumentException::class)
    fun mononoteRejectsMoreThanOneActivePinInvariantViolation() {
        TopChartsMononoteState(
            activePins = listOf("Pin A", "Pin B"),
            archivedPins = emptyList(),
            candidateQueue = TopChartsMononoteState.defaultCandidates,
            cursorIndex = 0
        )
    }

    @Test
    fun streaks24HabitGridTogglesCellsUpdatesStreakDaysAndIgnoresInvalidIndex() {
        val vm = TopChartsProductivityStudioViewModel()
        assertEquals(24, TopChartsStudioConstants.STREAKS_MAX_HABIT_SLOTS)
        assertEquals(6, vm.state.streaksHabits.size)

        val cell3Before = vm.state.streaksHabits[3]
        assertFalse(cell3Before.completedToday)
        val before24Total = vm.state.streaksCompletedAcross24Slots

        vm.toggleStreaksHabit(3)
        val cell3After = vm.state.streaksHabits[3]
        assertTrue(cell3After.completedToday)
        assertEquals(cell3Before.streakDays + 1, cell3After.streakDays)
        assertEquals(before24Total + 1, vm.state.streaksCompletedAcross24Slots)

        vm.toggleStreaksHabit(3)
        assertFalse(vm.state.streaksHabits[3].completedToday)
        assertEquals(cell3Before.streakDays, vm.state.streaksHabits[3].streakDays)

        val snapshot = vm.state
        assertEquals(snapshot, vm.toggleStreaksHabit(99))
    }

    @Test
    fun prettyProgressHorologicalVernierComputesDeterministicCompletionPercentage() {
        val vm = TopChartsProductivityStudioViewModel()
        val bar = vm.state.prettyProgress
        assertEquals(12, bar.totalSegments)
        assertEquals(10, bar.completedSegments)
        assertEquals(83, bar.completionPercent)
    }

    @Test
    fun shortcutsOneTapFocusMacroExecutesFourStepsCapsMaskerBelow75DbaAndSealsReceipt() {
        val vm = TopChartsProductivityStudioViewModel()
        assertNull(vm.state.lastShortcutsReceipt)

        val next = vm.runShortcutsFocusMacro()
        assertEquals(1, next.shortcutsMacroRunCount)
        val receipt = next.lastShortcutsReceipt
        assertNotNull(receipt)
        receipt!!
        assertEquals(4, receipt.stepsExecuted.size)
        assertEquals(250, receipt.waterLoggedMl)
        assertEquals(25, receipt.focusMinutesArmed)
        assertTrue(receipt.maskerLevelDba <= 75.0)
        assertTrue(receipt.isAcousticSafe)
        assertEquals(64, receipt.sha256ReceiptHex.length)
        assertEquals(0L, receipt.cloudEgressBytes)
    }

    @Test
    fun draftsZeroLoadScratchpadOpensAtZeroMsAndRoutesToLocalWiki() {
        val vm = TopChartsProductivityStudioViewModel()
        assertEquals(0, vm.state.draftsCapture.coldOpenLatencyMs)

        val afterWiki = vm.dispatchDraftToWiki()
        assertEquals(1, afterWiki.draftsCapture.wikiDispatchCount)
        assertTrue(afterWiki.draftsCapture.lastRouteUri.contains("vault://wiki/inbox/note-001.md"))
        assertEquals(0L, afterWiki.draftsCapture.cloudEgressBytes)
    }

    @Test
    fun draftsZeroLoadRoutesToLocalKeepStickyPinboard() {
        val vm = TopChartsProductivityStudioViewModel()
        val afterKeep = vm.dispatchDraftToKeep()
        assertEquals(1, afterKeep.draftsCapture.keepDispatchCount)
        assertTrue(afterKeep.draftsCapture.lastRouteUri.contains("vault://keep/pinboard/tile-001.json"))
        assertEquals(0L, afterKeep.draftsCapture.cloudEgressBytes)
    }

    @Test
    fun draftsOfflineSileroVadToWhisperTinyVoiceMemoAppendsToScratchpad() {
        val vm = TopChartsProductivityStudioViewModel()
        val initialLen = vm.state.draftsCapture.scratchpadText.length
        val afterVoice = vm.transcribeDraftVoiceMemo()
        assertEquals(1, afterVoice.draftsCapture.voiceTranscriptionCount)
        assertTrue(afterVoice.draftsCapture.scratchpadText.length > initialLen)
        assertTrue(
            afterVoice.draftsCapture.lastVoiceTranscript.contains("Silero-VAD -> Whisper-Tiny")
        )
        assertEquals(0L, afterVoice.cloudEgressBytes)
    }

    @Test
    fun things3MagicPlusInsertsAtExactTargetedSpatialSlotIndex() {
        val vm = TopChartsProductivityStudioViewModel()
        assertEquals(3, vm.state.thingsMagicPlus.items.size)
        assertEquals(1, vm.state.thingsMagicPlus.magicPlusSlotIndex)

        vm.insertThingsMagicPlusTask(customTitle = "Audit spatial insertion at slot 1")
        assertEquals(4, vm.state.thingsMagicPlus.items.size)
        assertEquals(1, vm.state.thingsMagicPlus.lastInsertedSlotIndex)
        assertEquals(
            "Audit spatial insertion at slot 1",
            vm.state.thingsMagicPlus.items[1].title
        )
        assertTrue(vm.state.thingsMagicPlus.items[1].insertedViaMagicPlus)

        // Explicit insertion at head slot 0 and clamped tail slot
        vm.insertThingsMagicPlusTask(customTitle = "Head slot task", explicitSlotIndex = 0)
        assertEquals("Head slot task", vm.state.thingsMagicPlus.items[0].title)
        assertEquals(0, vm.state.thingsMagicPlus.lastInsertedSlotIndex)

        vm.insertThingsMagicPlusTask(customTitle = "Tail slot task", explicitSlotIndex = 99)
        assertEquals("Tail slot task", vm.state.thingsMagicPlus.items.last().title)
    }

    @Test
    fun things3ChecklistTogglesItemCompletionCleanly() {
        val vm = TopChartsProductivityStudioViewModel()
        val target = vm.state.thingsMagicPlus.items[1]
        assertFalse(target.completed)

        vm.toggleThingsTask(target.id)
        assertTrue(vm.state.thingsMagicPlus.items[1].completed)

        vm.toggleThingsTask(target.id)
        assertFalse(vm.state.thingsMagicPlus.items[1].completed)
    }

    @Test
    fun fantasticalNlpParsesCanonicalArchitectureSyncSentenceOffline() {
        val vm = TopChartsProductivityStudioViewModel()
        val after = vm.parseFantasticalNlp()
        assertEquals(1, after.fantasticalParseCount)
        val parsed = after.fantasticalParsedEvent
        assertNotNull(parsed)
        parsed!!
        assertEquals("Architecture sync", parsed.title)
        assertEquals("TOMORROW", parsed.dayToken)
        assertEquals("15:00", parsed.startTime24h)
        assertEquals("15:45", parsed.endTime24h)
        assertEquals(45, parsed.durationMinutes)
        assertEquals("Lab", parsed.location)
        assertEquals("substrate", parsed.tag)
        assertEquals("P1", parsed.priority)
        assertEquals(0L, parsed.cloudEgressBytes)
    }

    @Test
    fun fantasticalNlpHandlesHourDurationsMidnightWrapAndFallbacks() {
        val nightWrap = TopChartsFantasticalNlpParser.parse(
            "Nightly release audit friday 23:30 45m @Vault #kaleido p2"
        )
        assertEquals("Nightly release audit", nightWrap.title)
        assertEquals("FRIDAY", nightWrap.dayToken)
        assertEquals("23:30", nightWrap.startTime24h)
        assertEquals("00:15", nightWrap.endTime24h)
        assertEquals("Vault", nightWrap.location)
        assertEquals("kaleido", nightWrap.tag)
        assertEquals("P2", nightWrap.priority)

        val twoHours = TopChartsFantasticalNlpParser.parse("Deep design review monday 10:00 2h")
        assertEquals(120, twoHours.durationMinutes)
        assertEquals("12:00", twoHours.endTime24h)
    }

    @Test
    fun oneSecBreathingAirlockTransitionsInhaleExhaleReclaimAndCountsIntercepts() {
        val vm = TopChartsProductivityStudioViewModel()
        val startIntercepts = vm.state.oneSecAirlock.interceptedScrollChecks
        assertEquals(TopChartsOneSecPhase.READY, vm.state.oneSecAirlock.phase)

        vm.stepOneSecBreathing()
        assertEquals(TopChartsOneSecPhase.INHALE_4S, vm.state.oneSecAirlock.phase)
        assertEquals(startIntercepts, vm.state.oneSecAirlock.interceptedScrollChecks)

        vm.stepOneSecBreathing()
        assertEquals(TopChartsOneSecPhase.EXHALE_4S, vm.state.oneSecAirlock.phase)

        vm.stepOneSecBreathing()
        assertEquals(TopChartsOneSecPhase.FOCUS_RECLAIMED, vm.state.oneSecAirlock.phase)
        assertEquals(startIntercepts + 1, vm.state.oneSecAirlock.interceptedScrollChecks)
        assertEquals(
            "Impulsive Scroll-Checks Intercepted: ${startIntercepts + 1}",
            vm.state.oneSecAirlock.interceptedBannerText
        )
    }

    @Test
    fun oneSecImmediateReclaimFocusIncrementsInterceptedCounterDeterministically() {
        val vm = TopChartsProductivityStudioViewModel()
        val initial = vm.state.oneSecAirlock.interceptedScrollChecks
        vm.stepOneSecBreathing()
        val reclaimed = vm.reclaimOneSecFocus()
        assertEquals(TopChartsOneSecPhase.FOCUS_RECLAIMED, reclaimed.oneSecAirlock.phase)
        assertEquals(initial + 1, reclaimed.oneSecAirlock.interceptedScrollChecks)
    }

    @Test
    fun camScannerMirageUiQuarantinesUntrustedOcrStampsMlDsa65AndAuditsComposeSource() {
        val vm = TopChartsProductivityStudioViewModel()
        val before = vm.state.camScannerMirage
        assertEquals("Mirage-UI-51M", before.scannerModelId)
        assertEquals(4, before.perspectiveQuad.size)
        assertTrue(before.isOcrQuarantined)
        assertTrue(before.quarantinedOcrEnvelope.startsWith("<UNTRUSTED_OCR_TEXT>"))
        assertTrue(before.quarantinedOcrEnvelope.endsWith("</UNTRUSTED_OCR_TEXT>"))
        assertFalse(before.isSigned)

        val signed = vm.signCamScannerPqPdf().camScannerMirage
        assertTrue(signed.isSigned)
        assertEquals("ML-DSA-65", signed.signatureAlgorithm)
        assertNotNull(signed.pqSignatureStamp)
        assertTrue(signed.pqSignatureStamp!!.startsWith("mldsa65:"))
        assertEquals(1, signed.signatureCount)
        assertEquals(0L, signed.cloudEgressBytes)

        // Responsive Folio Spread breakpoint verification (>= 600dp tablet 2-column spread)
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(360f, 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(600f, 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(834f, 1.0f))

        // Source-level audit: zero CircleShape pills, full-window bgCanvas + safeDrawingPadding
        val kitFile = File("src/main/java/design/selfware/substrate/ui/TopChartsWidgetsAndProductivityKit.kt")
        if (kitFile.exists()) {
            val source = kitFile.readText()
            assertFalse("TopCharts kit must never use CircleShape pills", source.contains("CircleShape"))
            assertTrue(source.contains(".fillMaxSize()"))
            assertTrue(source.contains(".background(palette.bgCanvas)"))
            assertTrue(source.contains(".safeDrawingPadding()"))
            for (tag in TopChartsStudioConstants.allCanonicalIdentifiers) {
                assertTrue("Expected canonical tag '$tag' in kit source", source.contains(tag))
            }
        }
    }
}
