import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
import XCTest

final class ResponsiveGridLayoutTests: XCTestCase {
    func testViewportClassBoundariesAndSafeAreaSanitization() {
        XCTAssertEqual(ViewportClass.fromWidth(.nan), .compact)
        XCTAssertEqual(ViewportClass.fromWidth(360), .compact)
        XCTAssertEqual(ViewportClass.fromWidth(375), .compact)
        XCTAssertEqual(ViewportClass.fromWidth(389.9), .compact)
        XCTAssertEqual(ViewportClass.fromWidth(390.0), .flagship)
        XCTAssertEqual(ViewportClass.fromWidth(402.0), .flagship)
        XCTAssertEqual(ViewportClass.fromWidth(599.9), .flagship)
        XCTAssertEqual(ViewportClass.fromWidth(600.0), .foldable)
        XCTAssertEqual(ViewportClass.fromWidth(680.0), .foldable)
        XCTAssertEqual(ViewportClass.fromWidth(839.9), .foldable)
        XCTAssertEqual(ViewportClass.fromWidth(840.0), .tablet)
        XCTAssertEqual(ViewportClass.fromWidth(1024.0), .tablet)
        XCTAssertEqual(ViewportClass.fromWidth(1366.0), .tablet)

        let vp = ViewportMetrics(
            width: 402,
            height: 874,
            safeArea: SafeAreaInsets(top: 62, bottom: 34, leading: -12, trailing: .nan)
        )
        XCTAssertEqual(vp.viewportClass, .flagship)
        XCTAssertEqual(vp.safeContentWidth(), 402, accuracy: 1e-6)
        XCTAssertEqual(vp.safeContentHeight(), 778, accuracy: 1e-6)
    }

    func testResolveGridColumnsMinItemWidthAndSpanClamping() {
        let cols = ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4)
        let compact = ViewportMetrics(width: 375, height: 812)
        let flagship = ViewportMetrics(width: 402, height: 874)
        let foldable = ViewportMetrics(width: 680, height: 820)
        let tablet = ViewportMetrics(width: 1024, height: 1366)

        XCTAssertEqual(resolveGridColumns(columns: cols, minItemWidth: nil, spacing: 12, viewport: compact, horizontalPadding: 32), 1)
        XCTAssertEqual(resolveGridColumns(columns: cols, minItemWidth: nil, spacing: 12, viewport: flagship, horizontalPadding: 32), 2)
        XCTAssertEqual(resolveGridColumns(columns: cols, minItemWidth: nil, spacing: 12, viewport: foldable, horizontalPadding: 32), 3)
        XCTAssertEqual(resolveGridColumns(columns: cols, minItemWidth: nil, spacing: 12, viewport: tablet, horizontalPadding: 32), 4)

        // minItemWidth = 260pt on 402pt flagship (avail = 370pt): 1 col fits cleanly instead of squeezing 2.
        XCTAssertEqual(resolveGridColumns(columns: cols, minItemWidth: 260, spacing: 12, viewport: flagship, horizontalPadding: 32), 1)
        // minItemWidth = 160pt on 402pt flagship (avail = 370pt): (370+12)/(160+12) = 2.22 -> 2 cols fit.
        XCTAssertEqual(resolveGridColumns(columns: cols, minItemWidth: 160, spacing: 12, viewport: flagship, horizontalPadding: 32), 2)
        // minItemWidth = 220pt on 1024pt tablet (avail = 992pt): (992+12)/(220+12) = 4.32 -> 4 cols fit.
        XCTAssertEqual(resolveGridColumns(columns: cols, minItemWidth: 220, spacing: 12, viewport: tablet, horizontalPadding: 32), 4)

        let heroSpan = ResponsiveSpan(compact: 1, flagship: 2, foldable: 3, tablet: 6)
        XCTAssertEqual(resolveNodeSpan(span: heroSpan, viewportClass: .compact, resolvedColumns: 1), 1)
        XCTAssertEqual(resolveNodeSpan(span: heroSpan, viewportClass: .flagship, resolvedColumns: 2), 2)
        XCTAssertEqual(resolveNodeSpan(span: heroSpan, viewportClass: .tablet, resolvedColumns: 4), 4)
    }

    func testGridRowPackingAndAdaptiveHStackWrapping() {
        let children = [
            UiNode(id: "hero", kind: .card, title: "Hero"),
            UiNode(id: "m1", kind: .metric, title: "A", value: "1"),
            UiNode(id: "m2", kind: .metric, title: "B", value: "2"),
            UiNode(id: "m3", kind: .metric, title: "C", value: "3"),
        ]
        let spans = [
            ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 2),
            ResponsiveSpan.fixed(1),
            ResponsiveSpan.fixed(1),
            ResponsiveSpan.fixed(1),
        ]

        // On 402pt flagship (2 cols): row 0 = [hero(2)], row 1 = [m1(1), m2(1)], row 2 = [m3(1)]
        let flagshipRows = ResponsiveLayoutResolver.packGridRows(
            children: children,
            spans: spans,
            viewportClass: .flagship,
            resolvedColumns: 2
        )
        XCTAssertEqual(flagshipRows.count, 3)
        XCTAssertEqual(flagshipRows[0].map(\.span), [2])
        XCTAssertEqual(flagshipRows[1].map(\.span), [1, 1])
        XCTAssertEqual(flagshipRows[2].map(\.span), [1])

        // On 1024pt tablet (4 cols): row 0 = [hero(2), m1(1), m2(1)], row 1 = [m3(1)]
        let tabletRows = ResponsiveLayoutResolver.packGridRows(
            children: children,
            spans: spans,
            viewportClass: .tablet,
            resolvedColumns: 4
        )
        XCTAssertEqual(tabletRows.count, 2)
        XCTAssertEqual(tabletRows[0].map(\.span), [2, 1, 1])
        XCTAssertEqual(tabletRows[1].map(\.span), [1])

        // Adaptive HStack wrapping on compact (375pt) vs flagship (402pt)
        let explicitWrap = UiNode(id: "hs1", kind: .hStack, children: Array(children.prefix(2)), wrapOnCompact: true)
        let denseAutoWrap = UiNode(id: "hs2", kind: .hStack, children: children, wrapOnCompact: nil)
        let neverWrap = UiNode(id: "hs3", kind: .hStack, children: children, wrapOnCompact: false)

        let compactVp = ViewportMetrics(width: 375, height: 812)
        let flagshipVp = ViewportMetrics(width: 402, height: 874)
        XCTAssertTrue(ResponsiveLayoutResolver.shouldWrapHStack(explicitWrap, viewport: compactVp))
        XCTAssertFalse(ResponsiveLayoutResolver.shouldWrapHStack(explicitWrap, viewport: flagshipVp))
        XCTAssertTrue(ResponsiveLayoutResolver.shouldWrapHStack(denseAutoWrap, viewport: compactVp))
        XCTAssertFalse(ResponsiveLayoutResolver.shouldWrapHStack(denseAutoWrap, viewport: flagshipVp))
        XCTAssertFalse(ResponsiveLayoutResolver.shouldWrapHStack(neverWrap, viewport: compactVp))
    }

    func testAllSixAppLayoutTemplatesMatchRustSpecs() {
        XCTAssertEqual(AppLayoutTemplate.allCases.count, 6)

        let dashCompact = AppLayoutTemplate.dashboardGrid.resolveSpec(for: .compact)
        XCTAssertEqual(dashCompact.resolvedColumns, 1)
        XCTAssertNil(dashCompact.splitDetailRatio)
        XCTAssertNil(dashCompact.maxContentWidth)

        let dashTablet = AppLayoutTemplate.dashboardGrid.resolveSpec(for: .tablet)
        XCTAssertEqual(dashTablet.resolvedColumns, 4)
        XCTAssertEqual(dashTablet.heroSpan.forClass(.tablet), 2)

        let splitFlagship = AppLayoutTemplate.masterDetailSplit.resolveSpec(for: .flagship)
        XCTAssertNil(splitFlagship.splitDetailRatio)

        let splitFoldable = AppLayoutTemplate.masterDetailSplit.resolveSpec(for: .foldable)
        XCTAssertEqual(splitFoldable.splitDetailRatio ?? 0, 0.38, accuracy: 1e-6)

        let splitTablet = AppLayoutTemplate.masterDetailSplit.resolveSpec(for: .tablet)
        XCTAssertEqual(splitTablet.splitDetailRatio ?? 0, 0.38, accuracy: 1e-6)

        XCTAssertEqual(AppLayoutTemplate.focusStage.resolveSpec(for: .tablet).maxContentWidth, 720.0)
        XCTAssertEqual(AppLayoutTemplate.trackerLog.resolveSpec(for: .tablet).maxContentWidth, 1040.0)
        XCTAssertEqual(AppLayoutTemplate.feedJournal.resolveSpec(for: .tablet).maxContentWidth, 820.0)
        XCTAssertEqual(AppLayoutTemplate.hardwareConsole.resolveSpec(for: .tablet).resolvedColumns, 4)
    }

    func testFullScreenViewportMetricsReconstructsSafeAreaSize() {
        let portrait = ResponsiveLayoutResolver.fullScreenViewportMetrics(
            safeAreaSize: CGSize(width: 402, height: 781),
            safeAreaInsets: EdgeInsets(top: 59, leading: 0, bottom: 34, trailing: 0)
        )
        XCTAssertEqual(portrait.width, 402.0, accuracy: 1e-6)
        XCTAssertEqual(portrait.height, 874.0, accuracy: 1e-6)
        XCTAssertEqual(portrait.safeArea.top, 59.0, accuracy: 1e-6)
        XCTAssertEqual(portrait.safeArea.bottom, 34.0, accuracy: 1e-6)
        XCTAssertEqual(portrait.safeContentWidth(), 402.0, accuracy: 1e-6)
        XCTAssertEqual(portrait.safeContentHeight(), 781.0, accuracy: 1e-6)

        let landscape = ResponsiveLayoutResolver.fullScreenViewportMetrics(
            safeAreaSize: CGSize(width: 756, height: 381),
            safeAreaInsets: EdgeInsets(top: 0, leading: 59, bottom: 21, trailing: 59)
        )
        XCTAssertEqual(landscape.width, 874.0, accuracy: 1e-6)
        XCTAssertEqual(landscape.height, 402.0, accuracy: 1e-6)
        XCTAssertEqual(landscape.safeContentWidth(), 756.0, accuracy: 1e-6)
        XCTAssertEqual(landscape.safeContentHeight(), 381.0, accuracy: 1e-6)

        let sanitized = ResponsiveLayoutResolver.fullScreenViewportMetrics(
            safeAreaSize: CGSize(width: 375, height: 812),
            safeAreaInsets: EdgeInsets(top: -10, leading: .nan, bottom: 0, trailing: -5)
        )
        XCTAssertEqual(sanitized.width, 375.0, accuracy: 1e-6)
        XCTAssertEqual(sanitized.height, 812.0, accuracy: 1e-6)
        XCTAssertEqual(sanitized.safeArea, .zero)
    }
}
