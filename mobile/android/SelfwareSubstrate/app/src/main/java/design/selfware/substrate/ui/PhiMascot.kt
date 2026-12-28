package design.selfware.substrate.ui

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MobileThermalLevel
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.acos
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.hypot
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.roundToLong
import kotlin.math.sign
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Canonical Phi the Fox palette ported from `src/evolve/web/phi/phi_fox.js` plus
 * architectural copper/cream character shading, eye anatomy, and Cool Steel-Cobalt / Emerald / Slate / Rose tokens.
 * Stored as pure 32-bit ARGB longs so JVM unit tests can assert values without Android dependencies.
 */
object PhiPalette {
    // Existing asserted canonical constants (must remain unchanged for PhiMascotTest)
    const val FUR_ARGB: Long = 0xFFD4A373L
    const val FUR_LIGHT_ARGB: Long = 0xFFE0B68CL
    const val TAIL_ARGB: Long = 0xFFB87333L
    const val TAIL_LIGHT_ARGB: Long = 0xFFC98545L
    const val CREAM_ARGB: Long = 0xFFFFF2DFL
    const val INK_ARGB: Long = 0xFF241B16L
    const val SAGE_ARGB: Long = 0xFF8F9779L
    const val SHADE_ARGB: Long = 0xFFB98A5EL
    const val SPARK_ARGB: Long = 0xFFE8C468L
    const val MOUTH_CAVITY_ARGB: Long = 0xFF5A2E22L
    const val MOUTH_TONGUE_ARGB: Long = 0xFFC97B6BL

    // Architectural lifelike fox fur & cream shading (strictly on character illustration)
    const val FUR_HIGHLIGHT_ARGB: Long = 0xFFE8C9A8L
    const val FUR_ARCHITECTURAL_ARGB: Long = 0xFFC8834BL
    const val FUR_COPPER_DEEP_ARGB: Long = 0xFF9C5B2CL
    const val TAIL_DEEP_ARGB: Long = 0xFF8F4E22L
    const val CREAM_HIGHLIGHT_ARGB: Long = 0xFFFFF8EEL
    const val CREAM_SHADOW_ARGB: Long = 0xFFEBD7BFL
    const val RIM_LIGHT_SURFACE_ARGB: Long = 0xFF6B4226L
    const val RIM_DARK_SURFACE_ARGB: Long = 0xFFF5DFC8L
    const val NECK_SHADOW_ARGB: Long = 0xFF8C5328L

    // Lifelike eye anatomy & nose highlight
    const val SCLERA_ARGB: Long = 0xFFFBF7F1L
    const val SCLERA_SHADOW_ARGB: Long = 0xFFE2D8CCL
    const val IRIS_OUTER_ARGB: Long = 0xFF8C4A1FL
    const val IRIS_INNER_ARGB: Long = 0xFFD48844L
    const val PUPIL_ARGB: Long = 0xFF17110DL
    const val NOSE_HIGHLIGHT_ARGB: Long = 0xFF7A6358L

    // Architectural Light + Dark chrome tokens (non-orange)
    const val COBALT_LIGHT_ARGB: Long = 0xFF2563EBL
    const val COBALT_DARK_ARGB: Long = 0xFF60A5FAL
    const val COBALT_ALT_ARGB: Long = 0xFF3B82F6L
    const val EMERALD_LIGHT_ARGB: Long = 0xFF059669L
    const val EMERALD_TEXT_LIGHT_ARGB: Long = 0xFF047857L
    const val EMERALD_DARK_ARGB: Long = 0xFF34D399L
    const val EMERALD_ALT_ARGB: Long = 0xFF10B981L
    const val SLATE_LIGHT_ARGB: Long = 0xFF526071L
    const val SLATE_BASE_ARGB: Long = 0xFF64748BL
    const val SLATE_DARK_ARGB: Long = 0xFF94A3B8L
    const val ROSE_LIGHT_ARGB: Long = 0xFFE11D48L
    const val ROSE_TEXT_LIGHT_ARGB: Long = 0xFFBE123CL
    const val ROSE_DARK_ARGB: Long = 0xFFFB7185L
}

/**
 * Facial expression parameters ported verbatim from `src/evolve/web/phi/phi_expression.js`.
 */
data class PhiExpressionSpec(
    val id: String,
    val label: String,
    val statusText: String,
    val accentHex: String,
    val browAngle: Float,
    val browLift: Float,
    val browAsymmetry: Float,
    val eyeOpen: Float,
    val eyeArc: Float,
    val pupilScale: Float,
    val earTilt: Float,
    val smile: Float,
    val tailEnergy: Float,
    val accessory: String?
)

/**
 * The 12 canonical Selfware Phi moods matching `EXPRESSIONS` in `phi_expression.js`,
 * paired with restrained Architectural Steel-Cobalt / Emerald / Slate / Rose chrome accents.
 */
enum class PhiMood(val spec: PhiExpressionSpec) {
    GREETING(
        PhiExpressionSpec(
            id = "greeting",
            label = "Hello",
            statusText = "Phi · Listening",
            accentHex = "#10b981",
            browAngle = 0f,
            browLift = 2f,
            browAsymmetry = 0f,
            eyeOpen = 1f,
            eyeArc = 0f,
            pupilScale = 1f,
            earTilt = 0f,
            smile = 0.5f,
            tailEnergy = 0.85f,
            accessory = null
        )
    ),
    THINKING(
        PhiExpressionSpec(
            id = "thinking",
            label = "Thinking",
            statusText = "Phi · Thinking",
            accentHex = "#3b82f6",
            browAngle = 4f,
            browLift = 1f,
            browAsymmetry = 3f,
            eyeOpen = 0.74f,
            eyeArc = 0f,
            pupilScale = 0.9f,
            earTilt = -8f,
            smile = 0f,
            tailEnergy = 0.55f,
            accessory = "thoughts"
        )
    ),
    WORKING(
        PhiExpressionSpec(
            id = "working",
            label = "Working",
            statusText = "Phi · Reading it",
            accentHex = "#3b82f6",
            browAngle = -6f,
            browLift = -1f,
            browAsymmetry = 0f,
            eyeOpen = 0.6f,
            eyeArc = 0f,
            pupilScale = 0.85f,
            earTilt = -4f,
            smile = 0.1f,
            tailEnergy = 1f,
            accessory = null
        )
    ),
    SUCCESS(
        PhiExpressionSpec(
            id = "success",
            label = "Bloom",
            statusText = "Phi · Green for now",
            accentHex = "#10b981",
            browAngle = 0f,
            browLift = 3f,
            browAsymmetry = 0f,
            eyeOpen = 0.25f,
            eyeArc = 1f,
            pupilScale = 1f,
            earTilt = 6f,
            smile = 1f,
            tailEnergy = 1.3f,
            accessory = "sprout"
        )
    ),
    ERROR(
        PhiExpressionSpec(
            id = "error",
            label = "Concerned",
            statusText = "Phi · Concerned",
            accentHex = "#e11d48",
            browAngle = 14f,
            browLift = -2f,
            browAsymmetry = 0f,
            eyeOpen = 0.88f,
            eyeArc = 0f,
            pupilScale = 1.1f,
            earTilt = -16f,
            smile = -0.8f,
            tailEnergy = 0.4f,
            accessory = null
        )
    ),
    IDLE(
        PhiExpressionSpec(
            id = "idle",
            label = "Resting",
            statusText = "Phi · Waiting",
            accentHex = "#64748b",
            browAngle = 0f,
            browLift = 0f,
            browAsymmetry = 0f,
            eyeOpen = 0.74f,
            eyeArc = 0f,
            pupilScale = 0.95f,
            earTilt = -6f,
            smile = 0.18f,
            tailEnergy = 0.45f,
            accessory = null
        )
    ),
    CURIOUS(
        PhiExpressionSpec(
            id = "curious",
            label = "Inspect",
            statusText = "Phi · Inspecting",
            accentHex = "#3b82f6",
            browAngle = 2f,
            browLift = 4f,
            browAsymmetry = 5f,
            eyeOpen = 1f,
            eyeArc = 0f,
            pupilScale = 1.25f,
            earTilt = 10f,
            smile = 0.2f,
            tailEnergy = 0.95f,
            accessory = "reticle"
        )
    ),
    EVOLVE(
        PhiExpressionSpec(
            id = "evolve",
            label = "Evolve",
            statusText = "Phi · Reworking",
            accentHex = "#3b82f6",
            browAngle = 0f,
            browLift = 3f,
            browAsymmetry = 0f,
            eyeOpen = 0.78f,
            eyeArc = 0f,
            pupilScale = 1f,
            earTilt = 4f,
            smile = 0.4f,
            tailEnergy = 1.4f,
            accessory = "glyph"
        )
    ),
    FLOW(
        PhiExpressionSpec(
            id = "flow",
            label = "Flow",
            statusText = "Phi · In flow",
            accentHex = "#60a5fa",
            browAngle = -4f,
            browLift = -2f,
            browAsymmetry = 0f,
            eyeOpen = 0.76f,
            eyeArc = 0f,
            pupilScale = 0.92f,
            earTilt = -12f,
            smile = 0.25f,
            tailEnergy = 1.5f,
            accessory = "speedlines"
        )
    ),
    GUARD(
        PhiExpressionSpec(
            id = "guard",
            label = "Guarded",
            statusText = "Phi · Guarding",
            accentHex = "#10b981",
            browAngle = -10f,
            browLift = -3f,
            browAsymmetry = 0f,
            eyeOpen = 0.80f,
            eyeArc = 0f,
            pupilScale = 0.98f,
            earTilt = 2f,
            smile = 0f,
            tailEnergy = 0.7f,
            accessory = "shield"
        )
    ),
    SPARK(
        PhiExpressionSpec(
            id = "spark",
            label = "Eureka",
            statusText = "Phi · That one held",
            accentHex = "#10b981",
            browAngle = 0f,
            browLift = 5f,
            browAsymmetry = 0f,
            eyeOpen = 0.22f,
            eyeArc = 1f,
            pupilScale = 1f,
            earTilt = 12f,
            smile = 1f,
            tailEnergy = 1.6f,
            accessory = "sparkles"
        )
    ),
    SLEEP(
        PhiExpressionSpec(
            id = "sleep",
            label = "Dormant",
            statusText = "Phi · Resting",
            accentHex = "#64748b",
            browAngle = 0f,
            browLift = 0f,
            browAsymmetry = 0f,
            eyeOpen = 0.04f,
            eyeArc = 0f,
            pupilScale = 0.8f,
            earTilt = -20f,
            smile = 0.2f,
            tailEnergy = 0.2f,
            accessory = "zs"
        )
    );

    /** Maps this [PhiMood] to the 6 canonical live [MascotExpressionState]s. */
    fun toExpressionState(isListening: Boolean = false): MascotExpressionState = when {
        this == ERROR -> MascotExpressionState.SKEPTICAL_ERROR
        this == THINKING || this == EVOLVE || this == FLOW || this == WORKING -> MascotExpressionState.THINKING
        this == GUARD || this == SLEEP -> MascotExpressionState.IDLE
        isListening || this == GREETING -> MascotExpressionState.LISTENING
        this == CURIOUS -> MascotExpressionState.ACTIVE_PERIPHERAL
        this == SUCCESS || this == SPARK -> MascotExpressionState.SUCCESS
        else -> MascotExpressionState.IDLE
    }

    companion object {
        fun fromId(id: String?): PhiMood =
            entries.firstOrNull { it.spec.id.equals(id?.trim(), ignoreCase = true) } ?: GREETING
    }
}

/**
 * Dual-scale Level-of-Detail framing specification so Phi renders as a full seated studio portrait
 * at Hero/Surface scale (`>= 96dp`) and as a crisp bust/head-focused portrait inside the ~48–56dp Orb.
 */
enum class PhiMascotLod {
    HERO,
    COMPACT
}

data class PhiMascotLodSpec(
    val lod: PhiMascotLod,
    val zoom: Float,
    val pivotX: Float,
    val pivotY: Float,
    val targetCenterX: Float,
    val targetCenterY: Float,
    val featureScale: Float,
    val strokeScale: Float,
    val showSubPixelDetails: Boolean,
    val compactTiltScale: Float = 1.0f
) {
    fun transformPoint(x: Float, y: Float): Pair<Float, Float> =
        (targetCenterX + (x - pivotX) * zoom) to (targetCenterY + (y - pivotY) * zoom)

    fun effectiveHeadTiltDeg(rawHeadTiltDeg: Float): Float =
        if (lod == PhiMascotLod.COMPACT) rawHeadTiltDeg * compactTiltScale else rawHeadTiltDeg

    fun transformHeadPoint(
        x: Float,
        y: Float,
        rawHeadTiltDeg: Float = 0f,
        headCounterBob: Float = 0f,
        breathY: Float = 0f
    ): Pair<Float, Float> {
        val tiltRad = Math.toRadians(effectiveHeadTiltDeg(rawHeadTiltDeg).toDouble())
        val cosA = cos(tiltRad)
        val sinA = sin(tiltRad)
        val neckX = PhiParametricGeometry.NECK.first
        val neckY = PhiParametricGeometry.NECK.second
        val dx = x.toDouble() - neckX
        val dy = y.toDouble() - neckY
        val rx = (neckX + dx * cosA - dy * sinA).toFloat()
        val ry = (neckY + dx * sinA + dy * cosA).toFloat() + headCounterBob + breathY
        return transformPoint(rx, ry)
    }

    companion object {
        fun resolve(size: PhiMascotSize, minDimensionDp: Float = size.defaultDp.toFloat()): PhiMascotLodSpec =
            if (size == PhiMascotSize.HERO && minDimensionDp >= 96f) {
                PhiMascotLodSpec(
                    lod = PhiMascotLod.HERO,
                    zoom = 1.0f,
                    pivotX = 100f,
                    pivotY = 100f,
                    targetCenterX = 100f,
                    targetCenterY = 100f,
                    featureScale = 1.0f,
                    strokeScale = 1.0f,
                    showSubPixelDetails = true,
                    compactTiltScale = 1.0f
                )
            } else {
                PhiMascotLodSpec(
                    lod = PhiMascotLod.COMPACT,
                    zoom = 1.11f,
                    pivotX = 100f,
                    pivotY = 62f,
                    targetCenterX = 100f,
                    targetCenterY = 104f,
                    featureScale = 1.26f,
                    strokeScale = 1.45f,
                    showSubPixelDetails = false,
                    compactTiltScale = 0.55f
                )
            }
    }
}

/**
 * Per-eye, brow, gaze, and mouth asymmetry parameters giving each of the 6 live expression states
 * (and 12 canonical moods) unmistakable facial silhouette at both Hero and Compact Orb scales.
 */
data class PhiFacialPose(
    val expressionState: MascotExpressionState,
    val eyeOpenL: Float,
    val eyeOpenR: Float,
    val gazeX: Float,
    val gazeY: Float,
    val browAngleL: Float,
    val browAngleR: Float,
    val browLiftL: Float,
    val browLiftR: Float,
    val smirkSkew: Float,
    val pupilScale: Float,
    val eyeArc: Float,
    val smile: Float,
    val lidSlopeL: Float,
    val lidSlopeR: Float
) {
    companion object {
        fun forState(state: MascotExpressionState): PhiFacialPose = when (state) {
            MascotExpressionState.IDLE -> forMood(PhiMood.IDLE, isListening = false)
            MascotExpressionState.LISTENING -> forMood(PhiMood.GREETING, isListening = true)
            MascotExpressionState.THINKING -> forMood(PhiMood.THINKING, isListening = false)
            MascotExpressionState.ACTIVE_PERIPHERAL -> forMood(PhiMood.CURIOUS, isListening = false)
            MascotExpressionState.SUCCESS -> forMood(PhiMood.SUCCESS, isListening = false)
            MascotExpressionState.SKEPTICAL_ERROR -> forMood(PhiMood.ERROR, isListening = false)
        }

        fun forMood(mood: PhiMood, isListening: Boolean = false): PhiFacialPose {
            val expr = mood.toExpressionState(isListening)
            if (isListening && expr == MascotExpressionState.LISTENING) {
                return PhiFacialPose(
                    expressionState = MascotExpressionState.LISTENING,
                    eyeOpenL = 1.0f,
                    eyeOpenR = 1.0f,
                    gazeX = 0f,
                    gazeY = -0.45f,
                    browAngleL = 0f,
                    browAngleR = 0f,
                    browLiftL = 2.6f,
                    browLiftR = 2.6f,
                    smirkSkew = 0.08f,
                    pupilScale = max(mood.spec.pupilScale, 1.08f),
                    eyeArc = 0f,
                    smile = max(mood.spec.smile, 0.52f),
                    lidSlopeL = -0.05f,
                    lidSlopeR = -0.05f
                )
            }
            return when (mood) {
                PhiMood.GREETING -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 1.0f,
                    eyeOpenR = 1.0f,
                    gazeX = 0f,
                    gazeY = -0.45f,
                    browAngleL = 0f,
                    browAngleR = 0f,
                    browLiftL = 2.6f,
                    browLiftR = 2.6f,
                    smirkSkew = 0.08f,
                    pupilScale = 1.08f,
                    eyeArc = 0f,
                    smile = 0.5f,
                    lidSlopeL = -0.05f,
                    lidSlopeR = -0.05f
                )
                PhiMood.THINKING -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 0.84f,
                    eyeOpenR = 0.68f,
                    gazeX = 1.65f,
                    gazeY = -1.25f,
                    browAngleL = 5f,
                    browAngleR = -4f,
                    browLiftL = 2.6f,
                    browLiftR = 0.4f,
                    smirkSkew = 0.48f,
                    pupilScale = 0.92f,
                    eyeArc = 0f,
                    smile = 0.14f,
                    lidSlopeL = -0.08f,
                    lidSlopeR = 0.14f
                )
                PhiMood.WORKING, PhiMood.EVOLVE, PhiMood.FLOW -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 0.82f,
                    eyeOpenR = 0.78f,
                    gazeX = 0.85f,
                    gazeY = -0.45f,
                    browAngleL = -4f,
                    browAngleR = -2f,
                    browLiftL = 1.0f,
                    browLiftR = 1.8f,
                    smirkSkew = 0.25f,
                    pupilScale = 0.95f,
                    eyeArc = 0f,
                    smile = max(mood.spec.smile, 0.22f),
                    lidSlopeL = 0.04f,
                    lidSlopeR = 0.04f
                )
                PhiMood.CURIOUS -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 1.0f,
                    eyeOpenR = 0.94f,
                    gazeX = 1.2f,
                    gazeY = -0.4f,
                    browAngleL = -3f,
                    browAngleR = 5f,
                    browLiftL = 2.2f,
                    browLiftR = 6.2f,
                    smirkSkew = 0.22f,
                    pupilScale = 1.25f,
                    eyeArc = 0f,
                    smile = 0.25f,
                    lidSlopeL = -0.06f,
                    lidSlopeR = -0.10f
                )
                PhiMood.SUCCESS, PhiMood.SPARK -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 0.25f,
                    eyeOpenR = 0.25f,
                    gazeX = 0f,
                    gazeY = 0f,
                    browAngleL = 0f,
                    browAngleR = 0f,
                    browLiftL = 3.5f,
                    browLiftR = 3.5f,
                    smirkSkew = 0f,
                    pupilScale = 1.0f,
                    eyeArc = 1.0f,
                    smile = 1.0f,
                    lidSlopeL = 0f,
                    lidSlopeR = 0f
                )
                PhiMood.ERROR -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 0.92f,
                    eyeOpenR = 0.48f,
                    gazeX = -1.75f,
                    gazeY = -0.25f,
                    browAngleL = -10f,
                    browAngleR = 14f,
                    browLiftL = 2.8f,
                    browLiftR = -2.4f,
                    smirkSkew = -0.52f,
                    pupilScale = 1.08f,
                    eyeArc = 0f,
                    smile = -0.8f,
                    lidSlopeL = -0.18f,
                    lidSlopeR = 0.25f
                )
                PhiMood.GUARD -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 0.80f,
                    eyeOpenR = 0.80f,
                    gazeX = 0f,
                    gazeY = -0.2f,
                    browAngleL = -10f,
                    browAngleR = -10f,
                    browLiftL = -2.5f,
                    browLiftR = -2.5f,
                    smirkSkew = 0f,
                    pupilScale = 0.98f,
                    eyeArc = 0f,
                    smile = 0f,
                    lidSlopeL = 0.08f,
                    lidSlopeR = 0.08f
                )
                PhiMood.IDLE -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 0.74f,
                    eyeOpenR = 0.74f,
                    gazeX = 0f,
                    gazeY = 0f,
                    browAngleL = 0f,
                    browAngleR = 0f,
                    browLiftL = 0.5f,
                    browLiftR = 0.5f,
                    smirkSkew = 0f,
                    pupilScale = 0.95f,
                    eyeArc = 0f,
                    smile = 0.18f,
                    lidSlopeL = 0f,
                    lidSlopeR = 0f
                )
                PhiMood.SLEEP -> PhiFacialPose(
                    expressionState = expr,
                    eyeOpenL = 0.04f,
                    eyeOpenR = 0.04f,
                    gazeX = 0f,
                    gazeY = 0f,
                    browAngleL = 0f,
                    browAngleR = 0f,
                    browLiftL = 0f,
                    browLiftR = 0f,
                    smirkSkew = 0f,
                    pupilScale = 0.8f,
                    eyeArc = 0f,
                    smile = 0.2f,
                    lidSlopeL = 0f,
                    lidSlopeR = 0f
                )
            }
        }
    }
}

/**
 * Resolves `(pillAccentArgb, pillTextArgb)` for [PhiStatusPill] so status pills harmonize with
 * Architectural Light + Dark surfaces and meet WCAG AA (`>= 4.5:1`) contrast without amber/orange chrome.
 */
fun resolvePhiStatusPillColors(mood: PhiMood, isDark: Boolean): Pair<Long, Long> = when (mood) {
    PhiMood.GREETING, PhiMood.SUCCESS, PhiMood.SPARK, PhiMood.GUARD ->
        if (isDark) {
            PhiPalette.EMERALD_DARK_ARGB to PhiPalette.EMERALD_DARK_ARGB
        } else {
            PhiPalette.EMERALD_LIGHT_ARGB to PhiPalette.EMERALD_TEXT_LIGHT_ARGB
        }
    PhiMood.ERROR ->
        if (isDark) {
            PhiPalette.ROSE_DARK_ARGB to PhiPalette.ROSE_DARK_ARGB
        } else {
            PhiPalette.ROSE_LIGHT_ARGB to PhiPalette.ROSE_TEXT_LIGHT_ARGB
        }
    PhiMood.IDLE, PhiMood.SLEEP ->
        if (isDark) {
            PhiPalette.SLATE_DARK_ARGB to PhiPalette.SLATE_DARK_ARGB
        } else {
            PhiPalette.SLATE_BASE_ARGB to PhiPalette.SLATE_LIGHT_ARGB
        }
    PhiMood.THINKING, PhiMood.WORKING, PhiMood.CURIOUS, PhiMood.EVOLVE, PhiMood.FLOW ->
        if (isDark) {
            PhiPalette.COBALT_DARK_ARGB to PhiPalette.COBALT_DARK_ARGB
        } else {
            PhiPalette.COBALT_LIGHT_ARGB to PhiPalette.COBALT_LIGHT_ARGB
        }
}

/**
 * Preston Blair / Disney 10-viseme mouth shapes matching `VISEMES` & `MOUTH_POSES` in `phi_rig.js`.
 */
enum class PhiViseme(
    val wireId: String,
    val halfWidth: Float,
    val cornerY: Float,
    val topY: Float,
    val bottomY: Float,
    val roundness: Float,
    val teethAlpha: Float,
    val tongueAlpha: Float,
    val tongueY: Float,
    val tongueWidth: Float
) {
    REST("rest", 8f, 103f, 103f, 103f, 0.65f, 0f, 0f, 103f, 4f),
    MBP("mbp", 9f, 103f, 103f, 103f, 0.85f, 0f, 0f, 103f, 4f),
    FV("fv", 9f, 103f, 102f, 105f, 0.85f, 1f, 0f, 104f, 4f),
    L_TH("l_th", 9f, 103f, 101f, 109f, 0.70f, 0.7f, 1f, 104f, 3f),
    WQ("wq", 4f, 103f, 101f, 106f, 0.85f, 0f, 0f, 104f, 3f),
    AI("ai", 10f, 103f, 100f, 113f, 0.60f, 0.8f, 0.9f, 110f, 6f),
    E("e", 12f, 103f, 102f, 107f, 0.85f, 1f, 0.3f, 106f, 6f),
    O("o", 6f, 103f, 98f, 110f, 0.55f, 0.3f, 0.7f, 107f, 4f),
    U("u", 4f, 103f, 100f, 107f, 0.55f, 0f, 0f, 105f, 3f),
    ETC("etc", 9f, 103f, 102f, 106f, 0.70f, 0.9f, 0f, 105f, 4f)
}

/** Timed viseme frame emitted by [PhiVisemeMapper] for live TTS lip-sync. */
data class PhiVisemeFrame(
    val phoneme: String,
    val viseme: PhiViseme,
    val durationMs: Long
)

/**
 * Offline English phonetic & Preston Blair 10-viseme mapper ported from `src/evolve/web/phi/phi_viseme.js`.
 */
object PhiVisemeMapper {
    private val commonLexicon: Map<String, List<PhiVisemeFrame>> = mapOf(
        "selfware" to listOf(
            PhiVisemeFrame("s", PhiViseme.ETC, 60L),
            PhiVisemeFrame("eh", PhiViseme.E, 90L),
            PhiVisemeFrame("l", PhiViseme.L_TH, 60L),
            PhiVisemeFrame("f", PhiViseme.FV, 60L),
            PhiVisemeFrame("w", PhiViseme.WQ, 60L),
            PhiVisemeFrame("eh", PhiViseme.E, 90L),
            PhiVisemeFrame("r", PhiViseme.ETC, 60L)
        ),
        "phi" to listOf(
            PhiVisemeFrame("f", PhiViseme.FV, 80L),
            PhiVisemeFrame("ay", PhiViseme.AI, 160L)
        ),
        "security" to listOf(
            PhiVisemeFrame("s", PhiViseme.ETC, 60L),
            PhiVisemeFrame("ih", PhiViseme.E, 60L),
            PhiVisemeFrame("k", PhiViseme.ETC, 50L),
            PhiVisemeFrame("y", PhiViseme.E, 50L),
            PhiVisemeFrame("uh", PhiViseme.U, 70L),
            PhiVisemeFrame("r", PhiViseme.ETC, 50L),
            PhiVisemeFrame("ih", PhiViseme.E, 60L),
            PhiVisemeFrame("t", PhiViseme.ETC, 50L),
            PhiVisemeFrame("iy", PhiViseme.E, 90L)
        ),
        "container" to listOf(
            PhiVisemeFrame("k", PhiViseme.ETC, 50L),
            PhiVisemeFrame("ah", PhiViseme.AI, 70L),
            PhiVisemeFrame("n", PhiViseme.ETC, 50L),
            PhiVisemeFrame("t", PhiViseme.ETC, 50L),
            PhiVisemeFrame("ey", PhiViseme.E, 90L),
            PhiVisemeFrame("n", PhiViseme.ETC, 50L),
            PhiVisemeFrame("er", PhiViseme.ETC, 70L)
        ),
        "docker" to listOf(
            PhiVisemeFrame("d", PhiViseme.ETC, 60L),
            PhiVisemeFrame("aa", PhiViseme.AI, 90L),
            PhiVisemeFrame("k", PhiViseme.ETC, 60L),
            PhiVisemeFrame("er", PhiViseme.ETC, 80L)
        ),
        "sandbox" to listOf(
            PhiVisemeFrame("s", PhiViseme.ETC, 60L),
            PhiVisemeFrame("ae", PhiViseme.AI, 90L),
            PhiVisemeFrame("n", PhiViseme.ETC, 50L),
            PhiVisemeFrame("d", PhiViseme.ETC, 50L),
            PhiVisemeFrame("b", PhiViseme.MBP, 60L),
            PhiVisemeFrame("aa", PhiViseme.AI, 90L),
            PhiVisemeFrame("k", PhiViseme.ETC, 50L),
            PhiVisemeFrame("s", PhiViseme.ETC, 60L)
        ),
        "code" to listOf(
            PhiVisemeFrame("k", PhiViseme.ETC, 60L),
            PhiVisemeFrame("ow", PhiViseme.O, 120L),
            PhiVisemeFrame("d", PhiViseme.ETC, 60L)
        ),
        "fox" to listOf(
            PhiVisemeFrame("f", PhiViseme.FV, 80L),
            PhiVisemeFrame("aa", PhiViseme.AI, 110L),
            PhiVisemeFrame("k", PhiViseme.ETC, 50L),
            PhiVisemeFrame("s", PhiViseme.ETC, 70L)
        )
    )

    private val camelBoundaryRegex = Regex("([a-z])([A-Z])")
    private val splitPartRegex = Regex("[_\\s-]+")
    private val nonAlphaRegex = Regex("[^a-z]")
    private val whitespaceTokenRegex = Regex("\\S+")

    /** Maps a single Latin character directly to its Preston Blair viseme. */
    fun mapCharToViseme(ch: Char): PhiViseme = when (ch.lowercaseChar()) {
        'b', 'm', 'p' -> PhiViseme.MBP
        'f', 'v' -> PhiViseme.FV
        'l' -> PhiViseme.L_TH
        'w', 'q' -> PhiViseme.WQ
        'a' -> PhiViseme.AI
        'e', 'i', 'y' -> PhiViseme.E
        'o' -> PhiViseme.O
        'u' -> PhiViseme.U
        in 'a'..'z' -> PhiViseme.ETC
        else -> PhiViseme.REST
    }

    /** Maps a single spoken word into timed Preston Blair viseme frames. */
    fun mapWordToVisemes(word: String, targetDurationMs: Long = 250L): List<PhiVisemeFrame> {
        val safeTarget = targetDurationMs.coerceAtLeast(40L)
        val parts = camelBoundaryRegex.replace(word, "$1 $2")
            .split(splitPartRegex)
            .filter { it.isNotBlank() }
        if (parts.size > 1) {
            val sliceDuration = (safeTarget / parts.size).coerceAtLeast(40L)
            return parts.flatMap { part -> mapWordToVisemes(part, sliceDuration) }
        }

        val cleanWord = nonAlphaRegex.replace(word.lowercase(), "")
        if (cleanWord.isEmpty()) {
            return listOf(PhiVisemeFrame("sil", PhiViseme.REST, safeTarget))
        }

        commonLexicon[cleanWord]?.let { entries ->
            return scaleFrames(entries, safeTarget)
        }

        val raw = mutableListOf<PhiVisemeFrame>()
        var i = 0
        while (i < cleanWord.length) {
            val c = cleanWord[i]
            val next = if (i + 1 < cleanWord.length) cleanWord[i + 1] else '\u0000'
            val pair = if (next != '\u0000') "$c$next" else ""

            val digraphFrame = when (pair) {
                "th" -> PhiVisemeFrame("th", PhiViseme.L_TH, 65L)
                "sh", "ch" -> PhiVisemeFrame(pair, PhiViseme.ETC, 60L)
                "ph" -> PhiVisemeFrame("f", PhiViseme.FV, 65L)
                "wh" -> PhiVisemeFrame("w", PhiViseme.WQ, 65L)
                "ee", "ea" -> PhiVisemeFrame("iy", PhiViseme.E, 90L)
                "oo" -> PhiVisemeFrame("uw", PhiViseme.U, 90L)
                "ou", "ow" -> PhiVisemeFrame("aw", PhiViseme.AI, 90L)
                "ai", "ay" -> PhiVisemeFrame("ey", PhiViseme.AI, 90L)
                else -> null
            }

            if (digraphFrame != null) {
                raw.add(digraphFrame)
                i += 2
                continue
            }

            val singleFrame = when (c) {
                'b', 'm', 'p' -> PhiVisemeFrame(c.toString(), PhiViseme.MBP, 55L)
                'f', 'v' -> PhiVisemeFrame(c.toString(), PhiViseme.FV, 60L)
                'l' -> PhiVisemeFrame("l", PhiViseme.L_TH, 60L)
                'w', 'q' -> PhiVisemeFrame(c.toString(), PhiViseme.WQ, 60L)
                'a' -> PhiVisemeFrame("ae", PhiViseme.AI, 85L)
                'e' -> PhiVisemeFrame("eh", PhiViseme.E, 80L)
                'i' -> PhiVisemeFrame("ih", PhiViseme.E, 80L)
                'o' -> PhiVisemeFrame("ow", PhiViseme.O, 85L)
                'u' -> PhiVisemeFrame("uh", PhiViseme.U, 80L)
                else -> PhiVisemeFrame(c.toString(), PhiViseme.ETC, 50L)
            }
            raw.add(singleFrame)
            i++
        }

        return scaleFrames(raw, safeTarget)
    }

    /** Maps a full sentence into timed Preston Blair viseme frames with inter-word rests. */
    fun mapTextToVisemes(text: String, wordsPerMinute: Int = 155): List<PhiVisemeFrame> {
        val tokens = whitespaceTokenRegex.findAll(text).map { it.value }.toList()
        if (tokens.isEmpty()) return emptyList()
        val wordMs = 60_000.0 / wordsPerMinute.coerceIn(60, 320)
        val spokenMs = (wordMs * 0.85).roundToLong().coerceAtLeast(60L)
        val pauseMs = (wordMs * 0.15).roundToLong().coerceAtLeast(25L)
        return tokens.flatMap { word ->
            mapWordToVisemes(word, spokenMs) + PhiVisemeFrame("sil", PhiViseme.REST, pauseMs)
        }
    }

    private fun scaleFrames(frames: List<PhiVisemeFrame>, targetDurationMs: Long): List<PhiVisemeFrame> {
        val totalRaw = frames.sumOf { it.durationMs }.coerceAtLeast(1L)
        val factor = targetDurationMs.toDouble() / totalRaw.toDouble()
        return frames.map { frame ->
            frame.copy(durationMs = (frame.durationMs * factor).roundToLong().coerceAtLeast(20L))
        }
    }
}

/**
 * Single point sample along Phi's golden-spiral tail, matching `tail(u, curl)` in `phi_fox.js`.
 */
data class PhiTailSample(
    val x: Double,
    val y: Double,
    val nx: Double,
    val ny: Double,
    val width: Double,
    val radius: Double,
    val theta: Double
)

/**
 * Exact parametric geometry of Phi the Fox ported verbatim from `src/evolve/web/phi/phi_fox.js`:
 * - Seated superellipse body: `|x/a|^n + |(y - 0.55)/b|^n = 1`
 * - Tapered oval head with two exactly mirrored Gaussian ear peaks (`t -> PI - t` negates `x`, preserves `y`)
 * - Inward golden-spiral tail decaying in radius by `PHI` every quarter turn, hinged at `(0.22, 0.58)`
 */
object PhiParametricGeometry {
    val PHI: Double = (1.0 + sqrt(5.0)) / 2.0

    const val ORIGIN_X: Double = 100.0
    const val ORIGIN_Y: Double = 110.0
    const val SCALE: Double = 76.0

    const val EARS_MIN: Double = 0.62
    const val EARS_MAX: Double = 1.04
    const val EARS_REST: Double = 0.82

    const val CURL_MIN: Double = 0.78
    const val CURL_MAX: Double = 1.18
    const val CURL_REST: Double = 1.0

    const val SOFTNESS_MIN: Double = 2.0
    const val SOFTNESS_MAX: Double = 3.2
    const val SOFTNESS_REST: Double = 2.4

    val TAIL_PIVOT_MASCOT: Pair<Double, Double> = 0.22 to 0.58
    val TAIL_PIVOT: Pair<Double, Double> = toScreen(0.22, 0.58)
    val EYE_LEFT: Pair<Double, Double> = toScreen(-0.22, -0.435)
    val EYE_RIGHT: Pair<Double, Double> = toScreen(0.22, -0.435)
    val MOUTH_CENTRE: Pair<Double, Double> = toScreen(0.0, 0.028)
    val NECK: Pair<Double, Double> = toScreen(0.0, 0.09)

    fun toScreen(x: Double, y: Double): Pair<Double, Double> =
        (ORIGIN_X + x * SCALE) to (ORIGIN_Y + y * SCALE)

    private fun signedPower(x: Double, p: Double): Double = sign(x) * abs(x).pow(p)

    /** 1. Superellipse seated body in mascot units. */
    fun bodyPoint(t: Double, softness: Double = SOFTNESS_REST): Pair<Double, Double> {
        val x = 0.455 * signedPower(cos(t), 2.0 / softness)
        val y = 0.55 + 0.52 * signedPower(sin(t), 2.0 / softness)
        return x to y
    }

    /** 2. Tapered oval head with two mirrored Gaussian ear peaks in mascot units. */
    fun headPoint(t: Double, ears: Double = EARS_REST): Pair<Double, Double> {
        val c = cos(t)
        val s = sin(t)
        val peaks = exp(-((c - 0.68).pow(2)) / 0.025) + exp(-((c + 0.68).pow(2)) / 0.025)
        val x = 0.66 * c * (1.0 + 0.32 * s)
        val y = -0.40 - 0.52 * s - ears * max(s, 0.0) * peaks
        return x to y
    }

    /** 3. Inward golden-spiral tail sample whose centreline radius falls by [PHI] every quarter turn. */
    fun tailSample(u: Double, curl: Double = CURL_REST): PhiTailSample {
        val omega = 5.2 * curl
        val theta = 2.1 - omega * u
        val radius = 0.98 * PHI.pow(-2.0 * omega * u / PI)
        val growth = 2.0 * omega * ln(PHI) / PI
        val x = 0.75 + radius * cos(theta)
        val y = 0.13 + radius * sin(theta)
        val dx = radius * (-growth * cos(theta) + omega * sin(theta))
        val dy = radius * (-growth * sin(theta) - omega * cos(theta))
        val length = hypot(dx, dy).let { if (it == 0.0) 1.0 else it }
        val sinTerm = max(0.0, sin(PI * u))
        val width = 0.018 + 0.205 * sinTerm.pow(0.7)
        return PhiTailSample(
            x = x,
            y = y,
            nx = -dy / length,
            ny = dx / length,
            width = width,
            radius = radius,
            theta = theta
        )
    }

    /** Computes Gaussian ear peak height parameter from mood `earTilt` (`-20..14`), matching `phi_rig.js`. */
    fun earAlertnessFromTilt(earTilt: Float): Double =
        EARS_MIN + ((earTilt.coerceIn(-20f, 14f) + 20f) / 34f) * (EARS_MAX - EARS_MIN)

    /** Anchor Y of the inner-ear patch so it tracks the Gaussian ear peak as `ears` animates. */
    fun innerEarPeakY(ears: Double = EARS_REST): Double = headPoint(acos(0.68), ears).second

    const val FULL_BODY_STEPS: Int = 110
    const val FULL_TAIL_STEPS: Int = 90
    const val FULL_TAIL_TIP_STEPS: Int = 42
    const val FULL_HEAD_STEPS: Int = 150

    const val CALM_BODY_STEPS: Int = 44
    const val CALM_TAIL_STEPS: Int = 36
    const val CALM_TAIL_TIP_STEPS: Int = 18
    const val CALM_HEAD_STEPS: Int = 56

    fun bodySteps(calmMode: Boolean): Int = if (calmMode) CALM_BODY_STEPS else FULL_BODY_STEPS

    fun tailSteps(calmMode: Boolean): Int = if (calmMode) CALM_TAIL_STEPS else FULL_TAIL_STEPS

    fun tailTipSteps(calmMode: Boolean): Int = if (calmMode) CALM_TAIL_TIP_STEPS else FULL_TAIL_TIP_STEPS

    fun headSteps(calmMode: Boolean): Int = if (calmMode) CALM_HEAD_STEPS else FULL_HEAD_STEPS

    /** Quantizes `ears` to 2 decimal places (`0.01` increments) for cached head-path keys. */
    fun quantizeEarsParam(ears: Double): Int =
        if (ears.isFinite()) (ears * 100.0).roundToInt() else (EARS_REST * 100.0).roundToInt()

    fun sampleBody(softness: Double = SOFTNESS_REST, steps: Int = 120): List<Pair<Double, Double>> =
        List(steps + 1) { i -> bodyPoint((2.0 * PI * i) / steps, softness) }

    fun sampleBodyForLod(calmMode: Boolean, softness: Double = SOFTNESS_REST): List<Pair<Double, Double>> =
        sampleBody(softness = softness, steps = bodySteps(calmMode))

    fun sampleHead(ears: Double = EARS_REST, steps: Int = 200): List<Pair<Double, Double>> =
        List(steps + 1) { i -> headPoint((2.0 * PI * i) / steps, ears) }

    fun sampleHeadForLod(calmMode: Boolean, ears: Double = EARS_REST): List<Pair<Double, Double>> =
        sampleHead(ears = ears, steps = headSteps(calmMode))

    fun sampleTailRibbon(
        curl: Double = CURL_REST,
        start: Double = 0.0,
        end: Double = 1.0,
        steps: Int = 100
    ): List<Pair<Double, Double>> {
        val samples = List(steps + 1) { i ->
            val u = start + (end - start) * i / steps
            tailSample(u, curl)
        }
        val outer = samples.map { p -> (p.x + p.nx * p.width) to (p.y + p.ny * p.width) }
        val inner = samples.asReversed().map { p -> (p.x - p.nx * p.width) to (p.y - p.ny * p.width) }
        return outer + inner
    }

    fun sampleTailRibbonForLod(calmMode: Boolean, curl: Double = CURL_REST): List<Pair<Double, Double>> =
        sampleTailRibbon(curl = curl, start = 0.0, end = 1.0, steps = tailSteps(calmMode))

    fun sampleTailTipRibbonForLod(calmMode: Boolean, curl: Double = CURL_REST): List<Pair<Double, Double>> =
        sampleTailRibbon(curl = curl, start = 0.70, end = 1.0, steps = tailTipSteps(calmMode))
}

/**
 * Shared read-only path cache for [PhiMascot] so Hero, Compact Orb, and Privacy Ledger instances
 * reuse lazy-built normal/calm LOD superellipse body, golden-spiral tail, static facial paths,
 * and quantized ear-alertness head polygons without first-frame or idle-frame trigonometry spikes.
 */
internal object PhiCachedGeometry {
    private const val MAX_HEAD_CACHE_ENTRIES: Int = 128

    private data class HeadCacheKey(
        val calmMode: Boolean,
        val quantizedEars: Int
    )

    internal data class CachedHeadPaths(
        val headPath: Path,
        val leftInnerEarPath: Path,
        val rightInnerEarPath: Path,
        val leftEarCavityPath: Path,
        val rightEarCavityPath: Path
    )

    private val polygonLock = Any()
    @Volatile
    private var normalBodyPoints: List<Pair<Double, Double>>? = null
    @Volatile
    private var calmBodyPoints: List<Pair<Double, Double>>? = null
    @Volatile
    private var normalTailRibbonPoints: List<Pair<Double, Double>>? = null
    @Volatile
    private var calmTailRibbonPoints: List<Pair<Double, Double>>? = null
    @Volatile
    private var normalTailTipPoints: List<Pair<Double, Double>>? = null
    @Volatile
    private var calmTailTipPoints: List<Pair<Double, Double>>? = null
    private val headPointsCache = object : LinkedHashMap<HeadCacheKey, List<Pair<Double, Double>>>(32, 0.75f, true) {
        override fun removeEldestEntry(
            eldest: MutableMap.MutableEntry<HeadCacheKey, List<Pair<Double, Double>>>?
        ): Boolean = size > MAX_HEAD_CACHE_ENTRIES
    }

    internal fun bodyPoints(calmMode: Boolean): List<Pair<Double, Double>> {
        val existing = if (calmMode) calmBodyPoints else normalBodyPoints
        if (existing != null) return existing
        val computed = PhiParametricGeometry.sampleBodyForLod(calmMode = calmMode)
        synchronized(polygonLock) {
            if (calmMode) {
                calmBodyPoints?.let { return it }
                calmBodyPoints = computed
            } else {
                normalBodyPoints?.let { return it }
                normalBodyPoints = computed
            }
        }
        return computed
    }

    internal fun tailRibbonPoints(calmMode: Boolean): List<Pair<Double, Double>> {
        val existing = if (calmMode) calmTailRibbonPoints else normalTailRibbonPoints
        if (existing != null) return existing
        val computed = PhiParametricGeometry.sampleTailRibbonForLod(calmMode = calmMode)
        synchronized(polygonLock) {
            if (calmMode) {
                calmTailRibbonPoints?.let { return it }
                calmTailRibbonPoints = computed
            } else {
                normalTailRibbonPoints?.let { return it }
                normalTailRibbonPoints = computed
            }
        }
        return computed
    }

    internal fun tailTipPoints(calmMode: Boolean): List<Pair<Double, Double>> {
        val existing = if (calmMode) calmTailTipPoints else normalTailTipPoints
        if (existing != null) return existing
        val computed = PhiParametricGeometry.sampleTailTipRibbonForLod(calmMode = calmMode)
        synchronized(polygonLock) {
            if (calmMode) {
                calmTailTipPoints?.let { return it }
                calmTailTipPoints = computed
            } else {
                normalTailTipPoints?.let { return it }
                normalTailTipPoints = computed
            }
        }
        return computed
    }

    internal fun headPoints(calmMode: Boolean, earsParam: Double): List<Pair<Double, Double>> {
        val quantized = PhiParametricGeometry.quantizeEarsParam(earsParam)
        val key = HeadCacheKey(calmMode = calmMode, quantizedEars = quantized)
        synchronized(polygonLock) {
            headPointsCache[key]?.let { return it }
            val snappedEars = quantized / 100.0
            val computed = PhiParametricGeometry.sampleHeadForLod(calmMode = calmMode, ears = snappedEars)
            headPointsCache[key] = computed
            return computed
        }
    }

    /**
     * Pure-Kotlin pre-warming of trigonometric mascot polygons (body, tail ribbon, tail tip,
     * and default idle/greeting head) suitable for `Dispatchers.Default` and JVM unit tests.
     */
    internal fun prewarmPolygons(calmMode: Boolean): Int {
        bodyPoints(calmMode)
        tailRibbonPoints(calmMode)
        tailTipPoints(calmMode)
        val idleEars = PhiParametricGeometry.earAlertnessFromTilt(PhiMood.IDLE.spec.earTilt)
        headPoints(calmMode = calmMode, earsParam = idleEars)
        return 4
    }

    internal fun isPolygonsPrewarmed(calmMode: Boolean): Boolean {
        val idleKey = HeadCacheKey(
            calmMode = calmMode,
            quantizedEars = PhiParametricGeometry.quantizeEarsParam(
                PhiParametricGeometry.earAlertnessFromTilt(PhiMood.IDLE.spec.earTilt)
            )
        )
        val hasBodyAndTail = if (calmMode) {
            calmBodyPoints != null && calmTailRibbonPoints != null && calmTailTipPoints != null
        } else {
            normalBodyPoints != null && normalTailRibbonPoints != null && normalTailTipPoints != null
        }
        if (!hasBodyAndTail) return false
        return synchronized(polygonLock) { headPointsCache.containsKey(idleKey) }
    }

    /**
     * Pre-warms both pure-Kotlin trigonometric polygons and native Compose [Path] geometry off
     * the main thread (`Dispatchers.Default`) during `MainActivity.onCreate` so Frame 0 draws
     * with zero trigonometry or static path construction on the UI thread.
     */
    internal fun prewarm(calmMode: Boolean): Boolean {
        prewarmPolygons(calmMode)
        return runCatching {
            bodyPath(calmMode)
            tailRibbonPath(calmMode)
            tailTipPath(calmMode)
            chestPath
            muzzlePath
            nosePath
            haunchPath
            toesPath
            headPaths(
                calmMode = calmMode,
                earsParam = PhiParametricGeometry.earAlertnessFromTilt(PhiMood.IDLE.spec.earTilt)
            )
        }.isSuccess
    }

    private val normalBodyPath: Path by lazy {
        Path().apply { writeMascotPolygon(bodyPoints(calmMode = false)) }
    }
    private val calmBodyPath: Path by lazy {
        Path().apply { writeMascotPolygon(bodyPoints(calmMode = true)) }
    }
    private val normalTailRibbonPath: Path by lazy {
        Path().apply { writeMascotPolygon(tailRibbonPoints(calmMode = false)) }
    }
    private val calmTailRibbonPath: Path by lazy {
        Path().apply { writeMascotPolygon(tailRibbonPoints(calmMode = true)) }
    }
    private val normalTailTipPath: Path by lazy {
        Path().apply { writeMascotPolygon(tailTipPoints(calmMode = false)) }
    }
    private val calmTailTipPath: Path by lazy {
        Path().apply { writeMascotPolygon(tailTipPoints(calmMode = true)) }
    }

    val chestPath: Path by lazy { buildChestPath() }
    val muzzlePath: Path by lazy { buildMuzzlePath() }
    val nosePath: Path by lazy { buildNosePath() }
    val haunchPath: Path by lazy { buildHaunchPath() }
    val toesPath: Path by lazy { buildToesPath() }

    private val headCacheLock = Any()
    private val headPathsCache = object : LinkedHashMap<HeadCacheKey, CachedHeadPaths>(32, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<HeadCacheKey, CachedHeadPaths>?): Boolean =
            size > MAX_HEAD_CACHE_ENTRIES
    }

    fun bodyPath(calmMode: Boolean): Path = if (calmMode) calmBodyPath else normalBodyPath

    fun tailRibbonPath(calmMode: Boolean): Path = if (calmMode) calmTailRibbonPath else normalTailRibbonPath

    fun tailTipPath(calmMode: Boolean): Path = if (calmMode) calmTailTipPath else normalTailTipPath

    fun headPaths(calmMode: Boolean, earsParam: Double): CachedHeadPaths {
        val quantized = PhiParametricGeometry.quantizeEarsParam(earsParam)
        val key = HeadCacheKey(calmMode = calmMode, quantizedEars = quantized)
        synchronized(headCacheLock) {
            headPathsCache[key]?.let { return it }
            val snappedEars = quantized / 100.0
            val earPeakY = PhiParametricGeometry.innerEarPeakY(snappedEars)
            val points = headPoints(calmMode = calmMode, earsParam = snappedEars)
            val built = CachedHeadPaths(
                headPath = Path().apply { writeMascotPolygon(points) },
                leftInnerEarPath = Path().also { populateInnerEarPath(it, earPeakY, mirrorX = true) },
                rightInnerEarPath = Path().also { populateInnerEarPath(it, earPeakY, mirrorX = false) },
                leftEarCavityPath = Path().also { populateInnerEarCavityPath(it, earPeakY, mirrorX = true) },
                rightEarCavityPath = Path().also { populateInnerEarCavityPath(it, earPeakY, mirrorX = false) }
            )
            headPathsCache[key] = built
            return built
        }
    }
}

/** Display size presets for [PhiMascot]. */
enum class PhiMascotSize(val defaultDp: Int) {
    HERO(156),
    COMPACT(56)
}

/**
 * Compact mood status pill displaying Phi's live state (e.g. `"Phi · Listening"`, `"Phi · Reworking"`).
 * Adapts cleanly across Architectural Light (`Crisp Paper`) and Dark (`Studio Carbon`) surfaces.
 */
@Composable
fun PhiStatusPill(
    mood: PhiMood,
    modifier: Modifier = Modifier,
    customStatus: String? = null
) {
    val isDark = LocalSelfwarePalette.current.isDark
    val (accentArgb, textArgb) = resolvePhiStatusPillColors(mood, isDark)
    val accent = Color(accentArgb)
    val textColor = Color(textArgb)
    val text = customStatus?.takeIf { it.isNotBlank() } ?: mood.spec.statusText
    val bgAlpha = if (isDark) 0.14f else 0.08f
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        modifier = modifier
            .background(accent.copy(alpha = bgAlpha), RoundedCornerShape(12.dp))
            .border(BorderStroke(1.dp, accent.copy(alpha = 0.45f)), RoundedCornerShape(12.dp))
            .padding(horizontal = 10.dp, vertical = 4.dp)
    ) {
        Box(
            modifier = Modifier
                .size(7.dp)
                .clip(CircleShape)
                .background(accent)
        )
        Text(
            text = text,
            color = textColor,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.SemiBold,
            fontSize = 10.sp,
            maxLines = 1,
            softWrap = false
        )
    }
}

/**
 * Deterministic animation policy helpers governing Liquid-Substrate widget materialization,
 * 16-band neural halo rendering, thermal throttling, and Reduce Motion accessibility.
 * Pure Kotlin (no Compose runtime calls) so JVM unit tests verify exact bounds directly.
 */
object LiquidSubstrateMotion {
    const val MAX_STAGGER_DELAY_MS: Int = 280
    const val STAGGER_STEP_MS: Int = 45
    const val VAULT_SEAL_SHIMMER_DURATION_MS: Int = 550
    const val HALO_BAND_COUNT: Int = 16

    /** Returns `true` when thermal pressure is SERIOUS or CRITICAL and animations should throttle. */
    fun isThermalThrottled(level: MobileThermalLevel): Boolean =
        level == MobileThermalLevel.SERIOUS || level == MobileThermalLevel.CRITICAL

    /** Computes capped entrance stagger delay in milliseconds (`0..280 ms`). */
    fun staggerDelayMs(
        index: Int,
        reduceMotion: Boolean,
        thermalThrottled: Boolean = false
    ): Int {
        if (reduceMotion || thermalThrottled) return 0
        val safeIdx = index.coerceAtLeast(0)
        return min(MAX_STAGGER_DELAY_MS, safeIdx * STAGGER_STEP_MS)
    }

    /** Initial vertical offset in dp (`10f`, or `0f` when Reduce Motion or thermal throttling is active). */
    fun entranceOffsetYDp(reduceMotion: Boolean, thermalThrottled: Boolean = false): Float =
        if (reduceMotion || thermalThrottled) 0f else 10f

    /** Initial entrance scale (`0.95f`, or `1f` when Reduce Motion or thermal throttling is active). */
    fun entranceInitialScale(reduceMotion: Boolean, thermalThrottled: Boolean = false): Float =
        if (reduceMotion || thermalThrottled) 1f else 0.95f

    /** Returns `false` when Reduce Motion or thermal throttling disables animated particles & halos. */
    fun particlesEnabled(reduceMotion: Boolean, thermalThrottled: Boolean): Boolean =
        !(reduceMotion || thermalThrottled)

    /**
     * Returns `true` when calm / low-overdraw mode should bypass multi-pass radial-gradient shaders,
     * elevation shadows, and idle `animateFloatAsState` state machines on entry GPUs.
     */
    fun useLowOverdrawShaders(reduceMotion: Boolean, thermalThrottled: Boolean): Boolean =
        reduceMotion || thermalThrottled

    /** Normalizes incoming spectrum bands to exactly 16 clamped `0f..1f` values (all zeros in calm mode). */
    fun normalizedHaloBands(
        audioBands: List<Float>,
        audioLevel: Float = 0f,
        isListening: Boolean,
        reduceMotion: Boolean,
        thermalThrottled: Boolean
    ): List<Float> {
        if (!isListening || !particlesEnabled(reduceMotion, thermalThrottled)) {
            return List(HALO_BAND_COUNT) { 0f }
        }
        val clampedLevel = if (audioLevel.isFinite()) audioLevel.coerceIn(0f, 1f) else 0f
        if (audioBands.isNotEmpty()) {
            return List(HALO_BAND_COUNT) { idx ->
                val raw = audioBands.getOrElse(idx) { 0f }
                if (raw.isFinite()) raw.coerceIn(0f, 1f) else 0f
            }
        }
        return List(HALO_BAND_COUNT) { idx ->
            val contour = 0.55f + 0.45f * sin(idx.toFloat() * 0.785f)
            (clampedLevel * contour).coerceIn(0f, 1f)
        }
    }

    /** Smooth decode breathing glow intensity (`0f..1f`) synced to `streamingTokenCount`. */
    fun decodeGlowIntensity(
        streamingTokenCount: Int,
        isDecoding: Boolean,
        reduceMotion: Boolean,
        thermalThrottled: Boolean
    ): Float {
        if (!isDecoding && streamingTokenCount <= 0) return 0f
        if (!particlesEnabled(reduceMotion, thermalThrottled)) return 0.35f
        val wave = 0.5f + 0.5f * sin(streamingTokenCount.coerceAtLeast(0).toFloat() * 0.55f)
        return (0.32f + 0.48f * wave).coerceIn(0f, 1f)
    }
}

/**
 * Native 120 Hz parametric Jetpack Compose Canvas renderer for Selfware's mascot **Phi the Fox (Φ)**.
 *
 * Renders multi-stop architectural copper/cream fur shading, almond sclera/iris/pupil/dual-catchlight
 * eyes with curved upper-lash eyelids, nuanced 6-state facial expression geometry, Light/Dark surface
 * rim separation, Hero vs Compact Orb (`~48–56dp`) Level-of-Detail framing, Preston Blair 10-viseme
 * mouth articulation, and Cool Steel-Cobalt / Emerald / Slate / Muted Rose halos and accessories.
 */
@Composable
fun PhiMascot(
    mood: PhiMood,
    modifier: Modifier = Modifier,
    viseme: PhiViseme = PhiViseme.REST,
    size: PhiMascotSize = PhiMascotSize.HERO,
    isListening: Boolean = false,
    audioLevel: Float = 0f,
    audioBands: List<Float> = emptyList(),
    streamingTokenCount: Int = 0,
    reduceMotion: Boolean = false,
    thermalThrottled: Boolean = false,
    onClick: (() -> Unit)? = null
) {
    val calmMode = reduceMotion || thermalThrottled
    val isDarkSurface = LocalSelfwarePalette.current.isDark
    val spec = mood.spec
    val targetPose = remember(mood, isListening) { PhiFacialPose.forMood(mood, isListening) }
    val (pillAccentArgb, _) = remember(mood, isDarkSurface) {
        resolvePhiStatusPillColors(mood, isDarkSurface)
    }
    val accentColor = remember(pillAccentArgb, isListening, isDarkSurface) {
        if (isListening) {
            Color(if (isDarkSurface) PhiPalette.EMERALD_DARK_ARGB else PhiPalette.EMERALD_ALT_ARGB)
        } else {
            Color(pillAccentArgb)
        }
    }
    val clampedAudio = if (audioLevel.isFinite()) audioLevel.coerceIn(0f, 1f) else 0f

    val targetEarTilt = if (isListening) {
        (max(spec.earTilt, 4f) + clampedAudio * 8.5f).coerceIn(-20f, 14f)
    } else {
        (spec.earTilt + clampedAudio * 4f).coerceIn(-20f, 14f)
    }
    val targetTailEnergy = if (isListening) max(spec.tailEnergy, 1.15f) else spec.tailEnergy
    val targetHaloBands = remember(audioBands, clampedAudio, isListening, reduceMotion, thermalThrottled) {
        LiquidSubstrateMotion.normalizedHaloBands(
            audioBands = audioBands,
            audioLevel = clampedAudio,
            isListening = isListening,
            reduceMotion = reduceMotion,
            thermalThrottled = thermalThrottled
        )
    }
    val isDecoding = mood == PhiMood.EVOLVE || mood == PhiMood.FLOW || streamingTokenCount > 0
    val targetDecodeGlow = LiquidSubstrateMotion.decodeGlowIntensity(
        streamingTokenCount = streamingTokenCount,
        isDecoding = isDecoding,
        reduceMotion = reduceMotion,
        thermalThrottled = thermalThrottled
    )

    // In calmMode, bypass all 41 animateFloatAsState state machines + 5 infinite oscillators so
    // frame-0 composition on entry SoCs allocates zero idle Animatables, Channels, or LaunchedEffects.
    val animBrowAngleL: Float
    val animBrowAngleR: Float
    val animBrowLiftL: Float
    val animBrowLiftR: Float
    val animEyeOpenL: Float
    val animEyeOpenR: Float
    val animGazeX: Float
    val animGazeY: Float
    val animEyeArc: Float
    val animPupilScale: Float
    val animLidSlopeL: Float
    val animLidSlopeR: Float
    val animEarTilt: Float
    val animSmile: Float
    val animSmirkSkew: Float
    val animTailEnergy: Float
    val animHaloBands: List<Float>
    val animDecodeGlow: Float
    val animMouthHalfW: Float
    val animMouthTopY: Float
    val animMouthBottomY: Float
    val animMouthRound: Float
    val animTeethAlpha: Float
    val animTongueAlpha: Float
    val animTongueY: Float
    val animTongueWidth: Float
    val breathPhase: Float
    val tailCycle: Float
    val blinkClock: Float
    val pulse: Float
    val orbitAngle: Float
    if (calmMode) {
        animBrowAngleL = targetPose.browAngleL
        animBrowAngleR = targetPose.browAngleR
        animBrowLiftL = targetPose.browLiftL
        animBrowLiftR = targetPose.browLiftR
        animEyeOpenL = targetPose.eyeOpenL
        animEyeOpenR = targetPose.eyeOpenR
        animGazeX = targetPose.gazeX
        animGazeY = targetPose.gazeY
        animEyeArc = targetPose.eyeArc
        animPupilScale = targetPose.pupilScale
        animLidSlopeL = targetPose.lidSlopeL
        animLidSlopeR = targetPose.lidSlopeR
        animEarTilt = targetEarTilt
        animSmile = targetPose.smile
        animSmirkSkew = targetPose.smirkSkew
        animTailEnergy = targetTailEnergy
        animHaloBands = targetHaloBands
        animDecodeGlow = targetDecodeGlow
        animMouthHalfW = viseme.halfWidth
        animMouthTopY = viseme.topY
        animMouthBottomY = viseme.bottomY
        animMouthRound = viseme.roundness
        animTeethAlpha = viseme.teethAlpha
        animTongueAlpha = viseme.tongueAlpha
        animTongueY = viseme.tongueY
        animTongueWidth = viseme.tongueWidth
        breathPhase = 0f
        tailCycle = 0f
        blinkClock = 0f
        pulse = 0f
        orbitAngle = 0f
    } else {
        // Smooth expression interpolation across mood & 6-state facial pose transitions.
        val rawBrowAngleL by animateFloatAsState(
            targetValue = targetPose.browAngleL,
            animationSpec = tween(durationMillis = 260, easing = FastOutSlowInEasing),
            label = "phi_brow_angle_l"
        )
        val rawBrowAngleR by animateFloatAsState(
            targetValue = targetPose.browAngleR,
            animationSpec = tween(durationMillis = 260, easing = FastOutSlowInEasing),
            label = "phi_brow_angle_r"
        )
        val rawBrowLiftL by animateFloatAsState(
            targetValue = targetPose.browLiftL,
            animationSpec = tween(durationMillis = 260, easing = FastOutSlowInEasing),
            label = "phi_brow_lift_l"
        )
        val rawBrowLiftR by animateFloatAsState(
            targetValue = targetPose.browLiftR,
            animationSpec = tween(durationMillis = 260, easing = FastOutSlowInEasing),
            label = "phi_brow_lift_r"
        )
        val rawEyeOpenL by animateFloatAsState(
            targetValue = targetPose.eyeOpenL,
            animationSpec = tween(durationMillis = 220, easing = FastOutSlowInEasing),
            label = "phi_eye_open_l"
        )
        val rawEyeOpenR by animateFloatAsState(
            targetValue = targetPose.eyeOpenR,
            animationSpec = tween(durationMillis = 220, easing = FastOutSlowInEasing),
            label = "phi_eye_open_r"
        )
        val rawGazeX by animateFloatAsState(
            targetValue = targetPose.gazeX,
            animationSpec = tween(durationMillis = 240, easing = FastOutSlowInEasing),
            label = "phi_gaze_x"
        )
        val rawGazeY by animateFloatAsState(
            targetValue = targetPose.gazeY,
            animationSpec = tween(durationMillis = 240, easing = FastOutSlowInEasing),
            label = "phi_gaze_y"
        )
        val rawEyeArc by animateFloatAsState(
            targetValue = targetPose.eyeArc,
            animationSpec = tween(durationMillis = 220, easing = FastOutSlowInEasing),
            label = "phi_eye_arc"
        )
        val rawPupilScale by animateFloatAsState(
            targetValue = targetPose.pupilScale,
            animationSpec = tween(durationMillis = 240, easing = FastOutSlowInEasing),
            label = "phi_pupil_scale"
        )
        val rawLidSlopeL by animateFloatAsState(
            targetValue = targetPose.lidSlopeL,
            animationSpec = tween(durationMillis = 220, easing = FastOutSlowInEasing),
            label = "phi_lid_slope_l"
        )
        val rawLidSlopeR by animateFloatAsState(
            targetValue = targetPose.lidSlopeR,
            animationSpec = tween(durationMillis = 220, easing = FastOutSlowInEasing),
            label = "phi_lid_slope_r"
        )
        val rawEarTilt by animateFloatAsState(
            targetValue = targetEarTilt,
            animationSpec = tween(durationMillis = 180, easing = FastOutSlowInEasing),
            label = "phi_ear_tilt"
        )
        val rawSmile by animateFloatAsState(
            targetValue = targetPose.smile,
            animationSpec = tween(durationMillis = 240, easing = FastOutSlowInEasing),
            label = "phi_smile"
        )
        val rawSmirkSkew by animateFloatAsState(
            targetValue = targetPose.smirkSkew,
            animationSpec = tween(durationMillis = 240, easing = FastOutSlowInEasing),
            label = "phi_smirk_skew"
        )
        val rawTailEnergy by animateFloatAsState(
            targetValue = targetTailEnergy,
            animationSpec = tween(durationMillis = 300, easing = FastOutSlowInEasing),
            label = "phi_tail_energy"
        )
        // Spring-interpolated 16-band neural soundwave halo energies.
        val rawHaloBands = List(LiquidSubstrateMotion.HALO_BAND_COUNT) { idx ->
            animateFloatAsState(
                targetValue = targetHaloBands[idx],
                animationSpec = spring(dampingRatio = 0.72f, stiffness = Spring.StiffnessMedium),
                label = "phi_halo_band_$idx"
            ).value
        }
        val rawDecodeGlow by animateFloatAsState(
            targetValue = targetDecodeGlow,
            animationSpec = tween(durationMillis = 220, easing = FastOutSlowInEasing),
            label = "phi_decode_glow"
        )
        // Fast co-articulation smoothing for Preston Blair 10-viseme mouth shapes.
        val rawMouthHalfW by animateFloatAsState(
            targetValue = viseme.halfWidth,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_w"
        )
        val rawMouthTopY by animateFloatAsState(
            targetValue = viseme.topY,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_top"
        )
        val rawMouthBottomY by animateFloatAsState(
            targetValue = viseme.bottomY,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_bottom"
        )
        val rawMouthRound by animateFloatAsState(
            targetValue = viseme.roundness,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_round"
        )
        val rawTeethAlpha by animateFloatAsState(
            targetValue = viseme.teethAlpha,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_teeth"
        )
        val rawTongueAlpha by animateFloatAsState(
            targetValue = viseme.tongueAlpha,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_tongue"
        )
        val rawTongueY by animateFloatAsState(
            targetValue = viseme.tongueY,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_tongue_y"
        )
        val rawTongueWidth by animateFloatAsState(
            targetValue = viseme.tongueWidth,
            animationSpec = tween(durationMillis = 60, easing = LinearEasing),
            label = "phi_mouth_tongue_w"
        )
        val infiniteTransition = rememberInfiniteTransition(label = "phi_rig_loop")
        val rawBreathPhase by infiniteTransition.animateFloat(
            initialValue = 0f,
            targetValue = (2.0 * PI).toFloat(),
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 4050, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "phi_breath_phase"
        )
        val rawTailCycle by infiniteTransition.animateFloat(
            initialValue = 0f,
            targetValue = (2.0 * PI).toFloat(),
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 2100, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "phi_tail_cycle"
        )
        val rawBlinkClock by infiniteTransition.animateFloat(
            initialValue = 0f,
            targetValue = 6.4f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 6400, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "phi_blink_clock"
        )
        val rawPulse by infiniteTransition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 1400, easing = FastOutSlowInEasing),
                repeatMode = RepeatMode.Reverse
            ),
            label = "phi_aura_pulse"
        )
        val rawOrbitAngle by infiniteTransition.animateFloat(
            initialValue = 0f,
            targetValue = 360f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 4200, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "phi_routing_orbit"
        )
        animBrowAngleL = rawBrowAngleL
        animBrowAngleR = rawBrowAngleR
        animBrowLiftL = rawBrowLiftL
        animBrowLiftR = rawBrowLiftR
        animEyeOpenL = rawEyeOpenL
        animEyeOpenR = rawEyeOpenR
        animGazeX = rawGazeX
        animGazeY = rawGazeY
        animEyeArc = rawEyeArc
        animPupilScale = rawPupilScale
        animLidSlopeL = rawLidSlopeL
        animLidSlopeR = rawLidSlopeR
        animEarTilt = rawEarTilt
        animSmile = rawSmile
        animSmirkSkew = rawSmirkSkew
        animTailEnergy = rawTailEnergy
        animHaloBands = rawHaloBands
        animDecodeGlow = rawDecodeGlow
        animMouthHalfW = rawMouthHalfW
        animMouthTopY = rawMouthTopY
        animMouthBottomY = rawMouthBottomY
        animMouthRound = rawMouthRound
        animTeethAlpha = rawTeethAlpha
        animTongueAlpha = rawTongueAlpha
        animTongueY = rawTongueY
        animTongueWidth = rawTongueWidth
        breathPhase = rawBreathPhase
        tailCycle = rawTailCycle
        blinkClock = rawBlinkClock
        pulse = rawPulse
        orbitAngle = rawOrbitAngle
    }

    // Shared lazy read-only mascot paths (superellipse body, golden-spiral tail, chest, muzzle, nose, haunch, toes).
    val bodyPath = PhiCachedGeometry.bodyPath(calmMode)
    val tailRibbonPath = PhiCachedGeometry.tailRibbonPath(calmMode)
    val tailTipPath = PhiCachedGeometry.tailTipPath(calmMode)
    val chestPath = PhiCachedGeometry.chestPath
    val muzzlePath = PhiCachedGeometry.muzzlePath
    val nosePath = PhiCachedGeometry.nosePath
    val haunchPath = PhiCachedGeometry.haunchPath
    val toesPath = PhiCachedGeometry.toesPath

    // Reusable mutable paths for dynamic eyes, brows, mouth lip-sync, and accessories.
    val eyeAlmondPath = remember { Path() }
    val eyeLidPath = remember { Path() }
    val eyeLashPath = remember { Path() }
    val mouthCavityPath = remember { Path() }
    val mouthLipPath = remember { Path() }
    val mouthTonguePath = remember { Path() }
    val leftBrowPath = remember { Path() }
    val rightBrowPath = remember { Path() }
    val eyeArcsPath = remember { Path() }
    val accessoryPath = remember { Path() }

    // Architectural copper & cream character fur colors + ink & eye anatomy colors.
    val furHighlight = Color(PhiPalette.FUR_HIGHLIGHT_ARGB)
    val furLight = Color(PhiPalette.FUR_LIGHT_ARGB)
    val furArchitectural = Color(PhiPalette.FUR_ARCHITECTURAL_ARGB)
    val furCopperDeep = Color(PhiPalette.FUR_COPPER_DEEP_ARGB)
    val tailLight = Color(PhiPalette.TAIL_LIGHT_ARGB)
    val tailBase = Color(PhiPalette.TAIL_ARGB)
    val tailDeep = Color(PhiPalette.TAIL_DEEP_ARGB)
    val creamHighlight = Color(PhiPalette.CREAM_HIGHLIGHT_ARGB)
    val cream = Color(PhiPalette.CREAM_ARGB)
    val creamShadow = Color(PhiPalette.CREAM_SHADOW_ARGB)
    val ink = Color(PhiPalette.INK_ARGB)
    val neckShadowColor = Color(PhiPalette.NECK_SHADOW_ARGB)
    val scleraColor = Color(PhiPalette.SCLERA_ARGB)
    val scleraShadowColor = Color(PhiPalette.SCLERA_SHADOW_ARGB)
    val irisOuterColor = Color(PhiPalette.IRIS_OUTER_ARGB)
    val irisInnerColor = Color(PhiPalette.IRIS_INNER_ARGB)
    val pupilColor = Color(PhiPalette.PUPIL_ARGB)
    val noseHighlightColor = Color(PhiPalette.NOSE_HIGHLIGHT_ARGB)
    val mouthCavityColor = Color(PhiPalette.MOUTH_CAVITY_ARGB)
    val mouthTongueColor = Color(PhiPalette.MOUTH_TONGUE_ARGB)

    val furBrush = remember(furHighlight, furLight, furArchitectural, furCopperDeep) {
        Brush.linearGradient(
            colorStops = arrayOf(
                0.0f to furHighlight,
                0.35f to furLight,
                0.74f to furArchitectural,
                1.0f to furCopperDeep
            ),
            start = Offset(40f, 12f),
            end = Offset(172f, 192f)
        )
    }
    val useLowOverdrawShaders = LiquidSubstrateMotion.useLowOverdrawShaders(
        reduceMotion = reduceMotion,
        thermalThrottled = thermalThrottled
    )
    val headCrownBrush = remember(useLowOverdrawShaders, furHighlight, furLight, furArchitectural) {
        if (useLowOverdrawShaders) {
            null
        } else {
            Brush.radialGradient(
                colorStops = arrayOf(
                    0.0f to furHighlight.copy(alpha = 0.72f),
                    0.55f to furLight.copy(alpha = 0.25f),
                    1.0f to furArchitectural.copy(alpha = 0f)
                ),
                center = Offset(94f, 52f),
                radius = 52f
            )
        }
    }
    val groundShadowBrush = remember(useLowOverdrawShaders, isDarkSurface, ink) {
        if (useLowOverdrawShaders) {
            null
        } else {
            Brush.radialGradient(
                colors = listOf(ink.copy(alpha = if (isDarkSurface) 0.34f else 0.14f), Color.Transparent),
                center = Offset(104f, 190f),
                radius = 48f
            )
        }
    }
    val neckShadowBrush = remember(useLowOverdrawShaders, neckShadowColor) {
        if (useLowOverdrawShaders) {
            null
        } else {
            Brush.radialGradient(
                colors = listOf(neckShadowColor.copy(alpha = 0.34f), Color.Transparent),
                center = Offset(100f, 121f),
                radius = 24f
            )
        }
    }
    val noseBrush = remember(useLowOverdrawShaders, ink, pupilColor) {
        if (useLowOverdrawShaders) {
            null
        } else {
            Brush.radialGradient(
                colors = listOf(ink, pupilColor),
                center = Offset(100f, 107.2f),
                radius = 4.5f
            )
        }
    }
    val tailBrush = remember(tailLight, tailBase, tailDeep) {
        Brush.linearGradient(
            colorStops = arrayOf(
                0.0f to tailLight,
                0.55f to tailBase,
                1.0f to tailDeep
            ),
            start = Offset(92f, 65f),
            end = Offset(192f, 188f)
        )
    }
    val creamMuzzleBrush = remember(creamHighlight, cream, creamShadow) {
        Brush.linearGradient(
            colorStops = arrayOf(
                0.0f to creamHighlight,
                0.6f to cream,
                1.0f to creamShadow
            ),
            start = Offset(100f, 76f),
            end = Offset(100f, 122f)
        )
    }
    val creamChestBrush = remember(creamHighlight, cream, creamShadow) {
        Brush.linearGradient(
            colorStops = arrayOf(
                0.0f to creamHighlight,
                0.5f to cream,
                1.0f to creamShadow
            ),
            start = Offset(100f, 115f),
            end = Offset(100f, 180f)
        )
    }
    val surfaceRimColor = remember(isDarkSurface) {
        if (isDarkSurface) {
            Color(PhiPalette.RIM_DARK_SURFACE_ARGB).copy(alpha = 0.22f)
        } else {
            Color(PhiPalette.RIM_LIGHT_SURFACE_ARGB).copy(alpha = 0.30f)
        }
    }

    val accessibilityLabel = if (isListening) {
        "Phi the Fox, ${spec.statusText}, tap to stop listening"
    } else if (onClick != null) {
        "Phi the Fox, ${spec.statusText}, tap to speak"
    } else {
        "Phi the Fox, ${spec.statusText}"
    }

    val interactiveModifier = if (onClick != null) {
        modifier
            .size(size.defaultDp.dp)
            .clip(CircleShape)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = accessibilityLabel }
    } else {
        modifier
            .size(size.defaultDp.dp)
            .semantics { contentDescription = accessibilityLabel }
    }

    Canvas(modifier = interactiveModifier) {
        val minDimPx = min(this.size.width, this.size.height)
        val viewScale = minDimPx / 200f
        val offsetX = (this.size.width - 200f * viewScale) * 0.5f
        val offsetY = (this.size.height - 200f * viewScale) * 0.5f
        val minDimDp = minDimPx / density
        val lodSpec = PhiMascotLodSpec.resolve(size = size, minDimensionDp = minDimDp)
        val isCompactLod = lodSpec.lod == PhiMascotLod.COMPACT

        val earsParam = PhiParametricGeometry.earAlertnessFromTilt(animEarTilt)
        val cachedHead = PhiCachedGeometry.headPaths(calmMode = calmMode, earsParam = earsParam)
        val headPath = cachedHead.headPath
        val leftInnerEarPath = cachedHead.leftInnerEarPath
        val rightInnerEarPath = cachedHead.rightInnerEarPath
        val leftEarCavityPath = cachedHead.leftEarCavityPath
        val rightEarCavityPath = cachedHead.rightEarCavityPath

        val breathY = if (calmMode) 0f else (if (isCompactLod) 0.9f else 1.6f) * sin(breathPhase)
        val breathScaleX = if (calmMode) 1f else 1f + 0.010f * cos(breathPhase)
        val breathScaleY = if (calmMode) 1f else 1f - 0.007f * cos(breathPhase)
        val headCounterBob = if (calmMode) 0f else -0.9f * sin(breathPhase - 0.4f)
        val tailSwayDeg = if (calmMode) {
            0f
        } else {
            4.2f * sin(tailCycle - 0.4f) * animTailEnergy +
                1.1f * sin(2f * tailCycle - 0.8f) * (animTailEnergy - 0.5f).coerceAtLeast(0f)
        }
        val rawHeadTiltDeg = when {
            calmMode -> 0f
            mood == PhiMood.CURIOUS -> 5.5f + 1.5f * sin(breathPhase)
            mood == PhiMood.THINKING -> -4.0f + 1.0f * sin(breathPhase)
            mood == PhiMood.ERROR -> -3.2f
            mood == PhiMood.SLEEP -> -6.0f
            else -> 0.8f * sin(breathPhase)
        }
        val headTiltDeg = lodSpec.effectiveHeadTiltDeg(rawHeadTiltDeg)

        // Exact Gaussian blink curve from phi_rig.js (paused when sleeping or calmMode).
        val blinkProgress = when {
            mood == PhiMood.SLEEP -> 1f
            calmMode -> 0f
            else -> {
                val delta = blinkClock - 5.9f
                (0.96f * exp(-(delta * delta) / 0.009f)).coerceIn(0f, 1f)
            }
        }

        val cobaltTone = Color(if (isDarkSurface) PhiPalette.COBALT_DARK_ARGB else PhiPalette.COBALT_LIGHT_ARGB)
        val cobaltAltTone = Color(PhiPalette.COBALT_ALT_ARGB)
        val emeraldTone = Color(if (isDarkSurface) PhiPalette.EMERALD_DARK_ARGB else PhiPalette.EMERALD_ALT_ARGB)
        val emeraldBrightTone = Color(PhiPalette.EMERALD_DARK_ARGB)
        val slateTone = Color(if (isDarkSurface) PhiPalette.SLATE_DARK_ARGB else PhiPalette.SLATE_BASE_ARGB)

        withTransform({
            translate(left = offsetX, top = offsetY)
            scale(scaleX = viewScale, scaleY = viewScale, pivot = Offset.Zero)
        }) {
            // 1. Subtle mood aura behind Phi (Cool Cobalt / Emerald / Slate / Rose).
            val baseAuraAlpha = when {
                isListening -> 0.22f + 0.12f * pulse
                mood == PhiMood.EVOLVE || mood == PhiMood.FLOW || mood == PhiMood.SPARK -> 0.18f + 0.08f * pulse
                mood == PhiMood.GUARD || mood == PhiMood.ERROR -> 0.15f + 0.06f * pulse
                else -> 0.10f + 0.04f * pulse
            }
            val auraAlpha = (baseAuraAlpha + animDecodeGlow * 0.20f).coerceIn(0f, 0.55f)
            val auraRadius = if (calmMode) 94f else (94f + animDecodeGlow * 5f)
            if (useLowOverdrawShaders) {
                drawCircle(
                    color = accentColor.copy(alpha = (auraAlpha * 0.42f).coerceIn(0.04f, 0.22f)),
                    radius = auraRadius * 0.88f,
                    center = Offset(100f, 102f)
                )
            } else {
                drawCircle(
                    brush = Brush.radialGradient(
                        colors = listOf(accentColor.copy(alpha = auraAlpha), Color.Transparent),
                        center = Offset(100f, 102f),
                        radius = auraRadius
                    ),
                    radius = auraRadius,
                    center = Offset(100f, 102f)
                )
            }

            // 1a. 16-band organic radial soundwave halo while listening (Emerald + Cobalt peaks, zero yellow).
            if (isListening) {
                if (calmMode) {
                    drawCircle(
                        color = emeraldTone.copy(alpha = 0.55f),
                        radius = 84f,
                        center = Offset(100f, 104f),
                        style = Stroke(width = if (!isCompactLod) 2.0f else 3.0f)
                    )
                } else {
                    drawCircle(
                        color = emeraldTone.copy(alpha = 0.24f),
                        radius = 80f,
                        center = Offset(100f, 104f),
                        style = Stroke(width = 1.0f)
                    )
                    val bandCount = LiquidSubstrateMotion.HALO_BAND_COUNT
                    val baseR = 80.5f
                    val maxExt = if (!isCompactLod) 16.5f else 13f
                    val barStroke = if (!isCompactLod) 3.2f else 4.2f
                    for (idx in 0 until bandCount) {
                        val angle = ((idx.toDouble() / bandCount.toDouble()) * 2.0 * PI - PI * 0.5).toFloat()
                        val rawBand = animHaloBands.getOrElse(idx) { 0f }
                        val idleRipple = 0.08f + 0.05f * sin(tailCycle * 1.5f + idx * 0.65f)
                        val energy = max(idleRipple, rawBand).coerceIn(0f, 1f)
                        val innerR = baseR
                        val outerR = baseR + 3.0f + energy * maxExt
                        val start = Offset(100f + cos(angle) * innerR, 104f + sin(angle) * innerR)
                        val end = Offset(100f + cos(angle) * outerR, 104f + sin(angle) * outerR)
                        val barColor = when {
                            energy > 0.62f -> cobaltAltTone
                            idx % 2 == 0 -> emeraldTone
                            else -> emeraldBrightTone
                        }
                        drawLine(
                            color = barColor.copy(alpha = (0.42f + 0.54f * energy).coerceIn(0f, 1f)),
                            start = start,
                            end = end,
                            strokeWidth = barStroke,
                            cap = StrokeCap.Round
                        )
                    }
                }
            }

            // 1b. Rotating Steel-Cobalt & Slate routing ring while thinking / evolving / streaming / peripheral.
            if (mood == PhiMood.THINKING || mood == PhiMood.EVOLVE || mood == PhiMood.FLOW || mood == PhiMood.CURIOUS) {
                val ringColor = if (mood == PhiMood.CURIOUS) cobaltAltTone else cobaltTone
                if (calmMode) {
                    drawCircle(
                        color = ringColor.copy(alpha = 0.45f),
                        radius = 84f,
                        center = Offset(100f, 104f),
                        style = Stroke(width = 1.5f)
                    )
                } else {
                    val speedScale = if (mood == PhiMood.FLOW) 1.5f else 1.0f
                    val dashEffect = PathEffect.dashPathEffect(floatArrayOf(8f, 5f, 20f, 5f), 0f)
                    withTransform({
                        rotate(degrees = (orbitAngle * speedScale) % 360f, pivot = Offset(100f, 104f))
                    }) {
                        drawCircle(
                            color = ringColor.copy(alpha = 0.72f + 0.22f * animDecodeGlow),
                            radius = 84f,
                            center = Offset(100f, 104f),
                            style = Stroke(width = 1.6f, cap = StrokeCap.Round, pathEffect = dashEffect)
                        )
                        drawCircle(
                            color = slateTone.copy(alpha = 0.55f),
                            radius = 92f,
                            center = Offset(100f, 104f),
                            style = Stroke(
                                width = 1.1f,
                                pathEffect = PathEffect.dashPathEffect(floatArrayOf(20f, 8f, 4f, 8f), 0f)
                            )
                        )
                        // 3 luminous orbital routing nodes
                        for (sparkIdx in 0 until 3) {
                            val theta = ((sparkIdx.toDouble() / 3.0) * 2.0 * PI).toFloat()
                            val sx = 100f + cos(theta) * 84f
                            val sy = 104f + sin(theta) * 84f
                            drawCircle(
                                color = ringColor,
                                radius = 2.4f + 0.8f * animDecodeGlow,
                                center = Offset(sx, sy)
                            )
                        }
                    }
                }
            }

            // Dual-scale LOD transform: bust/head-focused crop inside compact ~48-56dp orb.
            withTransform({
                translate(left = lodSpec.targetCenterX, top = lodSpec.targetCenterY)
                scale(scaleX = lodSpec.zoom, scaleY = lodSpec.zoom, pivot = Offset.Zero)
                translate(left = -lodSpec.pivotX, top = -lodSpec.pivotY)
            }) {
                // Ground contact shadow (Hero LOD only)
                if (lodSpec.showSubPixelDetails) {
                    if (groundShadowBrush != null) {
                        drawOval(
                            brush = groundShadowBrush,
                            topLeft = Offset(56f, 178f),
                            size = Size(96f, 20f)
                        )
                    } else {
                        drawOval(
                            color = ink.copy(alpha = if (isDarkSurface) 0.18f else 0.08f),
                            topLeft = Offset(62f, 181f),
                            size = Size(84f, 14f)
                        )
                    }
                }

                // 2. Body + Tail Group with thoracic breathing about (100, 152).
                withTransform({
                    translate(left = 0f, top = breathY)
                    scale(scaleX = breathScaleX, scaleY = breathScaleY, pivot = Offset(100f, 152f))
                }) {
                    // Golden-spiral tail rotated about TAIL_PIVOT.
                    withTransform({
                        rotate(
                            degrees = tailSwayDeg,
                            pivot = Offset(
                                PhiParametricGeometry.TAIL_PIVOT.first.toFloat(),
                                PhiParametricGeometry.TAIL_PIVOT.second.toFloat()
                            )
                        )
                    }) {
                        drawPath(path = tailRibbonPath, brush = tailBrush)
                        drawPath(path = tailTipPath, brush = creamChestBrush)
                        drawPath(
                            path = tailRibbonPath,
                            color = surfaceRimColor,
                            style = Stroke(width = 0.85f * lodSpec.strokeScale, join = StrokeJoin.Round)
                        )
                    }

                    // Seated superellipse body, cream chest patch, chin shadow & hero-only haunch/toe details.
                    drawPath(path = bodyPath, brush = furBrush)
                    drawPath(path = chestPath, brush = creamChestBrush)
                    drawPath(
                        path = bodyPath,
                        color = surfaceRimColor,
                        style = Stroke(width = 0.9f * lodSpec.strokeScale, join = StrokeJoin.Round)
                    )
                    // Chin / neck occlusion shadow beneath head
                    if (neckShadowBrush != null) {
                        drawOval(
                            brush = neckShadowBrush,
                            topLeft = Offset(76f, 111f),
                            size = Size(48f, 20f)
                        )
                    } else {
                        drawOval(
                            color = neckShadowColor.copy(alpha = 0.20f),
                            topLeft = Offset(80f, 113f),
                            size = Size(40f, 16f)
                        )
                    }
                    if (lodSpec.showSubPixelDetails) {
                        drawPath(
                            path = haunchPath,
                            color = tailDeep.copy(alpha = 0.58f),
                            style = Stroke(width = 0.95f, cap = StrokeCap.Round)
                        )
                        drawPath(
                            path = toesPath,
                            color = tailDeep.copy(alpha = 0.78f),
                            style = Stroke(width = 0.95f, cap = StrokeCap.Round)
                        )
                    }

                    // 3. Head Group with lagged counter-bob & neck pivot.
                    val neckPivot = Offset(
                        PhiParametricGeometry.NECK.first.toFloat(),
                        PhiParametricGeometry.NECK.second.toFloat()
                    )
                    withTransform({
                        translate(left = 0f, top = headCounterBob)
                        rotate(degrees = headTiltDeg, pivot = neckPivot)
                    }) {
                        // Head silhouette + forehead crown light + crisp Light/Dark rim separation
                        drawPath(path = headPath, brush = furBrush)
                        if (headCrownBrush != null) {
                            drawPath(path = headPath, brush = headCrownBrush)
                        }
                        drawPath(
                            path = headPath,
                            color = surfaceRimColor,
                            style = Stroke(width = 1.0f * lodSpec.strokeScale, join = StrokeJoin.Round)
                        )

                        // Layered inner ear cavities + cream fur tuft accents
                        drawPath(path = leftInnerEarPath, color = tailBase)
                        drawPath(path = rightInnerEarPath, color = tailBase)
                        drawPath(path = leftEarCavityPath, color = tailDeep.copy(alpha = 0.72f))
                        drawPath(path = rightEarCavityPath, color = tailDeep.copy(alpha = 0.72f))

                        // Sculpted muzzle + subtle cheek-ruff contour
                        drawPath(path = muzzlePath, brush = creamMuzzleBrush)
                        drawPath(
                            path = muzzlePath,
                            color = surfaceRimColor.copy(alpha = surfaceRimColor.alpha * 0.75f),
                            style = Stroke(width = 0.75f * lodSpec.strokeScale, join = StrokeJoin.Round)
                        )

                        // Nose + soft bridge highlight
                        if (noseBrush != null) {
                            drawPath(path = nosePath, brush = noseBrush)
                        } else {
                            drawPath(path = nosePath, color = ink)
                        }
                        drawOval(
                            color = noseHighlightColor.copy(alpha = 0.60f),
                            topLeft = Offset(97.9f, 105.5f),
                            size = Size(2.4f, 1.15f)
                        )

                        // Ear equalizer bars (Hero scale only — avoids sub-pixel specks in 52dp Orb)
                        if (lodSpec.showSubPixelDetails) {
                            val speakingActive = viseme != PhiViseme.REST
                            val eqIntensity = when {
                                isListening && clampedAudio > 0.02f -> (0.35f + 0.65f * clampedAudio).coerceIn(0f, 1f)
                                isListening -> 0.55f + 0.45f * pulse
                                speakingActive -> 0.85f
                                else -> 0.25f
                            }
                            drawEarEqualizerBars(
                                cream = creamHighlight,
                                activeAccent = if (isListening) emeraldTone else cobaltAltTone,
                                intensity = eqIntensity,
                                pulse = pulse
                            )
                        }

                        // Brows (per-eye angle & lift, scaled cleanly for Hero & Compact Orb)
                        val eyeLX = PhiParametricGeometry.EYE_LEFT.first.toFloat()
                        val eyeLY = PhiParametricGeometry.EYE_LEFT.second.toFloat()
                        val eyeRX = PhiParametricGeometry.EYE_RIGHT.first.toFloat()
                        val eyeRY = PhiParametricGeometry.EYE_RIGHT.second.toFloat()
                        val fScale = lodSpec.featureScale
                        val sScale = lodSpec.strokeScale
                        val browSpan = 7.4f * fScale
                        val browYOffset = 8.4f * fScale
                        val browArchOffset = 12.2f * fScale

                        leftBrowPath.reset()
                        leftBrowPath.moveTo(eyeLX - browSpan, eyeLY - browYOffset)
                        leftBrowPath.quadraticTo(eyeLX, eyeLY - browArchOffset, eyeLX + browSpan, eyeLY - browYOffset)
                        withTransform({
                            translate(left = 0f, top = -animBrowLiftL * fScale)
                            rotate(degrees = -animBrowAngleL, pivot = Offset(eyeLX, eyeLY - browYOffset))
                        }) {
                            drawPath(
                                path = leftBrowPath,
                                color = ink,
                                style = Stroke(width = 2.0f * sScale, cap = StrokeCap.Round)
                            )
                        }

                        rightBrowPath.reset()
                        rightBrowPath.moveTo(eyeRX - browSpan, eyeRY - browYOffset)
                        rightBrowPath.quadraticTo(eyeRX, eyeRY - browArchOffset, eyeRX + browSpan, eyeRY - browYOffset)
                        withTransform({
                            translate(left = 0f, top = -animBrowLiftR * fScale)
                            rotate(degrees = animBrowAngleR, pivot = Offset(eyeRX, eyeRY - browYOffset))
                        }) {
                            drawPath(
                                path = rightBrowPath,
                                color = ink,
                                style = Stroke(width = 2.0f * sScale, cap = StrokeCap.Round)
                            )
                        }

                        // Lifelike almond eyes (sclera, copper iris, pupil, dual catchlights, curved eyelids)
                        val pupil = animPupilScale.coerceIn(0.6f, 1.5f)
                        val lidCoverageL = max(
                            max(1f - animEyeOpenL.coerceIn(0f, 1f), blinkProgress),
                            animEyeArc.coerceIn(0f, 1f)
                        )
                        val lidCoverageR = max(
                            max(1f - animEyeOpenR.coerceIn(0f, 1f), blinkProgress),
                            animEyeArc.coerceIn(0f, 1f)
                        )

                        if (animEyeArc < 0.88f) {
                            drawPhiEye(
                                cx = eyeLX,
                                cy = eyeLY,
                                featureScale = fScale,
                                strokeScale = sScale,
                                pupilScale = pupil,
                                gazeX = animGazeX,
                                gazeY = animGazeY,
                                lidCoverage = lidCoverageL,
                                lidSlope = animLidSlopeL,
                                isDarkSurface = isDarkSurface,
                                lowOverdraw = useLowOverdrawShaders,
                                sclera = scleraColor,
                                scleraShadow = scleraShadowColor,
                                irisOuter = irisOuterColor,
                                irisInner = irisInnerColor,
                                pupilColor = pupilColor,
                                catchlightColor = creamHighlight,
                                ink = ink,
                                furBrush = furBrush,
                                almondPath = eyeAlmondPath,
                                lidPath = eyeLidPath,
                                lashPath = eyeLashPath
                            )
                            drawPhiEye(
                                cx = eyeRX,
                                cy = eyeRY,
                                featureScale = fScale,
                                strokeScale = sScale,
                                pupilScale = pupil,
                                gazeX = animGazeX,
                                gazeY = animGazeY,
                                lidCoverage = lidCoverageR,
                                lidSlope = animLidSlopeR,
                                isDarkSurface = isDarkSurface,
                                lowOverdraw = useLowOverdrawShaders,
                                sclera = scleraColor,
                                scleraShadow = scleraShadowColor,
                                irisOuter = irisOuterColor,
                                irisInner = irisInnerColor,
                                pupilColor = pupilColor,
                                catchlightColor = creamHighlight,
                                ink = ink,
                                furBrush = furBrush,
                                almondPath = eyeAlmondPath,
                                lidPath = eyeLidPath,
                                lashPath = eyeLashPath
                            )
                        }

                        if (animEyeArc > 0.04f) {
                            val arcW = 5.4f * fScale
                            val arcLift = 5.2f * fScale
                            eyeArcsPath.reset()
                            eyeArcsPath.moveTo(eyeLX - arcW, eyeLY + 2.0f * fScale)
                            eyeArcsPath.quadraticTo(eyeLX, eyeLY - arcLift, eyeLX + arcW, eyeLY + 2.0f * fScale)
                            eyeArcsPath.moveTo(eyeRX - arcW, eyeRY + 2.0f * fScale)
                            eyeArcsPath.quadraticTo(eyeRX, eyeRY - arcLift, eyeRX + arcW, eyeRY + 2.0f * fScale)
                            drawPath(
                                path = eyeArcsPath,
                                color = ink.copy(alpha = animEyeArc.coerceIn(0f, 1f)),
                                style = Stroke(width = 2.0f * sScale, cap = StrokeCap.Round)
                            )
                        }

                        // Muzzle `:3` philtrum line connecting nose base to upper lip
                        drawLine(
                            color = ink.copy(alpha = 0.72f),
                            start = Offset(100f, mascotY(-0.008)),
                            end = Offset(100f, mascotY(0.022)),
                            strokeWidth = 1.15f * sScale,
                            cap = StrokeCap.Round
                        )

                        // Preston Blair 10-viseme mouth articulation + nuanced REST smirk/contour.
                        val mouthShiftX = (PhiParametricGeometry.MOUTH_CENTRE.first - 100.0).toFloat()
                        val mouthShiftY = (PhiParametricGeometry.MOUTH_CENTRE.second - 103.0).toFloat()
                        withTransform({
                            translate(left = mouthShiftX, top = mouthShiftY)
                            scale(scaleX = fScale, scaleY = fScale, pivot = Offset(100f, 103f))
                        }) {
                            val w = animMouthHalfW
                            val cy = 103f
                            val top = animMouthTopY
                            val bottom = animMouthBottomY
                            val round = animMouthRound

                            mouthCavityPath.reset()
                            mouthCavityPath.moveTo(100f - w, cy)
                            mouthCavityPath.cubicTo(100f - w, top, 100f - w * round, top, 100f, top)
                            mouthCavityPath.cubicTo(100f + w * round, top, 100f + w, top, 100f + w, cy)
                            mouthCavityPath.cubicTo(100f + w, bottom, 100f + w * round, bottom, 100f, bottom)
                            mouthCavityPath.cubicTo(100f - w * round, bottom, 100f - w, bottom, 100f - w, cy)
                            mouthCavityPath.close()

                            if (abs(bottom - top) > 0.35f) {
                                drawPath(path = mouthCavityPath, color = mouthCavityColor)
                            }

                            if (animTongueAlpha > 0.03f) {
                                mouthTonguePath.reset()
                                mouthTonguePath.moveTo(100f - animTongueWidth, animTongueY)
                                mouthTonguePath.quadraticTo(100f, animTongueY - 2f, 100f + animTongueWidth, animTongueY)
                                mouthTonguePath.quadraticTo(100f, bottom, 100f - animTongueWidth, animTongueY)
                                mouthTonguePath.close()
                                drawPath(
                                    path = mouthTonguePath,
                                    color = mouthTongueColor.copy(alpha = animTongueAlpha.coerceIn(0f, 1f))
                                )
                            }

                            if (animTeethAlpha > 0.03f) {
                                drawLine(
                                    color = creamHighlight.copy(alpha = animTeethAlpha.coerceIn(0f, 1f)),
                                    start = Offset(100f - w * 0.72f, top + 1f),
                                    end = Offset(100f + w * 0.72f, top + 1f),
                                    strokeWidth = 1.6f,
                                    cap = StrokeCap.Round
                                )
                            }

                            if (viseme == PhiViseme.REST && (abs(animSmile) > 0.02f || abs(animSmirkSkew) > 0.04f)) {
                                val curve = animSmile * 6.5f
                                val half = 8.8f
                                val leftCornerY = cy - curve * 0.25f + animSmirkSkew * 2.2f
                                val rightCornerY = cy - curve * 0.25f - animSmirkSkew * 2.8f
                                val ctrlY = cy + curve * 0.85f + animSmirkSkew * 0.6f
                                mouthLipPath.reset()
                                mouthLipPath.moveTo(100f - half, leftCornerY)
                                mouthLipPath.quadraticTo(100f, ctrlY, 100f + half, rightCornerY)
                                drawPath(
                                    path = mouthLipPath,
                                    color = ink,
                                    style = Stroke(width = 1.55f * (sScale / fScale), cap = StrokeCap.Round)
                                )
                            } else {
                                drawPath(
                                    path = mouthCavityPath,
                                    color = ink,
                                    style = Stroke(
                                        width = 1.5f * (sScale / fScale),
                                        cap = StrokeCap.Round,
                                        join = StrokeJoin.Round
                                    )
                                )
                            }
                        }

                        // 4. Mood-specific accessories (Hero LOD or critical non-cluttered compact badges, Cobalt/Emerald/Slate/Rose).
                        if ((!thermalThrottled || spec.accessory != "sparkles") &&
                            (lodSpec.showSubPixelDetails || spec.accessory in setOf("reticle", "shield", "sparkles"))
                        ) {
                            drawPhiAccessory(
                                accessory = spec.accessory,
                                cobalt = cobaltTone,
                                emerald = emeraldTone,
                                slate = slateTone,
                                pulse = pulse,
                                scratchPath = accessoryPath
                            )
                        }
                    }
                }
            }
        }
    }
}

private fun mascotX(x: Double): Float = (PhiParametricGeometry.ORIGIN_X + x * PhiParametricGeometry.SCALE).toFloat()
private fun mascotY(y: Double): Float = (PhiParametricGeometry.ORIGIN_Y + y * PhiParametricGeometry.SCALE).toFloat()

private fun Path.writeMascotPolygon(points: List<Pair<Double, Double>>) {
    if (points.isEmpty()) return
    moveTo(mascotX(points[0].first), mascotY(points[0].second))
    for (i in 1 until points.size) {
        lineTo(mascotX(points[i].first), mascotY(points[i].second))
    }
    close()
}

private fun populateInnerEarPath(path: Path, peakY: Double, mirrorX: Boolean) {
    val s = if (mirrorX) -1.0 else 1.0
    path.reset()
    path.moveTo(mascotX(s * 0.415), mascotY(peakY + 0.14))
    path.quadraticTo(mascotX(s * 0.65), mascotY(-0.84), mascotX(s * 0.57), mascotY(-0.69))
    path.quadraticTo(mascotX(s * 0.46), mascotY(-0.73), mascotX(s * 0.415), mascotY(-0.855))
    path.close()
}

private fun populateInnerEarCavityPath(path: Path, peakY: Double, mirrorX: Boolean) {
    val s = if (mirrorX) -1.0 else 1.0
    path.reset()
    path.moveTo(mascotX(s * 0.44), mascotY(peakY + 0.22))
    path.quadraticTo(mascotX(s * 0.59), mascotY(-0.82), mascotX(s * 0.535), mascotY(-0.71))
    path.quadraticTo(mascotX(s * 0.465), mascotY(-0.74), mascotX(s * 0.44), mascotY(-0.82))
    path.close()
}

private fun buildChestPath(): Path = Path().apply {
    moveTo(mascotX(0.0), mascotY(0.075))
    cubicTo(mascotX(-0.19), mascotY(0.265), mascotX(-0.27), mascotY(0.565), mascotX(0.0), mascotY(0.885))
    cubicTo(mascotX(0.27), mascotY(0.565), mascotX(0.19), mascotY(0.265), mascotX(0.0), mascotY(0.075))
    close()
}

private fun buildMuzzlePath(): Path = Path().apply {
    moveTo(mascotX(0.0), mascotY(0.109))
    cubicTo(mascotX(-0.145), mascotY(0.105), mascotX(-0.495), mascotY(-0.06), mascotX(-0.586), mascotY(-0.338))
    cubicTo(mascotX(-0.445), mascotY(-0.376), mascotX(-0.255), mascotY(-0.321), mascotX(0.0), mascotY(-0.046))
    cubicTo(mascotX(0.255), mascotY(-0.321), mascotX(0.445), mascotY(-0.376), mascotX(0.586), mascotY(-0.338))
    cubicTo(mascotX(0.495), mascotY(-0.06), mascotX(0.145), mascotY(0.105), mascotX(0.0), mascotY(0.109))
    close()
}

private fun buildNosePath(): Path = Path().apply {
    moveTo(mascotX(-0.048), mascotY(-0.052))
    quadraticTo(mascotX(0.0), mascotY(-0.069), mascotX(0.048), mascotY(-0.052))
    quadraticTo(mascotX(0.042), mascotY(-0.025), mascotX(0.0), mascotY(-0.007))
    quadraticTo(mascotX(-0.042), mascotY(-0.025), mascotX(-0.048), mascotY(-0.052))
    close()
}

private fun buildHaunchPath(): Path = Path().apply {
    moveTo(mascotX(-0.225), mascotY(0.45))
    quadraticTo(mascotX(-0.2), mascotY(0.71), mascotX(-0.215), mascotY(0.93))
    moveTo(mascotX(0.225), mascotY(0.45))
    quadraticTo(mascotX(0.2), mascotY(0.71), mascotX(0.215), mascotY(0.93))
}

private fun buildToesPath(): Path = Path().apply {
    moveTo(mascotX(-0.24), mascotY(1.014))
    quadraticTo(mascotX(-0.18), mascotY(0.991), mascotX(-0.11), mascotY(1.031))
    moveTo(mascotX(0.11), mascotY(1.031))
    quadraticTo(mascotX(0.18), mascotY(0.991), mascotX(0.24), mascotY(1.014))
}

/**
 * Lifelike almond eye with sclera shadow, layered copper iris, pupil, dual catchlights,
 * and a curved upper-lash eyelid polygon (replacing the flat rectangular eyelid box).
 */
private fun DrawScope.drawPhiEye(
    cx: Float,
    cy: Float,
    featureScale: Float,
    strokeScale: Float,
    pupilScale: Float,
    gazeX: Float,
    gazeY: Float,
    lidCoverage: Float,
    lidSlope: Float,
    isDarkSurface: Boolean,
    lowOverdraw: Boolean = false,
    sclera: Color,
    scleraShadow: Color,
    irisOuter: Color,
    irisInner: Color,
    pupilColor: Color,
    catchlightColor: Color,
    ink: Color,
    furBrush: Brush,
    almondPath: Path,
    lidPath: Path,
    lashPath: Path
) {
    val rx = 4.7f * featureScale
    val ry = 5.2f * featureScale

    almondPath.reset()
    almondPath.moveTo(cx - rx, cy + 0.3f * featureScale)
    almondPath.cubicTo(
        cx - rx * 0.55f,
        cy - ry * 1.08f,
        cx + rx * 0.55f,
        cy - ry * 1.08f,
        cx + rx,
        cy + 0.1f * featureScale
    )
    almondPath.cubicTo(
        cx + rx * 0.52f,
        cy + ry * 0.96f,
        cx - rx * 0.52f,
        cy + ry * 0.96f,
        cx - rx,
        cy + 0.3f * featureScale
    )
    almondPath.close()

    clipPath(almondPath) {
        // 1. Sclera + subtle top ambient shadow
        if (lowOverdraw) {
            drawRect(
                color = sclera,
                topLeft = Offset(cx - rx - 1f, cy - ry - 1f),
                size = Size((rx + 1f) * 2f, (ry + 1f) * 2f)
            )
        } else {
            drawRect(
                brush = Brush.verticalGradient(
                    colorStops = arrayOf(
                        0.0f to scleraShadow,
                        0.32f to sclera,
                        1.0f to sclera
                    ),
                    startY = cy - ry,
                    endY = cy + ry
                ),
                topLeft = Offset(cx - rx - 1f, cy - ry - 1f),
                size = Size((rx + 1f) * 2f, (ry + 1f) * 2f)
            )
        }

        // 2. Layered iris shifted by live gaze
        val irisR = 3.2f * featureScale
        val irisX = cx + gazeX * featureScale * 0.85f
        val irisY = cy + gazeY * featureScale * 0.85f
        if (lowOverdraw) {
            drawCircle(
                color = irisOuter,
                radius = irisR,
                center = Offset(irisX, irisY)
            )
            drawCircle(
                color = irisInner,
                radius = irisR * 0.68f,
                center = Offset(irisX, irisY + irisR * 0.12f)
            )
        } else {
            drawCircle(
                brush = Brush.radialGradient(
                    colors = listOf(irisInner, irisOuter),
                    center = Offset(irisX, irisY + irisR * 0.15f),
                    radius = irisR
                ),
                radius = irisR,
                center = Offset(irisX, irisY)
            )
        }
        drawCircle(
            color = pupilColor.copy(alpha = 0.42f),
            radius = irisR,
            center = Offset(irisX, irisY),
            style = Stroke(width = 0.7f * strokeScale)
        )

        // 3. Crisp pupil
        val pupilR = (1.68f * featureScale * pupilScale).coerceIn(1.1f, irisR * 0.82f)
        drawCircle(
            color = pupilColor,
            radius = pupilR,
            center = Offset(irisX, irisY)
        )

        // 4. Dual catchlights
        drawCircle(
            color = catchlightColor.copy(alpha = 0.96f),
            radius = 1.05f * featureScale,
            center = Offset(irisX + irisR * 0.36f, irisY - irisR * 0.36f)
        )
        drawCircle(
            color = catchlightColor.copy(alpha = 0.72f),
            radius = 0.48f * featureScale,
            center = Offset(irisX - irisR * 0.34f, irisY + irisR * 0.34f)
        )

        // 5. Curved upper eyelid polygon (zero drawRoundRect box)
        val clampedLid = lidCoverage.coerceIn(0f, 1f)
        if (clampedLid > 0.02f) {
            val lidEdgeY = (cy - ry * 0.98f) + clampedLid * (ry * 1.98f)
            val slopeOffset = lidSlope * rx * 0.75f
            val leftLidY = lidEdgeY - slopeOffset
            val rightLidY = lidEdgeY + slopeOffset
            val midLidY = lidEdgeY - (1f - clampedLid) * 1.25f * featureScale
            val topPad = cy - ry * 1.5f

            lidPath.reset()
            lidPath.moveTo(cx - rx - 1.5f, topPad)
            lidPath.lineTo(cx + rx + 1.5f, topPad)
            lidPath.lineTo(cx + rx + 1.5f, rightLidY)
            lidPath.quadraticTo(cx, midLidY, cx - rx - 1.5f, leftLidY)
            lidPath.close()
            drawPath(path = lidPath, brush = furBrush)

            // Curved upper-lash stroke along eyelid margin
            lashPath.reset()
            lashPath.moveTo(cx - rx - 0.5f, leftLidY)
            lashPath.quadraticTo(cx, midLidY, cx + rx + 0.5f, rightLidY)
            drawPath(
                path = lashPath,
                color = ink.copy(alpha = 0.90f),
                style = Stroke(width = 1.35f * strokeScale, cap = StrokeCap.Round)
            )
        }
    }

    // 6. Subtle upper-lash & lower-lid contour around almond eye
    drawPath(
        path = almondPath,
        color = ink.copy(alpha = if (isDarkSurface) 0.55f else 0.72f),
        style = Stroke(width = 0.95f * strokeScale, join = StrokeJoin.Round)
    )
}

private fun DrawScope.drawEarEqualizerBars(
    cream: Color,
    activeAccent: Color,
    intensity: Float,
    pulse: Float
) {
    val barRadius = CornerRadius(0.9f, 0.9f)
    val leftBars = listOf(
        Triple(57.5f, 47f, cream),
        Triple(58.5f, 51f, cream),
        Triple(59.5f, 55f, activeAccent)
    )
    val rightBars = listOf(
        Triple(138.9f, 47f, cream),
        Triple(137.9f, 51f, cream),
        Triple(136.9f, 55f, activeAccent)
    )
    leftBars.forEachIndexed { idx, (x, y, color) ->
        val alpha = (intensity - idx * 0.12f + pulse * 0.15f).coerceIn(0.2f, 0.95f)
        drawRoundRect(
            color = color.copy(alpha = alpha),
            topLeft = Offset(x, y),
            size = Size(3.6f, 1.8f),
            cornerRadius = barRadius
        )
    }
    rightBars.forEachIndexed { idx, (x, y, color) ->
        val alpha = (intensity - idx * 0.12f + pulse * 0.15f).coerceIn(0.2f, 0.95f)
        drawRoundRect(
            color = color.copy(alpha = alpha),
            topLeft = Offset(x, y),
            size = Size(3.6f, 1.8f),
            cornerRadius = barRadius
        )
    }
}

private fun DrawScope.drawPhiAccessory(
    accessory: String?,
    cobalt: Color,
    emerald: Color,
    slate: Color,
    pulse: Float,
    scratchPath: Path
) {
    when (accessory) {
        "thoughts" -> {
            val bob = -1.5f * pulse
            val c = cobalt.copy(alpha = 0.88f)
            drawCircle(c, radius = 2.4f, center = Offset(163f, 50f + bob * 0.4f))
            drawCircle(c, radius = 3.6f, center = Offset(172f, 39f + bob * 0.7f))
            drawCircle(c, radius = 5.2f, center = Offset(184f, 26f + bob))
        }
        "sprout" -> {
            val leaf = emerald
            val leafBright = Color(PhiPalette.EMERALD_DARK_ARGB)
            withTransform({ translate(left = 170f, top = 38f) }) {
                scratchPath.reset()
                scratchPath.moveTo(0f, 14f)
                scratchPath.quadraticTo(-2f, -1f, 8f, -13f)
                drawPath(scratchPath, color = leaf, style = Stroke(width = 2f, cap = StrokeCap.Round))

                scratchPath.reset()
                scratchPath.moveTo(3f, -5f)
                scratchPath.quadraticTo(-16f, -18f, -10f, -1f)
                scratchPath.quadraticTo(-1f, 7f, 3f, -5f)
                scratchPath.close()
                drawPath(scratchPath, color = leaf)

                scratchPath.reset()
                scratchPath.moveTo(6f, -9f)
                scratchPath.quadraticTo(7f, -27f, 20f, -20f)
                scratchPath.quadraticTo(24f, -8f, 6f, -9f)
                scratchPath.close()
                drawPath(scratchPath, color = leafBright)
            }
        }
        "reticle" -> {
            val reticleTone = cobalt.copy(alpha = 0.85f + 0.15f * pulse)
            withTransform({ translate(left = 170f, top = 40f) }) {
                drawCircle(reticleTone, radius = 9.5f, center = Offset.Zero, style = Stroke(width = 1.5f))
                drawLine(reticleTone, start = Offset(0f, -14f), end = Offset(0f, 14f), strokeWidth = 1.5f)
                drawLine(reticleTone, start = Offset(-14f, 0f), end = Offset(14f, 0f), strokeWidth = 1.5f)
                drawCircle(reticleTone, radius = 2.6f, center = Offset.Zero)
            }
        }
        "glyph" -> {
            val primary = cobalt
            val sparkAccent = emerald
            withTransform({ translate(left = 170f, top = 38f - 1.5f * pulse) }) {
                drawCircle(primary, radius = 7.5f, center = Offset.Zero, style = Stroke(width = 2.1f))
                drawLine(
                    color = primary,
                    start = Offset(0f, -14f),
                    end = Offset(0f, 14f),
                    strokeWidth = 2.1f,
                    cap = StrokeCap.Round
                )
                drawCircle(
                    color = sparkAccent.copy(alpha = 0.72f + 0.28f * pulse),
                    radius = 2.4f,
                    center = Offset(15f, -16f)
                )
            }
        }
        "speedlines" -> {
            val lineColor = cobalt.copy(alpha = 0.7f + 0.25f * pulse)
            val strokeW = 1.8f
            drawLine(lineColor, Offset(30f, 62f), Offset(8f, 62f), strokeW, cap = StrokeCap.Round)
            drawLine(lineColor, Offset(26f, 73f), Offset(0f, 73f), strokeW, cap = StrokeCap.Round)
            drawLine(lineColor, Offset(32f, 84f), Offset(12f, 84f), strokeW, cap = StrokeCap.Round)
            drawLine(lineColor, Offset(170f, 62f), Offset(192f, 62f), strokeW, cap = StrokeCap.Round)
            drawLine(lineColor, Offset(174f, 73f), Offset(200f, 73f), strokeW, cap = StrokeCap.Round)
            drawLine(lineColor, Offset(168f, 84f), Offset(188f, 84f), strokeW, cap = StrokeCap.Round)
        }
        "shield" -> {
            val shieldStroke = emerald
            withTransform({ translate(left = 171f, top = 42f) }) {
                scratchPath.reset()
                scratchPath.moveTo(0f, -13f)
                scratchPath.lineTo(11f, -8f)
                scratchPath.lineTo(11f, 2f)
                scratchPath.quadraticTo(11f, 12f, 0f, 16f)
                scratchPath.quadraticTo(-11f, 12f, -11f, 2f)
                scratchPath.lineTo(-11f, -8f)
                scratchPath.close()
                drawPath(scratchPath, color = shieldStroke.copy(alpha = 0.22f + 0.08f * pulse))
                drawPath(
                    scratchPath,
                    color = shieldStroke,
                    style = Stroke(width = 1.8f, join = StrokeJoin.Round)
                )

                scratchPath.reset()
                scratchPath.moveTo(-4.5f, 1f)
                scratchPath.lineTo(-1f, 5.5f)
                scratchPath.lineTo(5.5f, -4.5f)
                drawPath(
                    scratchPath,
                    color = shieldStroke,
                    style = Stroke(width = 2.0f, cap = StrokeCap.Round, join = StrokeJoin.Round)
                )
            }
        }
        "sparkles" -> {
            val starPrimary = emerald.copy(alpha = 0.78f + 0.22f * pulse)
            val starSecondary = cobalt.copy(alpha = 0.85f)
            drawFourPointStar(scratchPath, 172f, 46f, 12f, 3f, starPrimary)
            drawFourPointStar(scratchPath, 28f, 58f, 8f, 2f, starSecondary)
            drawFourPointStar(scratchPath, 188f, 77f, 5f, 1.3f, starSecondary)
        }
        "zs" -> {
            val zsColor = slate.copy(alpha = 0.85f)
            drawVectorZ(scratchPath, 158f, 44f, 6.5f, zsColor, 1.6f)
            drawVectorZ(scratchPath, 170f, 30f, 8.5f, zsColor, 1.9f)
            drawVectorZ(scratchPath, 183f, 15f, 10.5f, zsColor, 2.2f)
        }
    }
}

private fun DrawScope.drawFourPointStar(
    path: Path,
    cx: Float,
    cy: Float,
    outerR: Float,
    innerR: Float,
    color: Color
) {
    path.reset()
    path.moveTo(cx, cy - outerR)
    path.lineTo(cx + innerR, cy - innerR)
    path.lineTo(cx + outerR, cy)
    path.lineTo(cx + innerR, cy + innerR)
    path.lineTo(cx, cy + outerR)
    path.lineTo(cx - innerR, cy + innerR)
    path.lineTo(cx - outerR, cy)
    path.lineTo(cx - innerR, cy - innerR)
    path.close()
    drawPath(path, color = color)
}

private fun DrawScope.drawVectorZ(
    path: Path,
    left: Float,
    top: Float,
    size: Float,
    color: Color,
    strokeWidth: Float
) {
    path.reset()
    path.moveTo(left, top)
    path.lineTo(left + size, top)
    path.lineTo(left, top + size)
    path.lineTo(left + size, top + size)
    drawPath(
        path,
        color = color,
        style = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round)
    )
}
