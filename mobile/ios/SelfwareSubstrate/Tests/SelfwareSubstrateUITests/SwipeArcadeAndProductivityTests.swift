import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Sovereign Swipe-Arcade & 1-Gesture Productivity Folio Studio Test Suite

final class SwipeArcadeAndProductivityTests: XCTestCase {

    func testCanonicalSharedIdentifiersAndArchitecturalZeroEgressInvariants() {
        let expectedIds: [String] = [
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
            "swipe_arcade_8app_catalog_card",
        ]
        XCTAssertEqual(expectedIds.count, 27)
        XCTAssertEqual(SwipeArcadeConstants.allCanonicalIds, expectedIds)
        XCTAssertEqual(Set(SwipeArcadeConstants.allCanonicalIds).count, expectedIds.count)

        XCTAssertLessThanOrEqual(SwipeArcadeConstants.plateCornerRadiusPt, 2)
        XCTAssertLessThanOrEqual(SwipeArcadeConstants.stampCornerRadiusPt, 2)
        XCTAssertLessThanOrEqual(SwipeArcadeConstants.maxAllowedCornerRadiusPt, 2)
        XCTAssertEqual(SwipeArcadeConstants.frameBorderWidthPt, 1)
        XCTAssertEqual(SwipeArcadeConstants.letterpressShadowOffsetPt, 2)
        XCTAssertEqual(SwipeArcadeConstants.cloudEgressBytes, 0)
        XCTAssertEqual(SwipeArcadeConstants.adsCount, 0)
        XCTAssertEqual(SwipeArcadeConstants.lootboxCount, 0)
    }

    func testDayAndNightPalettesSatisfyExactHexAndWcagAaaContrast() {
        let day = SwipeArcadePalette.resolve(mode: .archivalDay)
        let night = SwipeArcadePalette.resolve(mode: .nocturneNight)

        XCTAssertEqual(day.bgCanvasHex, "#F4EFE4")
        XCTAssertEqual(day.primaryInkHex, "#161513")
        XCTAssertEqual(day.cinnabarOrEmberHex, "#A62B22")
        XCTAssertEqual(day.prussianOrGoldHex, "#19445C")
        XCTAssertEqual(day.verdigrisOrCeladonHex, "#1E5647")

        XCTAssertEqual(night.bgCanvasHex, "#101210")
        XCTAssertEqual(night.primaryInkHex, "#ECE6D8")
        XCTAssertEqual(night.cinnabarOrEmberHex, "#E06D58")
        XCTAssertEqual(night.prussianOrGoldHex, "#DFB45A")
        XCTAssertEqual(night.verdigrisOrCeladonHex, "#72BEAA")

        XCTAssertTrue(day.isWcagAaaCompliant)
        XCTAssertTrue(night.isWcagAaaCompliant)
        XCTAssertGreaterThanOrEqual(day.minimumAllSurfaceTextContrast, 7.0)
        XCTAssertGreaterThanOrEqual(night.minimumAllSurfaceTextContrast, 7.0)
        XCTAssertGreaterThanOrEqual(
            KaleidoColorMath.luminanceDelta(day.bgCanvasHex, night.bgCanvasHex),
            0.72
        )
    }

    func testEvery2048TilePigmentAchievesWcagAaaInDayAndNightEditions() {
        for mode in KaleidoEditionMode.allCases {
            let palette = SwipeArcadePalette.resolve(mode: mode)
            var distinctPairs = Set<String>()
            for tier in SwipeArcadePalette.canonicalTileValues {
                let pigment = palette.tilePigment(tier)
                XCTAssertGreaterThanOrEqual(
                    pigment.wcagContrastRatio,
                    7.0,
                    "[\(mode.wireId) tile=\(tier)] expected >= 7.0:1 AAA, got \(pigment.wcagContrastRatio)"
                )
                XCTAssertTrue(pigment.isWcagAaaCompliant)
                distinctPairs.insert("\(pigment.fillHex)|\(pigment.borderHex)")
            }
            XCTAssertEqual(distinctPairs.count, SwipeArcadePalette.canonicalTileValues.count)
        }
    }

    func testSwipeVectorClassifierResolves4WayCardinalsAndRejectsJitter() {
        XCTAssertNil(SwipeVectorClassifier.classify(dx: 10, dy: -12, threshold: 24))
        XCTAssertNil(SwipeVectorClassifier.classify(dx: .nan, dy: 40, threshold: 24))

        XCTAssertEqual(SwipeVectorClassifier.classify(dx: 54, dy: 12), .right)
        XCTAssertEqual(SwipeVectorClassifier.classify(dx: -54, dy: -18), .left)
        XCTAssertEqual(SwipeVectorClassifier.classify(dx: 8, dy: -60), .up)
        XCTAssertEqual(SwipeVectorClassifier.classify(dx: -11, dy: 62), .down)
    }

    func testDeterministicRngMatchesCrossPlatformSequence() {
        let s1 = SwipeArcadeRng.nextInt(SwipeArcadeRng.defaultDodgeSeed, bound: 1000)
        let s2 = SwipeArcadeRng.nextInt(s1.nextState, bound: 1000)
        let s3 = SwipeArcadeRng.nextInt(s2.nextState, bound: 1000)

        let r1 = SwipeArcadeRng.nextInt(SwipeArcadeRng.defaultDodgeSeed, bound: 1000)
        let r2 = SwipeArcadeRng.nextInt(r1.nextState, bound: 1000)
        let r3 = SwipeArcadeRng.nextInt(r2.nextState, bound: 1000)

        XCTAssertEqual([s1.index, s2.index, s3.index], [r1.index, r2.index, r3.index])
        XCTAssertTrue((0..<1000).contains(s1.index))
        XCTAssertTrue((0..<1000).contains(s2.index))
        XCTAssertTrue((0..<1000).contains(s3.index))
    }

    func testFoxLaneDodgeLaneMovementAndBoundaryClamping() {
        let initial = FoxLaneDodgeState.fixture(lane: 1, entities: [])
        XCTAssertEqual(initial.lane, 1)
        XCTAssertEqual(initial.cloudEgressBytes, 0)

        let movedLeft = initial.swipeLeft()
        XCTAssertEqual(movedLeft.lane, 0)
        let clampedLeft = movedLeft.swipeLeft()
        XCTAssertEqual(clampedLeft.lane, 0)

        let center = clampedLeft.swipeRight()
        XCTAssertEqual(center.lane, 1)
        let right = center.swipeRight()
        XCTAssertEqual(right.lane, 2)
        let clampedRight = right.swipeRight()
        XCTAssertEqual(clampedRight.lane, 2)
    }

    func testFoxLaneDodgeJumpClearsLowBarrierWhileStayCollides() {
        let barrierAhead = FoxLaneDodgeState.fixture(
            lane: 1,
            entities: [
                FoxTrackEntity(
                    id: 1,
                    lane: 1,
                    row: FoxLaneDodgeState.runnerRow - 1,
                    kind: .lowBarrier
                )
            ]
        )

        let collided = barrierAhead.stay()
        XCTAssertEqual(collided.shields, 2)
        XCTAssertEqual(collided.collisionsCount, 1)
        XCTAssertEqual(collided.avoidedCount, 0)
        XCTAssertEqual(collided.combo, 1)

        let vaulted = barrierAhead.applySwipe(.up)
        XCTAssertEqual(vaulted.stance, .jump)
        XCTAssertEqual(vaulted.shields, 3)
        XCTAssertEqual(vaulted.collisionsCount, 0)
        XCTAssertEqual(vaulted.avoidedCount, 1)
        XCTAssertEqual(vaulted.combo, 2)
        XCTAssertGreaterThan(vaulted.score, barrierAhead.score)
    }

    func testFoxLaneDodgeDuckClearsHighArchWhileJumpCollides() {
        let archAhead = FoxLaneDodgeState.fixture(
            lane: 1,
            entities: [
                FoxTrackEntity(
                    id: 2,
                    lane: 1,
                    row: FoxLaneDodgeState.runnerRow - 1,
                    kind: .highArch
                )
            ]
        )

        let collided = archAhead.jump()
        XCTAssertEqual(collided.shields, 2)
        XCTAssertEqual(collided.collisionsCount, 1)

        let ducked = archAhead.applySwipe(.down)
        XCTAssertEqual(ducked.stance, .duck)
        XCTAssertEqual(ducked.shields, 3)
        XCTAssertEqual(ducked.collisionsCount, 0)
        XCTAssertEqual(ducked.avoidedCount, 1)
        XCTAssertEqual(ducked.combo, 2)
        XCTAssertGreaterThan(ducked.score, archAhead.score)
    }

    func testFoxLaneDodgeFullPillarRequiresLateralSwipeToAvoid() {
        let pillarAhead = FoxLaneDodgeState.fixture(
            lane: 1,
            entities: [
                FoxTrackEntity(
                    id: 3,
                    lane: 1,
                    row: FoxLaneDodgeState.runnerRow - 1,
                    kind: .fullPillar
                )
            ]
        )

        XCTAssertEqual(pillarAhead.jump().shields, 2)
        XCTAssertEqual(pillarAhead.duck().shields, 2)

        let dodged = pillarAhead.swipeLeft()
        XCTAssertEqual(dodged.lane, 0)
        XCTAssertEqual(dodged.shields, 3)
        XCTAssertEqual(dodged.avoidedCount, 1)
        XCTAssertEqual(dodged.combo, 2)
    }

    func testFoxLaneDodgeWaxSealPickupComboCapAt8xAndGameOverReset() {
        let sealAhead = FoxLaneDodgeState.fixture(
            lane: 2,
            combo: 8,
            entities: [
                FoxTrackEntity(
                    id: 4,
                    lane: 2,
                    row: FoxLaneDodgeState.runnerRow - 1,
                    kind: .waxSealBonus
                )
            ]
        )
        let collected = sealAhead.stay()
        XCTAssertEqual(collected.sealsCollected, 1)
        XCTAssertEqual(collected.shields, 3)
        XCTAssertEqual(collected.combo, 8)
        XCTAssertEqual(collected.formattedCombo, "8x")
        XCTAssertGreaterThanOrEqual(collected.score, 50 * 8)

        let fatalPillar = FoxLaneDodgeState.fixture(
            lane: 1,
            shields: 1,
            entities: [
                FoxTrackEntity(
                    id: 5,
                    lane: 1,
                    row: FoxLaneDodgeState.runnerRow - 1,
                    kind: .fullPillar
                )
            ]
        )
        let gameOverState = fatalPillar.stay()
        XCTAssertEqual(gameOverState.shields, 0)
        XCTAssertTrue(gameOverState.isGameOver)
        let frozenTick = gameOverState.tick
        XCTAssertEqual(gameOverState.swipeRight().tick, frozenTick)

        let resetState = gameOverState.apply(.reset)
        XCTAssertFalse(resetState.isGameOver)
        XCTAssertEqual(resetState.shields, 3)
        XCTAssertEqual(resetState.score, 0)
        XCTAssertEqual(resetState.lane, 1)
    }

    func testFoxLaneDodgeSpawnerNeverCreatesUnsurvivableTripleFullPillarRow() {
        var state = FoxLaneDodgeState.initial()
        for stepIdx in 0..<40 {
            let grouped = Dictionary(
                grouping: state.entities.filter { $0.kind == .fullPillar },
                by: \.row
            )
            for (row, pillars) in grouped {
                XCTAssertLessThan(pillars.count, 3, "Row \(row) at step \(stepIdx) spawned 3 pillars")
            }
            state = state.isGameOver ? state.reset() : state.stay()
        }
    }

    func testVellum2048SingleMergePerMoveRulePreventsDoubleCascade() {
        let lineQuad = Vellum2048State.mergeLineLeft([2, 2, 2, 2])
        XCTAssertEqual(lineQuad.line, [4, 4, 0, 0])
        XCTAssertEqual(lineQuad.gain, 8)

        let lineChain = Vellum2048State.mergeLineLeft([2, 2, 4, 0])
        XCTAssertEqual(lineChain.line, [4, 4, 0, 0])
        XCTAssertEqual(lineChain.gain, 4)
    }

    func testVellum2048AllFourSwipeDirectionsAndNoOpRejection() {
        let board = Vellum2048State.fromGrid([
            2, 0, 0, 0,
            2, 0, 0, 0,
            0, 0, 4, 4,
            0, 0, 0, 0,
        ])

        let right = board.swipe(.right, spawnNewTile: false)
        XCTAssertEqual(right.tileAt(row: 2, col: 3), 8)
        XCTAssertEqual(right.tileAt(row: 0, col: 3), 2)
        XCTAssertEqual(right.tileAt(row: 1, col: 3), 2)
        XCTAssertEqual(right.score, 8)
        XCTAssertEqual(right.moveCount, 1)

        let noop = right.swipe(.right, spawnNewTile: true)
        XCTAssertEqual(noop.grid, right.grid)
        XCTAssertEqual(noop.moveCount, 1)
        XCTAssertEqual(noop.undoStack.count, 1)

        let up = right.swipe(.up, spawnNewTile: false)
        XCTAssertEqual(up.tileAt(row: 0, col: 3), 4)
        XCTAssertEqual(up.tileAt(row: 1, col: 3), 8)
        XCTAssertEqual(up.score, 12)

        let down = up.swipe(.down, spawnNewTile: false)
        XCTAssertEqual(down.tileAt(row: 2, col: 3), 4)
        XCTAssertEqual(down.tileAt(row: 3, col: 3), 8)
    }

    func testVellum2048OneTapUndoRestoresExactGridScoreAndMoveCount() throws {
        let start = Vellum2048State.initial()
        XCTAssertFalse(start.canUndo)
        XCTAssertEqual(start.cloudEgressBytes, 0)

        let initialGrid = start.grid
        let moved = try XCTUnwrap(
            [SwipeDirection2048.left, .down, .right, .up]
                .map { start.swipe($0) }
                .first { $0.moveCount == 1 }
        )
        XCTAssertTrue(moved.canUndo)
        XCTAssertEqual(moved.moveCount, 1)

        let rewound = moved.undo()
        XCTAssertEqual(rewound.grid, initialGrid)
        XCTAssertEqual(rewound.score, 0)
        XCTAssertEqual(rewound.moveCount, 0)
        XCTAssertEqual(rewound.undoCount, 1)
        XCTAssertFalse(rewound.canUndo)
    }

    func testVellum2048Crown2048WinAndLockedBoardGameOverDetection() {
        let preCrown = Vellum2048State.fromGrid([
            1024, 1024, 0, 0,
            0, 0, 0, 0,
            0, 0, 0, 0,
            0, 0, 0, 0,
        ])
        let crowned = preCrown.swipe(.left, spawnNewTile: false)
        XCTAssertEqual(crowned.highestTile, 2048)
        XCTAssertTrue(crowned.hasWon2048)

        let locked = Vellum2048State.fromGrid([
            2, 4, 2, 4,
            4, 2, 4, 2,
            2, 4, 2, 4,
            4, 2, 4, 2,
        ])
        XCTAssertTrue(locked.isGameOver)
    }

    func testInboxSwipeTriageRightDoneAndLeftSnoozeProgressTowardInboxZero() {
        var state = InboxSwipeTriageState.initial()
        let total = state.deck.count
        XCTAssertEqual(total, 4)
        XCTAssertFalse(state.isInboxZero)
        XCTAssertEqual(state.cloudEgressBytes, 0)

        state = state.applyCardinalSwipe(.right)
        XCTAssertEqual(state.doneCount, 1)
        XCTAssertEqual(state.remainingCount, total - 1)

        state = state.applyCardinalSwipe(.left)
        XCTAssertEqual(state.snoozedCount, 1)
        XCTAssertEqual(state.remainingCount, total - 2)

        state = state.applyCardinalSwipe(.down)
        XCTAssertEqual(state.pinnedCount, 1)

        state = state.stampDone()
        XCTAssertEqual(state.doneCount, 2)
        XCTAssertEqual(state.remainingCount, 0)
        XCTAssertTrue(state.isInboxZero)
        XCTAssertNil(state.activeCard)
    }

    func testInboxSwipeTriageUpGeneratesInstantLocalQwen35DraftWithZeroEgress() throws {
        let state = InboxSwipeTriageState.initial()
        let firstCard = try XCTUnwrap(state.activeCard)
        XCTAssertEqual(
            firstCard.modelPipelineBadge,
            "Silero-VAD -> Whisper-Tiny -> FunctionGemma-270M -> Qwen3.5-0.8B-Q4_K_M"
        )
        XCTAssertNil(state.activeLocalDraftPreview)

        let drafted = state.applyCardinalSwipe(.up)
        XCTAssertEqual(drafted.activeIndex, 0)
        XCTAssertEqual(drafted.draftGeneratedCount, 1)
        XCTAssertEqual(drafted.cloudEgressBytes, 0)
        let draftText = try XCTUnwrap(drafted.activeLocalDraftPreview)
        XCTAssertTrue(draftText.contains("Qwen3.5-0.8B-Q4_K_M"))
        XCTAssertTrue(draftText.contains("0 B Egress"))
    }

    func testInboxSwipeTriageOneTapUndoReversesDraftSnoozeAndFinalDone() {
        let s0 = InboxSwipeTriageState.initial()
        let s1 = s0.generateLocalAiDraft()
        XCTAssertNotNil(s1.activeLocalDraftPreview)

        let undidDraft = s1.undo()
        XCTAssertNil(undidDraft.activeLocalDraftPreview)
        XCTAssertEqual(undidDraft.draftGeneratedCount, 0)

        var cursor = s0
        for _ in 0..<s0.deck.count {
            cursor = cursor.stampDone()
        }
        XCTAssertTrue(cursor.isInboxZero)

        let restoredLast = cursor.undo()
        XCTAssertFalse(restoredLast.isInboxZero)
        XCTAssertEqual(restoredLast.activeIndex, s0.deck.count - 1)
        XCTAssertEqual(restoredLast.doneCount, s0.deck.count - 1)
        XCTAssertEqual(restoredLast.activeCard?.id, InboxDossierCard.canonicalDeck.last?.id)
    }

    func testFamous8AppCatalogListsAllEightAppsAndVerifiedLocalModelMix() {
        XCTAssertEqual(FamousSwipeCatalog.apps.count, 8)
        let expectedTitles = [
            "Fox Lane Dodge",
            "Orbital Meteor Shield",
            "Vellum 2048 Press",
            "Intaglio Brick Zen",
            "Inbox Zero Swipe Triage",
            "Timeblock Ribbon Slider",
            "FSRS Swipe Flashcard Anvil",
            "Habit Press Streak Grid",
        ]
        XCTAssertEqual(FamousSwipeCatalog.apps.map(\.title), expectedTitles)
        XCTAssertEqual(FamousSwipeCatalog.totalCloudEgressBytes, 0)
        XCTAssertEqual(FamousSwipeCatalog.totalAdsAndLootboxes, 0)
        XCTAssertEqual(FamousSwipeCatalog.sovereignSeal, "0 Ads / 0 Lootboxes / 0 B Cloud Egress")

        let modelNames = FamousSwipeCatalog.shippedModelMixLedger.map(\.modelName)
        XCTAssertTrue(modelNames.contains("FunctionGemma-270M v7"))
        XCTAssertTrue(modelNames.contains("Qwen3.5-0.8B-Q4_K_M"))
        XCTAssertTrue(modelNames.contains("Ouro-1.4B"))
        XCTAssertTrue(modelNames.contains("Silero-VAD"))
        XCTAssertTrue(modelNames.contains("Whisper-Tiny"))
        XCTAssertTrue(modelNames.contains("Mirage-UI-51M"))
        XCTAssertTrue(FamousSwipeCatalog.shippedModelMixLedger.allSatisfy(\.loopbackOnly))
    }

    func testResponsiveTabletFolioSpreadResolverHonors600PtBreakpointAndDynamicType() {
        XCTAssertEqual(FamousSwipeCatalog.resolveFolioColumns(widthPt: 360), 1)
        XCTAssertEqual(FamousSwipeCatalog.resolveFolioColumns(widthPt: 599), 1)
        XCTAssertEqual(FamousSwipeCatalog.resolveFolioColumns(widthPt: 600), 2)
        XCTAssertEqual(FamousSwipeCatalog.resolveFolioColumns(widthPt: 834), 2)
        XCTAssertEqual(
            FamousSwipeCatalog.resolveFolioColumns(widthPt: 680, isAccessibilityType: true),
            1
        )
        XCTAssertEqual(
            FamousSwipeCatalog.resolveFolioColumns(widthPt: 900, isAccessibilityType: true),
            2
        )
    }

    func testStudioStateEditionPolarityToggleAndSfSymbolResolution() {
        var studio = SwipeArcadeStudioState()
        XCTAssertEqual(studio.editionMode, .archivalDay)
        XCTAssertEqual(studio.activeTab, .foxDodge)
        XCTAssertEqual(studio.cloudEgressBytes, 0)

        studio.dodgeState = studio.dodgeState.swipeRight()
        let savedTick = studio.dodgeState.tick
        XCTAssertEqual(savedTick, 1)

        studio = studio.toggleEdition().selectTab(.vellum2048)
        XCTAssertEqual(studio.editionMode, .nocturneNight)
        XCTAssertEqual(studio.palette.bgCanvasHex, "#101210")
        XCTAssertEqual(studio.activeTab, .vellum2048)
        XCTAssertEqual(studio.dodgeState.tick, savedTick)

        #if canImport(AppKit)
        let usedSymbols = [
            "figure.run",
            "square.grid.4x3.fill",
            "tray.full.fill",
            "square.grid.2x2.fill",
            "xmark",
            "arrow.uturn.backward",
            "clock.fill",
            "checkmark.seal.fill",
            "sparkles",
            "sun.max.fill",
            "moon.stars.fill",
        ]
        for symbol in usedSymbols {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve"
            )
        }
        #endif
    }

    @MainActor
    func test2xRetinaRenderAndHigTouchTargetAuditAcrossAllFourTabsPhonesIpadAX4AndRTL() throws {
        struct AuditCase {
            let name: String
            let width: CGFloat
            let height: CGFloat
            let mode: KaleidoEditionMode
            let tab: SwipeArcadeTab
            let expectedTargets: Int
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
        }

        let cases: [AuditCase] = [
            AuditCase(
                name: "phone_360pt_fox_dodge_day",
                width: 360,
                height: 800,
                mode: .archivalDay,
                tab: .foxDodge,
                expectedTargets: 12,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditCase(
                name: "iphone_375pt_vellum_2048_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .vellum2048,
                expectedTargets: 11,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditCase(
                name: "ipad_834pt_inbox_triage_2col_day",
                width: 834,
                height: 1194,
                mode: .archivalDay,
                tab: .inboxTriage,
                expectedTargets: 10,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditCase(
                name: "ipad_834pt_8app_catalog_2col_night",
                width: 834,
                height: 1194,
                mode: .nocturneNight,
                tab: .famousCatalog,
                expectedTargets: 6,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditCase(
                name: "iphone_375pt_AX4_inbox_triage_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .inboxTriage,
                expectedTargets: 10,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight
            ),
            AuditCase(
                name: "iphone_375pt_RTL_fox_dodge_day",
                width: 375,
                height: 812,
                mode: .archivalDay,
                tab: .foxDodge,
                expectedTargets: 12,
                dynamicType: .large,
                layoutDirection: .rightToLeft
            ),
        ]

        for c in cases {
            let sheet = SwipeArcadeProductivityStudioSheet(
                initialMode: c.mode,
                initialTab: c.tab,
                scrollable: false,
                syncColorScheme: false
            )

            // 1. 2x Retina ImageRenderer zero-bleed check
            let renderHost = sheet
                .frame(width: c.width, alignment: .topLeading)
                .environment(\.dynamicTypeSize, c.dynamicType)
                .environment(\.layoutDirection, c.layoutDirection)

            let renderer = ImageRenderer(content: renderHost)
            renderer.scale = 2.0
            let cgImage = try XCTUnwrap(renderer.cgImage, "[\(c.name)] ImageRenderer returned nil")
            let renderedW = CGFloat(cgImage.width) / 2.0
            let renderedH = CGFloat(cgImage.height) / 2.0
            XCTAssertLessThanOrEqual(
                renderedW,
                c.width + 1.0,
                "[\(c.name)] horizontal bleed \(renderedW)pt > \(c.width)pt"
            )
            XCTAssertGreaterThan(renderedH, 400.0, "[\(c.name)] unexpectedly short render")

            // 2. NSHostingView >= 44pt HIG touch target & zero-overlap audit
            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            let auditView = sheet
                .frame(width: c.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .environment(\.dynamicTypeSize, c.dynamicType)
                .environment(\.layoutDirection, c.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = max(c.height, 4200)
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: c.width, height: measureHeight),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.contentView = hostingView
            hostingView.frame = NSRect(x: 0, y: 0, width: c.width, height: measureHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            let fitted = hostingView.fittingSize
            XCTAssertLessThanOrEqual(
                fitted.width,
                c.width + 1.5,
                "[\(c.name)] fittingSize.width \(fitted.width)pt bleeds past \(c.width)pt"
            )

            let finalHeight = max(measureHeight, fitted.height + 32)
            window.setContentSize(NSSize(width: c.width, height: finalHeight))
            hostingView.frame = NSRect(x: 0, y: 0, width: c.width, height: finalHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            var byId: [String: CGRect] = [:]
            for item in capturedRects where item.frame.width > 0 && item.frame.height > 0 {
                byId[item.id] = item.frame
            }
            let targets = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }
            XCTAssertEqual(
                targets.count,
                c.expectedTargets,
                "[\(c.name)] expected \(c.expectedTargets) HIG targets, got \(targets.count): \(targets.map(\.id))"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(
                    entry.frame.width,
                    43.5,
                    "[\(c.name)] '\(entry.id)' width \(entry.frame.width)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.height,
                    43.5,
                    "[\(c.name)] '\(entry.id)' height \(entry.frame.height)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.minX,
                    -1.0,
                    "[\(c.name)] '\(entry.id)' bleeds leading (\(entry.frame.minX))"
                )
                XCTAssertLessThanOrEqual(
                    entry.frame.maxX,
                    c.width + 1.0,
                    "[\(c.name)] '\(entry.id)' bleeds trailing (\(entry.frame.maxX) > \(c.width))"
                )
            }

            // Pairwise zero-overlap verification
            for i in 0..<targets.count {
                for j in (i + 1)..<targets.count {
                    let a = targets[i]
                    let b = targets[j]
                    let overlaps = a.frame.minX < b.frame.maxX - 0.5
                        && a.frame.maxX > b.frame.minX + 0.5
                        && a.frame.minY < b.frame.maxY - 0.5
                        && a.frame.maxY > b.frame.minY + 0.5
                    XCTAssertFalse(
                        overlaps,
                        "[\(c.name)] overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                    )
                }
            }
            window.contentView = nil
            #endif
        }

        // Default scrollable sheet render sanity check
        let defaultScrollable = SwipeArcadeProductivityStudioSheet(syncColorScheme: false)
            .frame(width: 375, height: 812)
        let scrollRenderer = ImageRenderer(content: defaultScrollable)
        scrollRenderer.scale = 2.0
        XCTAssertNotNil(scrollRenderer.cgImage)
    }
}
