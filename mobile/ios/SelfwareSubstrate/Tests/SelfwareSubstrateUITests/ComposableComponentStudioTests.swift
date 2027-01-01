import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Composable Component Studio XCTest Suite (1:1 parity with Android)

final class ComposableComponentStudioTests: XCTestCase {

    func test01CanonicalConstants5Tabs16ComponentsAnd52IdentifiersAreUniqueAndSharpEdged() {
        let ids = ComposableStudioConstants.allCanonicalIdentifiers
        XCTAssertEqual(ids.count, 52)
        XCTAssertEqual(Set(ids).count, 52)
        XCTAssertEqual(ComposableStudioConstants.allComponentIds.count, 16)
        XCTAssertEqual(ComposableComponentSpec.canonicalCatalog.count, 16)
        XCTAssertEqual(ComposableStudioTab.allCases.count, 5)
        XCTAssertEqual(ComposableDomain.allCases.count, 4)
        XCTAssertEqual(ComposablePortType.allCases.count, 7)

        XCTAssertEqual(ComposableStudioConstants.plateCornerRadiusPt, 0)
        XCTAssertEqual(ComposableStudioConstants.stampCornerRadiusPt, 2)
        XCTAssertLessThanOrEqual(ComposableStudioConstants.maxAllowedCornerRadiusPt, 2)
        XCTAssertEqual(ComposableStudioConstants.minHitTargetPt, 44)
        XCTAssertEqual(ComposableStudioConstants.cloudEgressBytes, 0)

        for domain in ComposableDomain.allCases {
            XCTAssertEqual(ComposableComponentSpec.byDomain(domain).count, 4)
        }
        for spec in ComposableComponentSpec.canonicalCatalog {
            XCTAssertEqual(spec.egressBytes, 0)
            XCTAssertTrue(spec.preservesUndo)
            XCTAssertTrue(spec.supportsPhone)
            XCTAssertTrue(spec.supportsTablet)
            XCTAssertTrue(ids.contains(spec.cardTag))
            XCTAssertTrue(ids.contains(spec.actionTag))
        }
    }

    func test02KaleidoArchivalDayAndNocturneNightPalettesMeetWcagBodyAaaAndUiAccentContrast() {
        let day = ComposableStudioPalette.resolve(.archivalDay)
        XCTAssertEqual(day.canvasHex, "#F4EFE4")
        XCTAssertEqual(day.bodyInkHex, "#181A18")
        XCTAssertEqual(day.accentHex, "#9E2A2B")
        XCTAssertGreaterThanOrEqual(day.bodyOnCanvasContrast, 15.0)
        XCTAssertGreaterThanOrEqual(day.bodyOnPlateContrast, 15.0)
        XCTAssertGreaterThanOrEqual(day.accentOnCanvasContrast, 6.4)
        XCTAssertGreaterThanOrEqual(day.onAccentStampContrast, 7.0)
        XCTAssertGreaterThanOrEqual(day.chartLineOnPlateContrast, 3.0)
        XCTAssertGreaterThanOrEqual(day.chartBarOnPlateContrast, 3.0)
        XCTAssertTrue(day.isWcagCompliant)

        let night = ComposableStudioPalette.resolve(.nocturneNight)
        XCTAssertEqual(night.canvasHex, "#101210")
        XCTAssertEqual(night.bodyInkHex, "#EDE7DA")
        XCTAssertEqual(night.accentHex, "#E09F3E")
        XCTAssertGreaterThanOrEqual(night.bodyOnCanvasContrast, 15.0)
        XCTAssertGreaterThanOrEqual(night.bodyOnPlateContrast, 14.0)
        XCTAssertGreaterThanOrEqual(night.accentOnCanvasContrast, 8.0)
        XCTAssertGreaterThanOrEqual(night.onAccentStampContrast, 8.0)
        XCTAssertGreaterThanOrEqual(night.chartLineOnPlateContrast, 3.0)
        XCTAssertGreaterThanOrEqual(night.chartBarOnPlateContrast, 3.0)
        XCTAssertTrue(night.isWcagCompliant)

        XCTAssertGreaterThanOrEqual(abs(day.canvasRelativeLuminance - night.canvasRelativeLuminance), 0.72)
    }

    func test03PortCheckedChainsComposeAcrossDomainsAndRejectMismatchesTaintAndMissingSignoff() {
        let cross = ComposableChainValidator.tryComposeChain(ComposableChainValidator.crossDomainCanonicalPreset)
        guard case .valid(_, let inPort, let outPort, let domains, _, let egress, let undo) = cross else {
            return XCTFail("Expected cross-domain preset to be valid")
        }
        XCTAssertEqual(domains.count, 4)
        XCTAssertEqual(inPort, .triggerEvent)
        XCTAssertEqual(outPort, .evidenceBlob)
        XCTAssertEqual(egress, 0)
        XCTAssertTrue(undo)

        XCTAssertTrue(ComposableChainValidator.tryComposeChain(ComposableChainValidator.budgetToChartPreset).isValid)
        XCTAssertTrue(ComposableChainValidator.tryComposeChain(ComposableChainValidator.workflowAirlockPreset, explicitHumanConfirmed: true).isValid)

        let airlockBlocked = ComposableChainValidator.tryComposeChain(
            ComposableChainValidator.workflowAirlockPreset,
            explicitHumanConfirmed: false
        )
        XCTAssertEqual(
            airlockBlocked,
            .blocked(reasonCode: "blocked_requires_human_signoff", message: "L3 / swpoh1 sign-off requires explicit human confirmation.")
        )

        let mismatch = ComposableChainValidator.tryComposeChain(ComposableChainValidator.invalidPortMismatchProbe)
        if case .blocked(let code, _) = mismatch {
            XCTAssertEqual(code, "port_type_mismatch")
        } else {
            XCTFail("Expected port_type_mismatch")
        }

        let tainted = ComposableChainValidator.tryComposeChain(
            ComposableChainValidator.crossDomainCanonicalPreset,
            autonomyLevel: .l1SafeLocal,
            incomingTainted: true
        )
        if case .blocked(let code, _) = tainted {
            XCTAssertEqual(code, "blocked_tainted_autonomous")
        } else {
            XCTFail("Expected blocked_tainted_autonomous")
        }

        XCTAssertFalse(ComposableChainValidator.tryComposeChain([]).isValid)
        XCTAssertFalse(ComposableChainValidator.tryComposeChain(["wf_trigger_gate", "wf_trigger_gate"]).isValid)
        XCTAssertFalse(ComposableChainValidator.tryComposeChain(["unknown_id"]).isValid)
    }

    func test04All16ComponentsExerciseCleanlyAndPreserveOneTapUndoAndZeroEgress() {
        let vm = ComposableComponentViewModel()
        XCTAssertFalse(vm.state.canUndo)

        for spec in ComposableComponentSpec.canonicalCatalog {
            vm.exerciseComponent(spec.componentId)
            XCTAssertTrue(vm.state.current.exercisedComponentIds.contains(spec.componentId))
            XCTAssertEqual(vm.state.cloudEgressBytes, 0)
        }
        XCTAssertEqual(vm.state.current.exercisedComponentIds.count, 16)
        XCTAssertTrue(vm.state.canUndo)
        XCTAssertEqual(vm.state.budgetTotalCents, 12000)
        XCTAssertLessThanOrEqual(vm.state.current.activePinsCount, ComposableStudioConstants.mononoteMaxActivePins)
        XCTAssertLessThanOrEqual(vm.state.current.focusMaskerDba, ComposableStudioConstants.maxFocusMaskerDba)

        let beforeUndoCount = vm.state.undoStack.count
        vm.undo()
        XCTAssertEqual(vm.state.undoStack.count, beforeUndoCount - 1)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func test05ChartsEnforceFiniteClampAndPhoneVsTabletTickDensityCaps() {
        let dirtySpec = ChartPrimitiveSpec(
            kind: .lineSeries,
            unitLabel: "ms",
            minBound: 0,
            maxBound: 100,
            primaryPoints: [
                ChartSeriesPoint(label: "P1", rawValue: .nan),
                ChartSeriesPoint(label: "P2", rawValue: .infinity),
                ChartSeriesPoint(label: "P3", rawValue: -25),
                ChartSeriesPoint(label: "P4", rawValue: 250),
                ChartSeriesPoint(label: "P5", rawValue: 42),
                ChartSeriesPoint(label: "P6", rawValue: 60),
                ChartSeriesPoint(label: "P7", rawValue: 75),
                ChartSeriesPoint(label: "P8", rawValue: 88),
            ],
            alternatePoints: []
        )
        let phonePts = dirtySpec.sanitizedValues(useAlternate: false, maxTicks: ComposableStudioConstants.maxPhoneChartTicks)
        XCTAssertEqual(phonePts.count, 6)
        XCTAssertEqual(phonePts[0].value, 0.0, accuracy: 1e-6)
        XCTAssertEqual(phonePts[1].value, 0.0, accuracy: 1e-6)
        XCTAssertEqual(phonePts[2].value, 0.0, accuracy: 1e-6)
        XCTAssertEqual(phonePts[3].value, 100.0, accuracy: 1e-6)
        XCTAssertEqual(phonePts[4].value, 42.0, accuracy: 1e-6)

        let tabletPts = dirtySpec.sanitizedValues(useAlternate: false, maxTicks: ComposableStudioConstants.maxTabletChartTicks)
        XCTAssertEqual(tabletPts.count, 8)
    }

    func test06SubstrateModalSheetPreservesStudioCountsAndWiresComposableSheetWithPageSizing() {
        XCTAssertEqual(SubstrateModalSheet.flagshipStudios.count, 4)
        XCTAssertEqual(SubstrateModalSheet.allSovereignStudios.count, 10)
        XCTAssertEqual(
            SubstrateModalSheet.fromLaunchEnvironment(["SELFWARE_SIM_SHEET": "composable_studio"]),
            .composableStudio
        )
        XCTAssertEqual(
            SubstrateModalSheet.fromLaunchEnvironment(["SELFWARE_SIM_SHEET": "open_composable_component_studio"]),
            .composableStudio
        )
        XCTAssertEqual(
            SubstrateModalSheet.fromLaunchEnvironment(["SELFWARE_SIM_SHEET": "composable_studio_night"]),
            .composableStudioNight
        )
        XCTAssertTrue(SubstrateModalSheet.composableStudio.usesAdaptivePageSheetSizing)
        XCTAssertTrue(SubstrateModalSheet.composableStudioNight.usesAdaptivePageSheetSizing)
    }

    func test07ContractSha256ParityAndZeroPillSourceAudit() throws {
        let payload = ComposableCanonicalContract.canonicalContractPayload
        let lines = payload.split(separator: "\n")
        XCTAssertEqual(lines.count, 69)
        XCTAssertEqual(ComposableCanonicalContract.contractSha256Hex.count, 64)

        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/ComposableComponentStudioKit.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        XCTAssertFalse(source.contains("Capsule("), "Composable kit must never use Capsule pills")
        XCTAssertFalse(source.contains("Circle("), "Composable kit must never use Circle pills")
        XCTAssertTrue(source.contains("\"comp_card_\\(componentId)\""))
        XCTAssertTrue(source.contains("\"comp_btn_act_\\(componentId)\""))
        for compId in ComposableStudioConstants.allComponentIds {
            XCTAssertTrue(source.contains("\"\(compId)\""), "Expected SwiftUI source to declare componentId '\(compId)'")
        }
        let staticTags = ComposableStudioConstants.allCanonicalIdentifiers.filter {
            !$0.hasPrefix("comp_card_") && !$0.hasPrefix("comp_btn_act_")
        }
        for tag in staticTags {
            XCTAssertTrue(source.contains("\"\(tag)\""), "Expected SwiftUI source to wire identifier '\(tag)'")
        }
    }

    @MainActor
    func test08RetinaRenderHigTouchTargetsAndIpad2ColumnFolioSpreadAcrossAll5TabsAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let height: CGFloat
            let mode: KaleidoEditionMode
            let tab: ComposableStudioTab
            let expectedTargets: Int
            let leftPlateId: String
            let rightPlateId: String
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "phone_360pt_tab1_workflows_day",
                width: 360,
                height: 800,
                mode: .archivalDay,
                tab: .workflows,
                expectedTargets: 12,
                leftPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.wfTriggerGate),
                rightPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.wfTaintAirlock),
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab2_reminders_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .reminders,
                expectedTargets: 12,
                leftPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.remCadenceAlarm),
                rightPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.remGraceSnooze),
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_680pt_tab3_productivity_2col_day",
                width: 680,
                height: 1024,
                mode: .archivalDay,
                tab: .productivity,
                expectedTargets: 12,
                leftPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.prodInboxTriage),
                rightPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.prodFocusTimer),
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_834pt_tab4_charts_2col_night",
                width: 834,
                height: 1194,
                mode: .nocturneNight,
                tab: .charts,
                expectedTargets: 13,
                leftPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.chartWorkflowSpark),
                rightPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.chartFocusLine),
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_834pt_tab5_composer_2col_day",
                width: 834,
                height: 1194,
                mode: .archivalDay,
                tab: .composer,
                expectedTargets: 13,
                leftPlateId: ComposableStudioConstants.compComposerWorkbenchCard,
                rightPlateId: ComposableStudioConstants.compComposerPreviewCard,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab1_AX4_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .workflows,
                expectedTargets: 12,
                leftPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.wfTriggerGate),
                rightPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.wfTaintAirlock),
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab4_RTL_day",
                width: 375,
                height: 812,
                mode: .archivalDay,
                tab: .charts,
                expectedTargets: 13,
                leftPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.chartWorkflowSpark),
                rightPlateId: ComposableStudioConstants.cardTag(ComposableStudioConstants.chartFocusLine),
                dynamicType: .large,
                layoutDirection: .rightToLeft
            ),
        ]

        for profile in profiles {
            let sheet = ComposableComponentStudioSheet(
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
            XCTAssertGreaterThan(renderedH, 380.0, "[\(profile.name)] unexpectedly short render")

            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            var capturedPlates: [ComposablePlateFrameRect] = []
            let auditView = sheet
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .onPreferenceChange(ComposablePlateFramesKey.self) { plates in
                    capturedPlates = plates
                }
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = max(profile.height, 3800)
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
                profile.expectedTargets,
                "[\(profile.name)] expected \(profile.expectedTargets) HIG targets, got \(targets.count)"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(entry.frame.width, 43.5, "[\(profile.name)] '\(entry.id)' width < 44pt")
                XCTAssertGreaterThanOrEqual(entry.frame.height, 43.5, "[\(profile.name)] '\(entry.id)' height < 44pt")
                XCTAssertGreaterThanOrEqual(entry.frame.minX, -1.0, "[\(profile.name)] '\(entry.id)' bleeds leading")
                XCTAssertLessThanOrEqual(entry.frame.maxX, profile.width + 1.0, "[\(profile.name)] '\(entry.id)' bleeds trailing")
            }

            var platesById: [String: CGRect] = [:]
            for p in capturedPlates where p.frame.width > 0 && p.frame.height > 0 {
                platesById[p.id] = p.frame
            }
            let leftPlate = try XCTUnwrap(platesById[profile.leftPlateId], "[\(profile.name)] missing left plate")
            let rightPlate = try XCTUnwrap(platesById[profile.rightPlateId], "[\(profile.name)] missing right plate")
            if profile.width >= 600 && !profile.dynamicType.isAccessibilitySize {
                XCTAssertGreaterThan(
                    abs(rightPlate.minX - leftPlate.minX),
                    200.0,
                    "[\(profile.name)] expected 2-column Folio Spread"
                )
            } else {
                XCTAssertGreaterThanOrEqual(
                    rightPlate.minY,
                    leftPlate.maxY - 1.0,
                    "[\(profile.name)] expected 1-column stack"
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
                    XCTAssertFalse(overlaps, "[\(profile.name)] overlap between '\(a.id)' and '\(b.id)'")
                }
            }
            window.contentView = nil
            #endif
        }

        let launcherRenderer = ImageRenderer(
            content: ComposableComponentLauncherCard {}.frame(width: 375)
        )
        launcherRenderer.scale = 2.0
        XCTAssertNotNil(launcherRenderer.cgImage)
    }

    func test09Wave51HonestUnmeasuredEgressUntilExplicitMeasurement() throws {
        let unmeasured = ComposableStudioState()
        XCTAssertEqual(unmeasured.egressStatusTag, "EGRESS UNMEASURED")
        let summary = unmeasured.statusSummary(for: ComposableStudioConstants.wfTriggerGate)
        XCTAssertFalse(summary.contains("0 B CLOUD"), "Unmeasured summary must not claim 0 B CLOUD: \(summary)")
        XCTAssertFalse(summary.contains("VERIFIED"), "Unmeasured summary must not claim VERIFIED: \(summary)")

        let measuredZero = ComposableStudioState(measuredCloudEgressBytes: 0)
        XCTAssertEqual(measuredZero.egressStatusTag, "MEASURED 0 B CLOUD")

        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/ComposableComponentStudioKit.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        XCTAssertFalse(source.contains("VERIFIED · 0 B CLOUD"))
        XCTAssertFalse(source.contains("READY · 0 B"))
        XCTAssertFalse(source.contains("0 B EGRESS · UNDO="))
    }
}
