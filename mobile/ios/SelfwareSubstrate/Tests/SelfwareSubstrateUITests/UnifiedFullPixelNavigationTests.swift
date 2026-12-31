import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Unified Full-Pixel Navigation, Real hw.machine Hardware Honesty & Visual QA Audit Tests

final class UnifiedFullPixelNavigationTests: XCTestCase {

    // MARK: - 1. Real `hw.machine` Hardware Identity Honesty (Zero Fake "Pro" Labels)

    func testDeviceHardwareIdentityMapsRealAppleHwMachineHonestyAndNeverGuessesPro() {
        // Physical iPhone X (`iPhone10,3` & `iPhone10,6`) -> "iPhone X" (NEVER "iPhone Pro", NO Dynamic Island)
        for machine in ["iPhone10,3", "iPhone10,6"] {
            let id = DeviceHardwareIdentity.resolve(hwMachine: machine)
            XCTAssertEqual(id.rawMachineIdentifier, machine)
            XCTAssertEqual(id.marketingName, "iPhone X")
            XCTAssertFalse(id.marketingName.contains("Pro"), "iPhone X (\(machine)) must NEVER be labeled Pro")
            XCTAssertEqual(id.hardwareTier, .iphoneSeBudget)
            XCTAssertFalse(id.isSimulatorOrHost)
            XCTAssertFalse(id.hasDynamicIsland)
            XCTAssertTrue(id.supportsCoreHaptics)
            XCTAssertTrue(id.supportsBarometer)
            XCTAssertFalse(id.supportsApplePencil)

            // Confirm sculptor state & capability gate stay strictly honest on iPhone X
            let studio = LiveUiSculptorState(hardwareIdentity: id)
            XCTAssertEqual(studio.deviceDisplayName, "iPhone X")
            XCTAssertEqual(studio.deviceTier, .iphoneSeBudget)
            let liveActivityEval = IosDeviceCapabilityGate.evaluate(feature: .liveActivity, for: studio.deviceTier)
            XCTAssertEqual(liveActivityEval.availability, .gracefulFallback)
            XCTAssertNotEqual(liveActivityEval.badgeLevel, .verified)
        }

        // Physical iPhone 13 (`iPhone14,5`) -> "iPhone 13" (NEVER "iPhone Pro")
        let iphone13 = DeviceHardwareIdentity.resolve(hwMachine: "iPhone14,5")
        XCTAssertEqual(iphone13.marketingName, "iPhone 13")
        XCTAssertFalse(iphone13.marketingName.contains("Pro"))
        XCTAssertEqual(iphone13.hardwareTier, .iphoneSeBudget)
        XCTAssertFalse(iphone13.hasDynamicIsland)

        // Physical iPhone Pro (`iPhone17,1`, `iPhone18,1`) -> "iPhone Pro" (Dynamic Island verified)
        for proMachine in ["iPhone17,1", "iPhone18,1"] {
            let pro = DeviceHardwareIdentity.resolve(hwMachine: proMachine)
            XCTAssertEqual(pro.marketingName, "iPhone Pro")
            XCTAssertEqual(pro.hardwareTier, .iphonePro)
            XCTAssertTrue(pro.hasDynamicIsland)
        }

        // Physical iPhone Air (`iPhone18,4`) -> "iPhone Air" (Dynamic Island verified)
        let iphoneAir = DeviceHardwareIdentity.resolve(hwMachine: "iPhone18,4")
        XCTAssertEqual(iphoneAir.marketingName, "iPhone Air")
        XCTAssertEqual(iphoneAir.hardwareTier, .iphonePro)
        XCTAssertTrue(iphoneAir.hasDynamicIsland)

        // Physical iPad (9th gen) (`iPad12,1`, `iPad12,2`) -> "iPad (9th gen)" (NEVER "iPad Pro", NO barometer)
        for ipad9Machine in ["iPad12,1", "iPad12,2"] {
            let ipad9 = DeviceHardwareIdentity.resolve(hwMachine: ipad9Machine)
            XCTAssertEqual(ipad9.marketingName, "iPad (9th gen)")
            XCTAssertFalse(ipad9.marketingName.contains("Pro"))
            XCTAssertEqual(ipad9.hardwareTier, .ipad9thGen)
            XCTAssertTrue(ipad9.supportsApplePencil)
            XCTAssertFalse(ipad9.supportsBarometer)
            XCTAssertFalse(ipad9.supportsCoreHaptics)
        }

        // Physical iPad Pro 13 (`iPad16,5`, `iPad16,6`) -> "iPad Pro 13"
        for ipadProMachine in ["iPad16,5", "iPad16,6"] {
            let ipadPro = DeviceHardwareIdentity.resolve(hwMachine: ipadProMachine)
            XCTAssertEqual(ipadPro.marketingName, "iPad Pro 13")
            XCTAssertEqual(ipadPro.hardwareTier, .ipadProPencil)
            XCTAssertTrue(ipadPro.supportsApplePencil)
            XCTAssertTrue(ipadPro.supportsBarometer)
        }

        // Unknown / future `hw.machine` strings MUST fall back honestly to raw string and NEVER guess "Pro"
        let unknownIphone = DeviceHardwareIdentity.resolve(hwMachine: "iPhone24,9")
        XCTAssertEqual(unknownIphone.marketingName, "iPhone24,9")
        XCTAssertFalse(unknownIphone.marketingName.contains("Pro"))
        XCTAssertEqual(unknownIphone.hardwareTier, .iphoneSeBudget)
        XCTAssertFalse(unknownIphone.hasDynamicIsland)

        let unknownIpad = DeviceHardwareIdentity.resolve(hwMachine: "iPad22,4")
        XCTAssertEqual(unknownIpad.marketingName, "iPad22,4")
        XCTAssertFalse(unknownIpad.marketingName.contains("Pro"))
        XCTAssertEqual(unknownIpad.hardwareTier, .ipad9thGen)
        XCTAssertFalse(unknownIpad.supportsBarometer)

        let unknownOther = DeviceHardwareIdentity.resolve(hwMachine: "RealityDevice2,1")
        XCTAssertEqual(unknownOther.marketingName, "RealityDevice2,1")
        XCTAssertFalse(unknownOther.marketingName.contains("Pro"))
        XCTAssertEqual(unknownOther.hardwareTier, .simulator)

        let emptyMachine = DeviceHardwareIdentity.resolve(hwMachine: "   ")
        XCTAssertEqual(emptyMachine.marketingName, "Apple Device")
        XCTAssertFalse(emptyMachine.marketingName.contains("Pro"))

        // Simulator host resolves honestly to `.simulator` with zero fake-green hardware claims
        let simIdentity = DeviceHardwareIdentity.resolve(
            hwMachine: "arm64",
            isSimulatorHost: true,
            simulatorModelIdentifier: "iPhone10,6"
        )
        XCTAssertEqual(simIdentity.marketingName, "iOS Simulator (iPhone X)")
        XCTAssertEqual(simIdentity.hardwareTier, .simulator)
        XCTAssertTrue(simIdentity.isSimulatorOrHost)
        XCTAssertFalse(simIdentity.hasDynamicIsland)

        // Live sysctlbyname("hw.machine") reads cleanly on current macOS/iOS host
        XCTAssertFalse(DeviceHardwareIdentity.readSysctlMachine().isEmpty)
        XCTAssertFalse(DeviceHardwareIdentity.current.marketingName.isEmpty)

        // Non-breaking zero-byte helper prevents line wrap between "0" and "B" and plays cleanly with BiDi
        let nbsp = DeviceHardwareIdentity.withNonBreakingZeroBytes("0 B CLOUD · 0 B EGRESS")
        XCTAssertEqual(nbsp, "0\u{00A0}B CLOUD · 0\u{00A0}B EGRESS")
        XCTAssertFalse(nbsp.contains("0 B"))
        let bidiWrapped = SelfwareBiDi.isolateTechnicalTokens(in: nbsp)
        XCTAssertTrue(bidiWrapped.contains("\u{2066}0\u{00A0}B CLOUD\u{2069}"))
        XCTAssertTrue(bidiWrapped.contains("\u{2066}0\u{00A0}B EGRESS\u{2069}"))
    }

    // MARK: - 2. Module-Wide Zero "lock.hardware.fill" & SF Symbol Audit (IOS-VIS-001 Rule 5 Sweep)

    func testZeroLockHardwareFillAcrossEntireSelfwareSubstrateUIModuleAndValidSfSymbols() throws {
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let packageRoot = thisFileURL
            .deletingLastPathComponent() // SelfwareSubstrateUITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // SelfwareSubstrate package root
        let uiSourcesDir = packageRoot.appendingPathComponent("Sources/SelfwareSubstrateUI", isDirectory: true)
        let appEntryURL = packageRoot
            .deletingLastPathComponent() // mobile/ios
            .appendingPathComponent("SelfwareSubstrateApp/Sources/AppEntry.swift")

        let fm = FileManager.default
        let uiFiles = try fm.contentsOfDirectory(at: uiSourcesDir, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "swift" }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }

        XCTAssertGreaterThanOrEqual(uiFiles.count, 20, "Expected full SelfwareSubstrateUI Swift file set")

        let forbiddenSymbol = ["lock", "hardware", "fill"].joined(separator: ".")
        for fileURL in uiFiles + [appEntryURL] {
            let content = try String(contentsOf: fileURL, encoding: .utf8)
            XCTAssertFalse(
                content.contains(forbiddenSymbol),
                "IOS-VIS-001 violation: forbidden invalid SF Symbol '\(forbiddenSymbol)' found in \(fileURL.lastPathComponent)!"
            )
        }

        // Verify IosDeviceFeatureBadge.secureEnclave explicitly uses "lock.shield.fill"
        XCTAssertEqual(IosDeviceFeatureBadge.secureEnclave.sfSymbol, "lock.shield.fill")

        // Verify all enum SF symbols resolve cleanly on Apple platforms
        var symbolsToVerify = Set<String>()
        for badge in IosDeviceFeatureBadge.allCases { symbolsToVerify.insert(badge.sfSymbol) }
        for family in AppArchetypeFamily.allCases { symbolsToVerify.insert(family.sfSymbolName) }
        for slot in SemanticObjectSlot.allCases { symbolsToVerify.insert(slot.sfSymbol) }
        for cat in JepaChipCategory.allCases { symbolsToVerify.insert(cat.sfSymbol) }
        for tab in SovereignMarkdownFileTab.allCases { symbolsToVerify.insert(tab.sfSymbol) }
        for sheet in SubstrateModalSheet.allCases { symbolsToVerify.insert(sheet.studioSfSymbol) }
        symbolsToVerify.insert("arrow.up.left.and.arrow.down.right")
        symbolsToVerify.insert("slider.horizontal.3")
        symbolsToVerify.insert("chevron.left")
        symbolsToVerify.insert("chevron.right")

        XCTAssertFalse(symbolsToVerify.contains(forbiddenSymbol))

        #if canImport(AppKit)
        for symbol in symbolsToVerify.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve on Apple platform!"
            )
        }
        #endif
    }

    // MARK: - 3. All 4 Flagship SubstrateModalSheet Routes & AppEntry Launch Args

    @MainActor
    func testAllFourNewSubstrateModalSheetRoutesAndLaunchArgsRenderCleanly() throws {
        let expectedFlagship: [SubstrateModalSheet] = [
            .liveSculptor,
            .pqPercolatorPublish,
            .hardwareSetupPoh,
            .markdownContext,
        ]
        XCTAssertEqual(SubstrateModalSheet.flagshipStudios, expectedFlagship)
        XCTAssertEqual(Set(expectedFlagship.map(\.rawValue)).count, 4)

        for route in expectedFlagship {
            XCTAssertFalse(route.studioTitle.isEmpty)
            XCTAssertFalse(route.studioShortLabel.isEmpty)
            XCTAssertFalse(route.studioSubtitle.isEmpty)
            XCTAssertFalse(route.studioBadgeLabel.isEmpty)
            XCTAssertFalse(route.studioSfSymbol.isEmpty)
        }

        // Verify AppEntry.swift exposes both new launch-arg shortcuts alongside existing studio launch args
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let appEntryURL = thisFileURL
            .deletingLastPathComponent() // SelfwareSubstrateUITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // SelfwareSubstrate
            .deletingLastPathComponent() // mobile/ios
            .appendingPathComponent("SelfwareSubstrateApp/Sources/AppEntry.swift")
        let appEntrySource = try String(contentsOf: appEntryURL, encoding: .utf8)
        XCTAssertTrue(appEntrySource.contains("--selfware-pq-percolator-publish"))
        XCTAssertTrue(appEntrySource.contains("--selfware-setup-poh-pq"))
        XCTAssertTrue(appEntrySource.contains("--selfware-live-sculptor"))
        XCTAssertTrue(appEntrySource.contains("--selfware-markdown-context"))

        // Render all 4 new modal sheets via SubstrateRootView.modalSheetView(for:) at 2x Retina
        let tempBase = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-unified-nav-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempBase) }
        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: tempBase.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempBase.appendingPathComponent("vault", isDirectory: true)
        )
        let rootView = SubstrateRootView(coordinator: coordinator)

        for sheet in expectedFlagship {
            let rendered = rootView.modalSheetView(for: sheet)
                .frame(width: 375, height: 760, alignment: .topLeading)
            let renderer = ImageRenderer(content: rendered)
            renderer.scale = 2.0
            let cg = try XCTUnwrap(
                renderer.cgImage,
                "modalSheetView(for: .\(sheet.rawValue)) failed to render 2x Retina CGImage"
            )
            XCTAssertEqual(cg.width, 750, "Expected 375pt @ 2x width for .\(sheet.rawValue)")
            XCTAssertEqual(cg.height, 1520, "Expected 760pt @ 2x height for .\(sheet.rawValue)")
        }
    }

    // MARK: - 4. Full-Pixel Collapsible Chrome (>92% Compact Screen) & Responsive 2-Col iPad Bento (>= 700pt)

    @MainActor
    func testCollapsedThumbCapsuleFreesOver92PercentOfCompactIphoneXAndIpadRendersTwoColumnBento() throws {
        // 1. Verify mathematical compact-screen vertical budget on iPhone X (812pt total, 734pt safe area)
        let shareFull812 = LiveUiSculptorChromeMetrics.canvasVerticalShare(viewportHeight: 812)
        let shareSafe734 = LiveUiSculptorChromeMetrics.canvasVerticalShare(viewportHeight: 734)
        XCTAssertGreaterThan(shareFull812, 0.92, "Full iPhone X canvas vertical share must exceed 92% (got \(shareFull812))")
        XCTAssertGreaterThan(shareSafe734, 0.92, "Safe-area iPhone X canvas vertical share must exceed 92% (got \(shareSafe734))")

        // 2. Real rendered collapsed LiveUiSculptorCanvasView on 375pt iPhone X
        let iphoneXIdentity = DeviceHardwareIdentity.resolve(hwMachine: "iPhone10,3")
        var collapsedState = LiveUiSculptorState(
            archetypeId: "tiimo_visual_timeline",
            selectedSlot: .heroKpi,
            hardwareIdentity: iphoneXIdentity
        )
        collapsedState.selectSlot(.primaryChart) // activates quick Undo button in collapsed capsule too

        let collapsedAudit = try auditViewGeometry(
            LiveUiSculptorCanvasView(
                initialState: collapsedState,
                scrollable: false,
                initialChromeCollapsed: true,
                onClose: {}
            ),
            width: 375,
            dynamicType: .large,
            layoutDirection: .leftToRight,
            label: "sculptor_collapsed_375pt_iphone_x"
        )
        // Collapsed mode renders 7 semantic cards + thumb toggle + thumb undo + close = 10 controls (no bloated tuner/header)
        XCTAssertEqual(collapsedAudit.targets.count, 10, "Collapsed sculptor should render exactly 7 semantic slots + 3 thumb controls")
        let toggleRect = try XCTUnwrap(collapsedAudit.byId["sculptor_thumb_chrome_toggle"])
        XCTAssertLessThanOrEqual(toggleRect.height, 50.0, "Collapsed thumb toggle must stay compact")
        // Verify canvas slots span > 88% of total rendered vertical height in static non-scrolled stack
        let slotFrames = SemanticObjectSlot.allCases.compactMap { collapsedAudit.byId["sculptor_slot_\($0.rawValue)"] }
        XCTAssertEqual(slotFrames.count, 7)
        let canvasTop = slotFrames.map(\.minY).min() ?? 0
        let canvasBottom = slotFrames.map(\.maxY).max() ?? 0
        let canvasSpan = canvasBottom - canvasTop
        let totalRenderedHeight = max(toggleRect.maxY, canvasBottom)
        XCTAssertGreaterThan(
            canvasSpan / totalRenderedHeight,
            0.88,
            "Collapsed mode must dedicate > 88% of static stack (and > 92% of 812pt iPhone X viewport) to live sculpted canvas"
        )

        // 3. Real rendered 2-column Bento audit at 760pt and 1024pt iPad widths
        let ipadProIdentity = DeviceHardwareIdentity.resolve(hwMachine: "iPad16,5")
        let ipadState = LiveUiSculptorState(
            archetypeId: "hubspot_crm_deal_pipeline",
            selectedSlot: .heroKpi,
            hardwareIdentity: ipadProIdentity
        )

        for wideWidth in [CGFloat(760), CGFloat(1024)] {
            let wideAudit = try auditViewGeometry(
                LiveUiSculptorCanvasView(
                    initialState: ipadState,
                    scrollable: false,
                    initialChromeCollapsed: false,
                    onClose: {}
                ),
                width: wideWidth,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                label: "sculptor_ipad_bento_\(Int(wideWidth))pt"
            )
            XCTAssertGreaterThanOrEqual(wideAudit.targets.count, 42)

            let wideSlots = SemanticObjectSlot.allCases.compactMap { wideAudit.byId["sculptor_slot_\($0.rawValue)"] }
            XCTAssertEqual(wideSlots.count, 7)
            let leftColCards = wideSlots.filter { $0.minX < wideWidth * 0.35 }
            let rightColCards = wideSlots.filter { $0.minX >= wideWidth * 0.45 }
            XCTAssertGreaterThanOrEqual(
                leftColCards.count,
                3,
                "Expected >= 3 semantic cards in left Bento column at \(Int(wideWidth))pt"
            )
            XCTAssertGreaterThanOrEqual(
                rightColCards.count,
                3,
                "Expected >= 3 semantic cards in right Bento column at \(Int(wideWidth))pt (proving 2-col Bento!)"
            )
        }
    }

    // MARK: - 5. 2x Retina Apple HIG Audit Matrix (375pt iPhone X/SE, 760pt/1024pt iPad, AX4, RTL)

    @MainActor
    func testUnifiedNavigationSurfacesPass2xRetinaHigAuditAcross375ptIpadAX4AndRTL() throws {
        struct Profile {
            let name: String
            let width: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
        }

        let profiles: [Profile] = [
            Profile(name: "375pt_iphone_x", width: 375, dynamicType: .large, layoutDirection: .leftToRight),
            Profile(name: "760pt_ipad_bento", width: 760, dynamicType: .large, layoutDirection: .leftToRight),
            Profile(name: "1024pt_ipad_pro", width: 1024, dynamicType: .large, layoutDirection: .leftToRight),
            Profile(name: "375pt_AX4", width: 375, dynamicType: .accessibility4, layoutDirection: .leftToRight),
            Profile(name: "375pt_RTL", width: 375, dynamicType: .large, layoutDirection: .rightToLeft),
        ]

        let iphoneX = DeviceHardwareIdentity.resolve(hwMachine: "iPhone10,6")
        let ipad9 = DeviceHardwareIdentity.resolve(hwMachine: "iPad12,1")

        let tempBase = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-hig-nav-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempBase) }
        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: tempBase.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempBase.appendingPathComponent("vault", isDirectory: true)
        )
        let rootView = SubstrateRootView(coordinator: coordinator)

        for profile in profiles {
            // A. LiveUiSculptorCanvasView (collapsed chrome with real iPhone X / iPad 9th identity)
            let sculptorState = LiveUiSculptorState(
                archetypeId: "bevel_recovery_readiness",
                selectedSlot: .deviceHud,
                hardwareIdentity: profile.width >= 700 ? ipad9 : iphoneX
            )
            let sculptorAudit = try auditViewGeometry(
                LiveUiSculptorCanvasView(
                    initialState: sculptorState,
                    scrollable: false,
                    initialChromeCollapsed: true,
                    onClose: {}
                ),
                width: profile.width,
                dynamicType: profile.dynamicType,
                layoutDirection: profile.layoutDirection,
                label: "sculptor_collapsed_\(profile.name)"
            )
            XCTAssertGreaterThanOrEqual(sculptorAudit.targets.count, 9)

            // B. MarkdownContextWorkspaceView (with real DeviceHardwareIdentity, top scrim, 0\u{00A0}B, & Close CTA)
            let mdAudit = try auditViewGeometry(
                MarkdownContextWorkspaceView(
                    initialState: .sampleSovereignWorkspace(selectedTab: .context, showBlueprintPreview: false),
                    scrollable: false,
                    hardwareIdentity: profile.width >= 700 ? ipad9 : iphoneX,
                    onClose: {}
                ),
                width: profile.width,
                dynamicType: profile.dynamicType,
                layoutDirection: profile.layoutDirection,
                label: "markdown_context_\(profile.name)"
            )
            XCTAssertGreaterThanOrEqual(mdAudit.targets.count, 8)
            XCTAssertNotNil(mdAudit.byId["workspace_close_btn"])

            // C. SubstrateThumbStudioCapsule (expanded 4-studio 1-tap bar + Quiet Pulse Dot)
            let capsuleAudit = try auditViewGeometry(
                SubstrateThumbStudioCapsule(
                    isExpanded: .constant(true),
                    airGapLocked: true,
                    calmMode: true,
                    onOpenStudio: { _ in }
                )
                .padding(.horizontal, 12),
                width: profile.width,
                dynamicType: profile.dynamicType,
                layoutDirection: profile.layoutDirection,
                label: "thumb_capsule_expanded_\(profile.name)"
            )
            XCTAssertEqual(capsuleAudit.targets.count, 5, "[\(profile.name)]: expected toggle + 4 flagship studio buttons")

            // D. App Switcher 1-Tap Flagship Studio Cards (`appSwitcherListContentView`)
            let switcherAudit = try auditViewGeometry(
                rootView.appSwitcherListContentView,
                width: profile.width,
                dynamicType: profile.dynamicType,
                layoutDirection: profile.layoutDirection,
                label: "app_switcher_studios_\(profile.name)"
            )
            for studio in SubstrateModalSheet.flagshipStudios {
                XCTAssertNotNil(
                    switcherAudit.byId["switcher_studio_\(studio.rawValue)"],
                    "[\(profile.name)]: missing 1-tap studio card for \(studio.rawValue) in appSwitcherSheet"
                )
            }
        }
    }

    // MARK: - Shared 2x Retina + NSHostingView Apple HIG Geometry Helper

    private struct HigAuditSummary {
        let targets: [(id: String, frame: CGRect)]
        let byId: [String: CGRect]
    }

    @MainActor
    private func auditViewGeometry<V: View>(
        _ view: V,
        width: CGFloat,
        dynamicType: DynamicTypeSize,
        layoutDirection: LayoutDirection,
        label: String
    ) throws -> HigAuditSummary {
        // 1. Real 2x Retina CGImage rasterization check (zero horizontal bleed)
        let hostedForRender = view
            .frame(width: width, alignment: .topLeading)
            .environment(\.dynamicTypeSize, dynamicType)
            .environment(\.layoutDirection, layoutDirection)

        let renderer = ImageRenderer(content: hostedForRender)
        renderer.scale = 2.0
        let cgImage = try XCTUnwrap(renderer.cgImage, "[\(label)]: ImageRenderer returned nil CGImage")
        let renderedWidthPt = CGFloat(cgImage.width) / 2.0
        let renderedHeightPt = CGFloat(cgImage.height) / 2.0
        XCTAssertLessThanOrEqual(
            renderedWidthPt,
            width + 1.5,
            "[\(label)]: horizontal viewport bleed (\(renderedWidthPt)pt > \(width)pt)"
        )
        XCTAssertGreaterThan(renderedHeightPt, 44.0, "[\(label)]: rendered height unexpectedly empty")

        // 2. Host in NSHostingView + NSWindow and verify every interactive touch target >= 44pt & 0 overlap
        #if canImport(AppKit)
        var capturedRects: [HigTouchTargetRect] = []
        let auditView = view
            .frame(width: width, alignment: .topLeading)
            .coordinateSpace(name: "selfware_hig_audit_root")
            .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                capturedRects = rects
            }
            .environment(\.dynamicTypeSize, dynamicType)
            .environment(\.layoutDirection, layoutDirection)

        _ = NSApplication.shared
        let hostingView = NSHostingView(rootView: auditView)
        let initialHeight: CGFloat = 3200
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: initialHeight),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.contentView = hostingView
        hostingView.frame = NSRect(x: 0, y: 0, width: width, height: initialHeight)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        let fitted = hostingView.fittingSize
        XCTAssertLessThanOrEqual(
            fitted.width,
            width + 1.5,
            "[\(label)]: fittingSize.width \(fitted.width)pt bleeds past \(width)pt"
        )

        let finalHeight = max(initialHeight, fitted.height + 32)
        window.setContentSize(NSSize(width: width, height: finalHeight))
        hostingView.frame = NSRect(x: 0, y: 0, width: width, height: finalHeight)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        var byId: [String: CGRect] = [:]
        for item in capturedRects where item.frame.width > 0 || item.frame.height > 0 {
            byId[item.id] = item.frame
        }
        let targets = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }

        for entry in targets {
            XCTAssertGreaterThanOrEqual(
                entry.frame.width,
                43.5,
                "[\(label)]: control '\(entry.id)' width \(entry.frame.width)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.height,
                43.5,
                "[\(label)]: control '\(entry.id)' height \(entry.frame.height)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.minX,
                -1.0,
                "[\(label)]: control '\(entry.id)' bleeds past leading edge (\(entry.frame.minX))"
            )
            XCTAssertLessThanOrEqual(
                entry.frame.maxX,
                width + 1.5,
                "[\(label)]: control '\(entry.id)' bleeds past trailing edge (\(entry.frame.maxX) > \(width))"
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
                    "[\(label)]: overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                )
            }
        }
        window.contentView = nil
        return HigAuditSummary(targets: targets, byId: byId)
        #else
        return HigAuditSummary(targets: [], byId: [:])
        #endif
    }
}
