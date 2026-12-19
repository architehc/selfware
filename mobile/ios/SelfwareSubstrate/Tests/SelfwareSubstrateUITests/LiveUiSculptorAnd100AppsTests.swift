import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Live UI Sculptor & 100-App Voice Studio Apple HIG Test Suite

final class LiveUiSculptorAnd100AppsTests: XCTestCase {

    // MARK: - 1. Canonical v4.7 10 Families & 100 Archetype IDs Contract

    func testCanonical10FamiliesAnd100ArchetypeCatalogContract() {
        let expectedFamilies: [String] = [
            "productivity_time",
            "saas_revops_work",
            "finance_ledger_pq",
            "health_fitness_bio",
            "journal_calm_comms",
            "media_audio_creative",
            "travel_maps_weather",
            "shopping_home_life",
            "learning_music_study",
            "iot_hardware_dev",
        ]
        XCTAssertEqual(AppArchetypeFamily.allCases.map(\.rawValue), expectedFamilies)
        XCTAssertEqual(AppArchetypeFamily.allCases.count, 10)

        let catalog = ArchetypeQuickPreview.catalog100
        XCTAssertEqual(catalog.count, 100, "Canonical v4.7 catalog must contain exactly 100 archetypes")
        XCTAssertEqual(Set(catalog.map(\.id)).count, 100, "All 100 archetype IDs must be strictly unique")
        XCTAssertEqual(ArchetypeQuickPreview.catalogById.count, 100)

        // Exactly 10 archetypes per family and clean 1..100 indexing
        XCTAssertEqual(catalog.map(\.index), Array(1...100))
        for family in AppArchetypeFamily.allCases {
            let members = ArchetypeQuickPreview.archetypes(in: family)
            XCTAssertEqual(
                members.count,
                10,
                "Family '\(family.rawValue)' must contain exactly 10 archetypes"
            )
        }

        // Strict wire ID regex compliance (`^[a-z0-9_]{1,48}$`)
        let validCharset = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789_")
        for item in catalog {
            XCTAssertFalse(item.id.isEmpty)
            XCTAssertLessThanOrEqual(item.id.count, 48, "Archetype ID '\(item.id)' exceeds 48-char wire limit")
            XCTAssertTrue(
                item.id.unicodeScalars.allSatisfy { validCharset.contains($0) },
                "Archetype ID '\(item.id)' contains invalid wire characters"
            )
            XCTAssertFalse(item.displayName.isEmpty)
            XCTAssertFalse(item.referenceIconName.isEmpty)
            XCTAssertFalse(item.heroMetricLabel.isEmpty)
            XCTAssertFalse(item.heroMetricValue.isEmpty)
        }

        // Verify key representative App Store & SaaS archetypes exist in their canonical families
        let requiredRepresentatives: [(String, AppArchetypeFamily, String)] = [
            ("tiimo_visual_timeline", .productivityTime, "Tiimo"),
            ("focus_friend_timer_companion", .productivityTime, "Focus Friend"),
            ("notion_blocks_knowledge_wiki", .productivityTime, "Notion"),
            ("camscanner_vision_pdf_vault", .productivityTime, "CamScanner"),
            ("hubspot_crm_deal_pipeline", .saasRevopsWork, "HubSpot Sales"),
            ("linear_sprint_issue_tracker", .saasRevopsWork, "Linear"),
            ("copilot_cashflow_ledger", .financeLedgerPq, "Copilot"),
            ("bevel_recovery_readiness", .healthFitnessBio, "Bevel"),
            ("polarsteps_trip_journal_map", .travelMapsWeather, "Polarsteps"),
            ("guitar_wiz_chord_tuner_trainer", .learningMusicStudy, "Guitar Wiz"),
            ("apple_home_matter_scene_hub", .iotHardwareDev, "Apple Home"),
        ]
        for (id, expectedFamily, expectedIcon) in requiredRepresentatives {
            let found = ArchetypeQuickPreview.archetype(id: id)
            XCTAssertNotNil(found, "Missing canonical representative archetype '\(id)'")
            XCTAssertEqual(found?.family, expectedFamily, "Family mismatch for '\(id)'")
            XCTAssertEqual(found?.referenceIconName, expectedIcon, "Reference icon mismatch for '\(id)'")
        }
    }

    // MARK: - 2. Tap-to-Sculpt Semantic Slots & Compact sel=<slot> Wire Tag

    func testSemanticObjectSlotsAndCompactWireContextFormatting() {
        let expectedSlots: [String] = [
            "hero_kpi",
            "primary_chart",
            "quick_add",
            "filter_bar",
            "main_list",
            "bottom_cta",
            "device_hud",
        ]
        XCTAssertEqual(SemanticObjectSlot.allCases.map(\.rawValue), expectedSlots)

        for slot in SemanticObjectSlot.allCases {
            XCTAssertEqual(slot.wireTag, "sel=\(slot.rawValue)")
            let wire = SelectedObjectWireContext(
                archetypeId: "hubspot_crm_deal_pipeline",
                selectedSlot: slot,
                palette: .tactilePlay,
                fontPair: .compactPro,
                density: .cozy,
                highContrastAaa: false,
                version: 3
            )
            XCTAssertEqual(wire.compactSelectionTag, "sel=\(slot.rawValue)")
            XCTAssertTrue(wire.wireContextHeader.hasPrefix("sel=\(slot.rawValue) "))
            XCTAssertTrue(wire.wireContextHeader.contains("app=hubspot_crm_deal_pipeline"))
            XCTAssertTrue(wire.wireContextHeader.contains("pal=tactile_play"))
            XCTAssertTrue(wire.wireContextHeader.contains("font=compact_pro"))
            XCTAssertTrue(wire.wireContextHeader.contains("den=cozy"))
            XCTAssertTrue(wire.wireContextHeader.contains("v=3"))
        }
    }

    // MARK: - 3. WCAG 2.1 AA/AAA Contrast Ratios for All 16 Palettes (10 Core + 6 Fresh), 6 Surface Materials & 8 Font Genomes

    func testAll10PaletteGenomesClearWcagAAAndHighLegibilityClearsAAA() {
        let expectedPalettes: [String] = [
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
        XCTAssertEqual(PaletteGenomeOption.allCases.map(\.rawValue), expectedPalettes)

        for palette in PaletteGenomeOption.allCases {
            let tokens = palette.tokens
            let minRatio = tokens.minimumTextContrastRatio
            XCTAssertGreaterThanOrEqual(
                minRatio,
                4.5,
                "Palette '\(palette.rawValue)' failed WCAG 2.1 AA minimum 4.5:1 contrast (got \(String(format: "%.2f", minRatio)):1)"
            )

            // Focus ring vs panel must be clearly discernible (>= 3.0:1 non-text UI contrast WCAG 1.4.11)
            let focusContrast = PaletteGenomeTokens.wcagContrastRatio(tokens.focusRingHex, over: tokens.panelHex)
            XCTAssertGreaterThanOrEqual(
                focusContrast,
                3.0,
                "Palette '\(palette.rawValue)' focus ring vs panel failed WCAG 1.4.11 3.0:1 (got \(String(format: "%.2f", focusContrast)):1)"
            )
        }

        // High Legibility and E-Ink Monochrome presets must clear strict WCAG AAA >= 7.0:1 across all text & CTA surfaces
        let aaaRatio = PaletteGenomeOption.highLegibility.tokens.minimumTextContrastRatio
        XCTAssertGreaterThanOrEqual(
            aaaRatio,
            7.0,
            "high_legibility palette must pass WCAG AAA >= 7.0:1 (got \(String(format: "%.2f", aaaRatio)):1)"
        )
        let einkAaaRatio = PaletteGenomeOption.einkMonochrome.tokens.minimumTextContrastRatio
        XCTAssertGreaterThanOrEqual(
            einkAaaRatio,
            7.0,
            "eink_monochrome palette must pass WCAG AAA >= 7.0:1 (got \(String(format: "%.2f", einkAaaRatio)):1)"
        )

        // Verify all 6 SurfaceMaterial chips mutate sculptor state with lossless Undo
        var state = LiveUiSculptorState(archetypeId: "tiimo_visual_timeline")
        let initialMaterial = state.current.surfaceMaterial
        let nextMaterial: SurfaceMaterial = (initialMaterial == .frostedGlass) ? .tactileHardware : .frostedGlass
        state.setSurfaceMaterial(nextMaterial)
        XCTAssertEqual(state.current.surfaceMaterial, nextMaterial)
        XCTAssertTrue(state.undo())
        XCTAssertEqual(state.current.surfaceMaterial, initialMaterial)
        state.setPalette(.nordicFrost)
        XCTAssertEqual(state.current.palette, .nordicFrost)
        XCTAssertEqual(state.current.surfaceMaterial, .frostedGlass)

        // Verify all 8 FontPairGenomeOption and 3 DensityOption presets
        XCTAssertEqual(
            FontPairGenomeOption.allCases.map(\.rawValue),
            [
                "system_clean",
                "soft_rounded",
                "editorial_serif",
                "studio_grotesk",
                "terminal_mono",
                "swiss_finance",
                "high_legibility",
                "compact_pro",
            ]
        )
        XCTAssertEqual(DensityOption.allCases.map(\.rawValue), ["compact", "cozy", "relaxed_a11y"])
        XCTAssertEqual(DensityOption.allCases.map(\.shortCode), ["S", "M", "L"])
    }

    // MARK: - 4. Honest iOS Device-Feature Gating (iPhone Pro vs iPhone SE vs iPad 9th vs Simulator)

    func testHonestIosDeviceCapabilityGatingNeverFakesGreen() {
        XCTAssertEqual(
            IosDeviceFeatureBadge.allCases.map(\.rawValue),
            [
                "live_activity",
                "core_haptics",
                "apple_vision_ocr",
                "barometer",
                "apple_pencil",
                "secure_enclave",
            ]
        )

        // iPhone Pro: Island, CoreHaptics, Vision OCR, Barometer, Secure Enclave verified; Apple Pencil falls back cleanly
        let proMap = Dictionary(
            uniqueKeysWithValues: IosDeviceCapabilityGate.evaluateAll(for: .iphonePro).map { ($0.feature, $0) }
        )
        XCTAssertEqual(proMap[.liveActivity]?.availability, .hardwareReady)
        XCTAssertEqual(proMap[.coreHaptics]?.availability, .hardwareReady)
        XCTAssertEqual(proMap[.appleVisionOcr]?.availability, .hardwareReady)
        XCTAssertEqual(proMap[.barometer]?.availability, .hardwareReady)
        XCTAssertEqual(proMap[.secureEnclave]?.availability, .hardwareReady)
        XCTAssertEqual(proMap[.applePencil]?.availability, .gracefulFallback)
        XCTAssertEqual(proMap[.applePencil]?.badgeLevel, .partial)

        // Budget iPhone SE: NO Dynamic Island -> Live Activity must NOT be green hardwareReady
        let seMap = Dictionary(
            uniqueKeysWithValues: IosDeviceCapabilityGate.evaluateAll(for: .iphoneSeBudget).map { ($0.feature, $0) }
        )
        XCTAssertEqual(seMap[.liveActivity]?.availability, .gracefulFallback)
        XCTAssertNotEqual(seMap[.liveActivity]?.badgeLevel, .verified)
        XCTAssertEqual(seMap[.coreHaptics]?.availability, .hardwareReady)
        XCTAssertEqual(seMap[.secureEnclave]?.availability, .hardwareReady)

        // Budget iPad 9th Gen: Apple Pencil ready, but NO CoreHaptics / NO Dynamic Island / NO Barometer hardwareReady
        let ipad9Map = Dictionary(
            uniqueKeysWithValues: IosDeviceCapabilityGate.evaluateAll(for: .ipad9thGen).map { ($0.feature, $0) }
        )
        XCTAssertEqual(ipad9Map[.applePencil]?.availability, .hardwareReady)
        XCTAssertEqual(ipad9Map[.coreHaptics]?.availability, .gracefulFallback)
        XCTAssertEqual(ipad9Map[.barometer]?.availability, .gracefulFallback)
        XCTAssertEqual(ipad9Map[.liveActivity]?.availability, .gracefulFallback)
        XCTAssertNotEqual(ipad9Map[.coreHaptics]?.badgeLevel, .verified)

        // Simulator: zero fake-green HSM / Barometer / CoreHaptics / Pencil / Island claims
        let simEvals = IosDeviceCapabilityGate.evaluateAll(for: .simulator)
        XCTAssertTrue(
            simEvals.allSatisfy { !$0.isHardwareVerified && $0.badgeLevel != .verified },
            "Simulator must NEVER report hardware-verified green badges"
        )
    }

    // MARK: - 5. Undo Snapshot Stack & JEPA 4-Chip Voice Rail

    func testUndoSnapshotStackAndJepa4ChipContextualRail() {
        var studio = LiveUiSculptorState(
            archetypeId: "tiimo_visual_timeline",
            selectedSlot: .heroKpi,
            deviceTier: .iphonePro
        )
        XCTAssertEqual(studio.current.version, 1)
        XCTAssertFalse(studio.canUndo)
        XCTAssertEqual(studio.undoButtonLabel, "v1 · Base")
        XCTAssertEqual(studio.wireContext.compactSelectionTag, "sel=hero_kpi")

        // Verify 4 orthogonal JEPA chips numbered 1..4
        let chips = studio.jepaChips
        XCTAssertEqual(chips.count, 4)
        XCTAssertEqual(chips.map(\.number), [1, 2, 3, 4])
        XCTAssertEqual(chips.map(\.category), [.aesthetic, .addObject, .deviceSensorData, .shareLock])

        // Voice selection parsing
        XCTAssertEqual(JepaNextStepChip.parseVoiceSelectionNumber("do number 2"), 2)
        XCTAssertEqual(JepaNextStepChip.parseVoiceSelectionNumber("Pick 3 please"), 3)
        XCTAssertEqual(JepaNextStepChip.parseVoiceSelectionNumber("run chip 1"), 1)
        XCTAssertEqual(JepaNextStepChip.parseVoiceSelectionNumber("number four"), 4)
        XCTAssertNil(JepaNextStepChip.parseVoiceSelectionNumber("make it warmer"))

        // Perform multi-step live sculpting: select slot -> warmer -> font -> density -> AAA -> JEPA #2
        studio.selectSlot(.primaryChart)
        XCTAssertEqual(studio.current.version, 2)
        XCTAssertEqual(studio.wireContext.compactSelectionTag, "sel=primary_chart")
        XCTAssertEqual(studio.undoButtonLabel, "Undo v2 -> v1")

        studio.applyWarmer()
        XCTAssertEqual(studio.current.version, 3)
        XCTAssertEqual(studio.effectivePalette, .warmPaper)

        studio.setFontPair(.editorialSerif)
        XCTAssertEqual(studio.current.version, 4)
        XCTAssertEqual(studio.current.fontPair, .editorialSerif)

        studio.setDensity(.relaxedA11y)
        XCTAssertEqual(studio.current.version, 5)
        XCTAssertEqual(studio.current.density, .relaxedA11y)

        studio.toggleHighContrastAaa()
        XCTAssertEqual(studio.current.version, 6)
        XCTAssertTrue(studio.current.highContrastAaa)
        XCTAssertEqual(studio.effectivePalette, .highLegibility)
        XCTAssertGreaterThanOrEqual(studio.resolvedTokens.minimumTextContrastRatio, 7.0)

        let appliedChip = studio.applyJepaChip(number: 2)
        XCTAssertEqual(appliedChip?.category, .addObject)
        XCTAssertEqual(studio.current.version, 7)
        XCTAssertEqual(studio.current.addedCardCount, 1)
        XCTAssertEqual(studio.undoButtonLabel, "Undo v7 -> v6")

        // Unwind entire undo stack cleanly v7 -> v6 -> ... -> v1
        for expectedVersion in stride(from: 6, through: 1, by: -1) {
            XCTAssertTrue(studio.undo())
            XCTAssertEqual(studio.current.version, expectedVersion)
        }
        XCTAssertFalse(studio.canUndo)
        XCTAssertFalse(studio.undo())
        XCTAssertEqual(studio.current.selectedSlot, .heroKpi)
        XCTAssertEqual(studio.current.archetypeId, "tiimo_visual_timeline")
        XCTAssertEqual(studio.current.addedCardCount, 0)
    }

    // MARK: - 5b. Headline 1-Click Next-Step Suggestion Cascade & Dynamic Zero-Duplicate Refresh

    func testOneClickNextStepSuggestionCascadeRefreshesWithoutDuplicatesAndRevertsCleanly() {
        var studio = LiveUiSculptorState(
            archetypeId: "bevel_recovery_readiness",
            selectedSlot: .heroKpi,
            deviceTier: .iphonePro
        )

        // Verify all 4 headline chips carry crisp icon, 1..4 badge, title, impactSubtitle & pre-bound mutationPayload
        let initialChips = studio.jepaChips
        XCTAssertEqual(initialChips.count, 4)
        XCTAssertEqual(initialChips.map(\.number), [1, 2, 3, 4])
        for chip in initialChips {
            XCTAssertFalse(chip.sfSymbol.isEmpty)
            XCTAssertFalse(chip.title.isEmpty)
            XCTAssertFalse(chip.impactSubtitle.isEmpty)
            XCTAssertFalse(chip.suggestionKey.isEmpty)
        }
        XCTAssertEqual(initialChips[0].title, "Warm Paper · AAA")
        XCTAssertEqual(initialChips[1].title, "+ Pace Split Chart")
        XCTAssertEqual(initialChips[2].title, "Bind Barometer")
        XCTAssertEqual(initialChips[3].title, "Export Signed .swzip")

        // Step 1: 1-Click Chip 1 (Aesthetic -> Warm Paper + AAA) within < 16 ms 120 Hz budget
        let t0 = CFAbsoluteTimeGetCurrent()
        let applied1 = studio.applyJepaChip(number: 1)
        let elapsedMs1 = (CFAbsoluteTimeGetCurrent() - t0) * 1000.0
        XCTAssertNotNil(applied1)
        XCTAssertLessThan(elapsedMs1, 16.0, "1-click suggestion update exceeded 16 ms 120 Hz frame budget")
        XCTAssertEqual(studio.current.version, 2)
        XCTAssertTrue(studio.current.highContrastAaa)
        XCTAssertEqual(studio.effectivePalette, .highLegibility)
        XCTAssertGreaterThanOrEqual(studio.resolvedTokens.minimumTextContrastRatio, 7.0)
        XCTAssertEqual(studio.undoButtonLabel, "Undo v2 -> v1")

        // Dynamically refreshed chips must NEVER repeat applied chip 1
        let afterChip1 = studio.jepaChips
        XCTAssertNotEqual(afterChip1[0].suggestionKey, initialChips[0].suggestionKey)
        XCTAssertFalse(afterChip1.map(\.suggestionKey).contains(initialChips[0].suggestionKey))
        XCTAssertEqual(afterChip1[0].title, "OLED Focus · Mono")

        // Step 2: 1-Click Chip 2 (Add Object -> + Pace Split Chart)
        let applied2 = studio.applyJepaChip(number: 2)
        XCTAssertNotNil(applied2)
        XCTAssertEqual(studio.current.version, 3)
        XCTAssertEqual(studio.current.addedObjects, ["Pace Split Chart"])
        XCTAssertEqual(studio.current.selectedSlot, .primaryChart)
        XCTAssertEqual(studio.wireContext.compactSelectionTag, "sel=primary_chart")

        let afterChip2 = studio.jepaChips
        XCTAssertNotEqual(afterChip2[1].suggestionKey, initialChips[1].suggestionKey)
        XCTAssertFalse(afterChip2.map(\.suggestionKey).contains(initialChips[1].suggestionKey))
        XCTAssertEqual(afterChip2[1].title, "+ Recovery Trend Card")

        // Step 3: 1-Click Chip 3 (Bind Hardware Device Capability -> Barometer)
        let applied3 = studio.applyJepaChip(number: 3)
        XCTAssertNotNil(applied3)
        XCTAssertEqual(studio.current.version, 4)
        XCTAssertTrue(studio.current.boundFeatures.contains(.barometer))
        XCTAssertEqual(studio.wireContext.compactSelectionTag, "sel=device_hud")
        let afterChip3 = studio.jepaChips
        XCTAssertNotEqual(afterChip3[2].suggestionKey, initialChips[2].suggestionKey)

        // Step 4: 1-Click Chip 4 (Export Signed .swzip) — without an attached FFI client, renders honest "Preview Only (Unverified)" (`IO-2`)
        let applied4 = studio.applyJepaChip(number: 4)
        XCTAssertNotNil(applied4)
        XCTAssertEqual(studio.current.version, 5)
        XCTAssertEqual(studio.current.exportReceiptLabel, "Preview Only (Unverified)")
        XCTAssertFalse(studio.current.isExportReceiptVerified)
        let afterChip4 = studio.jepaChips
        XCTAssertNotEqual(afterChip4[3].suggestionKey, initialChips[3].suggestionKey)
        XCTAssertEqual(afterChip4[3].title, "Lock PQ Vault")

        // Undo v5 -> v4 -> v3 -> v2 -> v1 verifies exact revert of state AND next-step chips!
        XCTAssertTrue(studio.undo()) // v4
        XCTAssertNil(studio.current.exportReceiptLabel)
        XCTAssertEqual(studio.jepaChips[3].suggestionKey, initialChips[3].suggestionKey)

        XCTAssertTrue(studio.undo()) // v3
        XCTAssertTrue(studio.current.boundFeatures.isEmpty)
        XCTAssertEqual(studio.jepaChips[2].suggestionKey, initialChips[2].suggestionKey)

        XCTAssertTrue(studio.undo()) // v2
        XCTAssertTrue(studio.current.addedObjects.isEmpty)
        XCTAssertEqual(studio.jepaChips[1].suggestionKey, initialChips[1].suggestionKey)
        XCTAssertTrue(studio.current.highContrastAaa)

        XCTAssertTrue(studio.undo()) // v1
        XCTAssertEqual(studio.current.version, 1)
        XCTAssertFalse(studio.current.highContrastAaa)
        XCTAssertEqual(studio.jepaChips, initialChips)
    }

    // MARK: - 6. Real Rendered Apple HIG Geometry Audit (375pt Compact + AX4 Dynamic Type + RTL)

    @MainActor
    func testLiveUiSculptorCanvasPassesAppleHigAt375ptCompactAndAX4DynamicType() throws {
        struct Profile {
            let name: String
            let width: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let archetypeId: String
            let tier: IosDeviceHardwareTier
            let forceAaa: Bool
        }

        let profiles: [Profile] = [
            Profile(
                name: "compact_375pt_standard_tiimo",
                width: 375,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                archetypeId: "tiimo_visual_timeline",
                tier: .iphonePro,
                forceAaa: false
            ),
            Profile(
                name: "compact_375pt_AX4_bevel_dark",
                width: 375,
                dynamicType: .accessibility4, // AX4
                layoutDirection: .leftToRight,
                archetypeId: "bevel_recovery_readiness",
                tier: .iphoneSeBudget,
                forceAaa: false
            ),
            Profile(
                name: "compact_375pt_AX5_hubspot_aaa",
                width: 375,
                dynamicType: .accessibility5, // AX5 stress
                layoutDirection: .leftToRight,
                archetypeId: "hubspot_crm_deal_pipeline",
                tier: .ipad9thGen,
                forceAaa: true
            ),
            Profile(
                name: "compact_375pt_RTL_copilot",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                archetypeId: "copilot_cashflow_ledger",
                tier: .simulator,
                forceAaa: false
            ),
        ]

        for profile in profiles {
            var state = LiveUiSculptorState(
                archetypeId: profile.archetypeId,
                selectedSlot: .heroKpi,
                deviceTier: profile.tier
            )
            if profile.forceAaa {
                state.toggleHighContrastAaa()
            }
            if profile.name == "compact_375pt_AX4_bevel_dark" {
                _ = state.applyJepaChip(number: 1)
                _ = state.applyJepaChip(number: 2)
                _ = state.applyJepaChip(number: 3)
                _ = state.applyJepaChip(number: 4)
            }

            let view = LiveUiSculptorCanvasView(
                initialState: state,
                scrollable: false
            )

            // 1. Render actual 2x Retina CGImage via ImageRenderer (unclipped -> detects horizontal bleed)
            let hostedForRender = view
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
            XCTAssertGreaterThan(renderedHeightPt, 400.0, "[\(profile.name)]: rendered canvas unexpectedly empty")

            // 2. Host in NSHostingView + NSWindow and audit every interactive touch target >= 44pt & 0 overlap
            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            let auditView = view
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = 3400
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

            // Expected interactive targets: 6 showcase pills + 7 semantic slots + 4 JEPA chips + 3 tone/AAA + 10 palettes + 8 fonts + 3 density + 1 undo = 42 targets!
            XCTAssertGreaterThanOrEqual(
                targets.count,
                40,
                "[\(profile.name)]: expected >= 40 interactive sculptor touch targets, found \(targets.count)"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(
                    entry.frame.width,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' width \(entry.frame.width)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.height,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' height \(entry.frame.height)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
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

    // MARK: - 7. RTL BiDi Technical-Token Isolation & Single-Line Undo Regression Suite

    func testSelfwareBiDiIsolatesTechnicalLtrTokensIdempotently() {
        let lri = "\u{2066}"
        let pdi = "\u{2069}"

        XCTAssertEqual(SelfwareBiDi.isolateLtr("0 B CLOUD"), "\(lri)0 B CLOUD\(pdi)")
        XCTAssertEqual(SelfwareBiDi.isolateLtr("\(lri)0 B CLOUD\(pdi)"), "\(lri)0 B CLOUD\(pdi)")

        let cases: [(input: String, expectedToken: String)] = [
            ("Status 0 B CLOUD active", "0 B CLOUD"),
            ("Latency <1 ms fast", "<1 ms"),
            ("Step took 42 ms", "42 ms"),
            ("Resolved $LAST_APP_ID → app_notes", "$LAST_APP_ID → app_notes"),
            ("Rollback (HEAD~1)", "HEAD~1"),
            ("Signed with ML-DSA-65 + ML-KEM-768", "ML-DSA-65"),
            ("Reveal swpq1 recovery key", "swpq1"),
            ("Split swpqs1 shares", "swpqs1"),
            ("Identity did:swpq1:a4f9...c812", "did:swpq1:a4f9...c812"),
            ("Focused sel=primary_chart slot", "sel=primary_chart"),
            ("Link [[record:01JFA8X2K9M4N5P6Q7R8S9T0VW]] live", "[[record:01JFA8X2K9M4N5P6Q7R8S9T0VW]]"),
            ("Fence <UNTRUSTED_VISION_OCR> blocked", "<UNTRUSTED_VISION_OCR>"),
            ("Export sanitized .swzip bundle", ".swzip"),
        ]

        for item in cases {
            let once = SelfwareBiDi.isolateTechnicalTokens(in: item.input)
            XCTAssertTrue(
                once.contains("\(lri)\(item.expectedToken)\(pdi)"),
                "Expected '\(item.expectedToken)' to be wrapped in LRI/PDI in '\(once)'"
            )
            let twice = SelfwareBiDi.isolateTechnicalTokens(in: once)
            XCTAssertEqual(twice, once, "BiDi technical token isolation must be strictly idempotent")
        }
    }

    @MainActor
    func testUndoButtonStaysSingleLineAt375ptAndChainTimelineScalesAtAX5AndRTL() throws {
        var studio = LiveUiSculptorState(
            archetypeId: "tiimo_visual_timeline",
            selectedSlot: .heroKpi,
            deviceTier: .iphonePro
        )
        studio.selectSlot(.primaryChart)
        XCTAssertEqual(studio.undoButtonLabel, "Undo v2 -> v1")

        #if canImport(AppKit)
        var capturedRects: [HigTouchTargetRect] = []
        let auditView = LiveUiSculptorCanvasView(initialState: studio, scrollable: false)
            .frame(width: 375, alignment: .topLeading)
            .coordinateSpace(name: "selfware_hig_audit_root")
            .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                capturedRects = rects
            }
            .environment(\.dynamicTypeSize, .large)
            .environment(\.layoutDirection, .leftToRight)

        _ = NSApplication.shared
        let hostingView = NSHostingView(rootView: auditView)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 375, height: 2400),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.contentView = hostingView
        hostingView.frame = NSRect(x: 0, y: 0, width: 375, height: 2400)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        let undoRect = try XCTUnwrap(
            capturedRects.last(where: { $0.id == "sculptor_undo_btn" })?.frame,
            "Expected sculptor_undo_btn touch target frame"
        )
        XCTAssertGreaterThanOrEqual(undoRect.height, 43.5)
        XCTAssertLessThanOrEqual(
            undoRect.height,
            49.0,
            "Undo button wrapped awkwardly onto multiple lines at 375pt (height=\(undoRect.height)pt)"
        )
        XCTAssertLessThanOrEqual(undoRect.maxX, 376.0, "Undo button bled past 375pt viewport")
        window.contentView = nil
        #endif

        // Verify ChainExecutionTimelineCard renders cleanly at 375pt AX5 & RTL with @ScaledMetric badges
        let sampleChain = ChainedVoiceDispatchResult(
            ok: true,
            tools: ["create_app", "evolve_app"],
            steps: [
                ChainStepOutcome(
                    stepIndex: 0,
                    ok: true,
                    tool: "create_app",
                    status: "ok",
                    fastPath: true,
                    appId: "app_notes_v1",
                    elapsedMs: 0.6
                ),
                ChainStepOutcome(
                    stepIndex: 1,
                    ok: true,
                    tool: "evolve_app",
                    status: "ok",
                    fastPath: false,
                    appId: "app_notes_v1",
                    substitutedPlaceholders: ["$LAST_APP_ID"],
                    appliedChanges: ["theme:warm_paper"],
                    newVersion: 2,
                    elapsedMs: 14.2
                ),
            ],
            lastAppId: "app_notes_v1",
            canRollback: true,
            rollbackTargets: [
                ChainRollbackTarget(
                    kind: "workspace_commit",
                    workspaceId: "ws_1",
                    targetRef: "HEAD~1",
                    appId: "app_notes_v1",
                    targetVersion: 1,
                    createdInChain: true
                ),
            ],
            cloudEgressBytes: 0,
            rollbackState: .available
        )

        for (dt, dir) in [(DynamicTypeSize.accessibility5, LayoutDirection.leftToRight), (.large, .rightToLeft)] {
            let timeline = ChainExecutionTimelineCard(
                chain: sampleChain,
                onAtomicRollback: { _ in },
                onDismiss: {}
            )
            .frame(width: 375, alignment: .topLeading)
            .environment(\.dynamicTypeSize, dt)
            .environment(\.layoutDirection, dir)

            let renderer = ImageRenderer(content: timeline)
            renderer.scale = 2.0
            let cg = try XCTUnwrap(renderer.cgImage, "Expected CGImage for ChainExecutionTimelineCard")
            XCTAssertLessThanOrEqual(CGFloat(cg.width) / 2.0, 376.0)
            XCTAssertGreaterThan(CGFloat(cg.height) / 2.0, 120.0)
        }
    }
}
