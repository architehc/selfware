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
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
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
import kotlin.math.roundToLong
import kotlin.math.sign
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Canonical Phi the Fox palette ported verbatim from `src/evolve/web/phi/phi_fox.js`.
 * Stored as pure 32-bit ARGB longs so JVM unit tests can assert values without Android dependencies.
 */
object PhiPalette {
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
 * The 12 canonical Selfware Phi moods matching `EXPRESSIONS` in `phi_expression.js`.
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
            accentHex = "#a78bfa",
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
            accentHex = "#fbbf24",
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
            accentHex = "#22c55e",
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
            accentHex = "#f43f5e",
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
            eyeOpen = 0.3f,
            eyeArc = 0f,
            pupilScale = 0.9f,
            earTilt = -6f,
            smile = 0.15f,
            tailEnergy = 0.45f,
            accessory = null
        )
    ),
    CURIOUS(
        PhiExpressionSpec(
            id = "curious",
            label = "Inspect",
            statusText = "Phi · Inspecting",
            accentHex = "#38bdf8",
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
            accentHex = "#fbbf24",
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
            accentHex = "#f59e0b",
            browAngle = -4f,
            browLift = -2f,
            browAsymmetry = 0f,
            eyeOpen = 0.38f,
            eyeArc = 0f,
            pupilScale = 0.8f,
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
            accentHex = "#f43f5e",
            browAngle = -10f,
            browLift = -3f,
            browAsymmetry = 0f,
            eyeOpen = 0.72f,
            eyeArc = 0f,
            pupilScale = 0.95f,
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
            accentHex = "#fde047",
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
            accentHex = "#475569",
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

    companion object {
        fun fromId(id: String?): PhiMood =
            entries.firstOrNull { it.spec.id.equals(id?.trim(), ignoreCase = true) } ?: GREETING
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

    fun sampleBody(softness: Double = SOFTNESS_REST, steps: Int = 120): List<Pair<Double, Double>> =
        List(steps + 1) { i -> bodyPoint((2.0 * PI * i) / steps, softness) }

    fun sampleHead(ears: Double = EARS_REST, steps: Int = 200): List<Pair<Double, Double>> =
        List(steps + 1) { i -> headPoint((2.0 * PI * i) / steps, ears) }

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
}

/** Display size presets for [PhiMascot]. */
enum class PhiMascotSize(val defaultDp: Int) {
    HERO(156),
    COMPACT(56)
}

/**
 * Compact mood status pill displaying Phi's live state (e.g. `"Phi · Listening"`, `"Phi · Reworking"`).
 */
@Composable
fun PhiStatusPill(
    mood: PhiMood,
    customStatus: String? = null,
    modifier: Modifier = Modifier
) {
    val accent = Color(HexColor.parseArgb(mood.spec.accentHex))
    val text = customStatus?.takeIf { it.isNotBlank() } ?: mood.spec.statusText
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        modifier = modifier
            .background(accent.copy(alpha = 0.14f), RoundedCornerShape(999.dp))
            .border(BorderStroke(1.dp, accent.copy(alpha = 0.45f)), RoundedCornerShape(999.dp))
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
            color = accent,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.SemiBold,
            fontSize = 11.sp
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
 * Ports the canonical superellipse body, mirrored Gaussian-ear head, golden-spiral tail,
 * 12 mood expressions with accessories, thoracic breathing, Gaussian blinking, Preston Blair
 * 10-viseme mouth articulation, a 16-band audio-reactive organic radial soundwave halo,
 * rotating routing spark ring, and token-synced decode breathing glow.
 */
@Composable
fun PhiMascot(
    mood: PhiMood,
    viseme: PhiViseme = PhiViseme.REST,
    size: PhiMascotSize = PhiMascotSize.HERO,
    isListening: Boolean = false,
    audioLevel: Float = 0f,
    audioBands: List<Float> = emptyList(),
    streamingTokenCount: Int = 0,
    reduceMotion: Boolean = false,
    thermalThrottled: Boolean = false,
    onClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val calmMode = reduceMotion || thermalThrottled
    val spec = mood.spec
    val accentColor = remember(spec.accentHex, isListening) {
        if (isListening) Color(0xFF10B981) else Color(HexColor.parseArgb(spec.accentHex))
    }
    val clampedAudio = if (audioLevel.isFinite()) audioLevel.coerceIn(0f, 1f) else 0f

    // Smooth expression interpolation across mood transitions.
    val animBrowAngle by animateFloatAsState(
        targetValue = spec.browAngle,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 260, easing = FastOutSlowInEasing),
        label = "phi_brow_angle"
    )
    val animBrowLift by animateFloatAsState(
        targetValue = spec.browLift,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 260, easing = FastOutSlowInEasing),
        label = "phi_brow_lift"
    )
    val animBrowAsym by animateFloatAsState(
        targetValue = spec.browAsymmetry,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 260, easing = FastOutSlowInEasing),
        label = "phi_brow_asym"
    )
    val animEyeOpen by animateFloatAsState(
        targetValue = spec.eyeOpen,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 220, easing = FastOutSlowInEasing),
        label = "phi_eye_open"
    )
    val animEyeArc by animateFloatAsState(
        targetValue = spec.eyeArc,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 220, easing = FastOutSlowInEasing),
        label = "phi_eye_arc"
    )
    val animPupilScale by animateFloatAsState(
        targetValue = spec.pupilScale,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 240, easing = FastOutSlowInEasing),
        label = "phi_pupil_scale"
    )
    val targetEarTilt = if (isListening) {
        (max(spec.earTilt, 4f) + clampedAudio * 8.5f).coerceIn(-20f, 14f)
    } else {
        (spec.earTilt + clampedAudio * 4f).coerceIn(-20f, 14f)
    }
    val animEarTilt by animateFloatAsState(
        targetValue = targetEarTilt,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 180, easing = FastOutSlowInEasing),
        label = "phi_ear_tilt"
    )
    val animSmile by animateFloatAsState(
        targetValue = spec.smile,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 240, easing = FastOutSlowInEasing),
        label = "phi_smile"
    )
    val animTailEnergy by animateFloatAsState(
        targetValue = if (isListening) max(spec.tailEnergy, 1.15f) else spec.tailEnergy,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 300, easing = FastOutSlowInEasing),
        label = "phi_tail_energy"
    )

    // Spring-interpolated 16-band neural soundwave halo energies.
    val targetHaloBands = remember(audioBands, clampedAudio, isListening, reduceMotion, thermalThrottled) {
        LiquidSubstrateMotion.normalizedHaloBands(
            audioBands = audioBands,
            audioLevel = clampedAudio,
            isListening = isListening,
            reduceMotion = reduceMotion,
            thermalThrottled = thermalThrottled
        )
    }
    val animHaloBands = List(LiquidSubstrateMotion.HALO_BAND_COUNT) { idx ->
        animateFloatAsState(
            targetValue = targetHaloBands[idx],
            animationSpec = if (calmMode) {
                tween(durationMillis = 0)
            } else {
                spring(dampingRatio = 0.72f, stiffness = Spring.StiffnessMedium)
            },
            label = "phi_halo_band_$idx"
        ).value
    }

    val isDecoding = mood == PhiMood.EVOLVE || mood == PhiMood.FLOW || streamingTokenCount > 0
    val animDecodeGlow by animateFloatAsState(
        targetValue = LiquidSubstrateMotion.decodeGlowIntensity(
            streamingTokenCount = streamingTokenCount,
            isDecoding = isDecoding,
            reduceMotion = reduceMotion,
            thermalThrottled = thermalThrottled
        ),
        animationSpec = tween(durationMillis = if (calmMode) 0 else 220, easing = FastOutSlowInEasing),
        label = "phi_decode_glow"
    )

    // Fast co-articulation smoothing for Preston Blair 10-viseme mouth shapes.
    val animMouthHalfW by animateFloatAsState(
        targetValue = viseme.halfWidth,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_w"
    )
    val animMouthTopY by animateFloatAsState(
        targetValue = viseme.topY,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_top"
    )
    val animMouthBottomY by animateFloatAsState(
        targetValue = viseme.bottomY,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_bottom"
    )
    val animMouthRound by animateFloatAsState(
        targetValue = viseme.roundness,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_round"
    )
    val animTeethAlpha by animateFloatAsState(
        targetValue = viseme.teethAlpha,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_teeth"
    )
    val animTongueAlpha by animateFloatAsState(
        targetValue = viseme.tongueAlpha,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_tongue"
    )
    val animTongueY by animateFloatAsState(
        targetValue = viseme.tongueY,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_tongue_y"
    )
    val animTongueWidth by animateFloatAsState(
        targetValue = viseme.tongueWidth,
        animationSpec = tween(durationMillis = if (calmMode) 0 else 60, easing = LinearEasing),
        label = "phi_mouth_tongue_w"
    )

    // Continuous 120 Hz secondary animation oscillators (paused cleanly when calmMode is true).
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

    val breathPhase = if (calmMode) 0f else rawBreathPhase
    val tailCycle = if (calmMode) 0f else rawTailCycle
    val blinkClock = if (calmMode) 0f else rawBlinkClock
    val pulse = if (calmMode) 0f else rawPulse
    val orbitAngle = if (calmMode) 0f else rawOrbitAngle

    // Pre-built static mascot paths (superellipse body, chest, muzzle, nose, haunch, toes, tail ribbon).
    val bodyPath = remember {
        Path().apply { writeMascotPolygon(PhiParametricGeometry.sampleBody(steps = 110)) }
    }
    val tailRibbonPath = remember {
        Path().apply { writeMascotPolygon(PhiParametricGeometry.sampleTailRibbon(steps = 90)) }
    }
    val tailTipPath = remember {
        Path().apply { writeMascotPolygon(PhiParametricGeometry.sampleTailRibbon(start = 0.70, end = 1.0, steps = 42)) }
    }
    val chestPath = remember { buildChestPath() }
    val muzzlePath = remember { buildMuzzlePath() }
    val nosePath = remember { buildNosePath() }
    val haunchPath = remember { buildHaunchPath() }
    val toesPath = remember { buildToesPath() }

    // Reusable mutable paths for dynamic ear alertness, brows, and mouth lip-sync.
    val headPath = remember { Path() }
    val leftInnerEarPath = remember { Path() }
    val rightInnerEarPath = remember { Path() }
    val mouthCavityPath = remember { Path() }
    val mouthLipPath = remember { Path() }
    val mouthTonguePath = remember { Path() }
    val leftBrowPath = remember { Path() }
    val rightBrowPath = remember { Path() }
    val eyeArcsPath = remember { Path() }
    val accessoryPath = remember { Path() }

    // Canonical colors.
    val furLight = Color(PhiPalette.FUR_LIGHT_ARGB)
    val furMid = Color(PhiPalette.FUR_ARGB)
    val furShade = Color(PhiPalette.SHADE_ARGB)
    val tailLight = Color(PhiPalette.TAIL_LIGHT_ARGB)
    val tailBase = Color(PhiPalette.TAIL_ARGB)
    val cream = Color(PhiPalette.CREAM_ARGB)
    val ink = Color(PhiPalette.INK_ARGB)
    val spark = Color(PhiPalette.SPARK_ARGB)
    val mouthCavityColor = Color(PhiPalette.MOUTH_CAVITY_ARGB)
    val mouthTongueColor = Color(PhiPalette.MOUTH_TONGUE_ARGB)

    val furBrush = remember(furLight, furMid, furShade) {
        Brush.linearGradient(
            colorStops = arrayOf(
                0.0f to furLight,
                0.55f to furMid,
                1.0f to furShade
            ),
            start = Offset(30f, 15f),
            end = Offset(175f, 190f)
        )
    }
    val tailBrush = remember(tailLight, tailBase) {
        Brush.linearGradient(
            colors = listOf(tailLight, tailBase),
            start = Offset(90f, 60f),
            end = Offset(195f, 185f)
        )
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
        val viewScale = min(this.size.width, this.size.height) / 200f
        val offsetX = (this.size.width - 200f * viewScale) * 0.5f
        val offsetY = (this.size.height - 200f * viewScale) * 0.5f

        val earsParam = PhiParametricGeometry.earAlertnessFromTilt(animEarTilt)
        headPath.reset()
        headPath.writeMascotPolygon(PhiParametricGeometry.sampleHead(ears = earsParam, steps = 150))

        val earPeakY = PhiParametricGeometry.innerEarPeakY(earsParam)
        populateInnerEarPath(rightInnerEarPath, earPeakY, mirrorX = false)
        populateInnerEarPath(leftInnerEarPath, earPeakY, mirrorX = true)

        val breathY = if (calmMode) 0f else 1.6f * sin(breathPhase)
        val breathScaleX = if (calmMode) 1f else 1f + 0.010f * cos(breathPhase)
        val breathScaleY = if (calmMode) 1f else 1f - 0.007f * cos(breathPhase)
        val headCounterBob = if (calmMode) 0f else -0.9f * sin(breathPhase - 0.4f)
        val tailSwayDeg = if (calmMode) {
            0f
        } else {
            4.2f * sin(tailCycle - 0.4f) * animTailEnergy +
                1.1f * sin(2f * tailCycle - 0.8f) * (animTailEnergy - 0.5f).coerceAtLeast(0f)
        }
        val headTiltDeg = when {
            calmMode -> 0f
            mood == PhiMood.CURIOUS -> 5.5f + 1.5f * sin(breathPhase)
            mood == PhiMood.THINKING -> -4.0f + 1.0f * sin(breathPhase)
            mood == PhiMood.SLEEP -> -6.0f
            else -> 0.8f * sin(breathPhase)
        }

        // Exact Gaussian blink curve from phi_rig.js (paused when sleeping or calmMode).
        val blinkProgress = when {
            mood == PhiMood.SLEEP -> 1f
            calmMode -> 0f
            else -> {
                val delta = blinkClock - 5.9f
                (0.96f * exp(-(delta * delta) / 0.009f)).coerceIn(0f, 1f)
            }
        }

        withTransform({
            translate(left = offsetX, top = offsetY)
            scale(scaleX = viewScale, scaleY = viewScale, pivot = Offset.Zero)
        }) {
            // 1. Subtle mood aura behind Phi (amplified during voice capture & decode token stream).
            val baseAuraAlpha = when {
                isListening -> 0.24f + 0.14f * pulse
                mood == PhiMood.EVOLVE || mood == PhiMood.FLOW || mood == PhiMood.SPARK -> 0.20f + 0.10f * pulse
                mood == PhiMood.GUARD -> 0.16f + 0.08f * pulse
                else -> 0.12f + 0.05f * pulse
            }
            val auraAlpha = (baseAuraAlpha + animDecodeGlow * 0.22f).coerceIn(0f, 0.65f)
            val auraRadius = if (calmMode) 94f else (94f + animDecodeGlow * 5f)
            drawCircle(
                brush = Brush.radialGradient(
                    colors = listOf(accentColor.copy(alpha = auraAlpha), Color.Transparent),
                    center = Offset(100f, 104f),
                    radius = auraRadius
                ),
                radius = auraRadius,
                center = Offset(100f, 104f)
            )

            // 1a. 16-band organic radial soundwave halo while listening (calm static ring under calmMode).
            if (isListening) {
                val emerald = Color(0xFF10B981)
                val mint = Color(0xFF34D399)
                if (calmMode) {
                    drawCircle(
                        color = emerald.copy(alpha = 0.55f),
                        radius = 84f,
                        center = Offset(100f, 104f),
                        style = Stroke(width = if (size == PhiMascotSize.HERO) 2.0f else 3.0f)
                    )
                } else {
                    drawCircle(
                        color = emerald.copy(alpha = 0.24f),
                        radius = 80f,
                        center = Offset(100f, 104f),
                        style = Stroke(width = 1.0f)
                    )
                    val bandCount = LiquidSubstrateMotion.HALO_BAND_COUNT
                    val baseR = 80.5f
                    val maxExt = if (size == PhiMascotSize.HERO) 16.5f else 13f
                    val barStroke = if (size == PhiMascotSize.HERO) 3.2f else 4.2f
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
                            energy > 0.62f -> spark
                            idx % 2 == 0 -> emerald
                            else -> mint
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

            // 1b. Rotating golden/accent routing spark ring while thinking / evolving / streaming.
            if (mood == PhiMood.THINKING || mood == PhiMood.EVOLVE || mood == PhiMood.FLOW) {
                val ringColor = if (mood == PhiMood.THINKING) accentColor else spark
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
                            color = Color(PhiPalette.SAGE_ARGB).copy(alpha = 0.65f),
                            radius = 92f,
                            center = Offset(100f, 104f),
                            style = Stroke(
                                width = 1.1f,
                                pathEffect = PathEffect.dashPathEffect(floatArrayOf(20f, 8f, 4f, 8f), 0f)
                            )
                        )
                        // 3 luminous orbital routing sparks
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
                    drawPath(path = tailTipPath, color = cream)
                }

                // Seated superellipse body, cream chest patch, haunch & toe lines.
                drawPath(path = bodyPath, brush = furBrush)
                drawPath(path = chestPath, color = cream)
                drawPath(
                    path = haunchPath,
                    color = tailBase.copy(alpha = 0.70f),
                    style = Stroke(width = 0.92f, cap = StrokeCap.Round)
                )
                drawPath(
                    path = toesPath,
                    color = tailBase,
                    style = Stroke(width = 0.92f, cap = StrokeCap.Round)
                )

                // 3. Head Group with lagged counter-bob & neck pivot.
                val neckPivot = Offset(
                    PhiParametricGeometry.NECK.first.toFloat(),
                    PhiParametricGeometry.NECK.second.toFloat()
                )
                withTransform({
                    translate(left = 0f, top = headCounterBob)
                    rotate(degrees = headTiltDeg, pivot = neckPivot)
                }) {
                    drawPath(path = headPath, brush = furBrush)
                    drawPath(path = leftInnerEarPath, color = tailBase)
                    drawPath(path = rightInnerEarPath, color = tailBase)
                    drawPath(path = muzzlePath, color = cream)
                    drawPath(path = nosePath, color = ink)

                    // Ear equalizer bars (reacting to live mic audioLevel or speech).
                    val speakingActive = viseme != PhiViseme.REST
                    val eqIntensity = when {
                        isListening && clampedAudio > 0.02f -> (0.35f + 0.65f * clampedAudio).coerceIn(0f, 1f)
                        isListening -> 0.55f + 0.45f * pulse
                        speakingActive -> 0.85f
                        else -> 0.25f
                    }
                    drawEarEqualizerBars(
                        cream = cream,
                        spark = spark,
                        intensity = eqIntensity,
                        pulse = pulse
                    )

                    // Brows
                    val eyeLX = PhiParametricGeometry.EYE_LEFT.first.toFloat()
                    val eyeLY = PhiParametricGeometry.EYE_LEFT.second.toFloat()
                    val eyeRX = PhiParametricGeometry.EYE_RIGHT.first.toFloat()
                    val eyeRY = PhiParametricGeometry.EYE_RIGHT.second.toFloat()

                    leftBrowPath.reset()
                    leftBrowPath.moveTo(eyeLX - 7f, eyeLY - 7.5f)
                    leftBrowPath.quadraticTo(eyeLX, eyeLY - 11f, eyeLX + 7f, eyeLY - 7.5f)
                    withTransform({
                        translate(left = 0f, top = -animBrowLift)
                        rotate(degrees = -animBrowAngle, pivot = Offset(eyeLX, eyeLY - 8f))
                    }) {
                        drawPath(
                            path = leftBrowPath,
                            color = ink,
                            style = Stroke(width = 2.0f, cap = StrokeCap.Round)
                        )
                    }

                    rightBrowPath.reset()
                    rightBrowPath.moveTo(eyeRX - 7f, eyeRY - 7.5f)
                    rightBrowPath.quadraticTo(eyeRX, eyeRY - 11f, eyeRX + 7f, eyeRY - 7.5f)
                    withTransform({
                        translate(left = 0f, top = -animBrowLift - animBrowAsym)
                        rotate(degrees = animBrowAngle, pivot = Offset(eyeRX, eyeRY - 8f))
                    }) {
                        drawPath(
                            path = rightBrowPath,
                            color = ink,
                            style = Stroke(width = 2.0f, cap = StrokeCap.Round)
                        )
                    }

                    // Almond eyes + catchlights + fur eyelids + happy eye arcs.
                    val pupil = animPupilScale.coerceIn(0.4f, 1.8f)
                    val rx = 2.6f * pupil
                    val ry = 4.2f * (1f + (pupil - 1f) * 0.25f)
                    val lidCoverage = max(
                        max(1f - animEyeOpen.coerceIn(0f, 1f), blinkProgress),
                        animEyeArc.coerceIn(0f, 1f)
                    )
                    val lidHeight = lidCoverage * 13f

                    drawPhiEye(eyeLX, eyeLY, rx, ry, lidHeight, ink, cream, furBrush)
                    drawPhiEye(eyeRX, eyeRY, rx, ry, lidHeight, ink, cream, furBrush)

                    if (animEyeArc > 0.04f) {
                        eyeArcsPath.reset()
                        eyeArcsPath.moveTo(eyeLX - 4.6f, eyeLY + 2f)
                        eyeArcsPath.quadraticTo(eyeLX, eyeLY - 4.6f, eyeLX + 4.6f, eyeLY + 2f)
                        eyeArcsPath.moveTo(eyeRX - 4.6f, eyeRY + 2f)
                        eyeArcsPath.quadraticTo(eyeRX, eyeRY - 4.6f, eyeRX + 4.6f, eyeRY + 2f)
                        drawPath(
                            path = eyeArcsPath,
                            color = ink.copy(alpha = animEyeArc.coerceIn(0f, 1f)),
                            style = Stroke(width = 1.9f, cap = StrokeCap.Round)
                        )
                    }

                    // Preston Blair 10-viseme mouth articulation.
                    val mouthShiftX = (PhiParametricGeometry.MOUTH_CENTRE.first - 100.0).toFloat()
                    val mouthShiftY = (PhiParametricGeometry.MOUTH_CENTRE.second - 103.0).toFloat()
                    withTransform({
                        translate(left = mouthShiftX, top = mouthShiftY)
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
                                color = cream.copy(alpha = animTeethAlpha.coerceIn(0f, 1f)),
                                start = Offset(100f - w * 0.72f, top + 1f),
                                end = Offset(100f + w * 0.72f, top + 1f),
                                strokeWidth = 1.6f,
                                cap = StrokeCap.Round
                            )
                        }

                        if (viseme == PhiViseme.REST && abs(animSmile) > 0.02f) {
                            val curve = animSmile * 7f
                            val half = 8.5f
                            mouthLipPath.reset()
                            mouthLipPath.moveTo(100f - half, cy - curve * 0.3f)
                            mouthLipPath.quadraticTo(100f, cy + curve, 100f + half, cy - curve * 0.3f)
                            drawPath(
                                path = mouthLipPath,
                                color = ink,
                                style = Stroke(width = 1.5f, cap = StrokeCap.Round)
                            )
                        } else {
                            drawPath(
                                path = mouthCavityPath,
                                color = ink,
                                style = Stroke(width = 1.5f, cap = StrokeCap.Round, join = StrokeJoin.Round)
                            )
                        }
                    }

                    // 4. Mood-specific accessories from phi_expression.js.
                    if (!thermalThrottled || spec.accessory != "sparkles") {
                        drawPhiAccessory(
                            accessory = spec.accessory,
                            accent = accentColor,
                            pulse = pulse,
                            scratchPath = accessoryPath
                        )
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

private fun DrawScope.drawPhiEye(
    cx: Float,
    cy: Float,
    rx: Float,
    ry: Float,
    lidHeight: Float,
    ink: Color,
    cream: Color,
    furBrush: Brush
) {
    drawOval(
        color = ink,
        topLeft = Offset(cx - rx, cy - ry),
        size = Size(rx * 2f, ry * 2f)
    )
    drawCircle(
        color = cream.copy(alpha = 0.92f),
        radius = 0.85f,
        center = Offset(cx + 1.05f, cy - 1.7f)
    )
    if (lidHeight > 0.1f) {
        drawRoundRect(
            brush = furBrush,
            topLeft = Offset(cx - 5.2f, cy - 6.4f),
            size = Size(10.4f, lidHeight),
            cornerRadius = CornerRadius(2.4f, 2.4f)
        )
    }
}

private fun DrawScope.drawEarEqualizerBars(
    cream: Color,
    spark: Color,
    intensity: Float,
    pulse: Float
) {
    val barRadius = CornerRadius(0.9f, 0.9f)
    val leftBars = listOf(
        Triple(57.5f, 47f, cream),
        Triple(58.5f, 51f, cream),
        Triple(59.5f, 55f, spark)
    )
    val rightBars = listOf(
        Triple(138.9f, 47f, cream),
        Triple(137.9f, 51f, cream),
        Triple(136.9f, 55f, spark)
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
    accent: Color,
    pulse: Float,
    scratchPath: Path
) {
    when (accessory) {
        "thoughts" -> {
            val bob = -1.5f * pulse
            val c = Color(0xFFA78BFA).copy(alpha = 0.9f)
            drawCircle(c, radius = 2.4f, center = Offset(163f, 50f + bob * 0.4f))
            drawCircle(c, radius = 3.6f, center = Offset(172f, 39f + bob * 0.7f))
            drawCircle(c, radius = 5.2f, center = Offset(184f, 26f + bob))
        }
        "sprout" -> {
            val green = Color(0xFF22C55E)
            val lightGreen = Color(0xFF4ADE80)
            withTransform({ translate(left = 170f, top = 38f) }) {
                scratchPath.reset()
                scratchPath.moveTo(0f, 14f)
                scratchPath.quadraticTo(-2f, -1f, 8f, -13f)
                drawPath(scratchPath, color = green, style = Stroke(width = 2f, cap = StrokeCap.Round))

                scratchPath.reset()
                scratchPath.moveTo(3f, -5f)
                scratchPath.quadraticTo(-16f, -18f, -10f, -1f)
                scratchPath.quadraticTo(-1f, 7f, 3f, -5f)
                scratchPath.close()
                drawPath(scratchPath, color = green)

                scratchPath.reset()
                scratchPath.moveTo(6f, -9f)
                scratchPath.quadraticTo(7f, -27f, 20f, -20f)
                scratchPath.quadraticTo(24f, -8f, 6f, -9f)
                scratchPath.close()
                drawPath(scratchPath, color = lightGreen)
            }
        }
        "reticle" -> {
            val cyan = Color(0xFF38BDF8).copy(alpha = 0.85f + 0.15f * pulse)
            withTransform({ translate(left = 170f, top = 40f) }) {
                drawCircle(cyan, radius = 9.5f, center = Offset.Zero, style = Stroke(width = 1.4f))
                drawLine(cyan, start = Offset(0f, -14f), end = Offset(0f, 14f), strokeWidth = 1.4f)
                drawLine(cyan, start = Offset(-14f, 0f), end = Offset(14f, 0f), strokeWidth = 1.4f)
                drawCircle(cyan, radius = 2.6f, center = Offset.Zero)
            }
        }
        "glyph" -> {
            val gold = Color(0xFFFBBF24)
            val sparkYellow = Color(0xFFFDE047)
            withTransform({ translate(left = 170f, top = 38f - 1.5f * pulse) }) {
                drawCircle(gold, radius = 7.5f, center = Offset.Zero, style = Stroke(width = 2.1f))
                drawLine(
                    color = gold,
                    start = Offset(0f, -14f),
                    end = Offset(0f, 14f),
                    strokeWidth = 2.1f,
                    cap = StrokeCap.Round
                )
                drawCircle(
                    color = sparkYellow.copy(alpha = 0.7f + 0.3f * pulse),
                    radius = 2.4f,
                    center = Offset(15f, -16f)
                )
            }
        }
        "speedlines" -> {
            val amber = Color(0xFFF59E0B).copy(alpha = 0.7f + 0.25f * pulse)
            val strokeW = 1.8f
            drawLine(amber, Offset(30f, 62f), Offset(8f, 62f), strokeW, cap = StrokeCap.Round)
            drawLine(amber, Offset(26f, 73f), Offset(0f, 73f), strokeW, cap = StrokeCap.Round)
            drawLine(amber, Offset(32f, 84f), Offset(12f, 84f), strokeW, cap = StrokeCap.Round)
            drawLine(amber, Offset(170f, 62f), Offset(192f, 62f), strokeW, cap = StrokeCap.Round)
            drawLine(amber, Offset(174f, 73f), Offset(200f, 73f), strokeW, cap = StrokeCap.Round)
            drawLine(amber, Offset(168f, 84f), Offset(188f, 84f), strokeW, cap = StrokeCap.Round)
        }
        "shield" -> {
            val shieldStroke = Color(0xFFF43F5E)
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
            val starColor = Color(0xFFFDE047).copy(alpha = 0.75f + 0.25f * pulse)
            drawFourPointStar(scratchPath, 172f, 46f, 12f, 3f, starColor)
            drawFourPointStar(scratchPath, 28f, 58f, 8f, 2f, starColor)
            drawFourPointStar(scratchPath, 190f, 77f, 5f, 1.3f, accent.copy(alpha = 0.9f))
        }
        "zs" -> {
            val slate = Color(0xFFCBD5E1).copy(alpha = 0.85f)
            drawVectorZ(scratchPath, 158f, 44f, 6.5f, slate, 1.6f)
            drawVectorZ(scratchPath, 170f, 30f, 8.5f, slate, 1.9f)
            drawVectorZ(scratchPath, 183f, 15f, 10.5f, slate, 2.2f)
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
