import CSelfwareMobileABI
import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if canImport(AppKit)
import AppKit
#endif
#if canImport(UIKit)
import UIKit
#endif
import XCTest

/// Milestone E2E-2 (`File S`): SwiftPM macOS & Cross-Platform Opaque-Box E2E Suite.
///
/// Verifies wire-format parity (`Grid`, `ResponsiveColumns`, `ResponsiveSpan`, `AppLayoutTemplate`,
/// `HStack.wrapOnCompact`, 24-widget backward compatibility, fail-closed `WebView`/unknown enum),
/// safe-area/orb/radial-ring geometry & state machine, Architectural Light + Dark ("Less Phi")
/// theme resolution, live Rust FFI `Grid` validation/security checks, and `#if canImport(AppKit)`
/// `NSHostingView` multi-viewport smoke rendering.
final class E2ESubstrateSuiteTests: XCTestCase {
    // MARK: - Helpers

    private func makeTempSandbox(label: String) throws -> URL {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent(
            "selfware-e2e-swiftpm-\(label)-\(UUID().uuidString)",
            isDirectory: true
        )
        try fm.createDirectory(at: root, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: root)
        }
        return root
    }

    private func invokeBuildOrEditViaCABI(
        vaultDir: URL,
        prompt: String = "Validate grid",
        neuralBundleJson: String
    ) throws -> (ok: Bool, error: String?, rawJson: String) {
        let key = [UInt8](repeating: 0x42, count: Int(SW_MOBILE_KEY_LEN))
        let handle: OpaquePointer? = vaultDir.path.withCString { vaultPtr in
            key.withUnsafeBufferPointer { keyBuf in
                sw_mobile_init(
                    vaultPtr,
                    keyBuf.baseAddress,
                    key.count,
                    UInt8(SW_MOBILE_PRIVACY_SOVEREIGN_DEVICE_ONLY)
                )
            }
        }
        let unwrappedHandle = try XCTUnwrap(handle, "sw_mobile_init returned nil")
        defer { sw_mobile_destroy(unwrappedHandle) }

        let cStr: UnsafeMutablePointer<CChar>? = prompt.withCString { promptPtr in
            neuralBundleJson.withCString { bundlePtr in
                sw_mobile_build_or_edit_micro_app(unwrappedHandle, promptPtr, nil, bundlePtr, nil, nil)
            }
        }
        let rawPtr = try XCTUnwrap(cStr, "sw_mobile_build_or_edit_micro_app returned nil")
        let rawJson = String(cString: rawPtr)
        sw_mobile_free_string(rawPtr)

        let data = try XCTUnwrap(rawJson.data(using: .utf8))
        let obj = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let ok = (obj["ok"] as? Bool) ?? false
        let error = obj["error"] as? String
        return (ok, error, rawJson)
    }

    private func makeBundleJsonForFfiValidation(
        gridId: String = "grid_root",
        layoutTemplate: String = "dashboard_grid",
        minItemWidth: Double? = nil,
        spacing: Double? = nil
    ) -> String {
        var gridFields: [String] = [
            "\"id\": \"\(gridId)\"",
            "\"type\": \"Grid\"",
            "\"columns\": { \"compact\": 1, \"flagship\": 2, \"foldable\": 3, \"tablet\": 4 }",
        ]
        if let minItemWidth {
            gridFields.append("\"min_item_width\": \(minItemWidth)")
        }
        if let spacing {
            gridFields.append("\"spacing\": \(spacing)")
        }
        gridFields.append("\"children\": [{ \"id\": \"t1\", \"type\": \"Text\", \"content\": \"ok\" }]")

        return """
        {
          "id": "e2e_grid_val",
          "title": "Grid Validation",
          "version": 1,
          "description": "Grid validation bundle",
          "layout_template": "\(layoutTemplate)",
          "swl_workflow": {
            "name": "validate_grid",
            "triggers": [],
            "actions": [
              { "type": "AppendRecord", "id": "act_1", "collection": "items", "fields": ["val"] }
            ],
            "guardrails": []
          },
          "ui_tree": {
            \(gridFields.joined(separator: ",\n    "))
          },
          "created_by_model": "e2e_test",
          "kv_precision": "RotatedQ4_0"
        }
        """
    }

    private func assertOrbInsideSafeBounds(
        _ orb: OrbPosition,
        viewport: ViewportMetrics,
        orbDiameter: Double = OrbSnapGeometry.defaultOrbDiameter,
        margin: Double = OrbSnapGeometry.defaultEdgeMargin,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        let sa = viewport.safeArea.sanitized()
        let r = orbDiameter * 0.5
        XCTAssertTrue(orb.x.isFinite && orb.y.isFinite, "Orb coordinates must be finite", file: file, line: line)
        XCTAssertGreaterThanOrEqual(orb.x - r, sa.leading + margin - 1e-3, "Orb clipped leading edge", file: file, line: line)
        XCTAssertLessThanOrEqual(orb.x + r, viewport.width - sa.trailing - margin + 1e-3, "Orb clipped trailing edge", file: file, line: line)
        XCTAssertGreaterThanOrEqual(orb.y - r, sa.top + margin - 1e-3, "Orb clipped top safe edge", file: file, line: line)
        XCTAssertLessThanOrEqual(orb.y + r, viewport.height - sa.bottom - margin + 1e-3, "Orb clipped bottom safe edge", file: file, line: line)
    }

    private func assertRadialRingTargetsValid(
        orb: OrbPosition,
        targets: [RadialRingTarget],
        viewport: ViewportMetrics,
        orbDiameter: Double = OrbSnapGeometry.defaultOrbDiameter,
        margin: Double = OrbSnapGeometry.defaultEdgeMargin,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        XCTAssertEqual(targets.count, 6, "Radial ring must contain all 6 canonical actions", file: file, line: line)
        XCTAssertEqual(targets.map(\.action), RadialCommandAction.allCases, file: file, line: line)
        let sa = viewport.safeArea.sanitized()
        let orbR = orbDiameter * 0.5

        for (i, target) in targets.enumerated() {
            XCTAssertTrue(
                target.x.isFinite && target.y.isFinite && target.angleRadians.isFinite,
                "Target \(target.action.wireId) must have finite coordinates",
                file: file,
                line: line
            )
            XCTAssertGreaterThanOrEqual(target.diameter, 44.0, "Target \(target.action.wireId) < 44pt", file: file, line: line)
            let tr = target.diameter * 0.5
            XCTAssertGreaterThanOrEqual(target.x - tr, sa.leading + margin - 1e-3, "Target \(target.action.wireId) clipped left", file: file, line: line)
            XCTAssertLessThanOrEqual(target.x + tr, viewport.width - sa.trailing - margin + 1e-3, "Target \(target.action.wireId) clipped right", file: file, line: line)
            XCTAssertGreaterThanOrEqual(target.y - tr, sa.top + margin - 1e-3, "Target \(target.action.wireId) clipped top", file: file, line: line)
            XCTAssertLessThanOrEqual(target.y + tr, viewport.height - sa.bottom - margin + 1e-3, "Target \(target.action.wireId) clipped bottom", file: file, line: line)

            let orbDist = hypot(target.x - orb.x, target.y - orb.y)
            XCTAssertGreaterThanOrEqual(orbDist, orbR + tr - 0.5, "Target \(target.action.wireId) overlaps orb", file: file, line: line)

            for j in (i + 1)..<targets.count {
                let other = targets[j]
                let pairDist = hypot(other.x - target.x, other.y - target.y)
                let minDist = (target.diameter + other.diameter) * 0.5
                XCTAssertGreaterThanOrEqual(
                    pairDist,
                    minDist - 0.5,
                    "Targets \(target.action.wireId) and \(other.action.wireId) overlap",
                    file: file,
                    line: line
                )
            }
        }
    }

    // MARK: - T1-F02-05: Landscape Safe-Area Avoidance

    func testT1F0205LandscapeSafeAreaCutoutAvoidance() {
        let landscape = ViewportMetrics(
            width: 874.0,
            height: 402.0,
            safeArea: SafeAreaInsets(top: 0.0, bottom: 21.0, leading: 59.0, trailing: 59.0)
        )
        XCTAssertEqual(landscape.safeContentWidth(), 756.0, accuracy: 1e-4)
        XCTAssertEqual(landscape.safeContentHeight(), 381.0, accuracy: 1e-4)
        XCTAssertEqual(landscape.viewportClass, .tablet)

        let leadingOrb = OrbSnapGeometry.snapToSafeEdge(rawX: 12.0, rawY: 390.0, viewport: landscape)
        XCTAssertEqual(leadingOrb.edge, .leading)
        assertOrbInsideSafeBounds(leadingOrb, viewport: landscape)
        let leadingTargets = OrbSnapGeometry.clampRadialRingPositions(orb: leadingOrb, viewport: landscape)
        assertRadialRingTargetsValid(orb: leadingOrb, targets: leadingTargets, viewport: landscape)

        let trailingOrb = OrbSnapGeometry.snapToSafeEdge(rawX: 865.0, rawY: 8.0, viewport: landscape)
        XCTAssertEqual(trailingOrb.edge, .trailing)
        assertOrbInsideSafeBounds(trailingOrb, viewport: landscape)
        let trailingTargets = OrbSnapGeometry.clampRadialRingPositions(orb: trailingOrb, viewport: landscape)
        assertRadialRingTargetsValid(orb: trailingOrb, targets: trailingTargets, viewport: landscape)
    }

    // MARK: - T1-F03-03: FloatingPhiOrbController Lifecycle

    @MainActor
    func testT1F0303FloatingPhiOrbControllerIdleDimAndEdgeTuckLifecycle() async throws {
        let vp = ViewportMetrics(
            width: 402.0,
            height: 874.0,
            safeArea: SafeAreaInsets(top: 59.0, bottom: 34.0, leading: 0.0, trailing: 0.0)
        )

        // 1. Deterministic programmatic lifecycle
        let controller = FloatingPhiOrbController(
            viewport: vp,
            initialEdge: .trailing,
            enableAutomaticIdleTimers: false
        )
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)
        let untuckedX = controller.displayedCenter().x

        controller.triggerIdleDim()
        XCTAssertEqual(controller.activityState, .autoDimmed)
        XCTAssertLessThan(controller.displayedOpacity, 0.75)
        XCTAssertEqual(controller.displayedCenter().x, untuckedX, accuracy: 1e-4)

        controller.triggerIdleTuck()
        XCTAssertEqual(controller.activityState, .edgeTucked)
        XCTAssertLessThan(controller.displayedOpacity, 0.75)
        let tuckedX = controller.displayedCenter().x
        XCTAssertGreaterThan(tuckedX, untuckedX)
        let visibleStrip = vp.width - (tuckedX - controller.orbDiameter * 0.5)
        XCTAssertGreaterThanOrEqual(visibleStrip, 28.0 - 1e-4)

        controller.wake()
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)
        XCTAssertEqual(controller.displayedCenter().x, untuckedX, accuracy: 1e-4)

        // 2. Real async idle timer lifecycle: Active -> AutoDimmed -> EdgeTucked
        let timedController = FloatingPhiOrbController(
            viewport: vp,
            initialEdge: .leading,
            idleDimDelaySeconds: 0.06,
            idleTuckDelaySeconds: 0.14,
            enableAutomaticIdleTimers: true
        )
        XCTAssertEqual(timedController.activityState, .active)
        for _ in 0..<80 {
            if timedController.activityState != .active {
                break
            }
            try await Task.sleep(for: .milliseconds(15))
        }
        XCTAssertTrue(
            timedController.activityState == .autoDimmed || timedController.activityState == .edgeTucked,
            "Expected autoDimmed (or edgeTucked) after short idle delay, got \(timedController.activityState)"
        )
        for _ in 0..<100 {
            if timedController.activityState == .edgeTucked {
                break
            }
            try await Task.sleep(for: .milliseconds(15))
        }
        XCTAssertEqual(timedController.activityState, .edgeTucked)
        timedController.wake()
        XCTAssertEqual(timedController.activityState, .active)
        timedController.cancelIdleTimers()
    }

    // MARK: - T1-F03-04: Wake from AutoDimmed and EdgeTucked via Tap/Wake & Drag

    @MainActor
    func testT1F0304WakeFromAutoDimmedAndEdgeTuckedViaWakeAndDrag() {
        let vp = ViewportMetrics(
            width: 402.0,
            height: 874.0,
            safeArea: SafeAreaInsets(top: 59.0, bottom: 34.0, leading: 0.0, trailing: 0.0)
        )
        let controller = FloatingPhiOrbController(
            viewport: vp,
            initialEdge: .trailing,
            enableAutomaticIdleTimers: false
        )
        let untuckedX = controller.displayedCenter().x

        // 1. AutoDimmed -> wake()
        controller.triggerIdleDim()
        XCTAssertEqual(controller.activityState, .autoDimmed)
        XCTAssertLessThan(controller.displayedOpacity, 0.75)
        controller.wake()
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)
        XCTAssertEqual(controller.displayedCenter().x, untuckedX, accuracy: 1e-4)

        // 2. AutoDimmed -> beginDrag() -> endDrag(...)
        controller.triggerIdleDim()
        XCTAssertEqual(controller.activityState, .autoDimmed)
        controller.beginDrag()
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertTrue(controller.isDragging)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)
        controller.endDrag(at: CGPoint(x: vp.width, y: 400.0))
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)
        XCTAssertEqual(controller.displayedCenter().x, untuckedX, accuracy: 1e-4)

        // 3. EdgeTucked -> wake()
        controller.triggerIdleTuck()
        XCTAssertEqual(controller.activityState, .edgeTucked)
        XCTAssertGreaterThan(controller.displayedCenter().x, untuckedX)
        controller.wake()
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)
        XCTAssertEqual(controller.displayedCenter().x, untuckedX, accuracy: 1e-4)

        // 4. EdgeTucked -> beginDrag() -> endDrag(...)
        controller.triggerIdleTuck()
        XCTAssertEqual(controller.activityState, .edgeTucked)
        controller.beginDrag()
        XCTAssertEqual(controller.activityState, .active)
        controller.endDrag(at: CGPoint(x: vp.width, y: 400.0))
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)
        XCTAssertEqual(controller.displayedCenter().x, untuckedX, accuracy: 1e-4)
    }

    // MARK: - T1-F05-01..04 & T2-F05-01..05: Canonical Breakpoints & Boundaries

    func testT1F0501To04AndT2F0501To05CanonicalBreakpointsAndBoundaries() {
        // T1-F05-01..04
        for w in [360.0, 375.0] {
            let vc = ViewportClass.fromWidth(w)
            XCTAssertEqual(vc, .compact)
            XCTAssertEqual(vc.defaultGridColumns, 1)
            XCTAssertEqual(vc.wireName, "compact")
        }
        for w in [402.0, 412.0] {
            let vc = ViewportClass.fromWidth(w)
            XCTAssertEqual(vc, .flagship)
            XCTAssertEqual(vc.defaultGridColumns, 2)
            XCTAssertEqual(vc.wireName, "flagship")
        }
        let foldable = ViewportClass.fromWidth(680.0)
        XCTAssertEqual(foldable, .foldable)
        XCTAssertEqual(foldable.defaultGridColumns, 3)
        XCTAssertEqual(foldable.wireName, "foldable")

        for w in [1024.0, 1366.0] {
            let vc = ViewportClass.fromWidth(w)
            XCTAssertEqual(vc, .tablet)
            XCTAssertEqual(vc.defaultGridColumns, 4)
            XCTAssertEqual(vc.wireName, "tablet")
        }

        // T2-F05-01..03 exact thresholds
        XCTAssertEqual(ViewportClass.fromWidth(389.9), .compact)
        XCTAssertEqual(ViewportClass.fromWidth(390.0), .flagship)
        XCTAssertEqual(ViewportClass.fromWidth(599.9), .flagship)
        XCTAssertEqual(ViewportClass.fromWidth(600.0), .foldable)
        XCTAssertEqual(ViewportClass.fromWidth(839.9), .foldable)
        XCTAssertEqual(ViewportClass.fromWidth(840.0), .tablet)

        // T2-F05-04 all 13 canonical probe widths
        let probes: [(Double, ViewportClass)] = [
            (360.0, .compact),
            (375.0, .compact),
            (389.9, .compact),
            (390.0, .flagship),
            (402.0, .flagship),
            (412.0, .flagship),
            (599.9, .flagship),
            (600.0, .foldable),
            (680.0, .foldable),
            (839.9, .foldable),
            (840.0, .tablet),
            (1024.0, .tablet),
            (1366.0, .tablet),
        ]
        for (width, expected) in probes {
            XCTAssertEqual(ViewportClass.fromWidth(width), expected, "Width \(width) mismatch")
        }

        // T2-F05-05 degenerate widths
        for bad in [0.0, -100.0, Double.nan, Double.infinity, -Double.infinity] {
            XCTAssertEqual(ViewportClass.fromWidth(bad), .compact, "Degenerate width \(bad) should fall back safely")
        }
    }

    // MARK: - T1-F06-01,02,04 & T2-F06-01,04,05: Grid Wire Round-Trip, Columns, MinItemWidth & Errors

    func testT1F0601_02_04GridRoundTripColumnsAndMinItemWidth() throws {
        // T1-F06-01
        let gridJson = """
        {
          "id": "kpi_grid",
          "type": "Grid",
          "columns": { "compact": 1, "flagship": 2, "foldable": 3, "tablet": 4 },
          "min_item_width": 180.0,
          "spacing": 12.0,
          "spans": [
            { "compact": 1, "flagship": 2, "foldable": 2, "tablet": 2 },
            { "compact": 1, "flagship": 1, "foldable": 1, "tablet": 1 },
            1,
            1
          ],
          "children": [
            { "id": "m1", "type": "Metric", "title": "HR", "value": "72", "unit": "bpm" },
            { "id": "m2", "type": "Metric", "title": "SpO2", "value": "99", "unit": "%" },
            { "id": "m3", "type": "Metric", "title": "Steps", "value": "8400" },
            { "id": "m4", "type": "Metric", "title": "Sleep", "value": "7.5", "unit": "h" }
          ]
        }
        """
        let decoded = try JSONDecoder().decode(UiNode.self, from: XCTUnwrap(gridJson.data(using: .utf8)))
        XCTAssertEqual(decoded.kind, .grid)
        XCTAssertEqual(decoded.gridColumns, ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4))
        XCTAssertEqual(decoded.minItemWidth, 180.0)
        XCTAssertEqual(decoded.spacing, 12.0)
        XCTAssertEqual(decoded.spans.count, 4)
        XCTAssertEqual(decoded.children.count, 4)

        let reencoded = try JSONEncoder().encode(decoded)
        let roundtripped = try JSONDecoder().decode(UiNode.self, from: reencoded)
        XCTAssertEqual(roundtripped, decoded)

        // T1-F06-02
        let cols = try XCTUnwrap(decoded.gridColumns)
        for (width, expected) in [(375.0, 1), (402.0, 2), (680.0, 3), (1024.0, 4)] {
            let vp = ViewportMetrics(width: width, height: 900.0)
            XCTAssertEqual(
                resolveGridColumns(columns: cols, minItemWidth: nil, spacing: 12.0, viewport: vp, horizontalPadding: 0.0),
                expected
            )
        }

        // T1-F06-04: min_item_width: 180.0 fallback (nil -> default 1/2/3/4 cap; fixed(12) -> 1/2/3/5 fit)
        let cap12 = ResponsiveColumns.fixed(12)
        for (width, expectedDefaultCap, expectedFit) in [(360.0, 1, 1), (412.0, 2, 2), (680.0, 3, 3), (1024.0, 4, 5)] {
            let vp = ViewportMetrics(width: width, height: 900.0)
            XCTAssertEqual(
                resolveGridColumns(columns: nil, minItemWidth: 180.0, spacing: 12.0, viewport: vp, horizontalPadding: 0.0),
                expectedDefaultCap
            )
            XCTAssertEqual(
                resolveGridColumns(columns: cap12, minItemWidth: 180.0, spacing: 12.0, viewport: vp, horizontalPadding: 0.0),
                expectedFit
            )
        }
    }

    func testT2F0601_04_05GridClampingSpansAndInvalidInputs() throws {
        // T2-F06-01: 0 -> 1, 13 / 255 -> 12
        XCTAssertEqual(ResponsiveColumns.fixed(0), ResponsiveColumns.fixed(1))
        XCTAssertEqual(ResponsiveColumns.fixed(-5), ResponsiveColumns.fixed(1))
        XCTAssertEqual(ResponsiveColumns.fixed(13), ResponsiveColumns.fixed(12))
        XCTAssertEqual(ResponsiveColumns.fixed(255), ResponsiveColumns.fixed(12))
        let clampedJson = #"{"compact": 0, "flagship": 13, "foldable": 255, "tablet": 12}"#
        let clampedCols = try JSONDecoder().decode(ResponsiveColumns.self, from: XCTUnwrap(clampedJson.data(using: .utf8)))
        XCTAssertEqual(clampedCols.compact, 1)
        XCTAssertEqual(clampedCols.flagship, 12)
        XCTAssertEqual(clampedCols.foldable, 12)
        XCTAssertEqual(clampedCols.tablet, 12)

        // T2-F06-04: spans.len() < children.len(), spans.len() > children.len(), span = 0, span = 12 on 2-col grid
        let children = [
            UiNode(id: "c1", kind: .metric, title: "A", value: "1"),
            UiNode(id: "c2", kind: .metric, title: "B", value: "2"),
            UiNode(id: "c3", kind: .metric, title: "C", value: "3"),
        ]
        let shortSpans = [ResponsiveSpan.fixed(0), ResponsiveSpan.fixed(12)]
        let shortRows = ResponsiveLayoutResolver.packGridRows(
            children: children,
            spans: shortSpans,
            viewportClass: .flagship,
            resolvedColumns: 2
        )
        // c1 span=0->1, c2 span=12->2 (wraps to next row), c3 missing span->1 (wraps to next row)
        XCTAssertEqual(shortRows.count, 3)
        XCTAssertEqual(shortRows[0].map(\.span), [1])
        XCTAssertEqual(shortRows[1].map(\.span), [2])
        XCTAssertEqual(shortRows[2].map(\.span), [1])

        let longSpans = [
            ResponsiveSpan.fixed(1),
            ResponsiveSpan.fixed(1),
            ResponsiveSpan.fixed(1),
            ResponsiveSpan.fixed(4),
            ResponsiveSpan.fixed(9),
        ]
        let longRows = ResponsiveLayoutResolver.packGridRows(
            children: children,
            spans: longSpans,
            viewportClass: .flagship,
            resolvedColumns: 2
        )
        XCTAssertEqual(longRows.flatMap { $0.map(\.node.id) }, ["c1", "c2", "c3"])
        XCTAssertEqual(longRows.count, 2)

        // T2-F06-05: Negative/NaN min_item_width/spacing handled safely in Swift layout solver
        let vp = ViewportMetrics(width: 402, height: 874)
        XCTAssertEqual(
            resolveGridColumns(columns: .default, minItemWidth: -50.0, spacing: .nan, viewport: vp, horizontalPadding: -10.0),
            2
        )
        XCTAssertEqual(
            resolveGridColumns(columns: .default, minItemWidth: .nan, spacing: -12.0, viewport: vp, horizontalPadding: 0.0),
            2
        )

        // Non-integer columns JSON fails ResponsiveColumns decoding cleanly
        let badColsData = Data(#"{"compact":"two","flagship":2}"#.utf8)
        XCTAssertThrowsError(try JSONDecoder().decode(ResponsiveColumns.self, from: badColsData))

        // Live Rust C-ABI (`sw_mobile_build_or_edit_micro_app`) rejects negative min_item_width,
        // negative spacing, and <script> in Grid.id with typed error payloads.
        let sandbox = try makeTempSandbox(label: "t2-f06-05")
        let vaultDir = sandbox.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let negMinWidthResult = try invokeBuildOrEditViaCABI(
            vaultDir: vaultDir,
            neuralBundleJson: makeBundleJsonForFfiValidation(minItemWidth: -50.0)
        )
        XCTAssertFalse(negMinWidthResult.ok, "Rust FFI must reject negative min_item_width")
        let negMinWidthErr = try XCTUnwrap(negMinWidthResult.error)
        XCTAssertTrue(
            negMinWidthErr.contains("invalid micro-app field 'ui_tree.min_item_width'"),
            "Unexpected min_item_width error: \(negMinWidthErr)"
        )
        XCTAssertTrue(
            negMinWidthErr.contains("min_item_width must be finite and > 0"),
            "Unexpected min_item_width reason: \(negMinWidthErr)"
        )

        let negSpacingResult = try invokeBuildOrEditViaCABI(
            vaultDir: vaultDir,
            neuralBundleJson: makeBundleJsonForFfiValidation(spacing: -12.0)
        )
        XCTAssertFalse(negSpacingResult.ok, "Rust FFI must reject negative spacing")
        let negSpacingErr = try XCTUnwrap(negSpacingResult.error)
        XCTAssertTrue(
            negSpacingErr.contains("invalid micro-app field 'ui_tree.spacing'"),
            "Unexpected spacing error: \(negSpacingErr)"
        )
        XCTAssertTrue(
            negSpacingErr.contains("spacing must be finite and >= 0"),
            "Unexpected spacing reason: \(negSpacingErr)"
        )

        let scriptIdResult = try invokeBuildOrEditViaCABI(
            vaultDir: vaultDir,
            neuralBundleJson: makeBundleJsonForFfiValidation(gridId: "bad<script>alert(1)</script>")
        )
        XCTAssertFalse(scriptIdResult.ok, "Rust FFI must reject <script> in Grid.id")
        let scriptIdErr = try XCTUnwrap(scriptIdResult.error)
        XCTAssertTrue(
            scriptIdErr.contains("security guardrail rejected 'ui_tree.id'"),
            "Unexpected script Grid.id error: \(scriptIdErr)"
        )
        XCTAssertTrue(
            scriptIdErr.contains("<script>"),
            "Expected <script> mention in security guardrail error: \(scriptIdErr)"
        )
    }

    // MARK: - T1-F07-01: HStack.wrapOnCompact

    func testT1F0701HStackWrapOnCompactDecodeEncodeAndOmission() throws {
        let wrappedJson = """
        {
          "id": "hs_wrap",
          "type": "HStack",
          "spacing": 8,
          "wrap_on_compact": true,
          "children": [
            { "id": "t1", "type": "Text", "text": "One" },
            { "id": "t2", "type": "Text", "text": "Two" }
          ]
        }
        """
        let wrapped = try JSONDecoder().decode(UiNode.self, from: XCTUnwrap(wrappedJson.data(using: .utf8)))
        XCTAssertEqual(wrapped.kind, .hStack)
        XCTAssertEqual(wrapped.wrapOnCompact, true)
        let wrappedEncoded = try XCTUnwrap(String(data: try JSONEncoder().encode(wrapped), encoding: .utf8))
        XCTAssertTrue(wrappedEncoded.contains("wrap_on_compact"))

        let legacyJson = """
        {
          "id": "hs_legacy",
          "type": "HStack",
          "spacing": 8,
          "children": [
            { "id": "t1", "type": "Text", "text": "One" },
            { "id": "t2", "type": "Text", "text": "Two" }
          ]
        }
        """
        let legacy = try JSONDecoder().decode(UiNode.self, from: XCTUnwrap(legacyJson.data(using: .utf8)))
        XCTAssertNil(legacy.wrapOnCompact)
        let legacyEncoded = try XCTUnwrap(String(data: try JSONEncoder().encode(legacy), encoding: .utf8))
        XCTAssertFalse(legacyEncoded.contains("wrap_on_compact"))
    }

    // MARK: - T1-F08-01 & T2-F08-01,04: AppLayoutTemplate Round-Trip & Rejections

    func testT1F0801AndT2F0801_04AllSixLayoutTemplatesAndUnknownRejection() throws {
        let expectedWireNames = [
            "dashboard_grid",
            "master_detail_split",
            "focus_stage",
            "tracker_log",
            "feed_journal",
            "hardware_console",
        ]
        XCTAssertEqual(AppLayoutTemplate.allCases.map(\.wireName), expectedWireNames)

        for (idx, template) in AppLayoutTemplate.allCases.enumerated() {
            let wire = expectedWireNames[idx]
            let bundleJson = """
            {
              "id": "tpl_\(wire)",
              "title": "Template \(wire)",
              "version": 1,
              "description": "Template test",
              "layout_template": "\(wire)",
              "ui_tree": { "id": "root", "type": "VStack", "children": [] },
              "rendered_state": {
                "app_id": "tpl_\(wire)",
                "version": 1,
                "layout_template": "\(wire)",
                "metrics": {},
                "progress": {},
                "collections": {},
                "state_values": {},
                "record_counts": {}
              }
            }
            """
            let bundle = try JSONDecoder().decode(MicroAppBundle.self, from: XCTUnwrap(bundleJson.data(using: .utf8)))
            XCTAssertEqual(bundle.layoutTemplate, template)
            XCTAssertEqual(bundle.renderedState?.layoutTemplate, template)
            XCTAssertEqual(bundle.effectiveLayoutTemplate, template)

            let reencoded = try JSONEncoder().encode(bundle)
            let roundtripped = try JSONDecoder().decode(MicroAppBundle.self, from: reencoded)
            XCTAssertEqual(roundtripped.layoutTemplate, template)
            XCTAssertEqual(roundtripped.renderedState?.layoutTemplate, template)
        }

        // T2-F08-01: Unknown layout_template fails closed in AppLayoutTemplate decode and Rust FFI
        let unknownTemplateJson = """
        {
          "id": "tpl_bad",
          "title": "Bad Template",
          "version": 1,
          "layout_template": "carousel_3d",
          "ui_tree": { "id": "root", "type": "VStack", "children": [] }
        }
        """
        // Direct AppLayoutTemplate decode fails closed.
        XCTAssertThrowsError(
            try JSONDecoder().decode(AppLayoutTemplate.self, from: Data(#""carousel_3d""#.utf8))
        )
        // Rust C-ABI `sw_mobile_build_or_edit_micro_app` fails closed on unknown `layout_template` ("carousel_3d").
        let tplSandbox = try makeTempSandbox(label: "t2-f08-01")
        let tplVaultDir = tplSandbox.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: tplVaultDir, withIntermediateDirectories: true)
        let badTemplateResult = try invokeBuildOrEditViaCABI(
            vaultDir: tplVaultDir,
            neuralBundleJson: makeBundleJsonForFfiValidation(layoutTemplate: "carousel_3d")
        )
        XCTAssertFalse(badTemplateResult.ok, "Rust FFI must fail closed on unknown layout_template carousel_3d")
        let badTemplateErr = try XCTUnwrap(badTemplateResult.error)
        XCTAssertTrue(
            badTemplateErr.contains("unknown variant") && badTemplateErr.contains("carousel_3d"),
            "Unexpected unknown layout_template error: \(badTemplateErr)"
        )
        // Documented Swift client tolerance: MicroAppBundle.init(from:) uses decodeFirst with try? for optional layout_template,
        // degrading unknown legacy optional values to nil while Rust FFI enforces strict schema rejection.
        let badBundle = try JSONDecoder().decode(MicroAppBundle.self, from: XCTUnwrap(unknownTemplateJson.data(using: .utf8)))
        XCTAssertNil(badBundle.layoutTemplate)

        // T2-F08-04: RenderedAppState layoutTemplate fidelity & omitted nil
        let omittedState = try JSONDecoder().decode(
            RenderedAppState.self,
            from: Data(#"{"app_id":"a1","version":1,"metrics":{},"progress":{},"collections":{},"state_values":{},"record_counts":{}}"#.utf8)
        )
        XCTAssertNil(omittedState.layoutTemplate)

        let overrideBundle = MicroAppBundle(
            appId: "a1",
            name: "Override Test",
            version: 2,
            summary: "",
            ui: UiNode(id: "r", kind: .vStack),
            layoutTemplate: .trackerLog,
            renderedState: RenderedAppState(appId: "a1", version: 2, layoutTemplate: .hardwareConsole)
        )
        XCTAssertEqual(overrideBundle.effectiveLayoutTemplate, .hardwareConsole)
    }

    // MARK: - T1-F09-01 & T2-F09-05: 24 Legacy Variants & Fail-Closed WebView

    func testT1F0901AndT2F0905Legacy24WidgetsAndWebViewFailClosed() throws {
        // T1-F09-01
        let legacyKinds = UiNodeKind.allCases.filter { $0 != .grid }
        XCTAssertEqual(legacyKinds.count, 27)
        for kind in legacyKinds {
            let minimalJson = #"{"id":"n_\#(kind.rawValue)","type":"\#(kind.rawValue)"}"#
            let node = try JSONDecoder().decode(UiNode.self, from: XCTUnwrap(minimalJson.data(using: .utf8)))
            XCTAssertEqual(node.kind, kind)
        }

        // T2-F09-05: Unknown "type": "WebView" must fail closed with DecodingError
        let webViewNodeJson = #"{"id":"evil","type":"WebView","content":"<script>alert(1)</script>"}"#
        XCTAssertThrowsError(
            try JSONDecoder().decode(UiNode.self, from: XCTUnwrap(webViewNodeJson.data(using: .utf8)))
        )
        let webViewBundleJson = """
        {
          "id": "evil_app",
          "title": "Evil App",
          "version": 1,
          "ui_tree": \(webViewNodeJson)
        }
        """
        XCTAssertThrowsError(
            try JSONDecoder().decode(MicroAppBundle.self, from: XCTUnwrap(webViewBundleJson.data(using: .utf8)))
        )
    }

    // MARK: - T2-F02-01..04: Safe-Area Boundary & Pathological Fallbacks

    func testT2F0201To04SafeAreaBoundariesAndPathologicalFallbacks() {
        // T2-F02-01: Zero insets
        let zeroVp = ViewportMetrics(width: 375.0, height: 812.0, safeArea: .zero)
        XCTAssertEqual(zeroVp.safeContentWidth(), 375.0, accuracy: 1e-4)
        XCTAssertEqual(zeroVp.safeContentHeight(), 812.0, accuracy: 1e-4)
        let zeroOrb = OrbSnapGeometry.snapToSafeEdge(rawX: 0.0, rawY: 0.0, viewport: zeroVp)
        assertOrbInsideSafeBounds(zeroOrb, viewport: zeroVp)
        let zeroRing = OrbSnapGeometry.clampRadialRingPositions(orb: zeroOrb, viewport: zeroVp)
        assertRadialRingTargetsValid(orb: zeroOrb, targets: zeroRing, viewport: zeroVp)

        // T2-F02-02: Extreme asymmetric insets
        let asymVp = ViewportMetrics(
            width: 402.0,
            height: 874.0,
            safeArea: SafeAreaInsets(top: 64.0, bottom: 40.0, leading: 59.0, trailing: 16.0)
        )
        let asymLead = OrbSnapGeometry.snapToSafeEdge(rawX: 0.0, rawY: 0.0, viewport: asymVp)
        XCTAssertEqual(asymLead.edge, .leading)
        XCTAssertEqual(asymLead.x, 59.0 + 12.0 + 28.0, accuracy: 1e-4)
        XCTAssertEqual(asymLead.y, 64.0 + 12.0 + 28.0, accuracy: 1e-4)

        let asymTrail = OrbSnapGeometry.snapToSafeEdge(rawX: 402.0, rawY: 874.0, viewport: asymVp)
        XCTAssertEqual(asymTrail.edge, .trailing)
        XCTAssertEqual(asymTrail.x, 402.0 - 16.0 - 12.0 - 28.0, accuracy: 1e-4)
        XCTAssertEqual(asymTrail.y, 874.0 - 40.0 - 12.0 - 28.0, accuracy: 1e-4)

        // T2-F02-03: Negative / NaN / Infinity insets sanitize to 0.0
        let badInsets = SafeAreaInsets(top: -20.0, bottom: .nan, leading: .infinity, trailing: -.infinity)
        let clean = badInsets.sanitized()
        XCTAssertEqual(clean.top, 0.0, accuracy: 1e-6)
        XCTAssertEqual(clean.bottom, 0.0, accuracy: 1e-6)
        XCTAssertEqual(clean.leading, 0.0, accuracy: 1e-6)
        XCTAssertEqual(clean.trailing, 0.0, accuracy: 1e-6)
        let badVp = ViewportMetrics(width: 402.0, height: 874.0, safeArea: badInsets)
        let badOrb = OrbSnapGeometry.snapToSafeEdge(rawX: 100.0, rawY: 200.0, viewport: badVp)
        assertOrbInsideSafeBounds(badOrb, viewport: badVp)

        // T2-F02-04: Pathological 80x90 & 120x800 midpoint fallback
        let patho80 = ViewportMetrics(
            width: 80.0,
            height: 90.0,
            safeArea: SafeAreaInsets(top: 60.0, bottom: 50.0, leading: 50.0, trailing: 40.0)
        )
        let orb80 = OrbSnapGeometry.snapToSafeEdge(rawX: 25.0, rawY: 30.0, viewport: patho80)
        XCTAssertEqual(orb80.x, 40.0, accuracy: 1e-4)
        XCTAssertEqual(orb80.y, 45.0, accuracy: 1e-4)
        let ring80 = OrbSnapGeometry.clampRadialRingPositions(orb: orb80, viewport: patho80)
        XCTAssertEqual(ring80.count, 6)
        for target in ring80 {
            XCTAssertTrue(target.x.isFinite && target.y.isFinite && target.angleRadians.isFinite)
            XCTAssertTrue((0.0...80.0).contains(target.x))
            XCTAssertTrue((0.0...90.0).contains(target.y))
        }

        let narrow120 = ViewportMetrics(
            width: 120.0,
            height: 800.0,
            safeArea: SafeAreaInsets(top: 40.0, bottom: 30.0, leading: 50.0, trailing: 40.0)
        )
        let orb120 = OrbSnapGeometry.snapToSafeEdge(rawX: 30.0, rawY: 200.0, viewport: narrow120)
        XCTAssertEqual(orb120.x, 60.0, accuracy: 1e-4)
        XCTAssertGreaterThanOrEqual(orb120.y, 40.0 + 12.0 + 28.0 - 1e-3)
        XCTAssertLessThanOrEqual(orb120.y, 800.0 - 30.0 - 12.0 - 28.0 + 1e-3)
        let ring120 = OrbSnapGeometry.clampRadialRingPositions(orb: orb120, viewport: narrow120)
        XCTAssertEqual(ring120.count, 6)
        for target in ring120 {
            XCTAssertTrue(target.x.isFinite && target.y.isFinite)
            XCTAssertTrue((0.0...120.0).contains(target.x))
            XCTAssertTrue((0.0...800.0).contains(target.y))
        }
    }

    // MARK: - T2-F03-01,02,04,05 & T2-F04-01..03: Orb Snap Boundaries, Rapid State & 4-Corner Clamping

    @MainActor
    func testT2F0301_02_04_05AndT2F0401To03OrbSnapAndRadialCorners() {
        let vp = ViewportMetrics(
            width: 402.0,
            height: 874.0,
            safeArea: SafeAreaInsets(top: 59.0, bottom: 34.0, leading: 0.0, trailing: 0.0)
        )

        // T2-F03-01: Exact midpoint x == width/2 -> deterministic leading snap
        let mid = OrbSnapGeometry.snapToSafeEdge(rawX: vp.width * 0.5, rawY: 437.0, viewport: vp)
        XCTAssertEqual(mid.edge, .leading)
        assertOrbInsideSafeBounds(mid, viewport: vp)

        // T2-F03-02: Far out-of-bounds & non-finite drag
        let negOob = OrbSnapGeometry.snapToSafeEdge(rawX: -500.0, rawY: -300.0, viewport: vp)
        XCTAssertEqual(negOob.edge, .leading)
        XCTAssertEqual(negOob.x, 40.0, accuracy: 1e-4)
        XCTAssertEqual(negOob.y, 59.0 + 12.0 + 28.0, accuracy: 1e-4)

        let posOob = OrbSnapGeometry.snapToSafeEdge(rawX: 9999.0, rawY: 9999.0, viewport: vp)
        XCTAssertEqual(posOob.edge, .trailing)
        XCTAssertEqual(posOob.x, 402.0 - 40.0, accuracy: 1e-4)
        XCTAssertEqual(posOob.y, 874.0 - 34.0 - 40.0, accuracy: 1e-4)

        let nanOob = OrbSnapGeometry.snapToSafeEdge(rawX: .nan, rawY: .infinity, viewport: vp)
        assertOrbInsideSafeBounds(nanOob, viewport: vp)

        // T2-F03-04: Rapid transitions
        let rapid = OrbActivityState.edgeTucked
            .onDragStart()
            .onIdleDim()
            .onWake()
            .onToggleRing()
            .onIdleDim()
            .onIdleTuck()
            .onActionSelected()
        XCTAssertEqual(rapid, .active)

        // T2-F03-05: Drag closes open ring cleanly
        let controller = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
        controller.openRing()
        XCTAssertEqual(controller.activityState, .ringOpen)
        controller.updateDrag(to: CGPoint(x: 40, y: 300))
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertTrue(controller.isDragging)
        controller.endDrag(at: CGPoint(x: 40, y: 300))
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.position.edge, .leading)

        // T2-F04-01..03: 4 corners + 4 mid-edges radial arc clamping
        let anchors: [(Double, Double)] = [
            (0.0, 0.0),
            (vp.width, 0.0),
            (0.0, vp.height),
            (vp.width, vp.height),
            (vp.width * 0.5, 0.0),
            (vp.width * 0.5, vp.height),
            (0.0, vp.height * 0.5),
            (vp.width, vp.height * 0.5),
        ]
        for (ax, ay) in anchors {
            let orb = OrbSnapGeometry.snapToSafeEdge(rawX: ax, rawY: ay, viewport: vp)
            let targets = OrbSnapGeometry.clampRadialRingPositions(orb: orb, viewport: vp)
            assertRadialRingTargetsValid(orb: orb, targets: targets, viewport: vp)
            let angles = OrbSnapGeometry.clampRadialRingAngles(orb: orb, viewport: vp)
            XCTAssertEqual(angles.count, 6)
            XCTAssertTrue(angles.allSatisfy(\.isFinite))
        }
    }

    // MARK: - T3-13: Rust Parity Reference Vectors

    func testT313ExactRustParityLayoutColumnSpanAndTemplateVectors() {
        let cols = ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4)
        let span = ResponsiveSpan(compact: 2, flagship: 2, foldable: 2, tablet: 4)

        let vectors: [(width: Double, expectedClass: ViewportClass, expectedCols: Int, expectedSpan: Int)] = [
            (375.0, .compact, 1, 1),
            (402.0, .flagship, 2, 2),
            (680.0, .foldable, 3, 2),
            (1024.0, .tablet, 4, 4),
        ]
        for v in vectors {
            let vp = ViewportMetrics(width: v.width, height: 900.0)
            XCTAssertEqual(vp.viewportClass, v.expectedClass)
            let resolvedCols = resolveGridColumns(
                columns: cols,
                minItemWidth: nil,
                spacing: 12.0,
                viewport: vp,
                horizontalPadding: 0.0
            )
            XCTAssertEqual(resolvedCols, v.expectedCols)
            let resolvedSpan = resolveNodeSpan(
                span: span,
                viewportClass: vp.viewportClass,
                resolvedColumns: resolvedCols
            )
            XCTAssertEqual(resolvedSpan, v.expectedSpan)
        }

        XCTAssertEqual(AppLayoutTemplate.masterDetailSplit.resolveSpec(for: .foldable).splitDetailRatio ?? 0.0, 0.38, accuracy: 1e-6)
        XCTAssertEqual(AppLayoutTemplate.dashboardGrid.resolveSpec(for: .tablet).resolvedColumns, 4)
        XCTAssertEqual(AppLayoutTemplate.focusStage.resolveSpec(for: .tablet).maxContentWidth, 720.0)
        XCTAssertEqual(AppLayoutTemplate.feedJournal.resolveSpec(for: .tablet).maxContentWidth, 820.0)
        XCTAssertEqual(AppLayoutTemplate.trackerLog.resolveSpec(for: .tablet).maxContentWidth, 1040.0)
    }

    // MARK: - Architectural Light + Dark ("Less Phi") Theme & macOS NSHostingView Smoke

    func testArchitecturalLightAndDarkLessPhiPaletteContract() {
        XCTAssertEqual(SelfwarePalette.lightCanvasHex.hex, "#F8F9FA")
        XCTAssertEqual(SelfwarePalette.lightPanelHex.hex, "#FFFFFF")
        XCTAssertEqual(SelfwarePalette.darkCanvasHex.hex, "#0A0C0F")
        XCTAssertEqual(SelfwarePalette.darkPanelHex.hex, "#111418")
        XCTAssertEqual(SelfwarePalette.darkHairlineHex.hex, "#232A34")
        XCTAssertEqual(SelfwarePalette.lightChromeAccentHex.hex, "#3B82F6")
        XCTAssertEqual(SelfwarePalette.darkChromeAccentHex.hex, "#60A5FA")

        // HexColor.parse(nil) preserves amberFallback for mascot/compatibility, whereas chrome accent defaults to Steel-Cobalt.
        XCTAssertEqual(HexColor.parse(nil), .amberFallback)
        XCTAssertEqual(HexColor.parse(nil, fallback: .steelCobaltFallback).hex, "#3B82F6")

        // Contrast foreground checks
        XCTAssertEqual(SelfwarePalette.lightChromeAccentHex.contrastingForegroundHex.hex, "#FFFFFF")
        XCTAssertEqual(SelfwarePalette.darkChromeAccentHex.contrastingForegroundHex.hex, "#0F172A")

        #if canImport(AppKit)
        func srgbHex(of color: Color, appearanceName: NSAppearance.Name) -> String {
            let appearance = NSAppearance(named: appearanceName)!
            var hexOut = ""
            appearance.performAsCurrentDrawingAppearance {
                let nsColor = NSColor(color)
                let srgb = nsColor.usingColorSpace(.sRGB) ?? nsColor
                let r = Int((srgb.redComponent * 255.0).rounded())
                let g = Int((srgb.greenComponent * 255.0).rounded())
                let b = Int((srgb.blueComponent * 255.0).rounded())
                hexOut = String(format: "#%02X%02X%02X", r, g, b)
            }
            return hexOut
        }

        XCTAssertEqual(srgbHex(of: SelfwarePalette.canvas, appearanceName: .aqua), "#F8F9FA")
        XCTAssertEqual(srgbHex(of: SelfwarePalette.panel, appearanceName: .aqua), "#FFFFFF")
        XCTAssertEqual(srgbHex(of: SelfwarePalette.chromeAccent, appearanceName: .aqua), "#3B82F6")
        XCTAssertEqual(srgbHex(of: SelfwarePalette.statusVerified, appearanceName: .aqua), "#059669")

        XCTAssertEqual(srgbHex(of: SelfwarePalette.canvas, appearanceName: .darkAqua), "#0A0C0F")
        XCTAssertEqual(srgbHex(of: SelfwarePalette.panel, appearanceName: .darkAqua), "#111418")
        XCTAssertEqual(srgbHex(of: SelfwarePalette.hairline, appearanceName: .darkAqua), "#232A34")
        XCTAssertEqual(srgbHex(of: SelfwarePalette.chromeAccent, appearanceName: .darkAqua), "#60A5FA")
        XCTAssertEqual(srgbHex(of: SelfwarePalette.statusVerified, appearanceName: .darkAqua), "#34D399")

        // Color.fromHexOrCobalt(nil) & invalid-hex Steel-Cobalt fallback vs custom hex preservation
        XCTAssertEqual(srgbHex(of: Color.fromHexOrCobalt(nil), appearanceName: .aqua), "#3B82F6")
        XCTAssertEqual(srgbHex(of: Color.fromHexOrCobalt(nil), appearanceName: .darkAqua), "#60A5FA")
        XCTAssertEqual(srgbHex(of: Color.fromHexOrCobalt("not-hex"), appearanceName: .aqua), "#3B82F6")
        XCTAssertEqual(srgbHex(of: Color.fromHexOrCobalt("not-hex"), appearanceName: .darkAqua), "#60A5FA")
        XCTAssertEqual(srgbHex(of: Color.fromHexOrCobalt("#14B8A6"), appearanceName: .aqua), "#14B8A6")
        XCTAssertEqual(srgbHex(of: Color.fromHexOrCobalt("#14B8A6"), appearanceName: .darkAqua), "#14B8A6")
        #endif
    }

    #if canImport(AppKit)
    @MainActor
    func testMacOSNSHostingViewSmokeAcrossCanonicalViewportsAndThemes() {
        let bundle = MicroAppBundle(
            appId: "mac-smoke-grid",
            name: "macOS Smoke Grid",
            version: 1,
            summary: "Smoke verification across Light & Dark appearances",
            ui: UiNode(
                id: "root_grid",
                kind: .grid,
                spacing: 12,
                children: [
                    UiNode(id: "m1", kind: .metric, title: "Cloud Bytes", value: "0 B"),
                    UiNode(id: "m2", kind: .metric, title: "Status", value: "Air-Gap"),
                    UiNode(
                        id: "hs1",
                        kind: .hStack,
                        children: [
                            UiNode(id: "b1", kind: .button, title: "Run", action: "run"),
                            UiNode(id: "b2", kind: .button, title: "Export", action: "export"),
                        ],
                        wrapOnCompact: true
                    ),
                ],
                gridColumns: .default
            ),
            layoutTemplate: .dashboardGrid
        )

        for width in [375.0, 402.0, 680.0, 1024.0] {
            for appearanceName in [NSAppearance.Name.aqua, NSAppearance.Name.darkAqua] {
                let vp = ViewportMetrics(width: width, height: 840.0)
                let orbController = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
                orbController.openRing()

                let view = ZStack {
                    SubstrateRendererView(
                        bundle: bundle,
                        viewportOverride: vp,
                        appState: .constant([:]),
                        onDispatchAction: { _, _, _, _, _ in },
                        onVoicePrompt: { _ in },
                        onRollback: { _ in }
                    )
                    FloatingPhiOrbView(
                        controller: orbController,
                        phiMood: .idle,
                        viseme: .rest,
                        isListening: false,
                        isSpeaking: false,
                        audioLevel: 0.0,
                        audioBands: [],
                        streamingTokenCount: 0,
                        thermalThrottled: false,
                        canUndo: false,
                        onSelectAction: { _ in }
                    )
                }
                .environment(\.colorScheme, appearanceName == .darkAqua ? .dark : .light)

                let host = NSHostingView(rootView: view)
                host.appearance = NSAppearance(named: appearanceName)
                host.frame = CGRect(x: 0, y: 0, width: width, height: 840.0)
                host.layoutSubtreeIfNeeded()

                XCTAssertEqual(host.bounds.width, width, accuracy: 1.0)
                XCTAssertEqual(host.bounds.height, 840.0, accuracy: 1.0)
                XCTAssertFalse(host.fittingSize.height <= 0)
            }
        }
    }

    @MainActor
    func testTier5CompactOrbHintPlacementInwardAdjacentAcrossPhoneAndTablet() {
        let cases: [(String, ViewportMetrics)] = [
            ("phone_402x874", ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34, leading: 0, trailing: 0))),
            ("ipad_1024x1366", ViewportMetrics(width: 1024, height: 1366, safeArea: SafeAreaInsets(top: 24, bottom: 20, leading: 0, trailing: 0))),
        ]
        let pillHalfH: CGFloat = 14.0
        for (label, vp) in cases {
            let sa = vp.safeArea.sanitized()
            let controller = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
            for (edgeName, rawPt) in [("leading", CGPoint(x: 10, y: vp.height * 0.72)), ("trailing", CGPoint(x: vp.width - 10, y: vp.height * 0.72))] {
                controller.endDrag(at: rawPt)
                let orbCenter = controller.displayedCenter()
                let orbR = CGFloat(controller.orbDiameter * 0.5)
                let placement = PhiCompactOrbHintLayout.resolvePlacement(
                    viewport: vp,
                    orbCenter: orbCenter,
                    orbDiameter: controller.orbDiameter,
                    radialTargets: []
                )
                let pillHalfW = min(255.0, placement.maxWidth) * 0.5
                let pillFrame = CGRect(
                    x: placement.centerX - pillHalfW,
                    y: placement.centerY - pillHalfH,
                    width: pillHalfW * 2.0,
                    height: pillHalfH * 2.0
                )

                XCTAssertGreaterThanOrEqual(pillFrame.minX, CGFloat(sa.leading) + 8.0, "\(label) \(edgeName) breached leading safe area")
                XCTAssertLessThanOrEqual(pillFrame.maxX, CGFloat(vp.width - sa.trailing) - 8.0, "\(label) \(edgeName) breached trailing safe area")
                XCTAssertGreaterThanOrEqual(pillFrame.minY, CGFloat(sa.top) + 8.0, "\(label) \(edgeName) breached top safe area")
                XCTAssertLessThanOrEqual(pillFrame.maxY, CGFloat(vp.height - sa.bottom) - 8.0, "\(label) \(edgeName) breached bottom safe area")

                // Anchored on inward side of orb, never dead screen center.
                XCTAssertGreaterThan(abs(placement.centerX - CGFloat(vp.width) * 0.5), 10.0, "\(label) \(edgeName) must not sit at dead horizontal center")
                if edgeName == "leading" {
                    XCTAssertLessThan(placement.centerX, CGFloat(vp.width) * 0.5)
                    XCTAssertGreaterThanOrEqual(pillFrame.minX - (orbCenter.x + orbR), 6.0 - 0.5, "\(label) leading pill too close to orb")
                } else {
                    XCTAssertGreaterThan(placement.centerX, CGFloat(vp.width) * 0.5)
                    XCTAssertGreaterThanOrEqual((orbCenter.x - orbR) - pillFrame.maxX, 6.0 - 0.5, "\(label) trailing pill too close to orb")
                }
            }
        }
    }
    #endif
}
