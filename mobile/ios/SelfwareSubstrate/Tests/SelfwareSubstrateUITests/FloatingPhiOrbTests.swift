import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class FloatingPhiOrbTests: XCTestCase {
    private let viewports: [(name: String, metrics: ViewportMetrics)] = [
        ("compact_375", ViewportMetrics(width: 375, height: 812, safeArea: SafeAreaInsets(top: 59, bottom: 34, leading: 0, trailing: 0))),
        ("flagship_402", ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 62, bottom: 34, leading: 0, trailing: 0))),
        ("foldable_680", ViewportMetrics(width: 680, height: 820, safeArea: SafeAreaInsets(top: 24, bottom: 20, leading: 0, trailing: 0))),
        ("tablet_1024", ViewportMetrics(width: 1024, height: 1366, safeArea: SafeAreaInsets(top: 24, bottom: 20, leading: 0, trailing: 0))),
        ("tablet_1366", ViewportMetrics(width: 1366, height: 1024, safeArea: SafeAreaInsets(top: 24, bottom: 20, leading: 0, trailing: 0))),
    ]

    @MainActor
    func testOrbActivityStateMachineTransitions() {
        var state: OrbActivityState = .active
        state = state.onIdleDim()
        XCTAssertEqual(state, .autoDimmed)

        state = state.onIdleTuck()
        XCTAssertEqual(state, .edgeTucked)

        state = state.onWake()
        XCTAssertEqual(state, .active)

        state = state.onToggleRing()
        XCTAssertEqual(state, .ringOpen)

        // Extended idle tuck must never collapse an open Radial Command Ring.
        XCTAssertEqual(state.onIdleDim(), .ringOpen)
        XCTAssertEqual(state.onIdleTuck(), .ringOpen)

        state = state.onActionSelected()
        XCTAssertEqual(state, .active)

        let controller = FloatingPhiOrbController(
            viewport: viewports[1].metrics,
            enableAutomaticIdleTimers: false
        )
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)

        controller.triggerIdleDim()
        XCTAssertEqual(controller.activityState, .autoDimmed)
        XCTAssertLessThan(controller.displayedOpacity, 0.8)

        controller.triggerIdleTuck()
        XCTAssertEqual(controller.activityState, .edgeTucked)
        XCTAssertLessThan(controller.displayedOpacity, 0.8)

        controller.wake()
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)

        controller.toggleRing()
        XCTAssertEqual(controller.activityState, .ringOpen)
        controller.selectAction(.morphType)
        XCTAssertEqual(controller.activityState, .active)
    }

    @MainActor
    func testMagneticEdgeSnapAndMinimum28PtTuckStripAcrossAllViewports() {
        let orbD = OrbSnapGeometry.defaultOrbDiameter
        let orbR = orbD * 0.5
        let margin = OrbSnapGeometry.defaultEdgeMargin

        for (name, vp) in viewports {
            let sa = vp.safeArea.sanitized()
            let controller = FloatingPhiOrbController(
                viewport: vp,
                initialEdge: .trailing,
                enableAutomaticIdleTimers: false
            )

            // Drag to top-leading quadrant -> snaps to leading safe edge, y clamped inside safe top.
            controller.beginDrag()
            XCTAssertEqual(controller.activityState, .active)
            controller.updateDrag(to: CGPoint(x: 42, y: 10))
            XCTAssertTrue(controller.isDragging)
            controller.endDrag(at: CGPoint(x: 42, y: 10))

            XCTAssertFalse(controller.isDragging)
            XCTAssertEqual(controller.position.edge, .leading, "Expected leading snap on \(name)")
            XCTAssertEqual(controller.position.x, sa.leading + margin + orbR, accuracy: 1e-4)
            XCTAssertEqual(controller.position.y, sa.top + margin + orbR, accuracy: 1e-4)

            // Tuck on leading edge preserves >= 28pt inside safe area.
            controller.triggerIdleTuck()
            let leadingTuckedCenter = controller.displayedCenter()
            let leadingVisibleWidth = (leadingTuckedCenter.x + orbR) - sa.leading
            XCTAssertGreaterThanOrEqual(leadingVisibleWidth, 28.0 - 1e-4, "Leading tuck visible strip too small on \(name)")
            XCTAssertLessThan(leadingTuckedCenter.x, controller.position.x)

            // Drag to bottom-trailing quadrant -> snaps to trailing safe edge, y clamped above home indicator.
            controller.endDrag(at: CGPoint(x: vp.width - 25, y: vp.height - 2))
            XCTAssertEqual(controller.position.edge, .trailing, "Expected trailing snap on \(name)")
            XCTAssertEqual(controller.position.x, vp.width - sa.trailing - margin - orbR, accuracy: 1e-4)
            XCTAssertEqual(controller.position.y, vp.height - sa.bottom - margin - orbR, accuracy: 1e-4)

            // Tuck on trailing edge preserves >= 28pt inside safe area.
            controller.triggerIdleTuck()
            let trailingTuckedCenter = controller.displayedCenter()
            let trailingVisibleWidth = (vp.width - sa.trailing) - (trailingTuckedCenter.x - orbR)
            XCTAssertGreaterThanOrEqual(trailingVisibleWidth, 28.0 - 1e-4, "Trailing tuck visible strip too small on \(name)")
            XCTAssertGreaterThan(trailingTuckedCenter.x, controller.position.x)
        }
    }

    @MainActor
    func testRadialRingFourCornerClampingZeroOverlapAndMinimum44PtTargets() {
        let expectedWireIds = ["voice", "morph_type", "undo", "switch_app", "privacy_peripherals", "models"]
        let expectedLabels = ["Voice", "Morph / Type", "Undo", "Switch App", "Privacy & Peripherals", "Models"]
        XCTAssertEqual(RadialCommandAction.allCases.map(\.wireId), expectedWireIds)
        XCTAssertEqual(RadialCommandAction.allCases.map(\.label), expectedLabels)

        let margin = OrbSnapGeometry.defaultEdgeMargin
        let orbR = OrbSnapGeometry.defaultOrbDiameter * 0.5

        for (name, vp) in viewports {
            let sa = vp.safeArea.sanitized()
            let cornerProbes: [CGPoint] = [
                CGPoint(x: 10, y: 10),                            // top-leading
                CGPoint(x: vp.width - 10, y: 10),                 // top-trailing
                CGPoint(x: 10, y: vp.height - 10),                // bottom-leading
                CGPoint(x: vp.width - 10, y: vp.height - 10),     // bottom-trailing
                CGPoint(x: vp.width - 10, y: vp.height * 0.5),    // mid-trailing
            ]

            for probe in cornerProbes {
                let controller = FloatingPhiOrbController(
                    viewport: vp,
                    enableAutomaticIdleTimers: false
                )
                controller.endDrag(at: probe)
                controller.openRing()
                let targets = controller.radialTargets()
                XCTAssertEqual(targets.count, 6)
                XCTAssertEqual(targets.map(\.action), RadialCommandAction.allCases)

                for target in targets {
                    XCTAssertGreaterThanOrEqual(target.diameter, 44.0, "Tap target < 44pt on \(name)")
                    let tr = target.diameter * 0.5
                    XCTAssertGreaterThanOrEqual(target.x - tr, sa.leading + margin - 1e-4, "Left OOB on \(name) probe \(probe)")
                    XCTAssertLessThanOrEqual(target.x + tr, vp.width - sa.trailing - margin + 1e-4, "Right OOB on \(name) probe \(probe)")
                    XCTAssertGreaterThanOrEqual(target.y - tr, sa.top + margin - 1e-4, "Top OOB on \(name) probe \(probe)")
                    XCTAssertLessThanOrEqual(target.y + tr, vp.height - sa.bottom - margin + 1e-4, "Bottom OOB on \(name) probe \(probe)")

                    // Clear of Floating Phi Orb circle.
                    let orbDist = hypot(target.x - controller.position.x, target.y - controller.position.y)
                    XCTAssertGreaterThanOrEqual(orbDist, orbR + tr - 0.5, "Target overlaps orb on \(name) probe \(probe)")
                }

                // Zero pairwise overlap among all 6 targets.
                for i in 0..<targets.count {
                    for j in (i + 1)..<targets.count {
                        let pairDist = hypot(targets[j].x - targets[i].x, targets[j].y - targets[i].y)
                        let minRequired = (targets[i].diameter + targets[j].diameter) * 0.5
                        XCTAssertGreaterThanOrEqual(pairDist, minRequired - 0.5, "Targets \(i) and \(j) overlap on \(name) probe \(probe)")
                    }
                }
            }
        }
    }

    func testLessPhiThemeContrastForegroundHelper() {
        XCTAssertEqual(SelfwarePalette.lightChromeAccentHex.contrastingForegroundHex.hex, "#FFFFFF")
        XCTAssertEqual(SelfwarePalette.darkChromeAccentHex.contrastingForegroundHex.hex, "#0F172A")
        XCTAssertEqual(HexColor.parse("#7C3AED").contrastingForegroundHex.hex, "#FFFFFF")
        XCTAssertEqual(HexColor.parse("#34D399").contrastingForegroundHex.hex, "#0F172A")
        XCTAssertEqual(HexColor.parse("#059669").contrastingForegroundHex.hex, "#FFFFFF")
    }

    @MainActor
    func testPathologicalOversizedSafeAreaInsetsFallbackToViewportMidpointInsideScreenBounds() {
        // Insets exhaust/invert viewport dimensions (80x90 with top=60, bottom=50, leading=50, trailing=40).
        let pathological = ViewportMetrics(
            width: 80,
            height: 90,
            safeArea: SafeAreaInsets(top: 60, bottom: 50, leading: 50, trailing: 40)
        )

        let snapped = OrbSnapGeometry.snapToSafeEdge(
            rawX: 10,
            rawY: 10,
            viewport: pathological
        )
        XCTAssertTrue(snapped.x.isFinite && snapped.y.isFinite)
        XCTAssertEqual(snapped.x, 40.0, accuracy: 1e-4)
        XCTAssertEqual(snapped.y, 45.0, accuracy: 1e-4)
        XCTAssertGreaterThanOrEqual(snapped.x, 0.0)
        XCTAssertLessThanOrEqual(snapped.x, 80.0)
        XCTAssertGreaterThanOrEqual(snapped.y, 0.0)
        XCTAssertLessThanOrEqual(snapped.y, 90.0)

        let tuckedX = OrbSnapGeometry.tuckedCenterX(pos: snapped, viewport: pathological)
        XCTAssertTrue(tuckedX.isFinite)
        XCTAssertGreaterThanOrEqual(tuckedX, 0.0)
        XCTAssertLessThanOrEqual(tuckedX, 80.0)

        let targets = OrbSnapGeometry.clampRadialRingPositions(orb: snapped, viewport: pathological)
        XCTAssertEqual(targets.count, 6)
        for target in targets {
            XCTAssertTrue(target.x.isFinite && target.y.isFinite && target.angleRadians.isFinite)
            XCTAssertGreaterThanOrEqual(target.x, 0.0)
            XCTAssertLessThanOrEqual(target.x, 80.0)
            XCTAssertGreaterThanOrEqual(target.y, 0.0)
            XCTAssertLessThanOrEqual(target.y, 90.0)
        }

        let controller = FloatingPhiOrbController(
            viewport: pathological,
            enableAutomaticIdleTimers: false
        )
        controller.beginDrag()
        controller.updateDrag(to: CGPoint(x: -50, y: 200))
        let dragged = controller.displayedCenter()
        XCTAssertTrue(dragged.x.isFinite && dragged.y.isFinite)
        XCTAssertGreaterThanOrEqual(dragged.x, 0.0)
        XCTAssertLessThanOrEqual(dragged.x, 80.0)
        XCTAssertGreaterThanOrEqual(dragged.y, 0.0)
        XCTAssertLessThanOrEqual(dragged.y, 90.0)

        controller.endDrag(at: CGPoint(x: 999, y: -999))
        XCTAssertEqual(controller.position.x, 40.0, accuracy: 1e-4)
        XCTAssertEqual(controller.position.y, 45.0, accuracy: 1e-4)
    }

    @MainActor
    func testTight320x320RadialRingZeroOverlapAndCustomOrbDiameter() {
        let tight320 = ViewportMetrics(
            width: 320,
            height: 320,
            safeArea: SafeAreaInsets(top: 44, bottom: 34, leading: 44, trailing: 44)
        )
        let margin = OrbSnapGeometry.defaultEdgeMargin

        for orbD in [56.0, 120.0] {
            let orbR = orbD * 0.5
            for targetD in [52.0, 48.0] {
                let tr = targetD * 0.5
                let probes: [CGPoint] = [
                    CGPoint(x: 0, y: 0),
                    CGPoint(x: 320, y: 0),
                    CGPoint(x: 0, y: 160),
                    CGPoint(x: 320, y: 160),
                    CGPoint(x: 0, y: 320),
                    CGPoint(x: 320, y: 320),
                ]
                for probe in probes {
                    let orb = OrbSnapGeometry.snapToSafeEdge(
                        rawX: Double(probe.x),
                        rawY: Double(probe.y),
                        viewport: tight320,
                        orbDiameter: orbD,
                        edgeMargin: margin
                    )
                    let targets = OrbSnapGeometry.clampRadialRingPositions(
                        orb: orb,
                        viewport: tight320,
                        ringRadius: 116.0,
                        targetDiameter: targetD,
                        edgeMargin: margin,
                        orbDiameter: orbD
                    )
                    XCTAssertEqual(targets.count, 6)
                    for target in targets {
                        XCTAssertGreaterThanOrEqual(target.x - tr, 44.0 + margin - 1e-4, "Left OOB on 320x320 orbD=\(orbD) d=\(targetD)")
                        XCTAssertLessThanOrEqual(target.x + tr, 320.0 - 44.0 - margin + 1e-4, "Right OOB on 320x320 orbD=\(orbD) d=\(targetD)")
                        XCTAssertGreaterThanOrEqual(target.y - tr, 44.0 + margin - 1e-4, "Top OOB on 320x320 orbD=\(orbD) d=\(targetD)")
                        XCTAssertLessThanOrEqual(target.y + tr, 320.0 - 34.0 - margin + 1e-4, "Bottom OOB on 320x320 orbD=\(orbD) d=\(targetD)")
                        let orbDist = hypot(target.x - orb.x, target.y - orb.y)
                        XCTAssertGreaterThanOrEqual(orbDist, orbR + tr - 1e-4, "Orb overlap on 320x320 orbD=\(orbD) d=\(targetD) probe=\(probe)")
                    }
                    for i in 0..<targets.count {
                        for j in (i + 1)..<targets.count {
                            let pairDist = hypot(targets[j].x - targets[i].x, targets[j].y - targets[i].y)
                            XCTAssertGreaterThanOrEqual(pairDist, targetD - 1e-4, "Pair \(i)-\(j) overlap on 320x320 orbD=\(orbD) d=\(targetD) probe=\(probe)")
                        }
                    }
                }
            }
        }

        // Custom large orb diameters (120pt, 140pt) on flagship portrait and landscape viewports via controller + geometry.
        let customViewports = [
            ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34, leading: 0, trailing: 0)),
            ViewportMetrics(width: 874, height: 402, safeArea: SafeAreaInsets(top: 0, bottom: 21, leading: 59, trailing: 59)),
        ]
        for vp in customViewports {
            for orbD in [120.0, 140.0] {
                let controller = FloatingPhiOrbController(
                    viewport: vp,
                    orbDiameter: orbD,
                    enableAutomaticIdleTimers: false
                )
                for probe in [
                    CGPoint(x: 10, y: 10),
                    CGPoint(x: vp.width - 10, y: 10),
                    CGPoint(x: 10, y: vp.height - 10),
                    CGPoint(x: vp.width - 10, y: vp.height - 10),
                    CGPoint(x: vp.width - 10, y: vp.height * 0.5),
                ] {
                    controller.endDrag(at: probe)
                    controller.openRing()
                    let targets = controller.radialTargets()
                    let orbR = orbD * 0.5
                    for target in targets {
                        let tr = target.diameter * 0.5
                        let orbDist = hypot(target.x - controller.position.x, target.y - controller.position.y)
                        XCTAssertGreaterThanOrEqual(orbDist, orbR + tr - 1e-4, "Custom orbD=\(orbD) overlap on \(vp.width)x\(vp.height)")
                    }
                    for i in 0..<targets.count {
                        for j in (i + 1)..<targets.count {
                            let pairDist = hypot(targets[j].x - targets[i].x, targets[j].y - targets[i].y)
                            XCTAssertGreaterThanOrEqual(pairDist, controller.radialTargetDiameter - 1e-4)
                        }
                    }
                }
            }
        }

        // Extreme strip viewports (120x800 vertical strip, 800x120 horizontal strip) match Rust layout.rs strip solver.
        let stripCases: [ViewportMetrics] = [
            ViewportMetrics(width: 120, height: 800, safeArea: SafeAreaInsets(top: 40, bottom: 30, leading: 50, trailing: 40)),
            ViewportMetrics(width: 800, height: 120, safeArea: SafeAreaInsets(top: 50, bottom: 40, leading: 40, trailing: 30)),
        ]
        for vp in stripCases {
            for probe in [CGPoint(x: 10, y: 10), CGPoint(x: vp.width - 10, y: vp.height * 0.5), CGPoint(x: vp.width - 10, y: vp.height - 10)] {
                let orb = OrbSnapGeometry.snapToSafeEdge(rawX: Double(probe.x), rawY: Double(probe.y), viewport: vp)
                let targets = OrbSnapGeometry.clampRadialRingPositions(orb: orb, viewport: vp)
                let orbR = OrbSnapGeometry.defaultOrbDiameter * 0.5
                for target in targets {
                    XCTAssertGreaterThanOrEqual(target.x, 0.0)
                    XCTAssertLessThanOrEqual(target.x, vp.width)
                    XCTAssertGreaterThanOrEqual(target.y, 0.0)
                    XCTAssertLessThanOrEqual(target.y, vp.height)
                    XCTAssertGreaterThanOrEqual(hypot(target.x - orb.x, target.y - orb.y), orbR + target.diameter * 0.5 - 1e-4)
                }
                for i in 0..<targets.count {
                    for j in (i + 1)..<targets.count {
                        XCTAssertGreaterThanOrEqual(
                            hypot(targets[j].x - targets[i].x, targets[j].y - targets[i].y),
                            targets[i].diameter - 1e-4
                        )
                    }
                }
            }
        }
    }

    @MainActor
    func testCompactOrbHintPillPlacementAsymmetricAndClearOfRadialTargets() {
        let cases: [(String, ViewportMetrics)] = [
            ("asym_360x640", ViewportMetrics(width: 360, height: 640, safeArea: SafeAreaInsets(top: 44, bottom: 34, leading: 59, trailing: 0))),
            ("asym_375x667", ViewportMetrics(width: 375, height: 667, safeArea: SafeAreaInsets(top: 44, bottom: 34, leading: 59, trailing: 0))),
            ("flagship_402x874", ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34, leading: 0, trailing: 0))),
            ("asym_landscape_874x402", ViewportMetrics(width: 874, height: 402, safeArea: SafeAreaInsets(top: 59, bottom: 34, leading: 44, trailing: 0))),
            ("sym_landscape_874x402", ViewportMetrics(width: 874, height: 402, safeArea: SafeAreaInsets(top: 0, bottom: 21, leading: 59, trailing: 59))),
        ]

        let pillHalfH: CGFloat = 14.0
        for (name, vp) in cases {
            let sa = vp.safeArea.sanitized()
            let controller = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
            let anchors: [CGPoint] = [
                CGPoint(x: 10, y: 10),
                CGPoint(x: vp.width - 10, y: 10),
                CGPoint(x: 10, y: vp.height - 10),
                CGPoint(x: vp.width - 10, y: vp.height - 10),
                CGPoint(x: vp.width - 10, y: vp.height * 0.5),
            ]
            for anchor in anchors {
                controller.endDrag(at: anchor)
                controller.openRing()
                let orbCenter = controller.displayedCenter()
                let targets = controller.radialTargets()
                let placement = PhiCompactOrbHintLayout.resolvePlacement(
                    viewport: vp,
                    orbCenter: orbCenter,
                    orbDiameter: controller.orbDiameter,
                    radialTargets: targets
                )
                let pillWidth = min(255.0, placement.maxWidth)
                let pillMinX = placement.centerX - pillWidth * 0.5
                let pillMaxX = placement.centerX + pillWidth * 0.5
                let pillMinY = placement.centerY - pillHalfH
                let pillMaxY = placement.centerY + pillHalfH

                XCTAssertGreaterThanOrEqual(pillMinX, CGFloat(sa.leading) + 16.0 - 1e-4, "Pill breached leading on \(name) anchor \(anchor)")
                XCTAssertLessThanOrEqual(pillMaxX, CGFloat(vp.width - sa.trailing) - 16.0 + 1e-4, "Pill breached trailing on \(name) anchor \(anchor)")
                XCTAssertGreaterThanOrEqual(pillMinY, CGFloat(sa.top) - 1e-4, "Pill breached top on \(name) anchor \(anchor)")
                XCTAssertLessThanOrEqual(pillMaxY, CGFloat(vp.height - sa.bottom) + 1e-4, "Pill breached bottom on \(name) anchor \(anchor)")

                // Zero 2D overlap against orb & all 6 radial targets.
                var obstacles: [(x: CGFloat, y: CGFloat, r: CGFloat)] = [
                    (orbCenter.x, orbCenter.y, CGFloat(controller.orbDiameter) * 0.5)
                ]
                obstacles.append(contentsOf: targets.map { (CGFloat($0.x), CGFloat($0.y), CGFloat($0.diameter) * 0.5) })
                for obs in obstacles {
                    let dx = max(abs(obs.x - placement.centerX) - pillWidth * 0.5, 0.0)
                    let dy = max(abs(obs.y - placement.centerY) - pillHalfH, 0.0)
                    let dist = hypot(dx, dy)
                    XCTAssertGreaterThanOrEqual(dist, obs.r - 0.5, "Pill overlaps obstacle on \(name) anchor \(anchor)")
                }
            }
        }
    }
}
