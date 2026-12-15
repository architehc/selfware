import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Neo-Archival Color E-Ink Day & Nocturne Intaglio Night Test Suite

final class KaleidoArchivalDayNightTests: XCTestCase {

    /// Bit-exact SHA-256 parity digest shared 1:1 with Android `KaleidoArchivalDayNightUnitTest`.
    private static let expectedCatalogSha256Hex =
        "dbe86ea23389fb597a4d4b18aacc22646c4bf7fce7775cc37e3c7c4049d18844"

    func testEditionModeAndSubPlateWireContractsAndCaseInsensitiveParsers() {
        XCTAssertEqual(KaleidoEditionMode.allCases.count, 2)
        XCTAssertEqual(
            KaleidoEditionMode.allCases.map(\.wireId),
            ["archival_day", "nocturne_night"]
        )
        XCTAssertEqual(KaleidoEditionMode.ARCHIVAL_DAY, .archivalDay)
        XCTAssertEqual(KaleidoEditionMode.NOCTURNE_NIGHT, .nocturneNight)
        XCTAssertEqual(KaleidoEditionMode.archivalDay.displayName, "Kaleido Archival Day")
        XCTAssertEqual(KaleidoEditionMode.nocturneNight.displayName, "Nocturne Intaglio Night")

        XCTAssertEqual(KaleidoEditionMode.parse("archival_day"), .archivalDay)
        XCTAssertEqual(KaleidoEditionMode.parse("ARCHIVAL-DAY"), .archivalDay)
        XCTAssertEqual(KaleidoEditionMode.parse("day"), .archivalDay)
        XCTAssertEqual(KaleidoEditionMode.parse("nocturne_night"), .nocturneNight)
        XCTAssertEqual(KaleidoEditionMode.parse("night"), .nocturneNight)
        XCTAssertNil(KaleidoEditionMode.parse("neon_vaporwave"))

        XCTAssertEqual(KaleidoAccentSubPlate.allCases.count, 2)
        XCTAssertEqual(
            KaleidoAccentSubPlate.allCases.map(\.wireId),
            ["florentine_letterpress", "horological_observatory"]
        )
        XCTAssertEqual(
            KaleidoAccentSubPlate.parse("florentine-letterpress"),
            .florentineLetterpress
        )
        XCTAssertEqual(
            KaleidoAccentSubPlate.parse("observatory"),
            .horologicalObservatory
        )
        XCTAssertNil(KaleidoAccentSubPlate.parse(""))
    }

    func testArchivalDayExactHexTokensAndWcagAaaContrastProofs() {
        let day = KaleidoPaletteTokens.resolve(
            mode: .archivalDay,
            subPlate: .florentineLetterpress
        )
        XCTAssertEqual(day.canvasHex, "#F4EFE4")
        XCTAssertEqual(day.plateHex, "#FAF7F0")
        XCTAssertEqual(day.primaryInkHex, "#161513")
        XCTAssertEqual(day.secondaryInkHex, "#3D3932")
        XCTAssertEqual(day.frameHex, "#1B1917")
        XCTAssertEqual(day.shadowHex, "#1B1917")
        XCTAssertEqual(day.foxSealHex, "#A62B22")
        XCTAssertEqual(day.cobaltOrUltramarineHex, "#19445C")
        XCTAssertEqual(day.verdigrisOrCeladonHex, "#1E5647")
        XCTAssertEqual(day.brassOrLumenGoldHex, "#6E4B11")

        // Iron-gall primary ink >= 14.8:1 WCAG AAA on canvas & plate
        XCTAssertGreaterThanOrEqual(day.primaryOnCanvasContrast, 14.8)
        XCTAssertGreaterThanOrEqual(day.primaryOnPlateContrast, 14.8)

        // Secondary ink >= 9.4:1 WCAG AAA on canvas & plate
        XCTAssertGreaterThanOrEqual(day.secondaryOnCanvasContrast, 9.4)
        XCTAssertGreaterThanOrEqual(day.secondaryOnPlateContrast, 9.4)

        // Venetian Cinnabar Fox Wax Stamp relief contrast >= 7.0:1 AAA
        let sealReliefRatio = KaleidoColorMath.wcagContrastRatio(
            foregroundHex: day.foxSealReliefHex,
            backgroundHex: day.foxSealHex
        )
        XCTAssertGreaterThanOrEqual(sealReliefRatio, 7.0)

        // Prussian Cobalt, Verdigris Patina, and Ochre Brass on Folio Plate >= 7.0:1 AAA
        XCTAssertGreaterThanOrEqual(
            KaleidoColorMath.wcagContrastRatio(foregroundHex: "#19445C", backgroundHex: "#FAF7F0"),
            7.0
        )
        XCTAssertGreaterThanOrEqual(
            KaleidoColorMath.wcagContrastRatio(foregroundHex: "#1E5647", backgroundHex: "#FAF7F0"),
            7.0
        )
        XCTAssertGreaterThanOrEqual(
            KaleidoColorMath.wcagContrastRatio(foregroundHex: "#6E4B11", backgroundHex: "#FAF7F0"),
            7.0
        )
    }

    func testNocturneNightExactHexTokensAndWcagAaaContrastProofs() {
        let night = KaleidoPaletteTokens.resolve(
            mode: .nocturneNight,
            subPlate: .florentineLetterpress
        )
        XCTAssertEqual(night.canvasHex, "#101210")
        XCTAssertEqual(night.plateHex, "#171A17")
        XCTAssertEqual(night.primaryInkHex, "#ECE6D8")
        XCTAssertEqual(night.secondaryInkHex, "#BDB5A2")
        XCTAssertEqual(night.frameHex, "#7A6C4D")
        XCTAssertEqual(night.shadowHex, "#070807")
        XCTAssertEqual(night.foxSealHex, "#E06D58")
        XCTAssertEqual(night.brassOrLumenGoldHex, "#DFB45A")
        XCTAssertEqual(night.verdigrisOrCeladonHex, "#72BEAA")
        XCTAssertEqual(night.cobaltOrUltramarineHex, "#85B2D6")

        // Warm bone-vellum primary ink >= 13.8:1 WCAG AAA on canvas & plate
        XCTAssertGreaterThanOrEqual(night.primaryOnCanvasContrast, 13.8)
        XCTAssertGreaterThanOrEqual(night.primaryOnPlateContrast, 13.8)

        // Secondary ink >= 8.2:1 WCAG AAA on canvas & plate
        XCTAssertGreaterThanOrEqual(night.secondaryOnCanvasContrast, 8.2)
        XCTAssertGreaterThanOrEqual(night.secondaryOnPlateContrast, 8.2)

        // Horological Lumen Gold #DFB45A with #101210 ink >= 9.5:1 WCAG AAA
        XCTAssertGreaterThanOrEqual(
            KaleidoColorMath.wcagContrastRatio(foregroundHex: "#DFB45A", backgroundHex: "#101210"),
            9.5
        )

        // Mineral Celadon & Slate Ultramarine on #171A17 plate >= 7.0:1 AAA
        XCTAssertGreaterThanOrEqual(
            KaleidoColorMath.wcagContrastRatio(foregroundHex: "#72BEAA", backgroundHex: "#171A17"),
            7.0
        )
        XCTAssertGreaterThanOrEqual(
            KaleidoColorMath.wcagContrastRatio(foregroundHex: "#85B2D6", backgroundHex: "#171A17"),
            7.0
        )

        // Etched antique-brass frame clears WCAG 1.4.11 non-text UI border (>= 3.0:1)
        XCTAssertGreaterThanOrEqual(night.frameOnPlateContrast, 3.0)
    }

    func testAllFourEditionAndSubPlateCombinationsPassStrictWcagAaaMinimum7To1() {
        let hexCharset = CharacterSet(charactersIn: "0123456789ABCDEF")
        for mode in KaleidoEditionMode.allCases {
            for subPlate in KaleidoAccentSubPlate.allCases {
                let tokens = KaleidoPaletteTokens.resolve(mode: mode, subPlate: subPlate)
                for hex in tokens.allHexTokens {
                    XCTAssertEqual(hex.count, 7)
                    XCTAssertTrue(hex.hasPrefix("#"))
                    XCTAssertTrue(String(hex.dropFirst()).unicodeScalars.allSatisfy { hexCharset.contains($0) })
                    XCTAssertNotNil(KaleidoColorMath.parseHexRgb(hex))
                }
                XCTAssertGreaterThanOrEqual(
                    tokens.minimumTextContrastRatio,
                    7.0,
                    "\(mode.wireId)/\(subPlate.wireId) min contrast \(tokens.minimumTextContrastRatio) < 7.0:1 AAA"
                )
                XCTAssertTrue(tokens.isWcagAaaCompliant)
            }
        }
    }

    func testDayToNightCanvasAndPlateLuminanceDeltaExceeds072Threshold() {
        let canvasDelta = KaleidoColorMath.dayNightCanvasLuminanceDelta
        let plateDelta = KaleidoColorMath.dayNightPlateLuminanceDelta
        XCTAssertGreaterThanOrEqual(canvasDelta, 0.72)
        XCTAssertGreaterThanOrEqual(plateDelta, 0.72)
        XCTAssertGreaterThan(canvasDelta, 0.85)
        XCTAssertGreaterThan(plateDelta, 0.90)
    }

    func testSharpEdgeCornerRadiusFrameAndHardShadowInvariantsZeroPills() throws {
        XCTAssertEqual(KaleidoArchivalConstants.plateCornerRadiusPt, 0)
        XCTAssertEqual(KaleidoArchivalConstants.stampCornerRadiusPt, 2)
        XCTAssertEqual(KaleidoArchivalConstants.frameBorderWidthPt, 1)
        XCTAssertEqual(KaleidoArchivalConstants.letterpressShadowOffsetPt, 2)

        for mode in KaleidoEditionMode.allCases {
            let tokens = KaleidoPaletteTokens.resolve(mode: mode)
            XCTAssertLessThanOrEqual(tokens.plateCornerRadiusPt, 2)
            XCTAssertLessThanOrEqual(tokens.stampCornerRadiusPt, 2)
            XCTAssertEqual(tokens.plateCornerRadiusPt, 0)
            XCTAssertEqual(tokens.stampCornerRadiusPt, 2)
            XCTAssertEqual(tokens.frameBorderWidthPt, 1)
            XCTAssertEqual(tokens.shadowOffsetPt, 2)
        }

        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/KaleidoArchivalDayNightKit.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        XCTAssertFalse(source.contains("Capsule("), "Kaleido kit must have zero rounded Capsule pills")
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idStudioSheet))
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idStudioScrollView))
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idCloseButton))
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idModeDayBtn))
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idModeNightBtn))
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idFolioEnablementCard))
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idFolioChronometerCard))
        XCTAssertTrue(source.contains(KaleidoArchivalConstants.idWcagProofCard))
    }

    func testStatusBarIconPolarityMatchesDayAndNightCanvasLuminance() {
        let dayTokens = KaleidoPaletteTokens.resolve(mode: .archivalDay)
        let nightTokens = KaleidoPaletteTokens.resolve(mode: .nocturneNight)

        XCTAssertTrue(KaleidoEditionMode.archivalDay.prefersDarkStatusBarIcons)
        XCTAssertTrue(dayTokens.prefersDarkStatusBarIcons)
        XCTAssertFalse(KaleidoEditionMode.archivalDay.isNight)

        XCTAssertFalse(KaleidoEditionMode.nocturneNight.prefersDarkStatusBarIcons)
        XCTAssertFalse(nightTokens.prefersDarkStatusBarIcons)
        XCTAssertTrue(KaleidoEditionMode.nocturneNight.isNight)
    }

    func testCanonicalEndpointAndLocalStackEnablementLedgerEntriesAndZeroEgress() {
        let ledger = KaleidoEnablementEntry.canonicalLocalStackLedger
        XCTAssertEqual(ledger.count, 4)
        XCTAssertEqual(
            ledger.map(\.endpointToken),
            [
                "127.0.0.1:8787 RUST",
                "127.0.0.1:11434 OLLAMA",
                "OPENROUTER ZDR [DENY]",
                "4-BIT KV LOCKED",
            ]
        )
        let zdr = ledger.first { $0.id == "openrouter_zdr" }
        XCTAssertEqual(zdr?.isFailClosedDeny, true)
        XCTAssertEqual(KaleidoArchivalConstants.cloudEgressBytes, 0)
    }

    func testHorologicalChronometerSteppingWrapAroundCardinalDirectionsAnd60TickBezel() {
        XCTAssertEqual(KaleidoOctagonalCrestGeometry.chronometerTotalTicks, 60)
        XCTAssertEqual(KaleidoOctagonalCrestGeometry.chronometerHourTicks, 12)
        XCTAssertEqual(KaleidoOctagonalCrestGeometry.chronometerCardinalTicks, 4)

        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(0), "N")
        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(45), "NE")
        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(90), "E")
        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(135), "SE")
        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(180), "S")
        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(225), "SW")
        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(270), "W")
        XCTAssertEqual(KaleidoChronometerReading.cardinalForAzimuth(315), "NW")

        var state = KaleidoStudioState(azimuthDegrees: 345, beatSequence: 1)
        state.stepChronometer(deltaDegrees: 15)
        XCTAssertEqual(state.azimuthDegrees, 0)
        XCTAssertEqual(state.beatSequence, 2)
        XCTAssertEqual(state.chronometerReading.formattedBearing, "000° N")
        XCTAssertEqual(state.chronometerReading.formattedPressure, "1013.2 hPa")
    }

    func testEngravedOctagonalFoxSealCrestGeometryIsEightSidedBoundedAndSymmetric() {
        let oct = KaleidoOctagonalCrestGeometry.octagonVertices()
        XCTAssertEqual(oct.count, 8)
        for pt in oct {
            XCTAssertGreaterThanOrEqual(pt.x, 0.0)
            XCTAssertLessThanOrEqual(pt.x, 1.0)
            XCTAssertGreaterThanOrEqual(pt.y, 0.0)
            XCTAssertLessThanOrEqual(pt.y, 1.0)
        }
        let fox = KaleidoOctagonalCrestGeometry.foxReliefPolygon
        XCTAssertEqual(fox.count, 10)
        XCTAssertEqual(fox[0].x, 0.50, accuracy: 1e-9)
        XCTAssertEqual(fox[5].x, 0.50, accuracy: 1e-9)
        XCTAssertEqual(1.0 - fox[1].x, fox[9].x, accuracy: 1e-9)
        XCTAssertEqual(fox[1].y, fox[9].y, accuracy: 1e-9)
    }

    func testResponsiveFolioSpreadRegularSizeClassIpadVsCompact360Pt375PtPhoneAndAX4() {
        // Compact size class or < 600pt phones always render 1-column Folio
        XCTAssertEqual(
            KaleidoFolioLayoutResolver.resolveFolioColumns(widthPt: 360, isRegularHorizontalClass: false),
            1
        )
        XCTAssertEqual(
            KaleidoFolioLayoutResolver.resolveFolioColumns(widthPt: 375, isRegularHorizontalClass: false),
            1
        )
        XCTAssertEqual(
            KaleidoFolioLayoutResolver.resolveFolioColumns(widthPt: 375, isRegularHorizontalClass: nil),
            1
        )

        // Regular size class on iPadOS (or >= 600pt desktop/tablet) renders 2-column Folio Spread
        XCTAssertEqual(
            KaleidoFolioLayoutResolver.resolveFolioColumns(widthPt: 768, isRegularHorizontalClass: true),
            2
        )
        XCTAssertEqual(
            KaleidoFolioLayoutResolver.resolveFolioColumns(widthPt: 834, isRegularHorizontalClass: true),
            2
        )
        XCTAssertEqual(
            KaleidoFolioLayoutResolver.resolveFolioColumns(widthPt: 600, isRegularHorizontalClass: nil),
            2
        )

        // AX Dynamic Type collapses narrow tablets (< 840pt) to 1-column Folio
        XCTAssertEqual(
            KaleidoFolioLayoutResolver.resolveFolioColumns(
                widthPt: 768,
                isRegularHorizontalClass: true,
                isAccessibilityType: true
            ),
            1
        )
    }

    func testStudioStateOneTapDayNightFlipSubPlateSwitchStampAndProofRows() {
        var state = KaleidoStudioState()
        XCTAssertEqual(state.mode, .archivalDay)
        XCTAssertEqual(state.subPlate, .florentineLetterpress)
        XCTAssertTrue(state.isCurrentSelectionApplied)
        XCTAssertEqual(state.cloudEgressBytes, 0)

        let dayLum = state.tokens.canvasRelativeLuminance
        state.toggleDayNight()
        XCTAssertEqual(state.mode, .nocturneNight)
        XCTAssertFalse(state.isCurrentSelectionApplied)
        let nightLum = state.tokens.canvasRelativeLuminance
        XCTAssertGreaterThanOrEqual(abs(dayLum - nightLum), 0.72)

        state.selectSubPlate(.horologicalObservatory)
        XCTAssertEqual(state.subPlate, .horologicalObservatory)
        XCTAssertEqual(
            state.selection.wireSignature,
            "edition=nocturne_night subplate=horological_observatory"
        )

        state.verifyLocalEnablementLedger()
        XCTAssertEqual(state.ledgerVerificationCount, 2)
        XCTAssertEqual(state.cloudEgressBytes, 0)

        let applied = state.applyEdition()
        XCTAssertEqual(applied, state.selection)
        XCTAssertTrue(state.isCurrentSelectionApplied)

        let proofRows = state.wcagProofRows
        XCTAssertEqual(proofRows.count, 6)
        for row in proofRows {
            XCTAssertTrue(row.passesAaa, "\(row.tokenPairLabel) failed AAA")
            XCTAssertGreaterThanOrEqual(row.measuredRatio, 7.0)
            XCTAssertEqual(row.verdictStamp, "AAA PASS")
        }
    }

    func testBitExactCrossPlatformCatalogSha256ParityHashMatchesAndroid() {
        let payload = KaleidoColorMath.canonicalTokenCatalogPayload
        let lines = payload.split(separator: "\n")
        XCTAssertEqual(lines.count, 5)
        XCTAssertTrue(lines[0].hasPrefix(KaleidoArchivalConstants.schemaVersion))
        XCTAssertEqual(lines.filter { $0.hasPrefix("K|") }.count, 4)
        XCTAssertEqual(payload.utf8.count, 773)
        XCTAssertEqual(KaleidoColorMath.catalogSha256Hex, Self.expectedCatalogSha256Hex)
        XCTAssertEqual(
            KaleidoColorMath.catalogSha256Short,
            String(Self.expectedCatalogSha256Hex.prefix(12))
        )
    }

    func testAllKaleidoSfSymbolsResolveCleanlyOnApplePlatform() {
        let symbols: Set<String> = [
            KaleidoEditionMode.archivalDay.sfSymbol,
            KaleidoEditionMode.nocturneNight.sfSymbol,
            KaleidoAccentSubPlate.florentineLetterpress.sfSymbol,
            KaleidoAccentSubPlate.horologicalObservatory.sfSymbol,
            "xmark",
            "checkmark.seal.fill",
            "location.north.line.fill",
        ]
        #if canImport(AppKit)
        for symbol in symbols.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve!"
            )
        }
        #endif
    }

    @MainActor
    func test2xRetinaRenderAndHigTouchTargetAuditAcross360Pt375PtIpad834PtAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let height: CGFloat
            let mode: KaleidoEditionMode
            let subPlate: KaleidoAccentSubPlate
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "phone_360pt_archival_day_florentine",
                width: 360,
                height: 800,
                mode: .archivalDay,
                subPlate: .florentineLetterpress,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_nocturne_night_observatory",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                subPlate: .horologicalObservatory,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_834pt_2col_folio_spread_day",
                width: 834,
                height: 1194,
                mode: .archivalDay,
                subPlate: .horologicalObservatory,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_AX4_nocturne_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                subPlate: .florentineLetterpress,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_RTL_archival_day",
                width: 375,
                height: 812,
                mode: .archivalDay,
                subPlate: .florentineLetterpress,
                dynamicType: .large,
                layoutDirection: .rightToLeft
            ),
        ]

        let expectedTargetCount = 8

        for profile in profiles {
            let sheet = KaleidoArchivalDayNightStudioSheet(
                initialMode: profile.mode,
                initialSubPlate: profile.subPlate,
                scrollable: false,
                syncColorScheme: false
            )

            // 1. 2x Retina ImageRenderer audit (zero horizontal bleed)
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
            XCTAssertGreaterThan(renderedH, 400.0, "[\(profile.name)] unexpectedly short render")

            // 2. NSHostingView HIG >= 44pt touch target, zero-overlap & 2-column Folio Spread geometry audit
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
            let measureHeight: CGFloat = max(profile.height, 3600)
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

            let fitted = hostingView.fittingSize
            XCTAssertLessThanOrEqual(
                fitted.width,
                profile.width + 1.5,
                "[\(profile.name)] fittingSize.width \(fitted.width)pt bleeds past \(profile.width)pt"
            )

            let finalHeight = max(measureHeight, fitted.height + 32)
            window.setContentSize(NSSize(width: profile.width, height: finalHeight))
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: finalHeight)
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
                expectedTargetCount,
                "[\(profile.name)] expected \(expectedTargetCount) HIG targets, got \(targets.count)"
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

            // Verify 2-column Folio Spread on iPad 834pt places Chronometer card beside Enablement Ledger card
            if profile.width >= 600 && !profile.dynamicType.isAccessibilitySize {
                let leftLedgerBtn = try XCTUnwrap(byId[KaleidoArchivalConstants.idVerifyLedgerBtn])
                let rightChronoBtn = try XCTUnwrap(byId[KaleidoArchivalConstants.idChronometerStepBtn])
                XCTAssertGreaterThan(
                    rightChronoBtn.minX,
                    leftLedgerBtn.maxX - 1.0,
                    "[\(profile.name)] iPad Folio Spread must place Chronometer column beside Enablement column"
                )
            }

            // Zero pairwise touch-target overlap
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

        // Also verify default scrollable sheet constructs & renders cleanly
        let scrollableSheet = KaleidoArchivalDayNightStudioSheet(syncColorScheme: false)
            .frame(width: 375, height: 812)
        let scrollRenderer = ImageRenderer(content: scrollableSheet)
        scrollRenderer.scale = 2.0
        XCTAssertNotNil(scrollRenderer.cgImage)
    }
}
