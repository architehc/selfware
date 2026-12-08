import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - Viewport Metrics Environment Propagation

private struct SubstrateViewportMetricsKey: EnvironmentKey {
    static let defaultValue = ViewportMetrics(width: 402.0, height: 874.0, safeArea: .zero)
}

public extension EnvironmentValues {
    var substrateViewportMetrics: ViewportMetrics {
        get { self[SubstrateViewportMetricsKey.self] }
        set { self[SubstrateViewportMetricsKey.self] = newValue }
    }
}

// MARK: - Responsive Grid & Template Layout Solver

/// Pure-Swift layout resolver bridging `ViewportMetrics`, `UiNodeKind.grid`, adaptive `HStack`,
/// and `AppLayoutTemplate` presets between `SelfwareCoreBridge` and `SubstrateRendererView`.
public enum ResponsiveLayoutResolver {
    /// Converts SwiftUI `CGSize` and `EdgeInsets` into sanitized `ViewportMetrics`.
    public static func viewportMetrics(
        size: CGSize,
        safeAreaInsets: EdgeInsets
    ) -> ViewportMetrics {
        let sa = SafeAreaInsets(
            top: Double(safeAreaInsets.top),
            bottom: Double(safeAreaInsets.bottom),
            leading: Double(safeAreaInsets.leading),
            trailing: Double(safeAreaInsets.trailing)
        ).sanitized()
        return ViewportMetrics(
            width: Double(size.width),
            height: Double(size.height),
            safeArea: sa
        )
    }

    /// Reconstructs full-screen `ViewportMetrics` from a non-ignoring `GeometryReader`'s
    /// safe-area size and `safeAreaInsets` so edge-to-edge overlays and safe-bounds geometry
    /// share `(0, 0)` full-screen coordinates without double-subtracting insets.
    public static func fullScreenViewportMetrics(
        safeAreaSize: CGSize,
        safeAreaInsets: EdgeInsets
    ) -> ViewportMetrics {
        let sa = SafeAreaInsets(
            top: Double(safeAreaInsets.top),
            bottom: Double(safeAreaInsets.bottom),
            leading: Double(safeAreaInsets.leading),
            trailing: Double(safeAreaInsets.trailing)
        ).sanitized()
        let fullW = (safeAreaSize.width.isFinite && safeAreaSize.width > 0.0 ? Double(safeAreaSize.width) : 0.0)
            + sa.leading
            + sa.trailing
        let fullH = (safeAreaSize.height.isFinite && safeAreaSize.height > 0.0 ? Double(safeAreaSize.height) : 0.0)
            + sa.top
            + sa.bottom
        return ViewportMetrics(
            width: fullW,
            height: fullH,
            safeArea: sa
        )
    }

    /// Resolves effective column count (`1...12`) for a `Grid` node or template container.
    public static func resolveGridColumns(
        for node: UiNode,
        viewport: ViewportMetrics,
        horizontalPadding: Double = 32.0,
        templateSpec: LayoutTemplateSpec? = nil
    ) -> Int {
        let configuredColumns = node.gridColumns ?? templateSpec?.columns
        let spacing = node.spacing ?? templateSpec?.spacing ?? 12.0
        return SelfwareCoreBridge.resolveGridColumns(
            columns: configuredColumns,
            minItemWidth: node.minItemWidth,
            spacing: spacing,
            viewport: viewport,
            horizontalPadding: horizontalPadding
        )
    }

    /// Resolves effective column span (`1...resolvedColumns`) for a child at `childIndex` inside `gridNode`.
    public static func resolveChildSpan(
        gridNode: UiNode,
        childIndex: Int,
        viewportClass: ViewportClass,
        resolvedColumns: Int
    ) -> Int {
        let span: ResponsiveSpan? = (childIndex >= 0 && childIndex < gridNode.spans.count)
            ? gridNode.spans[childIndex]
            : nil
        return SelfwareCoreBridge.resolveNodeSpan(
            span: span,
            viewportClass: viewportClass,
            resolvedColumns: resolvedColumns
        )
    }

    /// Packs `Grid` children into deterministic `GridRow` slices obeying resolved spans and column count.
    public static func packGridRows(
        children: [UiNode],
        spans: [ResponsiveSpan],
        viewportClass: ViewportClass,
        resolvedColumns: Int
    ) -> [[(index: Int, node: UiNode, span: Int)]] {
        let cols = min(max(resolvedColumns, 1), 12)
        var rows: [[(index: Int, node: UiNode, span: Int)]] = []
        var currentRow: [(index: Int, node: UiNode, span: Int)] = []
        var currentSpanSum = 0

        for (idx, child) in children.enumerated() {
            let rawSpan: ResponsiveSpan? = idx < spans.count ? spans[idx] : nil
            let childSpan = SelfwareCoreBridge.resolveNodeSpan(
                span: rawSpan,
                viewportClass: viewportClass,
                resolvedColumns: cols
            )
            if !currentRow.isEmpty && (currentSpanSum + childSpan > cols) {
                rows.append(currentRow)
                currentRow = []
                currentSpanSum = 0
            }
            currentRow.append((index: idx, node: child, span: childSpan))
            currentSpanSum += childSpan
            if currentSpanSum >= cols {
                rows.append(currentRow)
                currentRow = []
                currentSpanSum = 0
            }
        }
        if !currentRow.isEmpty {
            rows.append(currentRow)
        }
        return rows
    }

    /// Determines whether an `HStack` node should adaptively stack vertically to prevent clipping on narrow viewports.
    public static func shouldWrapHStack(_ node: UiNode, viewport: ViewportMetrics) -> Bool {
        let vc = viewport.viewportClass
        if vc == .compact {
            if let explicit = node.wrapOnCompact {
                return explicit
            }
            // Auto-wrap dense horizontal rows on compact screens (< 390pt) to eliminate horizontal clipping.
            return node.children.count >= 3
        }
        if node.wrapOnCompact == true && viewport.safeContentWidth() < 360.0 {
            return true
        }
        return false
    }

    /// Resolves template layout guidance (max readable width, split ratio, spacing) for the current viewport.
    public static func resolveTemplateSpec(
        template: AppLayoutTemplate?,
        viewport: ViewportMetrics
    ) -> LayoutTemplateSpec? {
        template?.resolveSpec(for: viewport.viewportClass)
    }

    /// Computes master and detail child slices when `master_detail_split` is active on foldable/tablet viewports.
    public static func splitMasterDetailChildren(
        root: UiNode,
        spec: LayoutTemplateSpec?
    ) -> (ratio: Double, master: [UiNode], detail: [UiNode])? {
        guard let spec,
              spec.template == .masterDetailSplit,
              let ratio = spec.splitDetailRatio,
              root.kind == .vStack || root.kind == .grid,
              root.children.count >= 2
        else {
            return nil
        }
        let masterCount = max(1, root.children.count / 3)
        let master = Array(root.children.prefix(masterCount))
        let detail = Array(root.children.dropFirst(masterCount))
        guard !detail.isEmpty else { return nil }
        return (ratio: ratio, master: master, detail: detail)
    }
}

// MARK: - Responsive SwiftUI Containers

/// Renders `UiNodeKind.grid` with explicit proportional track widths derived from the available
/// container width minus inter-column spacing, matching Android's `weight(span)` contract so
/// narrow/wide controls in one column never push sibling columns past the viewport bounds.
public struct ResponsiveGridContainer<CellContent: View>: View {
    public let node: UiNode
    public let viewport: ViewportMetrics
    public let templateSpec: LayoutTemplateSpec?
    public let horizontalPadding: Double
    public let cellContent: (_ index: Int, _ child: UiNode) -> CellContent

    public init(
        node: UiNode,
        viewport: ViewportMetrics,
        templateSpec: LayoutTemplateSpec? = nil,
        horizontalPadding: Double = 32.0,
        @ViewBuilder cellContent: @escaping (_ index: Int, _ child: UiNode) -> CellContent
    ) {
        self.node = node
        self.viewport = viewport
        self.templateSpec = templateSpec
        self.horizontalPadding = horizontalPadding
        self.cellContent = cellContent
    }

    public var body: some View {
        let spacing = CGFloat(max(0.0, node.spacing ?? templateSpec?.spacing ?? 12.0))
        let resolvedCols = ResponsiveLayoutResolver.resolveGridColumns(
            for: node,
            viewport: viewport,
            horizontalPadding: horizontalPadding,
            templateSpec: templateSpec
        )
        let fallbackWidth = CGFloat(max(120.0, viewport.safeContentWidth() - horizontalPadding))

        if resolvedCols == 1 {
            VStack(alignment: .leading, spacing: spacing) {
                ForEach(Array(node.children.enumerated()), id: \.offset) { idx, child in
                    cellContent(idx, child)
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            let packedRows = ResponsiveLayoutResolver.packGridRows(
                children: node.children,
                spans: node.spans,
                viewportClass: viewport.viewportClass,
                resolvedColumns: resolvedCols
            )

            VStack(alignment: .leading, spacing: spacing) {
                ForEach(Array(packedRows.enumerated()), id: \.offset) { _, row in
                    ProportionalGridRowLayout(
                        columns: resolvedCols,
                        spacing: spacing,
                        spans: row.map(\.span),
                        fallbackWidth: fallbackWidth
                    ) {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, item in
                            cellContent(item.index, item.node)
                                .frame(maxWidth: .infinity, alignment: .topLeading)
                                .clipped()
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct ProportionalGridRowLayout: Layout {
    let columns: Int
    let spacing: CGFloat
    let spans: [Int]
    let fallbackWidth: CGFloat

    func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        let cols = max(1, columns)
        let totalWidth: CGFloat = {
            if let w = proposal.width, w.isFinite, w > 0 {
                return w
            }
            return max(120.0, fallbackWidth)
        }()
        let totalSpacing = spacing * CGFloat(max(0, cols - 1))
        let trackW = max(1.0, (totalWidth - totalSpacing) / CGFloat(cols))

        var maxHeight: CGFloat = 0
        for (idx, subview) in subviews.enumerated() {
            let span = idx < spans.count ? max(1, min(spans[idx], cols)) : 1
            let cellWidth = trackW * CGFloat(span) + spacing * CGFloat(max(0, span - 1))
            let size = subview.sizeThatFits(ProposedViewSize(width: cellWidth, height: nil))
            if size.height.isFinite {
                maxHeight = max(maxHeight, size.height)
            }
        }
        return CGSize(width: totalWidth, height: maxHeight)
    }

    func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        let cols = max(1, columns)
        let totalWidth = bounds.width.isFinite && bounds.width > 0 ? bounds.width : max(120.0, fallbackWidth)
        let totalSpacing = spacing * CGFloat(max(0, cols - 1))
        let trackW = max(1.0, (totalWidth - totalSpacing) / CGFloat(cols))

        var x = bounds.minX
        for (idx, subview) in subviews.enumerated() {
            let span = idx < spans.count ? max(1, min(spans[idx], cols)) : 1
            let cellWidth = trackW * CGFloat(span) + spacing * CGFloat(max(0, span - 1))
            subview.place(
                at: CGPoint(x: x, y: bounds.minY),
                anchor: .topLeading,
                proposal: ProposedViewSize(width: cellWidth, height: nil)
            )
            x += cellWidth + spacing
        }
    }
}

/// Applies `AppLayoutTemplate` readable max-width constraints (`720pt` focus, `820pt` journal,
/// `1040pt` tracker) centered cleanly on wide foldable/tablet canvases.
public struct TemplateReadableContainer<Content: View>: View {
    public let spec: LayoutTemplateSpec?
    public let content: () -> Content

    public init(
        spec: LayoutTemplateSpec?,
        @ViewBuilder content: @escaping () -> Content
    ) {
        self.spec = spec
        self.content = content
    }

    public var body: some View {
        if let maxWidth = spec?.maxContentWidth, maxWidth.isFinite, maxWidth > 0 {
            HStack(spacing: 0) {
                Spacer(minLength: 0)
                content()
                    .frame(maxWidth: CGFloat(maxWidth), alignment: .leading)
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity)
        } else {
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}
