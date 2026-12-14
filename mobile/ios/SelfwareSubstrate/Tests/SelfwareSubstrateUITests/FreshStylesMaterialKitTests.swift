import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Fresh Styles SurfaceMaterial & 16-Palette Kit Apple HIG & Parity Test Suite

final class FreshStylesMaterialKitTests: XCTestCase {

    /// Bit-exact SHA-256 parity digest shared 1:1 with Android `FreshStylesMaterialKitUnitTest`.
    private static let expectedCatalogSha256Hex =
        "cd889f92801721abce46ee838fd29ffed92dc0cea2cb4e3eac674d97fb19b7dc"

    // MARK: - 1. Canonical 16 Palettes, 6 Surface Materials, 4 Themes & Parser Contract

    func testCanonical16PalettesAnd6SurfaceMaterialsSchemaAndParsers() {
        let expectedPaletteIds: [String] = [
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
            "eink_monochrome",
        ]
        XCTAssertEqual(PalettePreset.allCases.count, 16)
        XCTAssertEqual(PalettePreset.allCases.map(\.wireId), expectedPaletteIds)
        XCTAssertEqual(PalettePreset.corePresets.count, 10)
        XCTAssertEqual(PalettePreset.freshPresets.count, 6)
        XCTAssertEqual(
            PalettePreset.freshPresets.map(\.wireId),
            [
                "nordic_frost",
                "matcha_studio",
                "terracotta_clay",
                "dieter_industrial",
                "cyber_acid",
                "eink_monochrome",
            ]
        )

        let expectedMaterialIds: [String] = [
            "matte_flat",
            "frosted_glass",
            "hairline_grid",
            "tactile_hardware",
            "paper_grain",
            "eink_flat",
        ]
        XCTAssertEqual(SurfaceMaterial.allCases.count, 6)
        XCTAssertEqual(SurfaceMaterial.allCases.map(\.wireId), expectedMaterialIds)

        let expectedThemeIds: [String] = ["dark", "light", "night_recovery", "hc_a11y"]
        XCTAssertEqual(FreshThemeMode.allCases.count, 4)
        XCTAssertEqual(FreshThemeMode.allCases.map(\.wireId), expectedThemeIds)

        // Strict snake_case wire IDs, zero snake_case in display names, exact #RRGGBB hex tokens
        let wireCharset = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789_")
        let hexCharset = CharacterSet(charactersIn: "0123456789ABCDEF")
        for preset in PalettePreset.allCases {
            XCTAssertTrue(preset.wireId.unicodeScalars.allSatisfy { wireCharset.contains($0) })
            XCTAssertFalse(preset.displayName.contains("_"), "Display name must not expose snake_case")
            XCTAssertEqual(PalettePreset.parse(preset.wireId), preset)
            XCTAssertEqual(PalettePreset.parse(preset.wireId.uppercased().replacingOccurrences(of: "_", with: "-")), preset)

            for theme in FreshThemeMode.allCases {
                let tokens = preset.tokens(for: theme)
                XCTAssertEqual(tokens.preset, preset)
                XCTAssertEqual(tokens.themeMode, theme)
                for hex in tokens.allHexTokens {
                    XCTAssertEqual(hex.count, 7, "Invalid hex '\(hex)' for \(preset.wireId)/\(theme.wireId)")
                    XCTAssertTrue(hex.hasPrefix("#"))
                    let body = String(hex.dropFirst())
                    XCTAssertTrue(
                        body.unicodeScalars.allSatisfy { hexCharset.contains($0) },
                        "Hex '\(hex)' must be uppercase #RRGGBB"
                    )
                }
            }
        }

        for material in SurfaceMaterial.allCases {
            XCTAssertTrue(material.wireId.unicodeScalars.allSatisfy { wireCharset.contains($0) })
            XCTAssertFalse(material.displayName.contains("_"))
            XCTAssertEqual(SurfaceMaterial.parse(material.wireId), material)
            XCTAssertEqual(SurfaceMaterial.parse(material.wireId.replacingOccurrences(of: "_", with: "-")), material)
        }

        // Verify key aliases
        XCTAssertEqual(PalettePreset.parse("nordic"), .nordicFrost)
        XCTAssertEqual(PalettePreset.parse("rams"), .dieterIndustrial)
        XCTAssertEqual(PalettePreset.parse("e-ink"), .einkMonochrome)
        XCTAssertEqual(SurfaceMaterial.parse("ultra_thin_material"), .frostedGlass)
        XCTAssertEqual(SurfaceMaterial.parse("epaper"), .einkFlat)
        XCTAssertEqual(FreshThemeMode.parse("hc-a11y"), .hcA11y)
    }

    // MARK: - 2. WCAG 2.1 AA/AAA Contrast Algebra Across All 64 Theme Matrices & 384 Material Combinations

    func testWcag21AaAndAaaContrastAcrossAll64PaletteThemeMatricesAnd6Materials() {
        // Sanity check mathematical WCAG extremes
        XCTAssertEqual(FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: "#FFFFFF", backgroundHex: "#000000"), 21.0, accuracy: 0.001)
        XCTAssertEqual(FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: "#777777", backgroundHex: "#777777"), 1.0, accuracy: 0.001)

        var totalChecked = 0
        for preset in PalettePreset.allCases {
            for theme in FreshThemeMode.allCases {
                let tokens = preset.tokens(for: theme)
                let requiresAaa = preset.requiresAaa || theme.requiresAaa
                let expectedTextMin: Double = requiresAaa ? 7.0 : 4.5
                let expectedFocusMin: Double = requiresAaa ? 7.0 : 3.0

                let minText = tokens.minimumTextContrastRatio
                XCTAssertGreaterThanOrEqual(
                    minText,
                    expectedTextMin,
                    "\(preset.wireId)/\(theme.wireId) min text contrast \(String(format: "%.2f", minText)):1 < \(expectedTextMin):1"
                )
                let minFocus = tokens.minimumFocusContrastRatio
                XCTAssertGreaterThanOrEqual(
                    minFocus,
                    expectedFocusMin,
                    "\(preset.wireId)/\(theme.wireId) min focus contrast \(String(format: "%.2f", minFocus)):1 < \(expectedFocusMin):1"
                )
                XCTAssertTrue(tokens.isAaCompliant)
                if requiresAaa {
                    XCTAssertTrue(tokens.isAaaCompliant, "\(preset.wireId)/\(theme.wireId) must be AAA compliant")
                    XCTAssertEqual(tokens.wcagComplianceBadge, "AAA")
                }

                // Pure zero-chroma grayscale invariant for eink_monochrome
                if preset == .einkMonochrome {
                    for hex in tokens.allHexTokens {
                        let rgb = try! XCTUnwrap(FreshStylesMaterialKit.parseHexRgb(hex))
                        XCTAssertEqual(rgb.r, rgb.g, accuracy: 1e-9, "eink_monochrome '\(hex)' must be pure grayscale")
                        XCTAssertEqual(rgb.g, rgb.b, accuracy: 1e-9, "eink_monochrome '\(hex)' must be pure grayscale")
                    }
                }

                // Verify effective composited backdrop contrast across all 6 SurfaceMaterials (including frosted_glass!)
                for material in SurfaceMaterial.allCases {
                    let compositedMin = material.effectiveSurfaceContrastRatio(for: tokens)
                    XCTAssertGreaterThanOrEqual(
                        compositedMin,
                        expectedTextMin,
                        "\(preset.wireId)/\(theme.wireId)/\(material.wireId) composited contrast \(String(format: "%.2f", compositedMin)):1 < \(expectedTextMin):1"
                    )
                    totalChecked += 1
                }
            }
        }
        XCTAssertEqual(totalChecked, 16 * 4 * 6)
    }

    // MARK: - 3. Light/Dark Status-Bar Polarity Recommendations & SurfaceMaterial Specs

    func testLightDarkStatusBarPolarityRecommendationsAndMaterialSpecs() {
        for preset in PalettePreset.allCases {
            for theme in FreshThemeMode.allCases {
                let tokens = preset.tokens(for: theme)
                let expectedDarkIcons = (theme == .light)
                XCTAssertEqual(
                    tokens.isDarkSurface,
                    !expectedDarkIcons,
                    "\(preset.wireId)/\(theme.wireId) isDarkSurface mismatch"
                )
                XCTAssertEqual(
                    tokens.prefersDarkStatusBarIcons,
                    expectedDarkIcons,
                    "\(preset.wireId)/\(theme.wireId) luminance-derived status bar polarity mismatch (L=\(tokens.canvasRelativeLuminance))"
                )
                for material in SurfaceMaterial.allCases {
                    XCTAssertEqual(
                        material.prefersDarkStatusBarIcons(for: tokens),
                        expectedDarkIcons,
                        "\(preset.wireId)/\(theme.wireId)/\(material.wireId) composited status bar polarity mismatch"
                    )
                    let selection = FreshStyleSelection(
                        palette: preset,
                        surfaceMaterial: material,
                        themeMode: theme
                    )
                    XCTAssertEqual(selection.prefersDarkStatusBarIcons, expectedDarkIcons)
                    XCTAssertEqual(
                        selection.wireSignature,
                        "pal=\(preset.wireId) mat=\(material.wireId) theme=\(theme.wireId)"
                    )
                }
            }
        }

        // Exact material attribute assertions
        XCTAssertTrue(SurfaceMaterial.frostedGlass.usesPlatformBlur)
        XCTAssertEqual(SurfaceMaterial.frostedGlass.backdropOpacityPct, 78)
        XCTAssertEqual(SurfaceMaterial.frostedGlass.elevationTenths, 60)

        XCTAssertTrue(SurfaceMaterial.hairlineGrid.usesTechnicalGrid)
        XCTAssertEqual(SurfaceMaterial.hairlineGrid.elevationTenths, 0)

        XCTAssertEqual(SurfaceMaterial.tactileHardware.borderWidthTenths, 15)
        XCTAssertEqual(SurfaceMaterial.tactileHardware.bevelOpacityPct, 35)

        XCTAssertTrue(SurfaceMaterial.paperGrain.usesPaperTint)
        XCTAssertEqual(SurfaceMaterial.paperGrain.grainOpacityPct, 6)

        XCTAssertTrue(SurfaceMaterial.einkFlat.prefersReducedMotion)
        XCTAssertEqual(SurfaceMaterial.einkFlat.elevationTenths, 0)
        XCTAssertEqual(SurfaceMaterial.einkFlat.shadowOpacityPct, 0)
        XCTAssertEqual(SurfaceMaterial.einkFlat.borderWidthTenths, 15)
    }

    // MARK: - 4. Bit-Exact Cross-Platform SHA-256 Catalog Parity Hash

    func testBitExactCrossPlatformCatalogSha256ParityHash() {
        let payload = FreshStylesMaterialKit.canonicalCatalogPayload
        let lines = payload.split(separator: "\n")
        XCTAssertEqual(lines.first, Substring(FreshStylesMaterialKit.catalogSchemaVersion))
        XCTAssertEqual(lines.filter { $0.hasPrefix("P|") }.count, 16)
        XCTAssertEqual(lines.filter { $0.hasPrefix("T|") }.count, 64)
        XCTAssertEqual(lines.filter { $0.hasPrefix("M|") }.count, 6)
        XCTAssertEqual(payload.utf8.count, 8102)

        let digest = FreshStylesMaterialKit.catalogSha256Hex
        XCTAssertEqual(digest.count, 64)
        XCTAssertEqual(
            digest,
            Self.expectedCatalogSha256Hex,
            "iOS catalog SHA-256 diverged from canonical cross-platform golden hash!"
        )
        XCTAssertEqual(FreshStylesMaterialKit.catalogSha256Short, String(Self.expectedCatalogSha256Hex.prefix(12)))
    }

    // MARK: - 5. Pure-Value Deck State 1-Tap Selection, Apply, Match Pair & Lossless Undo

    func testDeckStateOneTapSelectionApplyMatchPairAndLosslessUndo() {
        var state = FreshStyleDeckState(
            initialSelection: FreshStyleSelection(
                palette: .nordicFrost,
                surfaceMaterial: .frostedGlass,
                themeMode: .light
            )
        )
        XCTAssertTrue(state.isApplied)
        XCTAssertFalse(state.canUndo)

        state.selectPalette(.cyberAcid)
        XCTAssertEqual(state.selection.palette, .cyberAcid)
        XCTAssertFalse(state.isApplied)
        XCTAssertTrue(state.canUndo)

        state.matchRecommendedPair()
        XCTAssertEqual(state.selection.surfaceMaterial, .hairlineGrid)
        XCTAssertEqual(state.selection.themeMode, .dark)
        XCTAssertFalse(state.selection.prefersDarkStatusBarIcons)

        state.selectMaterial(.tactileHardware)
        XCTAssertEqual(state.selection.surfaceMaterial, .tactileHardware)

        let applied = state.applyCurrentSelection()
        XCTAssertEqual(applied, state.selection)
        XCTAssertTrue(state.isApplied)

        // Lossless undo restores step by step back to initial nordic_frost/frosted_glass/light
        XCTAssertTrue(state.undo())
        XCTAssertEqual(state.selection.surfaceMaterial, .hairlineGrid)
        XCTAssertTrue(state.undo())
        XCTAssertEqual(state.selection.themeMode, .light)
        XCTAssertTrue(state.undo())
        XCTAssertEqual(state.selection.palette, .nordicFrost)
        XCTAssertFalse(state.undo())
    }

    // MARK: - 6. Exhaustive SF Symbol Validation (iOS 16+ / macOS 13+, Zero Invalid Symbols)

    func testAllSfSymbolsAreValidWithZeroForbiddenSymbols() throws {
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let sourceURL = thisFileURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/FreshStylesMaterialKit.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)

        XCTAssertFalse(source.contains("lock.hardware.fill"))
        XCTAssertFalse(source.contains("book.pages.fill"), "book.pages.fill requires iOS 17+; keep iOS 16+ safe")

        let regex = try NSRegularExpression(
            pattern: #"Image\(systemName:\s*(?:[^"?\n]+\?\s*)?"([a-z0-9.]+)"(?:\s*:\s*"([a-z0-9.]+)")?\)"#,
            options: []
        )
        let nsSource = source as NSString
        let matches = regex.matches(in: source, options: [], range: NSRange(location: 0, length: nsSource.length))
        var symbols = Set<String>()
        for m in matches {
            for g in 1..<m.numberOfRanges {
                let r = m.range(at: g)
                if r.location != NSNotFound {
                    symbols.insert(nsSource.substring(with: r))
                }
            }
        }
        for mode in FreshThemeMode.allCases { symbols.insert(mode.sfSymbol) }
        for mat in SurfaceMaterial.allCases { symbols.insert(mat.sfSymbol) }

        XCTAssertGreaterThanOrEqual(symbols.count, 10)
        #if canImport(AppKit)
        for symbol in symbols.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve on Apple platform!"
            )
        }
        #endif
    }

    // MARK: - 7. Real 2x Retina ImageRenderer + NSHostingView HIG Visual Layout Audit (375x812, 834x1194, AX4, RTL)

    @MainActor
    func test2xRetinaHigLayoutAuditAt375x812Ipad834x1194AX4AndRTL() throws {
        // First render standalone FreshStyleSurfaceCard across all 6 SurfaceMaterials at 2x Retina
        for material in SurfaceMaterial.allCases {
            let tokens = PalettePreset.nordicFrost.tokens(for: .light)
            let card = FreshStyleSurfaceCard(tokens: tokens, material: material, isSelected: true) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(material.displayName)
                        .font(.headline)
                        .foregroundStyle(tokens.textPrimaryColor)
                    Text(material.subtitle)
                        .font(.caption)
                        .foregroundStyle(tokens.textSecondaryColor)
                }
            }
            .frame(width: 343)

            let cardRenderer = ImageRenderer(content: card)
            cardRenderer.scale = 2.0
            let cardImg = try XCTUnwrap(
                cardRenderer.cgImage,
                "FreshStyleSurfaceCard failed to render for material '\(material.wireId)'"
            )
            XCTAssertLessThanOrEqual(CGFloat(cardImg.width) / 2.0, 344.0)
            XCTAssertGreaterThan(CGFloat(cardImg.height) / 2.0, 44.0)
        }

        struct AuditProfile {
            let name: String
            let width: CGFloat
            let height: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let selection: FreshStyleSelection
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "iphone_375x812_nordic_frost_frosted_glass",
                width: 375,
                height: 812,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                selection: FreshStyleSelection(palette: .nordicFrost, surfaceMaterial: .frostedGlass, themeMode: .light)
            ),
            AuditProfile(
                name: "ipad_834x1194_bento_cyber_acid_hairline_grid",
                width: 834,
                height: 1194,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                selection: FreshStyleSelection(palette: .cyberAcid, surfaceMaterial: .hairlineGrid, themeMode: .dark)
            ),
            AuditProfile(
                name: "iphone_375x812_AX4_eink_monochrome_eink_flat",
                width: 375,
                height: 812,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                selection: FreshStyleSelection(palette: .einkMonochrome, surfaceMaterial: .einkFlat, themeMode: .light)
            ),
            AuditProfile(
                name: "iphone_375x812_RTL_terracotta_clay_paper_grain",
                width: 375,
                height: 812,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                selection: FreshStyleSelection(palette: .terracottaClay, surfaceMaterial: .paperGrain, themeMode: .light)
            ),
            AuditProfile(
                name: "iphone_375x812_hc_a11y_dieter_industrial_tactile",
                width: 375,
                height: 812,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                selection: FreshStyleSelection(palette: .dieterIndustrial, surfaceMaterial: .tactileHardware, themeMode: .hcA11y)
            ),
        ]

        let expectedTargetCount = 16 + 6 + 4 + 2 // 16 palettes + 6 materials + 4 themes + apply + match pair

        for profile in profiles {
            let deck = FreshStylePreviewDeck(
                initialSelection: profile.selection,
                scrollable: false,
                syncColorScheme: false
            )

            // 1. 2x Retina ImageRenderer CGImage audit (zero horizontal viewport bleed)
            let hostedForRender = deck
                .frame(width: profile.width, alignment: .topLeading)
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            let renderer = ImageRenderer(content: hostedForRender)
            renderer.scale = 2.0
            let cgImage = try XCTUnwrap(
                renderer.cgImage,
                "[\(profile.name)]: ImageRenderer returned nil CGImage"
            )
            let renderedWidthPt = CGFloat(cgImage.width) / 2.0
            let renderedHeightPt = CGFloat(cgImage.height) / 2.0
            XCTAssertLessThanOrEqual(
                renderedWidthPt,
                profile.width + 1.0,
                "[\(profile.name)]: horizontal viewport bleed (\(renderedWidthPt)pt > \(profile.width)pt)"
            )
            XCTAssertGreaterThan(renderedHeightPt, 350.0, "[\(profile.name)]: rendered view unexpectedly short")

            // 2. NSHostingView + NSWindow interactive touch-target geometry audit (>= 44pt, 0 bleed, 0 overlap)
            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            let auditView = deck
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = max(profile.height, 4200)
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
                "[\(profile.name)]: fittingSize.width \(fitted.width)pt bleeds past \(profile.width)pt"
            )

            let finalHeight = max(measureHeight, fitted.height + 32)
            window.setContentSize(NSSize(width: profile.width, height: finalHeight))
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: finalHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            var byId: [String: CGRect] = [:]
            for item in capturedRects where item.frame.width > 0 || item.frame.height > 0 {
                byId[item.id] = item.frame
            }
            let targets = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }

            XCTAssertEqual(
                targets.count,
                expectedTargetCount,
                "[\(profile.name)]: expected \(expectedTargetCount) interactive targets, found \(targets.count)"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(
                    entry.frame.width,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' width \(entry.frame.width)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.height,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' height \(entry.frame.height)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.minX,
                    -1.0,
                    "[\(profile.name)]: control '\(entry.id)' bleeds past leading edge (\(entry.frame.minX))"
                )
                XCTAssertLessThanOrEqual(
                    entry.frame.maxX,
                    profile.width + 1.0,
                    "[\(profile.name)]: control '\(entry.id)' bleeds past trailing edge (\(entry.frame.maxX) > \(profile.width))"
                )
            }

            // On iPad 834x1194 Bento, right palette catalog sits beside left live preview column
            if profile.width >= 700 {
                let leftCta = try XCTUnwrap(byId["fresh_apply_cta"])
                let rightPalette = try XCTUnwrap(byId["fresh_palette_nordic_frost"])
                XCTAssertGreaterThan(
                    rightPalette.minX,
                    leftCta.maxX - 1.0,
                    "[\(profile.name)]: iPad Bento must place palette column beside preview column"
                )
            }

            // On AX4, verify 1-column reflow (e.g. nordic_frost and matcha_studio stack vertically)
            if profile.dynamicType.isAccessibilitySize {
                let firstPal = try XCTUnwrap(byId["fresh_palette_nordic_frost"])
                let secondPal = try XCTUnwrap(byId["fresh_palette_matcha_studio"])
                XCTAssertGreaterThanOrEqual(
                    secondPal.minY,
                    firstPal.maxY - 1.0,
                    "[\(profile.name)]: AX4 must reflow palette tiles into single vertical stack"
                )
            }

            // Zero pairwise overlap across all 28 interactive touch targets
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
                        "[\(profile.name)]: overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                    )
                }
            }
            window.contentView = nil
            #endif
        }
    }
}
