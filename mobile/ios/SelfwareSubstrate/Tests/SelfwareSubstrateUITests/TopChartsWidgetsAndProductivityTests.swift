import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Sovereign Top-Charts Widgets & Micro-Productivity Studio XCTest Suite

final class TopChartsWidgetsAndProductivityTests: XCTestCase {

    func testCanonicalConstantsAnd31SharedIdentifiersAreCompleteAndSharpEdged() {
        XCTAssertEqual(TopChartsStudioConstants.allCanonicalIdentifiers.count, 31)
        XCTAssertEqual(Set(TopChartsStudioConstants.allCanonicalIdentifiers).count, 31)
        XCTAssertEqual(TopChartsStudioConstants.plateCornerRadiusPt, 0)
        XCTAssertEqual(TopChartsStudioConstants.stampCornerRadiusPt, 2)
        XCTAssertLessThanOrEqual(TopChartsStudioConstants.maxAllowedCornerRadiusPt, 2)
        XCTAssertEqual(TopChartsStudioConstants.frameBorderWidthPt, 1)
        XCTAssertEqual(TopChartsStudioConstants.letterpressShadowOffsetPt, 2)
        XCTAssertEqual(TopChartsStudioConstants.cloudEgressBytes, 0)
        XCTAssertEqual(TopChartsStudioConstants.streaksHabitCellTags.count, 6)
        for idx in 0..<6 {
            XCTAssertEqual(
                TopChartsStudioConstants.streaksHabitCellTag(idx),
                "streaks_habit_cell_\(idx)"
            )
        }
    }

    func testSixteenAppTopChartsCatalogCoversAllCategoriesAndZeroCloudEgress() {
        let catalog = TopChartsCatalogEntry.canonical16AppCatalog
        XCTAssertEqual(catalog.count, 16)
        XCTAssertEqual(Set(catalog.map(\.id)).count, 16)
        XCTAssertEqual(catalog.map(\.rankIndex), Array(1...16))
        XCTAssertEqual(
            Set(catalog.map(\.category)),
            Set(TopChartsDomainCategory.allCases)
        )
        XCTAssertTrue(catalog.allSatisfy { $0.cloudEgressBytes == 0 })

        let joined = catalog.map {
            "\($0.topChartLeaderTitle) \($0.platformComparisonSummary) \($0.sovereignReplacementEngine)"
        }.joined(separator: " | ")

        for keyword in [
            "Notion", "Obsidian", "Apple Notes", "Google Keep",
            "Todoist", "TickTick", "Things 3", "Fantastical", "Google Calendar",
            "Qwen3.5-0.8B", "Ouro-1.4B", "Widgy", "Shortcuts",
            "Drafts", "Mononote", "Streaks", "One Sec", "CamScanner", "LAN mTLS",
        ] {
            XCTAssertTrue(joined.contains(keyword), "Expected catalog to contain '\(keyword)'")
        }
    }

    func testEightInnovativeUiPatternsAreCompleteAndMappedToCanonicalControls() {
        let patterns = TopChartsInnovativePattern.canonical8Patterns
        XCTAssertEqual(patterns.count, 8)
        XCTAssertEqual(Set(patterns.map(\.id)).count, 8)
        XCTAssertEqual(patterns.map(\.ordinal), Array(1...8))
        for pattern in patterns {
            XCTAssertTrue(
                TopChartsStudioConstants.allCanonicalIdentifiers.contains(pattern.primaryControlTag),
                "Missing control identifier '\(pattern.primaryControlTag)'"
            )
        }
    }

    func testArchivalDayPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        let day = TopChartsPalette.resolve(.archivalDay)
        XCTAssertEqual(day.bgCanvasHex, "#F4EFE4")
        XCTAssertEqual(day.plateHex, "#FAF7F0")
        XCTAssertEqual(day.primaryInkHex, "#161513")
        XCTAssertEqual(day.cinnabarOrEmberHex, "#A62B22")
        XCTAssertEqual(day.cobaltOrUltramarineHex, "#19445C")
        XCTAssertEqual(day.verdigrisOrCeladonHex, "#1E5647")
        XCTAssertEqual(day.brassOrHorologicalGoldHex, "#6E4B11")
        XCTAssertLessThanOrEqual(day.maxCornerRadiusPt, 2)
        XCTAssertGreaterThanOrEqual(day.minimumTextContrastRatio, 7.0)
        XCTAssertGreaterThanOrEqual(day.frameOnPlateContrast, 3.0)
        XCTAssertTrue(day.isWcagAaaCompliant)
    }

    func testNocturneNightPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        let night = TopChartsPalette.resolve(.nocturneNight)
        XCTAssertEqual(night.bgCanvasHex, "#101210")
        XCTAssertEqual(night.plateHex, "#171A17")
        XCTAssertEqual(night.primaryInkHex, "#ECE6D8")
        XCTAssertEqual(night.brassOrHorologicalGoldHex, "#DFB45A")
        XCTAssertEqual(night.cinnabarOrEmberHex, "#E06D58")
        XCTAssertEqual(night.verdigrisOrCeladonHex, "#72BEAA")
        XCTAssertLessThanOrEqual(night.maxCornerRadiusPt, 2)
        XCTAssertGreaterThanOrEqual(night.minimumTextContrastRatio, 7.0)
        XCTAssertGreaterThanOrEqual(night.frameOnPlateContrast, 3.0)
        XCTAssertTrue(night.isWcagAaaCompliant)
    }

    func testLiveEditionToggleFlipsBetweenArchivalDayAndNocturneNightWithHighLuminanceDelta() {
        let vm = TopChartsProductivityStudioViewModel()
        XCTAssertEqual(vm.state.editionMode, .archivalDay)
        XCTAssertEqual(vm.palette.bgCanvasHex, "#F4EFE4")

        vm.toggleEditionMode()
        XCTAssertEqual(vm.state.editionMode, .nocturneNight)
        XCTAssertEqual(vm.palette.bgCanvasHex, "#101210")
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
        XCTAssertGreaterThanOrEqual(KaleidoColorMath.dayNightCanvasLuminanceDelta, 0.72)

        vm.toggleEditionMode()
        XCTAssertEqual(vm.state.editionMode, .archivalDay)
    }

    func testTabSelectionSwitchesCleanlyAcrossAllFourFolioStudios() {
        let vm = TopChartsProductivityStudioViewModel()
        XCTAssertEqual(vm.state.selectedTab, .widgets)

        for tab in TopChartsStudioTab.allCases {
            let updated = vm.selectTab(tab)
            XCTAssertEqual(updated.selectedTab, tab)
            XCTAssertEqual(updated.cloudEgressBytes, 0)
        }
    }

    func testMononoteEnforcesAtMostOneActivePinAcrossRotationsAndArchivesDisplacedPin() {
        let vm = TopChartsProductivityStudioViewModel()
        XCTAssertLessThanOrEqual(vm.state.mononote.activePinCount, 1)
        XCTAssertEqual(vm.state.mononote.activePinCount, 1)
        XCTAssertNotNil(vm.state.mononote.currentPin)
        let initialArchiveCount = vm.state.mononote.archivedPins.count

        for step in 1...5 {
            let prevPin = vm.state.mononote.currentPin
            let next = vm.cycleMononotePin()
            XCTAssertLessThanOrEqual(next.mononote.activePinCount, 1)
            XCTAssertEqual(next.mononote.activePinCount, 1)
            XCTAssertNotEqual(prevPin, next.mononote.currentPin)
            XCTAssertEqual(prevPin, next.mononote.archivedPins.first)
            XCTAssertEqual(next.mononote.archivedPins.count, initialArchiveCount + step)
        }

        let cleared = vm.state.mononote.clearActivePin()
        XCTAssertEqual(cleared.activePinCount, 0)
        XCTAssertLessThanOrEqual(cleared.activePinCount, 1)
    }

    func testMononoteRejectsMoreThanOneActivePinInvariantViolation() {
        XCTAssertThrowsError(
            try TopChartsMononoteState(
                activePins: ["Pin A", "Pin B"],
                archivedPins: [],
                candidateQueue: TopChartsMononoteState.defaultCandidates,
                cursorIndex: 0
            )
        ) { error in
            XCTAssertEqual(
                error as? TopChartsInvariantError,
                .mononoteActivePinOverflow(count: 2)
            )
        }
    }

    func testStreaks24HabitGridTogglesCellsUpdatesStreakDaysAndIgnoresInvalidIndex() {
        let vm = TopChartsProductivityStudioViewModel()
        XCTAssertEqual(TopChartsStudioConstants.streaksMaxHabitSlots, 24)
        XCTAssertEqual(vm.state.streaksHabits.count, 6)

        let cell3Before = vm.state.streaksHabits[3]
        XCTAssertFalse(cell3Before.completedToday)
        let before24Total = vm.state.streaksCompletedAcross24Slots

        vm.toggleStreaksHabit(3)
        let cell3After = vm.state.streaksHabits[3]
        XCTAssertTrue(cell3After.completedToday)
        XCTAssertEqual(cell3After.streakDays, cell3Before.streakDays + 1)
        XCTAssertEqual(vm.state.streaksCompletedAcross24Slots, before24Total + 1)

        vm.toggleStreaksHabit(3)
        XCTAssertFalse(vm.state.streaksHabits[3].completedToday)
        XCTAssertEqual(vm.state.streaksHabits[3].streakDays, cell3Before.streakDays)

        let snapshot = vm.state
        XCTAssertEqual(snapshot, vm.toggleStreaksHabit(99))
    }

    func testPrettyProgressHorologicalVernierComputesDeterministicCompletionPercentage() {
        let vm = TopChartsProductivityStudioViewModel()
        let bar = vm.state.prettyProgress
        XCTAssertEqual(bar.totalSegments, 12)
        XCTAssertEqual(bar.completedSegments, 10)
        XCTAssertEqual(bar.completionPercent, 83)
    }

    func testShortcutsOneTapFocusMacroExecutesFourStepsCapsMaskerBelow75DbaAndSealsReceipt() throws {
        let vm = TopChartsProductivityStudioViewModel()
        XCTAssertNil(vm.state.lastShortcutsReceipt)

        let next = vm.runShortcutsFocusMacro()
        XCTAssertEqual(next.shortcutsMacroRunCount, 1)
        let receipt = try XCTUnwrap(next.lastShortcutsReceipt)
        XCTAssertEqual(receipt.stepsExecuted.count, 4)
        XCTAssertEqual(receipt.waterLoggedMl, 250)
        XCTAssertEqual(receipt.focusMinutesArmed, 25)
        XCTAssertLessThanOrEqual(receipt.maskerLevelDba, 75.0)
        XCTAssertTrue(receipt.isAcousticSafe)
        XCTAssertEqual(receipt.sha256ReceiptHex.count, 64)
        XCTAssertEqual(receipt.cloudEgressBytes, 0)
    }

    func testDraftsZeroLoadScratchpadOpensAtZeroMsAndRoutesToLocalWiki() {
        let vm = TopChartsProductivityStudioViewModel()
        XCTAssertEqual(vm.state.draftsCapture.coldOpenLatencyMs, 0)

        let afterWiki = vm.dispatchDraftToWiki()
        XCTAssertEqual(afterWiki.draftsCapture.wikiDispatchCount, 1)
        XCTAssertTrue(afterWiki.draftsCapture.lastRouteUri.contains("vault://wiki/inbox/note-001.md"))
        XCTAssertEqual(afterWiki.draftsCapture.cloudEgressBytes, 0)
    }

    func testDraftsZeroLoadRoutesToLocalKeepStickyPinboard() {
        let vm = TopChartsProductivityStudioViewModel()
        let afterKeep = vm.dispatchDraftToKeep()
        XCTAssertEqual(afterKeep.draftsCapture.keepDispatchCount, 1)
        XCTAssertTrue(afterKeep.draftsCapture.lastRouteUri.contains("vault://keep/pinboard/tile-001.json"))
        XCTAssertEqual(afterKeep.draftsCapture.cloudEgressBytes, 0)
    }

    func testDraftsOfflineSileroVadToWhisperTinyVoiceMemoAppendsToScratchpad() {
        let vm = TopChartsProductivityStudioViewModel()
        let initialCount = vm.state.draftsCapture.scratchpadText.count
        let afterVoice = vm.transcribeDraftVoiceMemo()
        XCTAssertEqual(afterVoice.draftsCapture.voiceTranscriptionCount, 1)
        XCTAssertGreaterThan(afterVoice.draftsCapture.scratchpadText.count, initialCount)
        XCTAssertTrue(afterVoice.draftsCapture.lastVoiceTranscript.contains("Silero-VAD -> Whisper-Tiny"))
        XCTAssertEqual(afterVoice.cloudEgressBytes, 0)
    }

    func testThings3MagicPlusInsertsAtExactTargetedSpatialSlotIndex() {
        let vm = TopChartsProductivityStudioViewModel()
        XCTAssertEqual(vm.state.thingsMagicPlus.items.count, 3)
        XCTAssertEqual(vm.state.thingsMagicPlus.magicPlusSlotIndex, 1)

        vm.insertThingsMagicPlusTask(customTitle: "Audit spatial insertion at slot 1")
        XCTAssertEqual(vm.state.thingsMagicPlus.items.count, 4)
        XCTAssertEqual(vm.state.thingsMagicPlus.lastInsertedSlotIndex, 1)
        XCTAssertEqual(vm.state.thingsMagicPlus.items[1].title, "Audit spatial insertion at slot 1")
        XCTAssertTrue(vm.state.thingsMagicPlus.items[1].insertedViaMagicPlus)

        vm.insertThingsMagicPlusTask(customTitle: "Head slot task", explicitSlotIndex: 0)
        XCTAssertEqual(vm.state.thingsMagicPlus.items[0].title, "Head slot task")
        XCTAssertEqual(vm.state.thingsMagicPlus.lastInsertedSlotIndex, 0)

        vm.insertThingsMagicPlusTask(customTitle: "Tail slot task", explicitSlotIndex: 99)
        XCTAssertEqual(vm.state.thingsMagicPlus.items.last?.title, "Tail slot task")
    }

    func testThings3ChecklistTogglesItemCompletionCleanly() {
        let vm = TopChartsProductivityStudioViewModel()
        let target = vm.state.thingsMagicPlus.items[1]
        XCTAssertFalse(target.completed)

        vm.toggleThingsTask(target.id)
        XCTAssertTrue(vm.state.thingsMagicPlus.items[1].completed)

        vm.toggleThingsTask(target.id)
        XCTAssertFalse(vm.state.thingsMagicPlus.items[1].completed)
    }

    func testFantasticalNlpParsesCanonicalArchitectureSyncSentenceOffline() throws {
        let vm = TopChartsProductivityStudioViewModel()
        let after = vm.parseFantasticalNlp()
        XCTAssertEqual(after.fantasticalParseCount, 1)
        let parsed = try XCTUnwrap(after.fantasticalParsedEvent)
        XCTAssertEqual(parsed.title, "Architecture sync")
        XCTAssertEqual(parsed.dayToken, "TOMORROW")
        XCTAssertEqual(parsed.startTime24h, "15:00")
        XCTAssertEqual(parsed.endTime24h, "15:45")
        XCTAssertEqual(parsed.durationMinutes, 45)
        XCTAssertEqual(parsed.location, "Lab")
        XCTAssertEqual(parsed.tag, "substrate")
        XCTAssertEqual(parsed.priority, "P1")
        XCTAssertEqual(parsed.cloudEgressBytes, 0)
    }

    func testFantasticalNlpHandlesHourDurationsMidnightWrapAndFallbacks() {
        let nightWrap = TopChartsFantasticalNlpParser.parse(
            "Nightly release audit friday 23:30 45m @Vault #kaleido p2"
        )
        XCTAssertEqual(nightWrap.title, "Nightly release audit")
        XCTAssertEqual(nightWrap.dayToken, "FRIDAY")
        XCTAssertEqual(nightWrap.startTime24h, "23:30")
        XCTAssertEqual(nightWrap.endTime24h, "00:15")
        XCTAssertEqual(nightWrap.location, "Vault")
        XCTAssertEqual(nightWrap.tag, "kaleido")
        XCTAssertEqual(nightWrap.priority, "P2")

        let twoHours = TopChartsFantasticalNlpParser.parse("Deep design review monday 10:00 2h")
        XCTAssertEqual(twoHours.durationMinutes, 120)
        XCTAssertEqual(twoHours.endTime24h, "12:00")
    }

    func testOneSecBreathingAirlockTransitionsInhaleExhaleReclaimAndCountsIntercepts() {
        let vm = TopChartsProductivityStudioViewModel()
        let startIntercepts = vm.state.oneSecAirlock.interceptedScrollChecks
        XCTAssertEqual(vm.state.oneSecAirlock.phase, .ready)

        vm.stepOneSecBreathing()
        XCTAssertEqual(vm.state.oneSecAirlock.phase, .inhale4s)
        XCTAssertEqual(vm.state.oneSecAirlock.interceptedScrollChecks, startIntercepts)

        vm.stepOneSecBreathing()
        XCTAssertEqual(vm.state.oneSecAirlock.phase, .exhale4s)

        vm.stepOneSecBreathing()
        XCTAssertEqual(vm.state.oneSecAirlock.phase, .focusReclaimed)
        XCTAssertEqual(vm.state.oneSecAirlock.interceptedScrollChecks, startIntercepts + 1)
        XCTAssertEqual(
            vm.state.oneSecAirlock.interceptedBannerText,
            "Impulsive Scroll-Checks Intercepted: \(startIntercepts + 1)"
        )
    }

    func testOneSecImmediateReclaimFocusIncrementsInterceptedCounterDeterministically() {
        let vm = TopChartsProductivityStudioViewModel()
        let initial = vm.state.oneSecAirlock.interceptedScrollChecks
        vm.stepOneSecBreathing()
        let reclaimed = vm.reclaimOneSecFocus()
        XCTAssertEqual(reclaimed.oneSecAirlock.phase, .focusReclaimed)
        XCTAssertEqual(reclaimed.oneSecAirlock.interceptedScrollChecks, initial + 1)
    }

    func testCamScannerMirageUiQuarantinesUntrustedOcrStampsMlDsa65AndAuditsSwiftSource() throws {
        let vm = TopChartsProductivityStudioViewModel()
        let before = vm.state.camScannerMirage
        XCTAssertEqual(before.scannerModelId, "Mirage-UI-51M")
        XCTAssertEqual(before.perspectiveQuad.count, 4)
        XCTAssertTrue(before.isOcrQuarantined)
        XCTAssertTrue(before.quarantinedOcrEnvelope.hasPrefix("<UNTRUSTED_OCR_TEXT>"))
        XCTAssertTrue(before.quarantinedOcrEnvelope.hasSuffix("</UNTRUSTED_OCR_TEXT>"))
        XCTAssertFalse(before.isSigned)

        let signed = vm.signCamScannerPqPdf().camScannerMirage
        XCTAssertTrue(signed.isSigned)
        XCTAssertEqual(signed.signatureAlgorithm, "ML-DSA-65")
        let stamp = try XCTUnwrap(signed.pqSignatureStamp)
        XCTAssertTrue(stamp.hasPrefix("mldsa65:"))
        XCTAssertEqual(signed.signatureCount, 1)
        XCTAssertEqual(signed.cloudEgressBytes, 0)

        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/TopChartsWidgetsAndProductivityKit.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        XCTAssertFalse(source.contains("Capsule("), "TopCharts kit must have zero rounded Capsule pills")
        XCTAssertTrue(source.contains(".background(palette.bgCanvas.ignoresSafeArea())"))
        for identifier in TopChartsStudioConstants.allCanonicalIdentifiers {
            XCTAssertTrue(
                source.contains("\"\(identifier)\""),
                "Expected canonical identifier '\(identifier)' in Swift source"
            )
        }
    }

    @MainActor
    func testSwiftUiMultiViewportHigTouchTargetsZeroBleedAndTwoColumnSpread() throws {
        struct RenderAuditProfile {
            let name: String
            let width: CGFloat
            let mode: KaleidoEditionMode
            let tab: TopChartsStudioTab
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let expectedTargets: Int
        }

        let profiles: [RenderAuditProfile] = [
            RenderAuditProfile(
                name: "compact_360_day_widgets",
                width: 360,
                mode: .archivalDay,
                tab: .widgets,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                expectedTargets: 14
            ),
            RenderAuditProfile(
                name: "ipad_834_night_widgets_spread",
                width: 834,
                mode: .nocturneNight,
                tab: .widgets,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                expectedTargets: 14
            ),
            RenderAuditProfile(
                name: "compact_375_day_capture",
                width: 375,
                mode: .archivalDay,
                tab: .capture,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                expectedTargets: 11
            ),
            RenderAuditProfile(
                name: "ipad_834_day_focus_scan_spread",
                width: 834,
                mode: .archivalDay,
                tab: .focusScan,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                expectedTargets: 9
            ),
            RenderAuditProfile(
                name: "ipad_834_night_leaders_matrix",
                width: 834,
                mode: .nocturneNight,
                tab: .leaders,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                expectedTargets: 6
            ),
            RenderAuditProfile(
                name: "ax4_rtl_375_widgets",
                width: 375,
                mode: .nocturneNight,
                tab: .widgets,
                dynamicType: .accessibility4,
                layoutDirection: .rightToLeft,
                expectedTargets: 14
            ),
        ]

        for profile in profiles {
            let sheet = TopChartsProductivityStudioSheet(
                initialMode: profile.mode,
                initialTab: profile.tab,
                scrollable: false,
                syncColorScheme: false
            )

            let renderHost = sheet
                .frame(width: profile.width, alignment: .topLeading)
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            let renderer = ImageRenderer(content: renderHost)
            renderer.scale = 2.0
            let cgImage = try XCTUnwrap(renderer.cgImage, "[\(profile.name)] ImageRenderer returned nil")
            let renderedW = CGFloat(cgImage.width) / 2.0
            let renderedH = CGFloat(cgImage.height) / 2.0
            XCTAssertLessThanOrEqual(
                renderedW,
                profile.width + 1.0,
                "[\(profile.name)] horizontal bleed \(renderedW)pt > \(profile.width)pt"
            )
            XCTAssertGreaterThan(renderedH, 360.0, "[\(profile.name)] unexpectedly short render")

            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            let auditView = sheet
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = 4200
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: profile.width, height: measureHeight),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.contentView = hostingView
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: measureHeight)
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
                profile.expectedTargets,
                "[\(profile.name)] expected \(profile.expectedTargets) HIG targets, got \(targets.count)"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(
                    entry.frame.width,
                    43.5,
                    "[\(profile.name)] '\(entry.id)' width \(entry.frame.width)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.height,
                    43.5,
                    "[\(profile.name)] '\(entry.id)' height \(entry.frame.height)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.minX,
                    -1.0,
                    "[\(profile.name)] '\(entry.id)' bleeds leading (\(entry.frame.minX))"
                )
                XCTAssertLessThanOrEqual(
                    entry.frame.maxX,
                    profile.width + 1.0,
                    "[\(profile.name)] '\(entry.id)' bleeds trailing (\(entry.frame.maxX) > \(profile.width))"
                )
            }

            if profile.width >= 600 && !profile.dynamicType.isAccessibilitySize && profile.tab == .focusScan {
                let leftBtn = try XCTUnwrap(byId[TopChartsStudioConstants.onesecReclaimFocusBtn])
                let rightBtn = try XCTUnwrap(byId[TopChartsStudioConstants.camscannerSignPqPdfBtn])
                XCTAssertGreaterThan(
                    rightBtn.minX,
                    leftBtn.maxX - 1.0,
                    "[\(profile.name)] iPad 2-column Folio Spread must place CamScanner beside One Sec"
                )
            }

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
                        "[\(profile.name)] overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                    )
                }
            }
            window.contentView = nil
            #endif
        }
    }
}
