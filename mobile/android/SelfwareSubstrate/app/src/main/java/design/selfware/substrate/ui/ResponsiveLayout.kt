package design.selfware.substrate.ui

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.ResponsiveColumns
import design.selfware.substrate.bridge.ResponsiveSpan
import design.selfware.substrate.bridge.ViewportClass
import kotlin.math.floor
import kotlin.math.min

/** Hardware cutout, status bar, and gesture-bar safe-area insets in logical `dp`. */
@Immutable
data class SafeAreaInsets(
    val top: Float = 0f,
    val bottom: Float = 0f,
    val leading: Float = 0f,
    val trailing: Float = 0f
) {
    fun sanitized(): SafeAreaInsets = SafeAreaInsets(
        top = if (top.isFinite() && top > 0f) top else 0f,
        bottom = if (bottom.isFinite() && bottom > 0f) bottom else 0f,
        leading = if (leading.isFinite() && leading > 0f) leading else 0f,
        trailing = if (trailing.isFinite() && trailing > 0f) trailing else 0f
    )
}

/** Full edge-to-edge viewport dimensions and OS safe-area insets in logical `dp`. */
@Immutable
data class ViewportMetrics(
    val widthDp: Float,
    val heightDp: Float,
    val safeArea: SafeAreaInsets = SafeAreaInsets()
) {
    val viewportClass: ViewportClass
        get() = ViewportClass.fromWidth(widthDp)

    fun safeContentWidthDp(): Float {
        val sa = safeArea.sanitized()
        val w = if (widthDp.isFinite() && widthDp > 0f) widthDp else 0f
        return (w - sa.leading - sa.trailing).coerceAtLeast(0f)
    }

    fun safeContentHeightDp(): Float {
        val sa = safeArea.sanitized()
        val h = if (heightDp.isFinite() && heightDp > 0f) heightDp else 0f
        return (h - sa.top - sa.bottom).coerceAtLeast(0f)
    }
}

/** Resolved preset metrics for an [AppLayoutTemplate] at a specific [ViewportClass]. */
@Immutable
data class LayoutTemplateSpec(
    val template: AppLayoutTemplate,
    val wireName: String,
    val displayName: String,
    val columns: ResponsiveColumns,
    val resolvedColumns: Int,
    val spacing: Float,
    val splitDetailRatio: Float?,
    val heroSpan: ResponsiveSpan,
    val maxContentWidth: Float?
)

/** Resolve concrete responsive grid/spacing/split metrics matching Rust `crates/selfware-mobile/src/layout.rs`. */
fun AppLayoutTemplate.resolveSpec(viewportClass: ViewportClass): LayoutTemplateSpec {
    val columns: ResponsiveColumns
    val spacing: Float
    val splitDetailRatio: Float?
    val heroSpan: ResponsiveSpan
    val maxContentWidth: Float?

    when (this) {
        AppLayoutTemplate.DASHBOARD_GRID -> {
            columns = ResponsiveColumns(compact = 1, flagship = 2, foldable = 3, tablet = 4)
            spacing = 12f
            splitDetailRatio = null
            heroSpan = ResponsiveSpan(compact = 1, flagship = 2, foldable = 2, tablet = 2)
            maxContentWidth = null
        }
        AppLayoutTemplate.MASTER_DETAIL_SPLIT -> {
            columns = ResponsiveColumns(compact = 1, flagship = 1, foldable = 2, tablet = 2)
            spacing = 16f
            splitDetailRatio = when (viewportClass) {
                ViewportClass.FOLDABLE, ViewportClass.TABLET -> 0.38f
                ViewportClass.COMPACT, ViewportClass.FLAGSHIP -> null
            }
            heroSpan = ResponsiveSpan.fixed(1)
            maxContentWidth = null
        }
        AppLayoutTemplate.FOCUS_STAGE -> {
            columns = ResponsiveColumns(compact = 1, flagship = 1, foldable = 2, tablet = 2)
            spacing = 16f
            splitDetailRatio = null
            heroSpan = ResponsiveSpan(compact = 1, flagship = 1, foldable = 2, tablet = 2)
            maxContentWidth = 720f
        }
        AppLayoutTemplate.TRACKER_LOG -> {
            columns = ResponsiveColumns(compact = 1, flagship = 2, foldable = 2, tablet = 3)
            spacing = 12f
            splitDetailRatio = null
            heroSpan = ResponsiveSpan(compact = 1, flagship = 2, foldable = 2, tablet = 3)
            maxContentWidth = 1040f
        }
        AppLayoutTemplate.FEED_JOURNAL -> {
            columns = ResponsiveColumns(compact = 1, flagship = 1, foldable = 2, tablet = 2)
            spacing = 12f
            splitDetailRatio = null
            heroSpan = ResponsiveSpan(compact = 1, flagship = 1, foldable = 2, tablet = 2)
            maxContentWidth = 820f
        }
        AppLayoutTemplate.HARDWARE_CONSOLE -> {
            columns = ResponsiveColumns(compact = 1, flagship = 2, foldable = 3, tablet = 4)
            spacing = 12f
            splitDetailRatio = null
            heroSpan = ResponsiveSpan(compact = 1, flagship = 2, foldable = 3, tablet = 4)
            maxContentWidth = null
        }
    }

    return LayoutTemplateSpec(
        template = this,
        wireName = wireName,
        displayName = displayName,
        columns = columns,
        resolvedColumns = columns.forClass(viewportClass),
        spacing = spacing,
        splitDetailRatio = splitDetailRatio,
        heroSpan = heroSpan,
        maxContentWidth = maxContentWidth
    )
}

/**
 * Deterministically resolve effective grid column count (`1..12`) for [viewport],
 * honoring [columns] while capping columns so each track maintains at least [minItemWidth].
 */
fun resolveGridColumns(
    columns: ResponsiveColumns?,
    minItemWidth: Float?,
    spacing: Float,
    viewport: ViewportMetrics,
    horizontalPadding: Float = 0f
): Int {
    val viewportClass = viewport.viewportClass
    val base = (columns ?: ResponsiveColumns()).forClass(viewportClass).coerceIn(1, 12)
    val pad = if (horizontalPadding.isFinite() && horizontalPadding > 0f) horizontalPadding else 0f
    val avail = (viewport.safeContentWidthDp() - pad).coerceAtLeast(0f)
    val gap = if (spacing.isFinite() && spacing >= 0f) spacing else 12f

    if (minItemWidth != null && minItemWidth.isFinite() && minItemWidth > 0f) {
        val fit = floor((avail + gap) / (minItemWidth + gap)).coerceIn(1f, 12f).toInt()
        return min(base, fit).coerceIn(1, 12)
    }
    return base
}

/** Deterministically resolve a child node's effective column span (`1..resolvedColumns`). */
fun resolveNodeSpan(
    span: ResponsiveSpan?,
    viewportClass: ViewportClass,
    resolvedColumns: Int
): Int {
    val maxCols = resolvedColumns.coerceIn(1, 12)
    return (span?.forClass(viewportClass) ?: 1).coerceIn(1, maxCols)
}

/** Pack `(childIndex, effectiveSpan)` pairs into non-overflowing grid rows of width <= [resolvedColumns]. */
fun packGridRows(
    childrenCount: Int,
    resolvedColumns: Int,
    spans: List<Int>
): List<List<Pair<Int, Int>>> {
    val cols = resolvedColumns.coerceIn(1, 12)
    if (childrenCount <= 0) return emptyList()
    val rows = mutableListOf<List<Pair<Int, Int>>>()
    var currentRow = mutableListOf<Pair<Int, Int>>()
    var currentSum = 0
    for (idx in 0 until childrenCount) {
        val span = (spans.getOrNull(idx) ?: 1).coerceIn(1, cols)
        if (currentRow.isNotEmpty() && currentSum + span > cols) {
            rows.add(currentRow)
            currentRow = mutableListOf()
            currentSum = 0
        }
        currentRow.add(idx to span)
        currentSum += span
        if (currentSum >= cols) {
            rows.add(currentRow)
            currentRow = mutableListOf()
            currentSum = 0
        }
    }
    if (currentRow.isNotEmpty()) {
        rows.add(currentRow)
    }
    return rows
}

/**
 * Determine whether an `HStack` should stack vertically instead of squeezing children horizontally.
 */
fun shouldStackHStack(
    wrapOnCompact: Boolean?,
    childCount: Int,
    availableWidthDp: Float,
    viewportClass: ViewportClass
): Boolean {
    if (childCount <= 1) return false
    if (wrapOnCompact == false) return false
    if (wrapOnCompact == true && viewportClass == ViewportClass.COMPACT) return true
    if (availableWidthDp.isFinite() && availableWidthDp > 0f && (availableWidthDp / childCount.toFloat()) < 130f) {
        return true
    }
    return false
}

val LocalViewportMetrics = staticCompositionLocalOf {
    ViewportMetrics(widthDp = 390f, heightDp = 844f)
}
