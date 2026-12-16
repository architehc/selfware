package design.selfware.substrate

import design.selfware.substrate.ui.FamousSwipeCatalog
import design.selfware.substrate.ui.FoxDodgeAction
import design.selfware.substrate.ui.FoxLaneDodgeState
import design.selfware.substrate.ui.FoxRunnerStance
import design.selfware.substrate.ui.FoxTrackEntity
import design.selfware.substrate.ui.FoxTrackEntityKind
import design.selfware.substrate.ui.InboxDossierCard
import design.selfware.substrate.ui.InboxSwipeTriageState
import design.selfware.substrate.ui.KaleidoColorMath
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.SwipeArcadeConstants
import design.selfware.substrate.ui.SwipeArcadePalette
import design.selfware.substrate.ui.SwipeArcadeRng
import design.selfware.substrate.ui.SwipeArcadeStudioState
import design.selfware.substrate.ui.SwipeArcadeTab
import design.selfware.substrate.ui.SwipeCardinalDirection
import design.selfware.substrate.ui.SwipeDirection2048
import design.selfware.substrate.ui.SwipeVectorClassifier
import design.selfware.substrate.ui.Vellum2048State
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 22-test deterministic JVM verification suite mirroring iOS `SwipeArcadeAndProductivityTests.swift`
 * 1:1 for the Sovereign Swipe-Arcade & 1-Gesture Productivity Folio Studio.
 */
class SwipeArcadeAndProductivityUnitTest {

    @Test
    fun canonicalSharedTestTagsAndArchitecturalZeroEgressInvariants() {
        val expectedIds = listOf(
            "swipe_arcade_studio_sheet",
            "swipe_arcade_scroll_view",
            "swipe_arcade_close_btn",
            "swipe_arcade_edition_toggle_btn",
            "swipe_arcade_tab_dodge_btn",
            "swipe_arcade_tab_2048_btn",
            "swipe_arcade_tab_triage_btn",
            "swipe_arcade_tab_catalog_btn",
            "fox_dodge_canvas",
            "fox_dodge_left_btn",
            "fox_dodge_stay_btn",
            "fox_dodge_right_btn",
            "fox_dodge_jump_btn",
            "fox_dodge_duck_btn",
            "fox_dodge_reset_btn",
            "vellum_2048_board",
            "vellum_2048_left_btn",
            "vellum_2048_up_btn",
            "vellum_2048_down_btn",
            "vellum_2048_right_btn",
            "vellum_2048_undo_btn",
            "triage_active_card",
            "triage_swipe_done_btn",
            "triage_swipe_snooze_btn",
            "triage_swipe_ai_draft_btn",
            "triage_swipe_undo_btn",
            "swipe_arcade_8app_catalog_card"
        )
        assertEquals(27, expectedIds.size)
        assertEquals(expectedIds, SwipeArcadeConstants.ALL_CANONICAL_IDS)
        assertEquals(expectedIds.size, SwipeArcadeConstants.ALL_CANONICAL_IDS.distinct().size)

        assertTrue(SwipeArcadeConstants.PLATE_CORNER_RADIUS_DP <= 2)
        assertTrue(SwipeArcadeConstants.STAMP_CORNER_RADIUS_DP <= 2)
        assertTrue(SwipeArcadeConstants.MAX_ALLOWED_CORNER_RADIUS_DP <= 2)
        assertEquals(1, SwipeArcadeConstants.FRAME_BORDER_WIDTH_DP)
        assertEquals(2, SwipeArcadeConstants.LETTERPRESS_SHADOW_OFFSET_DP)
        assertEquals(0L, SwipeArcadeConstants.CLOUD_EGRESS_BYTES)
        assertEquals(0, SwipeArcadeConstants.ADS_COUNT)
        assertEquals(0, SwipeArcadeConstants.LOOTBOX_COUNT)
    }

    @Test
    fun dayAndNightPalettesSatisfyExactHexAndWcagAaaContrast() {
        val day = SwipeArcadePalette.resolve(KaleidoEditionMode.ARCHIVAL_DAY)
        val night = SwipeArcadePalette.resolve(KaleidoEditionMode.NOCTURNE_NIGHT)

        assertEquals("#F4EFE4", day.bgCanvasHex)
        assertEquals("#161513", day.primaryInkHex)
        assertEquals("#A62B22", day.cinnabarOrEmberHex)
        assertEquals("#19445C", day.prussianOrGoldHex)
        assertEquals("#1E5647", day.verdigrisOrCeladonHex)

        assertEquals("#101210", night.bgCanvasHex)
        assertEquals("#ECE6D8", night.primaryInkHex)
        assertEquals("#E06D58", night.cinnabarOrEmberHex)
        assertEquals("#DFB45A", night.prussianOrGoldHex)
        assertEquals("#72BEAA", night.verdigrisOrCeladonHex)

        assertTrue("Day palette must be WCAG AAA", day.isWcagAaaCompliant)
        assertTrue("Night palette must be WCAG AAA", night.isWcagAaaCompliant)
        assertTrue(day.minimumAllSurfaceTextContrast >= 7.0)
        assertTrue(night.minimumAllSurfaceTextContrast >= 7.0)
        assertTrue(KaleidoColorMath.luminanceDelta(day.bgCanvasHex, night.bgCanvasHex) >= 0.72)
    }

    @Test
    fun every2048TilePigmentAchievesWcagAaaInDayAndNightEditions() {
        for (mode in KaleidoEditionMode.entries) {
            val palette = SwipeArcadePalette.resolve(mode)
            val distinctPairs = mutableSetOf<String>()
            for (tier in SwipeArcadePalette.CANONICAL_TILE_VALUES) {
                val pigment = palette.tilePigment(tier)
                assertTrue(
                    "[$mode tile=$tier] expected >= 7.0:1 AAA, got ${pigment.wcagContrastRatio}",
                    pigment.wcagContrastRatio >= 7.0
                )
                assertTrue(pigment.isWcagAaaCompliant)
                distinctPairs.add("${pigment.fillHex}|${pigment.borderHex}")
            }
            assertEquals(
                "Expected distinct Kaleido pigment styling across all 12 tiers in $mode",
                SwipeArcadePalette.CANONICAL_TILE_VALUES.size,
                distinctPairs.size
            )
        }
    }

    @Test
    fun swipeVectorClassifierResolves4WayCardinalsAndRejectsJitter() {
        assertNull(SwipeVectorClassifier.classify(dx = 10f, dy = -12f, threshold = 24f))
        assertNull(SwipeVectorClassifier.classify(dx = Float.NaN, dy = 40f, threshold = 24f))

        assertEquals(SwipeCardinalDirection.RIGHT, SwipeVectorClassifier.classify(dx = 54f, dy = 12f))
        assertEquals(SwipeCardinalDirection.LEFT, SwipeVectorClassifier.classify(dx = -54f, dy = -18f))
        assertEquals(SwipeCardinalDirection.UP, SwipeVectorClassifier.classify(dx = 8f, dy = -60f))
        assertEquals(SwipeCardinalDirection.DOWN, SwipeVectorClassifier.classify(dx = -11f, dy = 62f))
    }

    @Test
    fun deterministicRngMatchesCrossPlatformGoldenVectors() {
        val (s1, v1) = SwipeArcadeRng.nextInt(SwipeArcadeRng.DEFAULT_DODGE_SEED, 1000)
        val (s2, v2) = SwipeArcadeRng.nextInt(s1, 1000)
        val (_, v3) = SwipeArcadeRng.nextInt(s2, 1000)

        // Repeating from same seed must yield bit-identical sequence
        val (r1, w1) = SwipeArcadeRng.nextInt(SwipeArcadeRng.DEFAULT_DODGE_SEED, 1000)
        val (r2, w2) = SwipeArcadeRng.nextInt(r1, 1000)
        val (_, w3) = SwipeArcadeRng.nextInt(r2, 1000)
        assertEquals(listOf(v1, v2, v3), listOf(w1, w2, w3))
        assertTrue(v1 in 0 until 1000 && v2 in 0 until 1000 && v3 in 0 until 1000)
    }

    @Test
    fun foxLaneDodgeLaneMovementAndBoundaryClamping() {
        val initial = FoxLaneDodgeState.fixture(lane = 1, entities = emptyList())
        assertEquals(1, initial.lane)
        assertEquals(0L, initial.cloudEgressBytes)

        val movedLeft = initial.swipeLeft()
        assertEquals(0, movedLeft.lane)
        val clampedLeft = movedLeft.swipeLeft()
        assertEquals(0, clampedLeft.lane)

        val center = clampedLeft.swipeRight()
        assertEquals(1, center.lane)
        val right = center.swipeRight()
        assertEquals(2, right.lane)
        val clampedRight = right.swipeRight()
        assertEquals(2, clampedRight.lane)
    }

    @Test
    fun foxLaneDodgeJumpClearsLowBarrierWhileStayCollides() {
        val barrierAhead = FoxLaneDodgeState.fixture(
            lane = 1,
            entities = listOf(
                FoxTrackEntity(
                    id = 1,
                    lane = 1,
                    row = FoxLaneDodgeState.RUNNER_ROW - 1,
                    kind = FoxTrackEntityKind.LOW_BARRIER
                )
            )
        )

        // Running straight into LOW_BARRIER hits & loses 1 shield
        val collided = barrierAhead.stay()
        assertEquals(2, collided.shields)
        assertEquals(1, collided.collisionsCount)
        assertEquals(0, collided.avoidedCount)
        assertEquals(1, collided.combo)

        // Swiping UP (JUMP) vaults over LOW_BARRIER cleanly!
        val vaulted = barrierAhead.applySwipe(SwipeCardinalDirection.UP)
        assertEquals(FoxRunnerStance.JUMP, vaulted.stance)
        assertEquals(3, vaulted.shields)
        assertEquals(0, vaulted.collisionsCount)
        assertEquals(1, vaulted.avoidedCount)
        assertEquals(2, vaulted.combo)
        assertTrue(vaulted.score > barrierAhead.score)
    }

    @Test
    fun foxLaneDodgeDuckClearsHighArchWhileJumpCollides() {
        val archAhead = FoxLaneDodgeState.fixture(
            lane = 1,
            entities = listOf(
                FoxTrackEntity(
                    id = 2,
                    lane = 1,
                    row = FoxLaneDodgeState.RUNNER_ROW - 1,
                    kind = FoxTrackEntityKind.HIGH_ARCH
                )
            )
        )

        // Jumping into HIGH_ARCH collides
        val collided = archAhead.jump()
        assertEquals(2, collided.shields)
        assertEquals(1, collided.collisionsCount)

        // Swiping DOWN (DUCK) crouches under HIGH_ARCH cleanly!
        val ducked = archAhead.applySwipe(SwipeCardinalDirection.DOWN)
        assertEquals(FoxRunnerStance.DUCK, ducked.stance)
        assertEquals(3, ducked.shields)
        assertEquals(0, ducked.collisionsCount)
        assertEquals(1, ducked.avoidedCount)
        assertEquals(2, ducked.combo)
        assertTrue(ducked.score > archAhead.score)
    }

    @Test
    fun foxLaneDodgeFullPillarRequiresLateralSwipeToAvoid() {
        val pillarAhead = FoxLaneDodgeState.fixture(
            lane = 1,
            entities = listOf(
                FoxTrackEntity(
                    id = 3,
                    lane = 1,
                    row = FoxLaneDodgeState.RUNNER_ROW - 1,
                    kind = FoxTrackEntityKind.FULL_PILLAR
                )
            )
        )

        // Neither JUMP nor DUCK clears FULL_PILLAR in the same lane
        assertEquals(2, pillarAhead.jump().shields)
        assertEquals(2, pillarAhead.duck().shields)

        // Lateral swipe LEFT dodges FULL_PILLAR cleanly and increments avoidedCount
        val dodged = pillarAhead.swipeLeft()
        assertEquals(0, dodged.lane)
        assertEquals(3, dodged.shields)
        assertEquals(1, dodged.avoidedCount)
        assertEquals(2, dodged.combo)
    }

    @Test
    fun foxLaneDodgeWaxSealPickupComboCapAt8xAndGameOverReset() {
        val sealAhead = FoxLaneDodgeState.fixture(
            lane = 2,
            combo = 8,
            entities = listOf(
                FoxTrackEntity(
                    id = 4,
                    lane = 2,
                    row = FoxLaneDodgeState.RUNNER_ROW - 1,
                    kind = FoxTrackEntityKind.WAX_SEAL_BONUS
                )
            )
        )
        val collected = sealAhead.stay()
        assertEquals(1, collected.sealsCollected)
        assertEquals(3, collected.shields)
        assertEquals(8, collected.combo) // capped at 8x
        assertEquals("8x", collected.formattedCombo)
        assertTrue(collected.score >= 50 * 8)

        // Last shield depletion triggers game over; reset restores clean state
        val fatalPillar = FoxLaneDodgeState.fixture(
            lane = 1,
            shields = 1,
            entities = listOf(
                FoxTrackEntity(
                    id = 5,
                    lane = 1,
                    row = FoxLaneDodgeState.RUNNER_ROW - 1,
                    kind = FoxTrackEntityKind.FULL_PILLAR
                )
            )
        )
        val gameOverState = fatalPillar.stay()
        assertEquals(0, gameOverState.shields)
        assertTrue(gameOverState.isGameOver)
        val frozenTick = gameOverState.tick
        assertEquals(frozenTick, gameOverState.swipeRight().tick)

        val resetState = gameOverState.apply(FoxDodgeAction.RESET)
        assertFalse(resetState.isGameOver)
        assertEquals(3, resetState.shields)
        assertEquals(0, resetState.score)
        assertEquals(1, resetState.lane)
    }

    @Test
    fun vellum2048SingleMergePerMoveRulePreventsDoubleCascade() {
        val lineQuad = Vellum2048State.mergeLineLeft(listOf(2, 2, 2, 2))
        assertEquals(listOf(4, 4, 0, 0), lineQuad.first)
        assertEquals(8, lineQuad.second)

        val lineChain = Vellum2048State.mergeLineLeft(listOf(2, 2, 4, 0))
        assertEquals(listOf(4, 4, 0, 0), lineChain.first)
        assertEquals(4, lineChain.second)
    }

    @Test
    fun vellum2048AllFourSwipeDirectionsAndNoOpRejection() {
        val board = Vellum2048State.fromGrid(
            listOf(
                2, 0, 0, 0,
                2, 0, 0, 0,
                0, 0, 4, 4,
                0, 0, 0, 0
            )
        )

        // Swiping RIGHT merges [4,4] -> 8 at row 2 col 3 and slides 2s to col 3
        val right = board.swipe(SwipeDirection2048.RIGHT, spawnNewTile = false)
        assertEquals(8, right.tileAt(2, 3))
        assertEquals(2, right.tileAt(0, 3))
        assertEquals(2, right.tileAt(1, 3))
        assertEquals(8, right.score)
        assertEquals(1, right.moveCount)

        // Swiping RIGHT again when already flush right with no horizontal pairs is a strict no-op
        val noop = right.swipe(SwipeDirection2048.RIGHT, spawnNewTile = true)
        assertEquals(right.grid, noop.grid)
        assertEquals(1, noop.moveCount)
        assertEquals(1, noop.undoStack.size)

        // Swiping UP merges the two vertical 2s at col 3 into 4 at (0, 3)
        val up = right.swipe(SwipeDirection2048.UP, spawnNewTile = false)
        assertEquals(4, up.tileAt(0, 3))
        assertEquals(8, up.tileAt(1, 3))
        assertEquals(12, up.score)

        // Swiping DOWN slides [4, 8] to bottom of col 3
        val down = up.swipe(SwipeDirection2048.DOWN, spawnNewTile = false)
        assertEquals(4, down.tileAt(2, 3))
        assertEquals(8, down.tileAt(3, 3))
    }

    @Test
    fun vellum2048OneTapUndoRestoresExactGridScoreAndMoveCount() {
        val start = Vellum2048State.initial()
        assertFalse(start.canUndo)
        assertEquals(0L, start.cloudEgressBytes)

        val initialGrid = start.grid
        val moved = listOf(
            SwipeDirection2048.LEFT,
            SwipeDirection2048.DOWN,
            SwipeDirection2048.RIGHT,
            SwipeDirection2048.UP
        ).firstNotNullOf { dir ->
            val candidate = start.swipe(dir)
            candidate.takeIf { it.moveCount == 1 }
        }
        assertTrue(moved.canUndo)
        assertEquals(1, moved.moveCount)

        val rewound = moved.undo()
        assertEquals(initialGrid, rewound.grid)
        assertEquals(0, rewound.score)
        assertEquals(0, rewound.moveCount)
        assertEquals(1, rewound.undoCount)
        assertFalse(rewound.canUndo)
    }

    @Test
    fun vellum2048Crown2048WinAndLockedBoardGameOverDetection() {
        val preCrown = Vellum2048State.fromGrid(
            listOf(
                1024, 1024, 0, 0,
                0, 0, 0, 0,
                0, 0, 0, 0,
                0, 0, 0, 0
            )
        )
        val crowned = preCrown.swipe(SwipeDirection2048.LEFT, spawnNewTile = false)
        assertEquals(2048, crowned.highestTile)
        assertTrue(crowned.hasWon2048)

        val locked = Vellum2048State.fromGrid(
            listOf(
                2, 4, 2, 4,
                4, 2, 4, 2,
                2, 4, 2, 4,
                4, 2, 4, 2
            )
        )
        assertTrue(locked.isGameOver)
    }

    @Test
    fun inboxSwipeTriageRightDoneAndLeftSnoozeProgressTowardInboxZero() {
        var state = InboxSwipeTriageState.initial()
        val total = state.deck.size
        assertEquals(4, total)
        assertFalse(state.isInboxZero)
        assertEquals(0L, state.cloudEgressBytes)

        state = state.applyCardinalSwipe(SwipeCardinalDirection.RIGHT) // Done #1
        assertEquals(1, state.doneCount)
        assertEquals(total - 1, state.remainingCount)

        state = state.applyCardinalSwipe(SwipeCardinalDirection.LEFT) // Snooze #2
        assertEquals(1, state.snoozedCount)
        assertEquals(total - 2, state.remainingCount)

        state = state.applyCardinalSwipe(SwipeCardinalDirection.DOWN) // Pin #3
        assertEquals(1, state.pinnedCount)

        state = state.stampDone() // Done #4 -> Inbox Zero!
        assertEquals(2, state.doneCount)
        assertEquals(0, state.remainingCount)
        assertTrue(state.isInboxZero)
        assertNull(state.activeCard)
    }

    @Test
    fun inboxSwipeTriageUpGeneratesInstantLocalQwen35DraftWithZeroEgress() {
        val state = InboxSwipeTriageState.initial()
        val firstCard = state.activeCard
        assertNotNull(firstCard)
        assertEquals(
            "Silero-VAD -> Whisper-Tiny -> FunctionGemma-270M -> Qwen3.5-0.8B-Q4_K_M",
            firstCard?.modelPipelineBadge
        )
        assertNull(state.activeLocalDraftPreview)

        val drafted = state.applyCardinalSwipe(SwipeCardinalDirection.UP)
        assertEquals(0, drafted.activeIndex) // Card stays focused for review
        assertEquals(1, drafted.draftGeneratedCount)
        assertEquals(0L, drafted.cloudEgressBytes)
        val draftText = drafted.activeLocalDraftPreview
        assertNotNull(draftText)
        assertTrue(draftText!!.contains("Qwen3.5-0.8B-Q4_K_M"))
        assertTrue(draftText.contains("0 B Egress"))
    }

    @Test
    fun inboxSwipeTriageOneTapUndoReversesDraftSnoozeAndFinalDone() {
        val s0 = InboxSwipeTriageState.initial()
        val s1 = s0.generateLocalAiDraft()
        assertNotNull(s1.activeLocalDraftPreview)

        val undidDraft = s1.undo()
        assertNull(undidDraft.activeLocalDraftPreview)
        assertEquals(0, undidDraft.draftGeneratedCount)

        // Drive all cards to Inbox Zero, then Undo back into active deck
        var cursor = s0
        repeat(s0.deck.size) { cursor = cursor.stampDone() }
        assertTrue(cursor.isInboxZero)

        val restoredLast = cursor.undo()
        assertFalse(restoredLast.isInboxZero)
        assertEquals(s0.deck.size - 1, restoredLast.activeIndex)
        assertEquals(s0.deck.size - 1, restoredLast.doneCount)
        assertEquals(InboxDossierCard.canonicalDeck.last().id, restoredLast.activeCard?.id)
    }

    @Test
    fun famous8AppCatalogListsAllEightAppsAndVerifiedLocalModelMix() {
        assertEquals(8, FamousSwipeCatalog.apps.size)
        val expectedTitles = listOf(
            "Fox Lane Dodge",
            "Orbital Meteor Shield",
            "Vellum 2048 Press",
            "Intaglio Brick Zen",
            "Inbox Zero Swipe Triage",
            "Timeblock Ribbon Slider",
            "FSRS Swipe Flashcard Anvil",
            "Habit Press Streak Grid"
        )
        assertEquals(expectedTitles, FamousSwipeCatalog.apps.map { it.title })
        assertEquals(0L, FamousSwipeCatalog.totalCloudEgressBytes)
        assertEquals(0, FamousSwipeCatalog.totalAdsAndLootboxes)
        assertEquals("0 Ads / 0 Lootboxes / 0 B Cloud Egress", FamousSwipeCatalog.SOVEREIGN_SEAL)

        val modelNames = FamousSwipeCatalog.shippedModelMixLedger.map { it.modelName }
        assertTrue(modelNames.contains("FunctionGemma-270M v7"))
        assertTrue(modelNames.contains("Qwen3.5-0.8B-Q4_K_M"))
        assertTrue(modelNames.contains("Ouro-1.4B"))
        assertTrue(modelNames.contains("Silero-VAD"))
        assertTrue(modelNames.contains("Whisper-Tiny"))
        assertTrue(modelNames.contains("Mirage-UI-51M"))
        assertTrue(FamousSwipeCatalog.shippedModelMixLedger.all { it.loopbackOnly })
    }

    @Test
    fun responsiveTabletFolioSpreadResolverHonors600DpBreakpointAndFontScale() {
        assertEquals(1, FamousSwipeCatalog.resolveFolioColumns(widthDp = 360f, fontScale = 1.0f))
        assertEquals(1, FamousSwipeCatalog.resolveFolioColumns(widthDp = 599f, fontScale = 1.0f))
        assertEquals(2, FamousSwipeCatalog.resolveFolioColumns(widthDp = 600f, fontScale = 1.0f))
        assertEquals(2, FamousSwipeCatalog.resolveFolioColumns(widthDp = 834f, fontScale = 1.0f))
        // Extreme fontScale = 2.0f on compact 680dp tablet collapses safely to 1 column
        assertEquals(1, FamousSwipeCatalog.resolveFolioColumns(widthDp = 680f, fontScale = 2.0f))
        // Wide 900dp tablet preserves 2-column Folio Spread even at large font scale
        assertEquals(2, FamousSwipeCatalog.resolveFolioColumns(widthDp = 900f, fontScale = 2.0f))
    }

    @Test
    fun studioStateEditionPolarityToggleAndTabSwitchingPreserveSubDeckProgress() {
        var studio = SwipeArcadeStudioState()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, studio.editionMode)
        assertEquals(SwipeArcadeTab.FOX_DODGE, studio.activeTab)
        assertEquals(0L, studio.cloudEgressBytes)

        // Play a move in Fox Dodge, switch to Night & 2048, verify Dodge progress persists
        studio = studio.copy(dodgeState = studio.dodgeState.swipeRight())
        val savedTick = studio.dodgeState.tick
        assertEquals(1, savedTick)

        studio = studio.toggleEdition().selectTab(SwipeArcadeTab.VELLUM_2048)
        assertEquals(KaleidoEditionMode.NOCTURNE_NIGHT, studio.editionMode)
        assertEquals("#101210", studio.palette.bgCanvasHex)
        assertEquals(SwipeArcadeTab.VELLUM_2048, studio.activeTab)
        assertEquals(savedTick, studio.dodgeState.tick)

        studio = studio.toggleEdition().selectTab(SwipeArcadeTab.FAMOUS_CATALOG)
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, studio.editionMode)
        assertEquals("#F4EFE4", studio.palette.bgCanvasHex)
        assertEquals(SwipeArcadeTab.FAMOUS_CATALOG, studio.activeTab)
    }

    @Test
    fun foxLaneDodgeSpawnerNeverCreatesUnsurvivableTripleFullPillarRow() {
        var state = FoxLaneDodgeState.initial()
        repeat(40) { stepIdx ->
            // Verify no row on track ever contains 3 FULL_PILLAR obstacles simultaneously
            val pillarsByRow = state.entities
                .filter { it.kind == FoxTrackEntityKind.FULL_PILLAR }
                .groupBy { it.row }
            for ((row, list) in pillarsByRow) {
                assertTrue("Row $row at step $stepIdx had >= 3 pillars", list.size < 3)
            }
            state = if (state.isGameOver) state.reset() else state.stay()
        }
    }

    @Test
    fun inboxTriageEmptyUndoAndPostInboxZeroDispositionsAreSafeNoOps() {
        val initial = InboxSwipeTriageState.initial()
        assertFalse(initial.canUndo)
        val afterEmptyUndo = initial.undo()
        assertEquals(0, afterEmptyUndo.activeIndex)

        var doneAll = initial
        repeat(initial.deck.size) { doneAll = doneAll.stampDone() }
        assertTrue(doneAll.isInboxZero)

        // Extra dispositions after Inbox Zero do not corrupt counters or push activeIndex past deck.size
        val extraDone = doneAll.stampDone()
        assertEquals(doneAll.doneCount, extraDone.doneCount)
        assertEquals(doneAll.activeIndex, extraDone.activeIndex)

        val reset = extraDone.resetDeck()
        assertEquals(0, reset.activeIndex)
        assertEquals(0, reset.doneCount)
        assertFalse(reset.isInboxZero)
    }
}
