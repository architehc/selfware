package design.selfware.substrate.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.exclude
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.MicroAppBundle
import kotlinx.coroutines.delay
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.asin
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

/** Six canonical control actions surfaced in the Floating Phi Orb's Radial Command Ring. */
enum class RadialCommandAction(val wireId: String, val label: String, val shortLabel: String) {
    VOICE("voice", "Voice", "Voice"),
    MORPH_TYPE("morph_type", "Morph / Type", "Morph"),
    UNDO("undo", "Undo", "Undo"),
    SWITCH_APP("switch_app", "Switch App", "Apps"),
    PRIVACY_PERIPHERALS("privacy_peripherals", "Privacy & Peripherals", "Privacy"),
    MODELS("models", "Models", "Models");

    companion object {
        fun fromWireId(wireId: String?): RadialCommandAction? =
            entries.firstOrNull { it.wireId.equals(wireId?.trim(), ignoreCase = true) }
    }
}

/** Vertical screen edge to which the Floating Phi Orb magnetically snaps. */
enum class OrbEdge(val wireName: String) {
    LEADING("leading"),
    TRAILING("trailing")
}

/** AssistiveTouch-style lifecycle state of the Translucent Floating Phi Orb. */
enum class OrbActivityState(val wireName: String) {
    ACTIVE("active"),
    AUTO_DIMMED("auto_dimmed"),
    EDGE_TUCKED("edge_tucked"),
    RING_OPEN("ring_open");

    fun onIdleDim(): OrbActivityState = when (this) {
        ACTIVE -> AUTO_DIMMED
        AUTO_DIMMED, EDGE_TUCKED, RING_OPEN -> this
    }

    fun onIdleTuck(): OrbActivityState = when (this) {
        ACTIVE, AUTO_DIMMED -> EDGE_TUCKED
        EDGE_TUCKED, RING_OPEN -> this
    }

    fun onWake(): OrbActivityState = when (this) {
        AUTO_DIMMED, EDGE_TUCKED -> ACTIVE
        ACTIVE, RING_OPEN -> this
    }

    fun onToggleRing(): OrbActivityState = when (this) {
        RING_OPEN -> ACTIVE
        ACTIVE, AUTO_DIMMED, EDGE_TUCKED -> RING_OPEN
    }

    fun onDragStart(): OrbActivityState = ACTIVE

    fun onActionSelected(): OrbActivityState = ACTIVE
}

/** Transient sheet surfaces launched from the Radial Command Ring. */
enum class OrbSheet(val testTag: String, val title: String) {
    MORPH_TYPE("sheet_morph_type", "Morph / Type"),
    SWITCH_APP("sheet_switch_app", "Switch App"),
    PRIVACY_PERIPHERALS("sheet_privacy_peripherals", "Privacy & Peripherals"),
    MODELS("sheet_models", "Models"),
    WORKSPACE_SCM("sheet_workspace_scm", "Workspace & SCM")
}

/** Snapped center coordinates and edge side for the Floating Phi Orb in logical `dp`. */
@Immutable
data class OrbPosition(
    val xDp: Float,
    val yDp: Float,
    val edge: OrbEdge
)

/** Resolved safe-area center coordinates and tap-target diameter for one radial ring button. */
@Immutable
data class RadialRingTarget(
    val action: RadialCommandAction,
    val angleRadians: Float,
    val xDp: Float,
    val yDp: Float,
    val diameterDp: Float
)

/** Resolved safe-area, non-overlapping bounding box for a radial ring button's caption pill. */
@Immutable
data class RadialCaptionPlacement(
    val action: RadialCommandAction,
    val leftDp: Float,
    val topDp: Float,
    val widthDp: Float,
    val heightDp: Float
)

/**
 * Pure-Kotlin geometry solver matching Rust `crates/selfware-mobile/src/layout.rs` (`OrbSnapGeometry`).
 * Handles safe-area magnetic edge snapping, edge tucking, and overlap-free Radial Command Ring arc clamping.
 */
object OrbSnapGeometry {
    const val DEFAULT_ORB_DIAMETER: Float = 56f
    const val MIN_RADIAL_TARGET_DIAMETER: Float = 48f
    const val DEFAULT_EDGE_MARGIN: Float = 12f
    const val DEFAULT_RING_RADIUS: Float = 112f
    const val DEFAULT_TUCK_FRACTION: Float = 0.42f
    const val DEFAULT_CAPTION_WIDTH: Float = 64f
    const val DEFAULT_CAPTION_HEIGHT: Float = 20f

    private data class SafeAxisBounds(
        val min: Float,
        val max: Float,
        val hasRoom: Boolean
    )

    private data class Box2D(
        val left: Float,
        val top: Float,
        val right: Float,
        val bottom: Float
    ) {
        fun intersects(other: Box2D, pad: Float = 0f): Boolean =
            left < other.right + pad &&
                right > other.left - pad &&
                top < other.bottom + pad &&
                bottom > other.top - pad

        fun overlapArea(other: Box2D): Float {
            val ox = max(0f, min(right, other.right) - max(left, other.left))
            val oy = max(0f, min(bottom, other.bottom) - max(top, other.top))
            return ox * oy
        }

        fun inside(minX: Float, maxX: Float, minY: Float, maxY: Float): Boolean =
            left >= minX - 0.01f &&
                right <= maxX + 0.01f &&
                top >= minY - 0.01f &&
                bottom <= maxY + 0.01f
    }

    /**
     * 3-tier axis bounds matching Rust `layout.rs:734-756`:
     * - Tier 1: safe bounds with `margin` fit (`rawMin <= rawMax`).
     * - Tier 2: tight safe bounds without `margin` fit (`tightMin <= tightMax`).
     * - Tier 3: collapsed/inverted axis falls back to bounded viewport midpoint.
     */
    private fun resolveSafeAxisBounds(
        span: Float,
        insetStart: Float,
        insetEnd: Float,
        radius: Float,
        margin: Float
    ): SafeAxisBounds {
        if (!span.isFinite() || span <= 0f) {
            return SafeAxisBounds(0f, 0f, false)
        }
        val rawMin = insetStart + margin + radius
        val rawMax = span - insetEnd - margin - radius
        if (rawMin.isFinite() && rawMax.isFinite() && rawMin <= rawMax) {
            return SafeAxisBounds(
                min = rawMin.coerceIn(0f, span),
                max = rawMax.coerceIn(0f, span),
                hasRoom = true
            )
        }
        val tightMin = insetStart + radius
        val tightMax = span - insetEnd - radius
        if (tightMin.isFinite() && tightMax.isFinite() && tightMin <= tightMax) {
            return SafeAxisBounds(
                min = tightMin.coerceIn(0f, span),
                max = tightMax.coerceIn(0f, span),
                hasRoom = true
            )
        }
        val mid = (span * 0.5f).coerceIn(0f, span)
        return SafeAxisBounds(mid, mid, false)
    }

    fun snapToSafeEdge(
        rawXDp: Float,
        rawYDp: Float,
        viewport: ViewportMetrics,
        orbDiameterDp: Float = DEFAULT_ORB_DIAMETER,
        edgeMarginDp: Float = DEFAULT_EDGE_MARGIN
    ): OrbPosition {
        val d = if (orbDiameterDp.isFinite()) max(orbDiameterDp, 44f) else DEFAULT_ORB_DIAMETER
        val r = d * 0.5f
        val m = if (edgeMarginDp.isFinite() && edgeMarginDp >= 0f) edgeMarginDp else 0f
        val sa = viewport.safeArea.sanitized()
        val w = if (viewport.widthDp.isFinite() && viewport.widthDp > 0f) viewport.widthDp else 0f
        val h = if (viewport.heightDp.isFinite() && viewport.heightDp > 0f) viewport.heightDp else 0f

        val (minX, maxX, hasXRoom) = resolveSafeAxisBounds(w, sa.leading, sa.trailing, r, m)
        val midX = minX + (maxX - minX) * 0.5f
        val edge = if (!rawXDp.isFinite() || rawXDp <= midX) OrbEdge.LEADING else OrbEdge.TRAILING
        val x = when {
            !hasXRoom -> midX
            edge == OrbEdge.LEADING -> minX
            else -> maxX
        }

        val (minY, maxY, hasYRoom) = resolveSafeAxisBounds(h, sa.top, sa.bottom, r, m)
        val y = when {
            !hasYRoom -> minY
            !rawYDp.isFinite() -> minY + (maxY - minY) * 0.5f
            else -> rawYDp.coerceIn(minY, maxY)
        }

        return OrbPosition(xDp = x, yDp = y, edge = edge)
    }

    fun tuckedCenterX(
        pos: OrbPosition,
        orbDiameterDp: Float = DEFAULT_ORB_DIAMETER,
        viewport: ViewportMetrics,
        @Suppress("UNUSED_PARAMETER") edgeMarginDp: Float = DEFAULT_EDGE_MARGIN
    ): Float {
        val d = if (orbDiameterDp.isFinite()) max(orbDiameterDp, 44f) else DEFAULT_ORB_DIAMETER
        val r = d * 0.5f
        val sa = viewport.safeArea.sanitized()
        val w = if (viewport.widthDp.isFinite() && viewport.widthDp > 0f) viewport.widthDp else 0f
        val shift = d * DEFAULT_TUCK_FRACTION
        val minVisibleStrip = min(28f, d)
        val safeWidth = (w - sa.leading - sa.trailing).coerceAtLeast(0f)
        if (safeWidth < d || (sa.leading + minVisibleStrip > w - sa.trailing)) {
            return (w * 0.5f).coerceIn(0f, w)
        }
        val minCenter = sa.leading + r
        val maxCenter = w - sa.trailing - r
        val baseX = if (pos.xDp.isFinite()) {
            if (minCenter <= maxCenter) {
                pos.xDp.coerceIn(minCenter, maxCenter)
            } else {
                (w * 0.5f).coerceIn(0f, w)
            }
        } else {
            (w * 0.5f).coerceIn(0f, w)
        }
        return when (pos.edge) {
            OrbEdge.LEADING -> {
                val minTucked = sa.leading + minVisibleStrip - r
                max(baseX - shift, minTucked).coerceIn(0f, w)
            }
            OrbEdge.TRAILING -> {
                val maxTucked = w - sa.trailing - minVisibleStrip + r
                min(baseX + shift, maxTucked).coerceIn(0f, w)
            }
        }
    }

    private fun distributeStripTargets(
        center: Float,
        safeMin: Float,
        safeMax: Float,
        crossCenter: Float,
        crossMin: Float,
        crossMax: Float,
        minOrbDist: Float,
        minPairDist: Float,
        count: Int
    ): List<Pair<Float, Float>> {
        val crossBase = crossCenter.coerceIn(crossMin, crossMax)
        val crossSpan = (crossMax - crossMin).coerceAtLeast(0f)
        val out = ArrayList<Pair<Float, Float>>(count)
        if (count == 0) return out

        val fitBefore = if (center - minOrbDist >= safeMin) {
            1 + floor((center - minOrbDist - safeMin) / minPairDist).toInt()
        } else {
            0
        }
        val fitAfter = if (center + minOrbDist <= safeMax) {
            1 + floor((safeMax - (center + minOrbDist)) / minPairDist).toInt()
        } else {
            0
        }

        val half = count / 2
        var nBefore = min(half, fitBefore)
        var nAfter = min(count - nBefore, fitAfter)
        if (nBefore + nAfter < count) {
            val extraBefore = min(count - nBefore - nAfter, (fitBefore - nBefore).coerceAtLeast(0))
            nBefore += extraBefore
            nAfter = min(count - nBefore, fitAfter)
        }

        if (nBefore + nAfter == count) {
            for (k in (nBefore - 1) downTo 0) {
                val pos = (center - minOrbDist - k.toFloat() * minPairDist).coerceIn(safeMin, safeMax)
                out.add(pos to crossBase)
            }
            for (k in 0 until nAfter) {
                val pos = (center + minOrbDist + k.toFloat() * minPairDist).coerceIn(safeMin, safeMax)
                out.add(pos to crossBase)
            }
            return out
        }

        val beforeHi = min(center - minOrbDist, safeMax)
        val beforeUsable = beforeHi >= safeMin
        val beforeSpan = if (beforeUsable) beforeHi - safeMin else 0f

        val afterLo = max(center + minOrbDist, safeMin)
        val afterUsable = afterLo <= safeMax
        val afterSpan = if (afterUsable) safeMax - afterLo else 0f

        if (!beforeUsable && !afterUsable) {
            val span = (safeMax - safeMin).coerceAtLeast(0f)
            val denom = max(1, count - 1).toFloat()
            val step = span / denom
            val stagger = step < minPairDist && crossSpan > 0f
            for (i in 0 until count) {
                val pos = (safeMin + step * i.toFloat()).coerceIn(safeMin, safeMax)
                val cross = if (stagger) (if (i % 2 == 0) crossMin else crossMax) else crossBase
                out.add(pos to cross)
            }
            return out
        }

        val (kBefore, kAfter) = when {
            !beforeUsable -> 0 to count
            !afterUsable -> count to 0
            else -> {
                fun intervalMinPair(k: Int, span: Float): Float {
                    if (k <= 1) return Float.POSITIVE_INFINITY
                    val step = span / (k - 1).toFloat()
                    return if (step < minPairDist && crossSpan > 0f) {
                        min(hypot(step, crossSpan), 2f * step)
                    } else {
                        step
                    }
                }
                var bestKb = 1
                var bestScore = -1f
                for (kb in 1 until count) {
                    val ka = count - kb
                    val score = min(intervalMinPair(kb, beforeSpan), intervalMinPair(ka, afterSpan))
                    if (score > bestScore) {
                        bestScore = score
                        bestKb = kb
                    }
                }
                bestKb to (count - bestKb)
            }
        }

        if (kBefore == 1) {
            out.add(beforeHi.coerceIn(safeMin, safeMax) to crossBase)
        } else if (kBefore > 1) {
            val step = beforeSpan / (kBefore - 1).toFloat()
            val stagger = step < minPairDist && crossSpan > 0f
            for (idx in 0 until kBefore) {
                val pos = (safeMin + step * idx.toFloat()).coerceIn(safeMin, safeMax)
                val cross = if (stagger) (if (idx % 2 == 0) crossMin else crossMax) else crossBase
                out.add(pos to cross)
            }
        }

        if (kAfter == 1) {
            out.add(afterLo.coerceIn(safeMin, safeMax) to crossBase)
        } else if (kAfter > 1) {
            val step = afterSpan / (kAfter - 1).toFloat()
            val stagger = step < minPairDist && crossSpan > 0f
            for (idx in 0 until kAfter) {
                val pos = (afterLo + step * idx.toFloat()).coerceIn(safeMin, safeMax)
                val cross = if (stagger) (if (idx % 2 == 0) crossMin else crossMax) else crossBase
                out.add(pos to cross)
            }
        }

        return out
    }

    fun clampRadialRingPositions(
        orb: OrbPosition,
        viewport: ViewportMetrics,
        ringRadiusDp: Float = DEFAULT_RING_RADIUS,
        targetDiameterDp: Float = MIN_RADIAL_TARGET_DIAMETER,
        edgeMarginDp: Float = DEFAULT_EDGE_MARGIN
    ): List<RadialRingTarget> {
        val d = if (targetDiameterDp.isFinite()) max(targetDiameterDp, 44f) else MIN_RADIAL_TARGET_DIAMETER
        val tr = d * 0.5f
        val m = if (edgeMarginDp.isFinite() && edgeMarginDp >= 0f) edgeMarginDp else 0f
        val sa = viewport.safeArea.sanitized()
        val w = if (viewport.widthDp.isFinite() && viewport.widthDp > 0f) viewport.widthDp else 0f
        val h = if (viewport.heightDp.isFinite() && viewport.heightDp > 0f) viewport.heightDp else 0f

        val (safeMinX, safeMaxX, _) = resolveSafeAxisBounds(w, sa.leading, sa.trailing, tr, m)
        val (safeMinY, safeMaxY, _) = resolveSafeAxisBounds(h, sa.top, sa.bottom, tr, m)

        val orbMinX = sa.leading
        val orbMaxX = w - sa.trailing
        val ox = if (!orb.xDp.isFinite() || orbMaxX < orbMinX) {
            (w * 0.5f).coerceIn(0f, w)
        } else {
            orb.xDp.coerceIn(orbMinX, orbMaxX).coerceIn(0f, w)
        }
        val orbMinY = sa.top
        val orbMaxY = h - sa.bottom
        val oy = if (!orb.yDp.isFinite() || orbMaxY < orbMinY) {
            (h * 0.5f).coerceIn(0f, h)
        } else {
            orb.yDp.coerceIn(orbMinY, orbMaxY).coerceIn(0f, h)
        }

        val upClear = (oy - safeMinY).coerceAtLeast(0f)
        val downClear = (safeMaxY - oy).coerceAtLeast(0f)
        val inwardClear = when (orb.edge) {
            OrbEdge.LEADING -> (safeMaxX - ox).coerceAtLeast(0f)
            OrbEdge.TRAILING -> (ox - safeMinX).coerceAtLeast(0f)
        }
        val maxFitR = max(min(inwardClear, max(upClear, downClear).coerceAtLeast(d * 1.25f)), d)
        val baseR = if (ringRadiusDp.isFinite()) max(ringRadiusDp, d + 36f) else DEFAULT_RING_RADIUS
        var r = min(baseR, maxFitR)

        val halfPi = (PI / 2.0).toFloat()
        for (pass in 0 until 3) {
            val upLim = if (upClear >= r) halfPi * 0.94f else asin((upClear / max(r, 1f)).coerceIn(0f, 1f))
            val downLim = if (downClear >= r) halfPi * 0.94f else asin((downClear / max(r, 1f)).coerceIn(0f, 1f))
            val span = (upLim + downLim).coerceAtLeast(0.45f)
            val step = span / 5f
            val minRChord = (d + 4f) / (2f * sin(step * 0.5f).coerceAtLeast(0.05f))
            val orbClearR = (DEFAULT_ORB_DIAMETER * 0.5f) + tr + 8f
            val targetR = max(baseR, max(minRChord, orbClearR))
            r = min(targetR, maxFitR)
        }

        val upLim = if (upClear >= r) halfPi * 0.94f else asin((upClear / max(r, 1f)).coerceIn(0f, 1f))
        val downLim = if (downClear >= r) halfPi * 0.94f else asin((downClear / max(r, 1f)).coerceIn(0f, 1f))
        val startLocal = -upLim
        val endLocal = downLim
        val actions = RadialCommandAction.entries
        val count = actions.size
        val xs = FloatArray(count)
        val ys = FloatArray(count)
        val minPairDist = d + 2f
        val minOrbDist = (DEFAULT_ORB_DIAMETER * 0.5f) + tr + 4f

        val safeWSpan = (safeMaxX - safeMinX).coerceAtLeast(0f)
        val safeHSpan = (safeMaxY - safeMinY).coerceAtLeast(0f)
        val minRadialSpan = minOrbDist * 3f
        val minStripSpan = minOrbDist * 2f + minPairDist

        val useHorizontalStrip = safeWSpan > 0f &&
            (safeHSpan <= 0f || (safeHSpan < minRadialSpan && safeWSpan > safeHSpan && safeWSpan >= minStripSpan))
        val useVerticalStrip = !useHorizontalStrip &&
            safeHSpan > 0f &&
            (safeWSpan <= 0f || (safeWSpan < minRadialSpan && safeHSpan > safeWSpan && safeHSpan >= minStripSpan))

        if (useHorizontalStrip) {
            // Vertical safe room collapsed or too narrow for a 2D radial arc while horizontal
            // strip remains open: balance targets left/right of `ox` along `oy` clamped to safe Y.
            val coords = distributeStripTargets(
                center = ox,
                safeMin = safeMinX,
                safeMax = safeMaxX,
                crossCenter = oy,
                crossMin = safeMinY,
                crossMax = safeMaxY,
                minOrbDist = minOrbDist,
                minPairDist = minPairDist,
                count = count
            )
            for (i in 0 until count) {
                xs[i] = coords[i].first
                ys[i] = coords[i].second
            }
        } else if (useVerticalStrip) {
            // Horizontal safe room collapsed or too narrow for a 2D radial arc while vertical
            // strip remains open: balance targets above/below `oy` along `ox` clamped to safe X.
            val coords = distributeStripTargets(
                center = oy,
                safeMin = safeMinY,
                safeMax = safeMaxY,
                crossCenter = ox,
                crossMin = safeMinX,
                crossMax = safeMaxX,
                minOrbDist = minOrbDist,
                minPairDist = minPairDist,
                count = count
            )
            for (i in 0 until count) {
                xs[i] = coords[i].second
                ys[i] = coords[i].first
            }
        } else {
            for (i in 0 until count) {
                val t = i.toFloat() / (count - 1).toFloat()
                val localAngle = startLocal + (endLocal - startLocal) * t
                val worldAngle = when (orb.edge) {
                    OrbEdge.LEADING -> localAngle
                    OrbEdge.TRAILING -> PI.toFloat() - localAngle
                }
                xs[i] = (ox + r * cos(worldAngle)).coerceIn(safeMinX, safeMaxX)
                ys[i] = (oy + r * sin(worldAngle)).coerceIn(safeMinY, safeMaxY)
            }
        }

        val tieDirX: Float
        val tieDirY: Float
        if ((safeMaxY - safeMinY) >= (safeMaxX - safeMinX)) {
            tieDirX = 0f
            tieDirY = 1f
        } else {
            tieDirX = if (orb.edge == OrbEdge.LEADING) 1f else -1f
            tieDirY = 0f
        }
        repeat(8) {
            for (i in 0 until count) {
                val dx = xs[i] - ox
                val dy = ys[i] - oy
                val dist = hypot(dx, dy)
                if (dist < minOrbDist) {
                    val ux: Float
                    val uy: Float
                    if (dist > 1e-3f) {
                        ux = dx / dist
                        uy = dy / dist
                    } else {
                        ux = if (orb.edge == OrbEdge.LEADING) 1f else -1f
                        uy = 0f
                    }
                    val push = minOrbDist - dist
                    xs[i] = (xs[i] + ux * push).coerceIn(safeMinX, safeMaxX)
                    ys[i] = (ys[i] + uy * push).coerceIn(safeMinY, safeMaxY)
                }
            }
            for (i in 0 until count) {
                for (j in (i + 1) until count) {
                    val dx = xs[j] - xs[i]
                    val dy = ys[j] - ys[i]
                    val dist = hypot(dx, dy)
                    if (dist < minPairDist) {
                        val ux: Float
                        val uy: Float
                        if (dist > 1e-3f) {
                            ux = dx / dist
                            uy = dy / dist
                        } else {
                            ux = tieDirX
                            uy = tieDirY
                        }
                        val push = (minPairDist - dist) * 0.5f
                        xs[i] = (xs[i] - ux * push).coerceIn(safeMinX, safeMaxX)
                        ys[i] = (ys[i] - uy * push).coerceIn(safeMinY, safeMaxY)
                        xs[j] = (xs[j] + ux * push).coerceIn(safeMinX, safeMaxX)
                        ys[j] = (ys[j] + uy * push).coerceIn(safeMinY, safeMaxY)
                    }
                }
            }
        }

        return actions.mapIndexed { i, action ->
            val rawAngle = atan2(ys[i] - oy, xs[i] - ox)
            RadialRingTarget(
                action = action,
                angleRadians = if (rawAngle.isFinite()) rawAngle else 0f,
                xDp = xs[i],
                yDp = ys[i],
                diameterDp = d
            )
        }
    }

    /**
     * Compute non-overlapping, safe-area-bounded caption pill placements for all 6 radial buttons.
     * Each placed pill avoids all 6 radial buttons, the Floating Phi Orb, and all prior caption pills.
     */
    fun layoutRadialCaptions(
        targets: List<RadialRingTarget>,
        orb: OrbPosition,
        viewport: ViewportMetrics,
        orbDiameterDp: Float = DEFAULT_ORB_DIAMETER,
        captionWidthDp: Float = DEFAULT_CAPTION_WIDTH,
        captionHeightDp: Float = DEFAULT_CAPTION_HEIGHT
    ): List<RadialCaptionPlacement> {
        val cw = if (captionWidthDp.isFinite() && captionWidthDp > 0f) captionWidthDp else DEFAULT_CAPTION_WIDTH
        val ch = if (captionHeightDp.isFinite() && captionHeightDp > 0f) captionHeightDp else DEFAULT_CAPTION_HEIGHT
        val orbD = if (orbDiameterDp.isFinite()) max(orbDiameterDp, 44f) else DEFAULT_ORB_DIAMETER
        val orbR = orbD * 0.5f
        val sa = viewport.safeArea.sanitized()
        val w = if (viewport.widthDp.isFinite() && viewport.widthDp > 0f) viewport.widthDp else 0f
        val h = if (viewport.heightDp.isFinite() && viewport.heightDp > 0f) viewport.heightDp else 0f

        val orbMinX = sa.leading
        val orbMaxX = w - sa.trailing
        val ox = if (!orb.xDp.isFinite() || orbMaxX < orbMinX) (w * 0.5f).coerceIn(0f, w) else orb.xDp.coerceIn(orbMinX, orbMaxX).coerceIn(0f, w)
        val orbMinY = sa.top
        val orbMaxY = h - sa.bottom
        val oy = if (!orb.yDp.isFinite() || orbMaxY < orbMinY) (h * 0.5f).coerceIn(0f, h) else orb.yDp.coerceIn(orbMinY, orbMaxY).coerceIn(0f, h)

        val safeLeft = sa.leading.coerceIn(0f, w)
        val safeRight = max(safeLeft, (w - sa.trailing).coerceIn(0f, w))
        val safeTop = sa.top.coerceIn(0f, h)
        val safeBottom = max(safeTop, (h - sa.bottom).coerceIn(0f, h))
        val prefLeft = if (safeRight - safeLeft >= cw + 4f) safeLeft + 2f else safeLeft
        val prefRight = if (safeRight - safeLeft >= cw + 4f) safeRight - 2f else safeRight
        val prefTop = if (safeBottom - safeTop >= ch + 4f) safeTop + 2f else safeTop
        val prefBottom = if (safeBottom - safeTop >= ch + 4f) safeBottom - 2f else safeBottom

        val orbBox = Box2D(ox - orbR, oy - orbR, ox + orbR, oy + orbR)
        val buttonBoxes = targets.map { t ->
            val tr = t.diameterDp * 0.5f
            Box2D(t.xDp - tr, t.yDp - tr, t.xDp + tr, t.yDp + tr)
        }
        val obstacles = buttonBoxes + orbBox

        val placedBoxes = mutableListOf<Box2D>()
        val results = mutableListOf<RadialCaptionPlacement>()
        val inwardSign = if (orb.edge == OrbEdge.LEADING) 1f else -1f
        val gap = 4f

        fun boxAtCenter(cx: Float, cy: Float): Box2D =
            Box2D(cx - cw * 0.5f, cy - ch * 0.5f, cx + cw * 0.5f, cy + ch * 0.5f)

        fun clampBox(b: Box2D, minX: Float, maxX: Float, minY: Float, maxY: Float): Box2D {
            val availW = max(0f, maxX - minX)
            val availH = max(0f, maxY - minY)
            val l = if (availW >= cw) b.left.coerceIn(minX, maxX - cw) else (minX + (availW - cw) * 0.5f).coerceIn(0f, max(0f, w - cw))
            val t = if (availH >= ch) b.top.coerceIn(minY, maxY - ch) else (minY + (availH - ch) * 0.5f).coerceIn(0f, max(0f, h - ch))
            return Box2D(l, t, l + cw, t + ch)
        }

        fun isClear(b: Box2D, pad: Float): Boolean =
            obstacles.none { b.intersects(it, pad) } && placedBoxes.none { b.intersects(it, pad) }

        for (target in targets) {
            val tr = target.diameterDp * 0.5f
            val tx = if (target.xDp.isFinite()) target.xDp else ox
            val ty = if (target.yDp.isFinite()) target.yDp else oy
            val dx = tx - ox
            val dy = ty - oy
            val len = hypot(dx, dy)
            val baseAngle = if (len > 1e-3f) atan2(dy, dx) else if (orb.edge == OrbEdge.LEADING) 0f else PI.toFloat()

            val candidates = mutableListOf<Box2D>()
            // 1. Preferred inward-horizontal centered on target
            val inwardCx = tx + inwardSign * (tr + gap + cw * 0.5f)
            candidates.add(boxAtCenter(inwardCx, ty))

            // 2. Radial-outward along ray from orb
            fun radialAt(angle: Float, extraDist: Float = 0f): Box2D {
                val ux = cos(angle)
                val uy = sin(angle)
                val sx = if (abs(ux) > 1e-3f) (tr + gap + cw * 0.5f) / abs(ux) else Float.POSITIVE_INFINITY
                val sy = if (abs(uy) > 1e-3f) (tr + gap + ch * 0.5f) / abs(uy) else Float.POSITIVE_INFINITY
                val dist = min(sx, sy) + extraDist
                return boxAtCenter(tx + ux * dist, ty + uy * dist)
            }
            candidates.add(radialAt(baseAngle))

            // 3. Above / Below centered on target (ordered away from orb vertical midpoint)
            val aboveBox = boxAtCenter(tx, ty - tr - gap - ch * 0.5f)
            val belowBox = boxAtCenter(tx, ty + tr + gap + ch * 0.5f)
            if (ty <= oy) {
                candidates.add(aboveBox)
                candidates.add(belowBox)
            } else {
                candidates.add(belowBox)
                candidates.add(aboveBox)
            }

            // 4. Inward-horizontal with vertical nudges
            for (dyNudge in floatArrayOf(-14f, 14f, -26f, 26f)) {
                candidates.add(boxAtCenter(inwardCx, ty + dyNudge))
            }

            // 5. Outward-horizontal
            candidates.add(boxAtCenter(tx - inwardSign * (tr + gap + cw * 0.5f), ty))

            // 6. Angular radial sweep around target
            val angleOffsets = floatArrayOf(0.26f, -0.26f, 0.52f, -0.52f, 0.85f, -0.85f, 1.2f, -1.2f, 1.6f, -1.6f, 2.2f, -2.2f, PI.toFloat())
            for (extra in floatArrayOf(0f, 14f, 28f)) {
                for (aOff in angleOffsets) {
                    candidates.add(radialAt(baseAngle + aOff, extra))
                }
            }

            val clampedCandidates = candidates.map { clampBox(it, prefLeft, prefRight, prefTop, prefBottom) }
            val exactClampedCandidates = candidates.map { clampBox(it, safeLeft, safeRight, safeTop, safeBottom) }

            val chosen =
                candidates.firstOrNull { it.inside(prefLeft, prefRight, prefTop, prefBottom) && isClear(it, 2f) }
                    ?: clampedCandidates.firstOrNull { it.inside(prefLeft, prefRight, prefTop, prefBottom) && isClear(it, 2f) }
                    ?: candidates.firstOrNull { it.inside(safeLeft, safeRight, safeTop, safeBottom) && isClear(it, 0.5f) }
                    ?: exactClampedCandidates.firstOrNull { it.inside(safeLeft, safeRight, safeTop, safeBottom) && isClear(it, 0.5f) }
                    ?: (candidates + exactClampedCandidates)
                        .map { clampBox(it, safeLeft, safeRight, safeTop, safeBottom) }
                        .minByOrNull { box ->
                            val overlap = obstacles.sumOf { box.overlapArea(it).toDouble() } +
                                placedBoxes.sumOf { box.overlapArea(it).toDouble() }
                            val cx = box.left + cw * 0.5f
                            val cy = box.top + ch * 0.5f
                            overlap * 100.0 + hypot(cx - tx, cy - ty).toDouble()
                        }
                    ?: clampBox(boxAtCenter(tx, ty), safeLeft, safeRight, safeTop, safeBottom)

            placedBoxes.add(chosen)
            results.add(
                RadialCaptionPlacement(
                    action = target.action,
                    leftDp = chosen.left,
                    topDp = chosen.top,
                    widthDp = cw,
                    heightDp = ch
                )
            )
        }
        return results
    }

    fun clampRadialRingAngles(
        orb: OrbPosition,
        viewport: ViewportMetrics,
        ringRadiusDp: Float = DEFAULT_RING_RADIUS,
        targetDiameterDp: Float = MIN_RADIAL_TARGET_DIAMETER,
        edgeMarginDp: Float = DEFAULT_EDGE_MARGIN
    ): List<Float> = clampRadialRingPositions(
        orb = orb,
        viewport = viewport,
        ringRadiusDp = ringRadiusDp,
        targetDiameterDp = targetDiameterDp,
        edgeMarginDp = edgeMarginDp
    ).map { it.angleRadians }
}

/**
 * Pure-Kotlin state machine and drag/snap/tuck controller for the Translucent Floating Phi Orb
 * and its 6-action Radial Command Ring.
 */
class FloatingPhiOrbController(initialViewport: ViewportMetrics) {
    var viewport: ViewportMetrics by mutableStateOf(initialViewport)
        private set

    var position: OrbPosition by mutableStateOf(
        OrbSnapGeometry.snapToSafeEdge(
            rawXDp = initialViewport.widthDp,
            rawYDp = initialViewport.heightDp * 0.88f,
            viewport = initialViewport
        )
    )
        private set

    var activityState: OrbActivityState by mutableStateOf(OrbActivityState.ACTIVE)
        private set

    var isDragging: Boolean by mutableStateOf(false)
        private set

    var activeSheet: OrbSheet? by mutableStateOf(null)
        private set

    var dragCenterX: Float by mutableFloatStateOf(position.xDp)
        private set

    var dragCenterY: Float by mutableFloatStateOf(position.yDp)
        private set

    private var rawDragX: Float = position.xDp
    private var rawDragY: Float = position.yDp

    var imeBottomDp: Float by mutableFloatStateOf(0f)
        private set

    private var preImeYDp: Float? = null

    val effectiveViewport: ViewportMetrics
        get() = withImeBottom(viewport, imeBottomDp)

    private fun withImeBottom(base: ViewportMetrics, imeBottom: Float): ViewportMetrics {
        val cleanIme = if (imeBottom.isFinite() && imeBottom > 0f) imeBottom else 0f
        val sa = base.safeArea.sanitized()
        return if (cleanIme <= sa.bottom) {
            base
        } else {
            base.copy(safeArea = sa.copy(bottom = cleanIme))
        }
    }

    fun updateImeBottom(nextImeBottomDp: Float) {
        val cleanNext = if (nextImeBottomDp.isFinite() && nextImeBottomDp >= 0.5f) nextImeBottomDp else 0f
        if (cleanNext == imeBottomDp || (cleanNext > 0f && abs(cleanNext - imeBottomDp) < 0.5f)) return
        val wasImeActive = imeBottomDp > 0f
        val isImeActive = cleanNext > 0f
        if (!wasImeActive && isImeActive && !isDragging) {
            preImeYDp = position.yDp
        }
        imeBottomDp = cleanNext
        if (!isDragging) {
            val eff = effectiveViewport
            val anchorX = if (position.edge == OrbEdge.LEADING) 0f else eff.widthDp
            val targetY = if (!isImeActive) {
                (preImeYDp ?: position.yDp).also { preImeYDp = null }
            } else {
                position.yDp
            }
            position = OrbSnapGeometry.snapToSafeEdge(
                rawXDp = anchorX,
                rawYDp = targetY,
                viewport = eff
            )
            dragCenterX = position.xDp
            dragCenterY = position.yDp
        }
    }

    fun updateViewport(nextViewport: ViewportMetrics) {
        if (nextViewport == viewport) return
        if (nextViewport.heightDp != viewport.heightDp) {
            preImeYDp = null
        }
        viewport = nextViewport
        if (!isDragging) {
            val eff = effectiveViewport
            val anchorX = if (position.edge == OrbEdge.LEADING) 0f else eff.widthDp
            position = OrbSnapGeometry.snapToSafeEdge(
                rawXDp = anchorX,
                rawYDp = position.yDp,
                viewport = eff
            )
            dragCenterX = position.xDp
            dragCenterY = position.yDp
        }
    }

    fun onDragStart() {
        isDragging = true
        activityState = activityState.onDragStart()
        val eff = effectiveViewport
        val cx = currentRenderCenterX()
        val cy = position.yDp
        val w = if (eff.widthDp.isFinite() && eff.widthDp > 0f) eff.widthDp else 0f
        val h = if (eff.heightDp.isFinite() && eff.heightDp > 0f) eff.heightDp else 0f
        rawDragX = if (cx.isFinite()) cx else (w * 0.5f)
        rawDragY = if (cy.isFinite()) cy else (h * 0.5f)
        dragCenterX = rawDragX
        dragCenterY = rawDragY
    }

    fun onDragBy(dxDp: Float, dyDp: Float) {
        if (!dxDp.isFinite() || !dyDp.isFinite()) return
        if (!isDragging) {
            onDragStart()
        }
        val eff = effectiveViewport
        val w = if (eff.widthDp.isFinite() && eff.widthDp > 0f) eff.widthDp else 0f
        val h = if (eff.heightDp.isFinite() && eff.heightDp > 0f) eff.heightDp else 0f
        if (!rawDragX.isFinite()) rawDragX = w * 0.5f
        if (!rawDragY.isFinite()) rawDragY = h * 0.5f
        rawDragX += dxDp
        rawDragY += dyDp
        val sa = eff.safeArea.sanitized()
        val r = OrbSnapGeometry.DEFAULT_ORB_DIAMETER * 0.5f
        val safeW = w - sa.leading - sa.trailing
        val safeH = h - sa.top - sa.bottom
        val minX = sa.leading + r
        val maxX = w - sa.trailing - r
        val minY = sa.top + r
        val maxY = h - sa.bottom - r
        dragCenterX = if (safeW < OrbSnapGeometry.DEFAULT_ORB_DIAMETER || minX > maxX) {
            (w * 0.5f).coerceIn(0f, w)
        } else {
            rawDragX.coerceIn(minX, maxX).coerceIn(0f, w)
        }
        dragCenterY = if (safeH < OrbSnapGeometry.DEFAULT_ORB_DIAMETER || minY > maxY) {
            (h * 0.5f).coerceIn(0f, h)
        } else {
            rawDragY.coerceIn(minY, maxY).coerceIn(0f, h)
        }
    }

    fun onDragEnd() {
        isDragging = false
        preImeYDp = null
        position = OrbSnapGeometry.snapToSafeEdge(
            rawXDp = dragCenterX,
            rawYDp = dragCenterY,
            viewport = effectiveViewport
        )
        dragCenterX = position.xDp
        dragCenterY = position.yDp
        activityState = OrbActivityState.ACTIVE
    }

    fun onTapOrb() {
        activityState = activityState.onToggleRing()
    }

    fun onWake() {
        activityState = activityState.onWake()
    }

    fun onIdleDimTimeout() {
        if (!isDragging) {
            activityState = activityState.onIdleDim()
        }
    }

    fun onIdleTuckTimeout() {
        if (!isDragging) {
            activityState = activityState.onIdleTuck()
        }
    }

    fun dismissRing() {
        if (activityState == OrbActivityState.RING_OPEN) {
            activityState = OrbActivityState.ACTIVE
        }
    }

    fun onSelectAction(action: RadialCommandAction) {
        activityState = activityState.onActionSelected()
        activeSheet = when (action) {
            RadialCommandAction.MORPH_TYPE -> OrbSheet.MORPH_TYPE
            RadialCommandAction.SWITCH_APP -> OrbSheet.SWITCH_APP
            RadialCommandAction.PRIVACY_PERIPHERALS -> OrbSheet.PRIVACY_PERIPHERALS
            RadialCommandAction.MODELS -> OrbSheet.MODELS
            RadialCommandAction.VOICE, RadialCommandAction.UNDO -> null
        }
    }

    fun openSheet(sheet: OrbSheet) {
        activityState = OrbActivityState.ACTIVE
        activeSheet = sheet
    }

    fun dismissSheet() {
        activeSheet = null
        activityState = OrbActivityState.ACTIVE
    }

    fun currentRenderCenterX(): Float = when {
        isDragging -> dragCenterX
        activityState == OrbActivityState.EDGE_TUCKED -> OrbSnapGeometry.tuckedCenterX(
            pos = position,
            orbDiameterDp = OrbSnapGeometry.DEFAULT_ORB_DIAMETER,
            viewport = effectiveViewport
        )
        else -> position.xDp
    }

    fun currentRenderCenterY(): Float = if (isDragging) dragCenterY else position.yDp

    fun currentAlpha(): Float = when (activityState) {
        OrbActivityState.ACTIVE, OrbActivityState.RING_OPEN -> 1f
        OrbActivityState.AUTO_DIMMED -> 0.48f
        OrbActivityState.EDGE_TUCKED -> 0.38f
    }

    fun currentTargets(): List<RadialRingTarget> = OrbSnapGeometry.clampRadialRingPositions(
        orb = position,
        viewport = effectiveViewport
    )

    companion object {
        const val AUTO_DIM_DELAY_MS: Long = 3_500L
        const val EDGE_TUCK_DELAY_MS: Long = 6_500L
    }
}

/**
 * Fullscreen AssistiveTouch-style Translucent Floating Phi Orb + 6-Action Radial Command Ring +
 * transient modal sheets (`Morph / Type`, `Switch App`, `Privacy & Peripherals`, `Models`).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FloatingPhiOrbOverlay(
    controller: FloatingPhiOrbController,
    phiMood: PhiMood,
    phiViseme: PhiViseme,
    isListening: Boolean,
    audioLevel: Float,
    audioBands: List<Float>,
    streamingTokenCount: Int,
    reduceMotion: Boolean,
    thermalThrottled: Boolean,
    accentColor: Color,
    apps: List<MicroAppBundle>,
    activeApp: MicroAppBundle?,
    canUndo: Boolean,
    onToggleVoice: () -> Unit,
    onUndo: () -> Unit,
    onSelectApp: (MicroAppBundle) -> Unit,
    onNewMorph: () -> Unit,
    morphSheetContent: @Composable () -> Unit,
    privacySheetContent: @Composable () -> Unit,
    modelsSheetContent: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    workspaceSheetContent: @Composable () -> Unit = {},
    onOpenStudioRoute: ((UnifiedStudioRoute) -> Unit)? = null
) {
    val density = LocalDensity.current
    val calmMode = reduceMotion || thermalThrottled
    val isRingOpen = controller.activityState == OrbActivityState.RING_OPEN

    val imeBottomDp = with(density) { WindowInsets.ime.getBottom(density).toDp().value }
    LaunchedEffect(controller, imeBottomDp) {
        controller.updateImeBottom(imeBottomDp)
    }

    // Idle auto-dim and extended-idle edge-tuck timers (paused during drag, open ring, or open sheet).
    LaunchedEffect(
        controller.activityState,
        controller.isDragging,
        controller.position,
        controller.activeSheet,
        isListening
    ) {
        if (controller.isDragging ||
            controller.activeSheet != null ||
            controller.activityState == OrbActivityState.RING_OPEN ||
            isListening
        ) {
            return@LaunchedEffect
        }
        when (controller.activityState) {
            OrbActivityState.ACTIVE -> {
                delay(FloatingPhiOrbController.AUTO_DIM_DELAY_MS)
                controller.onIdleDimTimeout()
            }
            OrbActivityState.AUTO_DIMMED -> {
                delay(FloatingPhiOrbController.EDGE_TUCK_DELAY_MS - FloatingPhiOrbController.AUTO_DIM_DELAY_MS)
                controller.onIdleTuckTimeout()
            }
            OrbActivityState.EDGE_TUCKED, OrbActivityState.RING_OPEN -> Unit
        }
    }

    val targetX = controller.currentRenderCenterX()
    val targetY = controller.currentRenderCenterY()
    val targetAlpha = controller.currentAlpha()

    val animX: Float
    val animY: Float
    val animAlpha: Float
    if (calmMode) {
        animX = targetX
        animY = targetY
        animAlpha = targetAlpha
    } else {
        val rawX by animateFloatAsState(
            targetValue = targetX,
            animationSpec = if (controller.isDragging) {
                tween(0)
            } else {
                spring(dampingRatio = 0.78f, stiffness = Spring.StiffnessMedium)
            },
            label = "orb_center_x"
        )
        val rawY by animateFloatAsState(
            targetValue = targetY,
            animationSpec = if (controller.isDragging) {
                tween(0)
            } else {
                spring(dampingRatio = 0.78f, stiffness = Spring.StiffnessMedium)
            },
            label = "orb_center_y"
        )
        val rawAlpha by animateFloatAsState(
            targetValue = targetAlpha,
            animationSpec = tween(durationMillis = 240),
            label = "orb_alpha"
        )
        animX = rawX
        animY = rawY
        animAlpha = rawAlpha
    }

    val ringBorderColor = orbRingColor(
        state = phiMood.toExpressionState(isListening),
        palette = LocalSelfwarePalette.current
    )
    val orbDiameterDp = OrbSnapGeometry.DEFAULT_ORB_DIAMETER
    val orbRadiusDp = orbDiameterDp * 0.5f

    Box(modifier = modifier.fillMaxSize()) {
        // 1. Scrim + 6-Action Radial Command Ring overlay
        val renderRadialRingOverlay: @Composable () -> Unit = {
            val effViewport = controller.effectiveViewport
            val targets = remember(controller.position, effViewport) {
                controller.currentTargets()
            }
            val captionPlacements = remember(targets, controller.position, effViewport) {
                OrbSnapGeometry.layoutRadialCaptions(
                    targets = targets,
                    orb = controller.position,
                    viewport = effViewport
                )
            }
            Box(modifier = Modifier.fillMaxSize()) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(Color.Black.copy(alpha = 0.34f))
                        .testTag("radial_ring_scrim")
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null
                        ) {
                            controller.dismissRing()
                        }
                )
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .testTag("radial_ring_overlay")
                ) {
                    targets.forEachIndexed { idx, target ->
                        RadialRingActionNode(
                            target = target,
                            captionPlacement = captionPlacements[idx],
                            isListening = isListening,
                            canUndo = canUndo,
                            calmMode = calmMode,
                            onClick = {
                                controller.onSelectAction(target.action)
                                when (target.action) {
                                    RadialCommandAction.VOICE -> onToggleVoice()
                                    RadialCommandAction.UNDO -> onUndo()
                                    RadialCommandAction.MORPH_TYPE,
                                    RadialCommandAction.SWITCH_APP,
                                    RadialCommandAction.PRIVACY_PERIPHERALS,
                                    RadialCommandAction.MODELS -> Unit
                                }
                            }
                        )
                    }
                }
            }
        }
        if (calmMode) {
            if (isRingOpen) {
                renderRadialRingOverlay()
            }
        } else {
            AnimatedVisibility(
                visible = isRingOpen,
                enter = fadeIn(tween(160)),
                exit = fadeOut(tween(140))
            ) {
                renderRadialRingOverlay()
            }
        }

        // 2. Draggable Translucent Floating Phi Orb composing sibling PhiMascot read-only
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier
                .offset {
                    with(density) {
                        IntOffset(
                            (animX - orbRadiusDp).dp.roundToPx(),
                            (animY - orbRadiusDp).dp.roundToPx()
                        )
                    }
                }
                .size(orbDiameterDp.dp)
                .graphicsLayer { alpha = animAlpha }
                .then(
                    if (calmMode) {
                        Modifier
                    } else {
                        Modifier.shadow(
                            elevation = if (isRingOpen || controller.isDragging) 14.dp else 8.dp,
                            shape = CircleShape
                        )
                    }
                )
                .clip(CircleShape)
                .background(SelfwareColors.Panel.copy(alpha = 0.90f))
                .border(
                    width = if (isRingOpen || isListening) 2.dp else 1.5.dp,
                    color = ringBorderColor.copy(alpha = if (isRingOpen) 0.95f else 0.78f),
                    shape = CircleShape
                )
                .clearAndSetSemantics {
                    testTag = "floating_phi_orb"
                    role = Role.Button
                    contentDescription = if (isListening) {
                        "Floating Phi Orb, listening"
                    } else {
                        "Floating Phi Orb"
                    }
                    stateDescription = when (controller.activityState) {
                        OrbActivityState.RING_OPEN -> "Radial command ring open"
                        OrbActivityState.AUTO_DIMMED -> "Dimmed"
                        OrbActivityState.EDGE_TUCKED -> "Tucked at edge"
                        OrbActivityState.ACTIVE -> "Ready"
                    }
                    onClick(
                        label = if (isRingOpen) {
                            "Close Phi radial actions"
                        } else {
                            "Open Phi radial actions"
                        }
                    ) {
                        controller.onTapOrb()
                        true
                    }
                    onLongClick(label = "Toggle Phi radial actions") {
                        controller.onTapOrb()
                        true
                    }
                }
                .pointerInput(controller) {
                    detectTapGestures(
                        onTap = { controller.onTapOrb() },
                        onLongPress = { controller.onTapOrb() }
                    )
                }
                .pointerInput(controller) {
                    detectDragGestures(
                        onDragStart = { controller.onDragStart() },
                        onDrag = { change, dragAmount ->
                            change.consume()
                            val dxDp = dragAmount.x / density.density
                            val dyDp = dragAmount.y / density.density
                            controller.onDragBy(dxDp, dyDp)
                        },
                        onDragEnd = { controller.onDragEnd() },
                        onDragCancel = { controller.onDragEnd() }
                    )
                }
        ) {
            PhiMascot(
                mood = phiMood,
                viseme = phiViseme,
                size = PhiMascotSize.COMPACT,
                isListening = isListening,
                audioLevel = audioLevel,
                audioBands = audioBands,
                streamingTokenCount = streamingTokenCount,
                reduceMotion = reduceMotion,
                thermalThrottled = thermalThrottled,
                onClick = null
            )
        }

        // 3. Transient Modal Bottom Sheets launched from Radial Command Ring
        val currentSheet = controller.activeSheet
        if (currentSheet != null) {
            val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
            ModalBottomSheet(
                onDismissRequest = { controller.dismissSheet() },
                sheetState = sheetState,
                containerColor = SelfwareColors.Panel,
                contentColor = SelfwareColors.TextPrimary
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .windowInsetsPadding(
                            WindowInsets.navigationBars
                                .union(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal))
                                .exclude(WindowInsets.ime)
                        )
                        .imePadding()
                        .testTag(currentSheet.testTag)
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 4.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = currentSheet.title,
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary,
                            modifier = Modifier.weight(1f)
                        )
                        IconButton(
                            onClick = { controller.dismissSheet() },
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .semantics {
                                    contentDescription = "Close ${currentSheet.title}"
                                }
                        ) {
                            Icon(
                                imageVector = Icons.Default.Close,
                                contentDescription = null,
                                tint = SelfwareColors.TextSecondary
                            )
                        }
                    }
                    HorizontalDivider(color = SelfwareColors.Hairline)

                    when (currentSheet) {
                        OrbSheet.MORPH_TYPE -> morphSheetContent()
                        OrbSheet.SWITCH_APP -> SwitchAppSheetContent(
                            apps = apps,
                            activeApp = activeApp,
                            accentColor = accentColor,
                            availableWidthDp = controller.effectiveViewport.safeContentWidthDp(),
                            onNewMorph = {
                                onNewMorph()
                                controller.dismissSheet()
                            },
                            onSelectApp = { app ->
                                onSelectApp(app)
                                controller.dismissSheet()
                            },
                            onOpenWorkspaceScm = {
                                controller.openSheet(OrbSheet.WORKSPACE_SCM)
                            },
                            onOpenStudioRoute = onOpenStudioRoute?.let { openStudio ->
                                { route ->
                                    controller.dismissSheet()
                                    openStudio(route)
                                }
                            }
                        )
                        OrbSheet.PRIVACY_PERIPHERALS -> Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 540.dp)
                        ) {
                            privacySheetContent()
                        }
                        OrbSheet.MODELS -> Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 540.dp)
                        ) {
                            modelsSheetContent()
                        }
                        OrbSheet.WORKSPACE_SCM -> Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 540.dp)
                        ) {
                            workspaceSheetContent()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun RadialRingActionNode(
    target: RadialRingTarget,
    captionPlacement: RadialCaptionPlacement,
    isListening: Boolean,
    canUndo: Boolean,
    calmMode: Boolean = false,
    onClick: () -> Unit
) {
    val density = LocalDensity.current
    val radiusDp = target.diameterDp * 0.5f
    val action = target.action
    val highlighted = (action == RadialCommandAction.VOICE && isListening)
    val enabled = !(action == RadialCommandAction.UNDO && !canUndo)
    val borderTone = when {
        highlighted -> SelfwareColors.StatusVerified
        enabled -> SelfwareColors.Accent
        else -> SelfwareColors.Hairline
    }
    val iconTint = when {
        highlighted -> SelfwareColors.StatusVerified
        enabled -> SelfwareColors.TextPrimary
        else -> SelfwareColors.TextMuted
    }

    // Main >= 48dp circular tap target placed at exact safe-area-clamped coordinates.
    Box(modifier = Modifier.fillMaxSize()) {
        Surface(
            shape = CircleShape,
            color = SelfwareColors.Panel.copy(alpha = 0.96f),
            border = BorderStroke(1.5.dp, borderTone.copy(alpha = if (enabled) 0.85f else 0.45f)),
            shadowElevation = if (calmMode) 0.dp else 6.dp,
            modifier = Modifier
                .offset {
                    with(density) {
                        IntOffset(
                            (target.xDp - radiusDp).dp.roundToPx(),
                            (target.yDp - radiusDp).dp.roundToPx()
                        )
                    }
                }
                .size(target.diameterDp.dp)
                .testTag("radial_action_${action.wireId}")
                .semantics { contentDescription = action.label }
                .clickable(role = Role.Button, onClick = onClick)
        ) {
            Box(contentAlignment = Alignment.Center, modifier = Modifier.fillMaxSize()) {
                Icon(
                    imageVector = actionIcon(action, isListening),
                    contentDescription = null,
                    tint = iconTint,
                    modifier = Modifier.size(22.dp)
                )
            }
        }

        // Compact non-overlapping caption pill solved inside safe-area bounds.
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier
                .offset {
                    with(density) {
                        IntOffset(
                            captionPlacement.leftDp.dp.roundToPx(),
                            captionPlacement.topDp.dp.roundToPx()
                        )
                    }
                }
                .size(width = captionPlacement.widthDp.dp, height = captionPlacement.heightDp.dp)
                .testTag("radial_caption_${action.wireId}")
                .background(SelfwareColors.Panel.copy(alpha = 0.92f), RoundedCornerShape(6.dp))
                .border(BorderStroke(0.5.dp, SelfwareColors.Hairline), RoundedCornerShape(6.dp))
                .padding(horizontal = 4.dp, vertical = 2.dp)
        ) {
            Text(
                text = action.shortLabel,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.SemiBold,
                fontSize = 9.sp,
                color = if (highlighted) HonestStatusLevel.VERIFIED.textColor() else SelfwareColors.TextSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

private fun actionIcon(action: RadialCommandAction, isListening: Boolean): ImageVector = when (action) {
    RadialCommandAction.VOICE -> if (isListening) Icons.Default.Stop else Icons.Default.Mic
    RadialCommandAction.MORPH_TYPE -> Icons.Default.AutoAwesome
    RadialCommandAction.UNDO -> Icons.AutoMirrored.Filled.Undo
    RadialCommandAction.SWITCH_APP -> Icons.Default.Apps
    RadialCommandAction.PRIVACY_PERIPHERALS -> Icons.Default.Lock
    RadialCommandAction.MODELS -> Icons.Default.Memory
}

@Composable
private fun SwitchAppSheetContent(
    apps: List<MicroAppBundle>,
    activeApp: MicroAppBundle?,
    accentColor: Color,
    availableWidthDp: Float = 360f,
    onNewMorph: () -> Unit,
    onSelectApp: (MicroAppBundle) -> Unit,
    onOpenWorkspaceScm: (() -> Unit)? = null,
    onOpenStudioRoute: ((UnifiedStudioRoute) -> Unit)? = null
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        val homeSelected = activeApp == null
        Surface(
            shape = RoundedCornerShape(12.dp),
            color = if (homeSelected) SelfwareColors.Accent.copy(alpha = 0.12f) else SelfwareColors.PanelAlt,
            border = BorderStroke(
                width = if (homeSelected) 1.5.dp else 1.dp,
                color = if (homeSelected) SelfwareColors.Accent else SelfwareColors.Hairline
            ),
            modifier = Modifier
                .fillMaxWidth()
                .testTag("switch_app_new_morph_canvas")
                .clickable(onClick = onNewMorph)
        ) {
            Row(
                modifier = Modifier.padding(14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.AutoAwesome,
                    contentDescription = null,
                    tint = SelfwareColors.Accent,
                    modifier = Modifier.size(20.dp)
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "New Morph Canvas",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = "Return to hero Phi stage to create a new micro-app",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                }
                if (homeSelected) {
                    Icon(
                        imageVector = Icons.Default.Check,
                        contentDescription = "Active",
                        tint = SelfwareColors.Accent
                    )
                }
            }
        }
        if (onOpenStudioRoute != null) {
            UnifiedStudioSwitcherSection(
                availableWidthDp = availableWidthDp,
                accentColor = accentColor,
                onSelectStudio = onOpenStudioRoute
            )
        }
        if (onOpenWorkspaceScm != null) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = SelfwareColors.PanelAlt,
                border = BorderStroke(1.dp, SelfwareColors.Accent.copy(alpha = 0.45f)),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("switch_app_open_workspace_scm")
                    .clickable(onClick = onOpenWorkspaceScm)
            ) {
                Row(
                    modifier = Modifier.padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.Folder,
                        contentDescription = null,
                        tint = SelfwareColors.Accent,
                        modifier = Modifier.size(20.dp)
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "Encrypted Workspaces & SCM",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextPrimary,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                        Text(
                            text = "Manage isolated AES-256-GCM workspaces, files, branches, commits & rollback",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                    HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
                }
            }
        }

        if (apps.isEmpty()) {
            Text(
                text = "No vaulted micro-apps yet. Use Voice or Morph / Type to generate one locally.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextMuted,
                modifier = Modifier.padding(vertical = 8.dp)
            )
        } else {
            apps.forEach { app ->
                val isSelected = activeApp?.appId == app.appId
                val appAccent = parseHexColorOrAccent(app.accentHex, accentColor)
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = if (isSelected) appAccent.copy(alpha = 0.12f) else SelfwareColors.PanelAlt,
                    border = BorderStroke(
                        width = if (isSelected) 1.5.dp else 1.dp,
                        color = if (isSelected) appAccent else SelfwareColors.Hairline
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { onSelectApp(app) }
                ) {
                    Row(
                        modifier = Modifier.padding(14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Box(
                            modifier = Modifier
                                .size(12.dp)
                                .background(appAccent, CircleShape)
                        )
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = app.name,
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    color = SelfwareColors.TextPrimary
                                )
                                HonestStatusBadge("v${app.version}", HonestStatusLevel.INFO)
                            }
                            if (app.summary.isNotEmpty()) {
                                Text(
                                    text = app.summary,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                            app.layoutTemplate?.let { tpl ->
                                Text(
                                    text = tpl.displayName,
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    color = SelfwareColors.TextMuted
                                )
                            }
                        }
                        if (isSelected) {
                            Icon(
                                imageVector = Icons.Default.Check,
                                contentDescription = "Selected",
                                tint = appAccent
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun MorphTypeSheetContent(
    typedInstruction: String,
    onTypedInstructionChange: (String) -> Unit,
    onSubmitInstruction: (String) -> Unit,
    isListening: Boolean,
    onToggleVoice: () -> Unit,
    composerFocusRequester: FocusRequester,
    accentColor: Color,
    examplePrompts: List<String>,
    voiceStatusBanner: @Composable () -> Unit,
    quickChipsBar: (@Composable () -> Unit)? = null
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        voiceStatusBanner()
        if (quickChipsBar != null) {
            quickChipsBar()
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            IconButton(onClick = onToggleVoice) {
                Icon(
                    imageVector = if (isListening) Icons.Default.Stop else Icons.Default.Mic,
                    contentDescription = if (isListening) "Stop listening" else "Start voice capture",
                    tint = if (isListening) SelfwareColors.StatusVerified else SelfwareColors.Accent
                )
            }
            OutlinedTextField(
                value = typedInstruction,
                onValueChange = onTypedInstructionChange,
                placeholder = { Text("Speak or type to morph this app...") },
                singleLine = true,
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(composerFocusRequester)
                    .testTag("morph_sheet_command_field")
            )
            IconButton(
                onClick = {
                    val prompt = typedInstruction
                    onTypedInstructionChange("")
                    onSubmitInstruction(prompt)
                },
                enabled = typedInstruction.isNotBlank()
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.Send,
                    contentDescription = "Run local voice morph command",
                    tint = accentColor
                )
            }
        }
        if (examplePrompts.isNotEmpty()) {
            Text(
                text = "QUICK MORPH PRESETS",
                fontFamily = FontFamily.Monospace,
                fontSize = 10.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextMuted
            )
            examplePrompts.forEach { example ->
                TextButton(
                    onClick = { onSubmitInstruction(example) },
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.Start,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Icon(
                            imageVector = Icons.Default.AutoAwesome,
                            contentDescription = null,
                            tint = SelfwareColors.Accent,
                            modifier = Modifier.size(16.dp)
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = example,
                            color = SelfwareColors.TextPrimary,
                            style = MaterialTheme.typography.bodySmall
                        )
                    }
                }
            }
        }
    }
}
