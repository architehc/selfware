package design.selfware.substrate.ui

import android.provider.Settings
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.launch

// MARK: - 1. Canonical Three-Scene Nano Banana Kinetic Waitscreen Contracts

/**
 * Three signature tactile-luxury horological kinetic waitscreen scenes distilled from the Nano Banana
 * master plates. Wire IDs match iOS SwiftUI (`NanoBananaWaitScene`) and Python stdlib showcase 1:1.
 */
enum class NanoBananaWaitScene(
    val wireId: String,
    val displayName: String,
    val tabLabel: String,
    val tabTestTag: String,
    val defaultHeadline: String,
    val defaultTelemetryCaption: String,
    val baseCycleDurationMs: Int,
    val surfaceHex: String,
    val surfaceAltHex: String,
    val inkHex: String,
    val mutedInkHex: String,
    val borderRuleHex: String,
    val claspAccentHex: String,
    val primaryAccentHex: String,
    val secondaryAccentHex: String,
    val tertiaryAccentHex: String,
    val waxCoreHex: String,
    val waxHighlightHex: String,
    val waxShadowHex: String
) {
    KALEIDO_FOX_WAX_PRESS_DAY(
        wireId = "kaleido_fox_wax_press_day",
        displayName = "Kaleido Wax-Press Chronometer · Day",
        tabLabel = "DAY · WAX PRESS",
        tabTestTag = "nano_banana_tab_day",
        defaultHeadline = "Engraving Sovereign Attestation Seal",
        defaultTelemetryCaption = "Swiss planetary escapement locked · Molten Venetian cinnabar press active",
        baseCycleDurationMs = 7200,
        surfaceHex = "#F4EFE4",
        surfaceAltHex = "#FAF7F0",
        inkHex = "#161513",
        mutedInkHex = "#433D33",
        borderRuleHex = "#6E4B11",
        claspAccentHex = "#1E5647",
        primaryAccentHex = "#19445C",
        secondaryAccentHex = "#1E5647",
        tertiaryAccentHex = "#9E7B2F",
        waxCoreHex = "#A62B22",
        waxHighlightHex = "#D6493E",
        waxShadowHex = "#5C140F"
    ),
    NOCTURNE_ASTROLABE_FOX_NIGHT(
        wireId = "nocturne_astrolabe_fox_night",
        displayName = "Nocturne Celestial Astrolabe · Night",
        tabLabel = "NIGHT · ASTROLABE",
        tabTestTag = "nano_banana_tab_night",
        defaultHeadline = "Aligning Nocturne Celestial Astrolabe",
        defaultTelemetryCaption = "3-axis armillary verniers synchronized · Low-blue circadian obsidian field",
        baseCycleDurationMs = 8000,
        surfaceHex = "#101210",
        surfaceAltHex = "#171A17",
        inkHex = "#ECE6D8",
        mutedInkHex = "#C5BCA9",
        borderRuleHex = "#7A6C4D",
        claspAccentHex = "#DFB45A",
        primaryAccentHex = "#DFB45A",
        secondaryAccentHex = "#72BEAA",
        tertiaryAccentHex = "#6E9BC5",
        waxCoreHex = "#E06D58",
        waxHighlightHex = "#DFB45A",
        waxShadowHex = "#5C140F"
    ),
    TENSOR_PRISM_CHRONOGRAPH(
        wireId = "tensor_prism_chronograph",
        displayName = "Guilloché Tensor Prism · Hydration",
        tabLabel = "HYDRATION · PRISM",
        tabTestTag = "nano_banana_tab_prism",
        defaultHeadline = "Hydrating Local GGUF Tensor Prism",
        defaultTelemetryCaption = "Endpoint Radar -> Local Stack Spawn -> GGUF Tensor Hydration -> ZDR Airlock Ready",
        baseCycleDurationMs = 6800,
        surfaceHex = "#101210",
        surfaceAltHex = "#171A17",
        inkHex = "#ECE6D8",
        mutedInkHex = "#C5BCA9",
        borderRuleHex = "#7A6C4D",
        claspAccentHex = "#DFB45A",
        primaryAccentHex = "#DFB45A",
        secondaryAccentHex = "#72BEAA",
        tertiaryAccentHex = "#6E9BC5",
        waxCoreHex = "#D6493E",
        waxHighlightHex = "#F4EFE4",
        waxShadowHex = "#19445C"
    );

    val surfaceColor: Color get() = NanoBananaColorAudit.parseComposeColor(surfaceHex)
    val surfaceAltColor: Color get() = NanoBananaColorAudit.parseComposeColor(surfaceAltHex)
    val inkColor: Color get() = NanoBananaColorAudit.parseComposeColor(inkHex)
    val mutedInkColor: Color get() = NanoBananaColorAudit.parseComposeColor(mutedInkHex)
    val borderRuleColor: Color get() = NanoBananaColorAudit.parseComposeColor(borderRuleHex)
    val claspAccentColor: Color get() = NanoBananaColorAudit.parseComposeColor(claspAccentHex)
    val primaryAccentColor: Color get() = NanoBananaColorAudit.parseComposeColor(primaryAccentHex)
    val secondaryAccentColor: Color get() = NanoBananaColorAudit.parseComposeColor(secondaryAccentHex)
    val tertiaryAccentColor: Color get() = NanoBananaColorAudit.parseComposeColor(tertiaryAccentHex)
    val waxCoreColor: Color get() = NanoBananaColorAudit.parseComposeColor(waxCoreHex)
    val waxHighlightColor: Color get() = NanoBananaColorAudit.parseComposeColor(waxHighlightHex)
    val waxShadowColor: Color get() = NanoBananaColorAudit.parseComposeColor(waxShadowHex)

    companion object {
        fun fromWireId(raw: String?): NanoBananaWaitScene? {
            val cleaned = raw?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() } ?: return null
            entries.firstOrNull { it.wireId == cleaned }?.let { return it }
            return when (cleaned) {
                "day", "wax_press", "kaleido_day" -> KALEIDO_FOX_WAX_PRESS_DAY
                "night", "astrolabe", "nocturne_night" -> NOCTURNE_ASTROLABE_FOX_NIGHT
                "prism", "hydration", "tensor_prism" -> TENSOR_PRISM_CHRONOGRAPH
                else -> null
            }
        }
    }
}

/** Kinetic cadence / horological flashiness speed tier selectable inside the Studio gallery. */
enum class NanoBananaKineticCadence(
    val wireId: String,
    val badgeLabel: String,
    val speedMultiplier: Double,
    val testTag: String
) {
    CALM_ARCHIVAL(
        wireId = "calm_archival",
        badgeLabel = "CALM ARCHIVAL 0.5x",
        speedMultiplier = 0.5,
        testTag = "nano_banana_cadence_calm_archival"
    ),
    HOROLOGICAL_FLASH(
        wireId = "horological_flash",
        badgeLabel = "HOROLOGICAL FLASH 1.0x",
        speedMultiplier = 1.0,
        testTag = "nano_banana_cadence_horological_flash"
    ),
    OVERDRIVE_STAMP(
        wireId = "overdrive_stamp",
        badgeLabel = "OVERDRIVE STAMP 1.6x",
        speedMultiplier = 1.6,
        testTag = "nano_banana_cadence_overdrive_stamp"
    );
}

/** Four sequential zero-egress runtime stages surfaced on the Tensor Prism Chronograph ribbon telemetry. */
enum class NanoBananaHydrationStage(
    val wireId: String,
    val label: String,
    val stageIndex: Int
) {
    ENDPOINT_RADAR("endpoint_radar", "Endpoint Radar", 0),
    LOCAL_STACK_SPAWN("local_stack_spawn", "Local Stack Spawn", 1),
    GGUF_TENSOR_HYDRATION("gguf_tensor_hydration", "GGUF Tensor Hydration", 2),
    ZDR_AIRLOCK_READY("zdr_airlock_ready", "ZDR Airlock Ready", 3);

    companion object {
        const val CANONICAL_TRAIL: String =
            "Endpoint Radar -> Local Stack Spawn -> GGUF Tensor Hydration -> ZDR Airlock Ready"

        fun forProgress(progress: Float?): NanoBananaHydrationStage {
            if (progress == null || !progress.isFinite()) return GGUF_TENSOR_HYDRATION
            val clamped = progress.coerceIn(0f, 1f)
            return when {
                clamped < 0.25f -> ENDPOINT_RADAR
                clamped < 0.55f -> LOCAL_STACK_SPAWN
                clamped < 0.90f -> GGUF_TENSOR_HYDRATION
                else -> ZDR_AIRLOCK_READY
            }
        }
    }
}

object NanoBananaTestTags {
    const val STUDIO_ROOT: String = "nano_banana_wait_studio_root"
    const val KINETIC_CANVAS: String = "nano_banana_kinetic_canvas"
    const val TAB_DAY: String = "nano_banana_tab_day"
    const val TAB_NIGHT: String = "nano_banana_tab_night"
    const val TAB_PRISM: String = "nano_banana_tab_prism"
    const val STAMP_TRIGGER: String = "nano_banana_stamp_trigger"
    const val TELEMETRY_STRIP: String = "nano_banana_telemetry_strip"
    const val CLOSE_BUTTON: String = "nano_banana_close_button"

    const val TELEMETRY_STRIP_TEXT: String =
        "0 B EGRESS · 60/120 HZ VECTOR · REDUCE-MOTION SAFE"
}

// MARK: - 2. Pure WCAG AAA Contrast, Luminance & Mineral HSV Luxury Verifier

@Immutable
data class NanoBananaHsv(val hueDeg: Double, val saturation: Double, val value: Double)

object NanoBananaColorAudit {
    fun parseRgbBytes(hex: String): Triple<Int, Int, Int> {
        val clean = hex.trim().removePrefix("#")
        require(clean.length == 6) { "Expected 6-digit RRGGBB hex, got: $hex" }
        val r = clean.substring(0, 2).toInt(16)
        val g = clean.substring(2, 4).toInt(16)
        val b = clean.substring(4, 6).toInt(16)
        return Triple(r, g, b)
    }

    fun parseComposeColor(hex: String): Color {
        val (r, g, b) = parseRgbBytes(hex)
        return Color(red = r, green = g, blue = b, alpha = 255)
    }

    fun relativeLuminance(hex: String): Double {
        val (r8, g8, b8) = parseRgbBytes(hex)
        fun linearize(channel8: Int): Double {
            val s = channel8 / 255.0
            return if (s <= 0.04045) s / 12.92 else ((s + 0.055) / 1.055).pow(2.4)
        }
        return 0.2126 * linearize(r8) + 0.7152 * linearize(g8) + 0.0722 * linearize(b8)
    }

    fun wcagContrastRatio(foregroundHex: String, backgroundHex: String): Double {
        val l1 = relativeLuminance(foregroundHex)
        val l2 = relativeLuminance(backgroundHex)
        val hi = max(l1, l2)
        val lo = min(l1, l2)
        return (hi + 0.05) / (lo + 0.05)
    }

    fun dayNightLuminanceSeparation(): Double {
        val dayLum = relativeLuminance(NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY.surfaceHex)
        val nightLum = relativeLuminance(NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT.surfaceHex)
        return abs(dayLum - nightLum)
    }

    fun toHsv(hex: String): NanoBananaHsv {
        val (r8, g8, b8) = parseRgbBytes(hex)
        val r = r8 / 255.0
        val g = g8 / 255.0
        val b = b8 / 255.0
        val cMax = max(r, max(g, b))
        val cMin = min(r, min(g, b))
        val delta = cMax - cMin
        val hue = when {
            delta <= 1e-9 -> 0.0
            cMax == r -> 60.0 * (((g - b) / delta) % 6.0)
            cMax == g -> 60.0 * (((b - r) / delta) + 2.0)
            else -> 60.0 * (((r - g) / delta) + 4.0)
        }.let { if (it < 0.0) it + 360.0 else it }
        val sat = if (cMax <= 1e-9) 0.0 else delta / cMax
        return NanoBananaHsv(hueDeg = hue, saturation = sat, value = cMax)
    }

    /**
     * Enforces mineral & metallic archival luxury palette discipline:
     * rejects synthetic casino-neon colors (`S > 0.85 && V > 0.88` or electric magenta/cyan neon).
     */
    fun isMineralLuxurySafe(hex: String): Boolean {
        val hsv = toHsv(hex)
        if (hsv.saturation > 0.85 && hsv.value > 0.88) return false
        val isElectricMagentaOrNeonGreen =
            (hsv.hueDeg in 275.0..335.0 || hsv.hueDeg in 95.0..145.0) &&
                hsv.saturation > 0.72 && hsv.value > 0.82
        return !isElectricMagentaOrNeonGreen
    }
}

// MARK: - 3. Deterministic Horological, Wax-Shockwave & Origami Fox Math Engine

@Immutable
data class NanoBananaPoint(val x: Double, val y: Double)

@Immutable
data class NanoBananaCaliperPose(
    val index: Int,
    val angleRad: Double,
    val pivot: NanoBananaPoint,
    val needleTip: NanoBananaPoint,
    val leftJawTip: NanoBananaPoint,
    val rightJawTip: NanoBananaPoint,
    val harmonicPulse: Double
)

@Immutable
data class NanoBananaPlanetaryGearPose(
    val index: Int,
    val center: NanoBananaPoint,
    val pitchRadius: Double,
    val toothCount: Int,
    val orbitAngleRad: Double,
    val spinAngleRad: Double,
    val isMajorSpokedWheel: Boolean
)

@Immutable
data class NanoBananaFoxFacet(
    val id: String,
    val vertices: List<NanoBananaPoint>,
    val shadeFactor: Double
)

@Immutable
data class NanoBananaGoldEmber(
    val index: Int,
    val position: NanoBananaPoint,
    val radius: Double,
    val alpha: Double
)

@Immutable
data class NanoBananaDispersionRibbon(
    val index: Int,
    val pigmentName: String,
    val rootHex: String,
    val tipHex: String,
    val polygon: List<NanoBananaPoint>
)

/**
 * Bit-exact normalized `[0.0, 1.0]` horological geometry engine shared across Compose, SwiftUI, and Python.
 */
object NanoBananaHorologicalMath {
    const val REDUCED_MOTION_KEYFRAME: Double = 0.25
    const val CALIPER_COUNT: Int = 8
    const val PLANETARY_GEAR_COUNT: Int = 8
    const val VERNIER_TICK_COUNT: Int = 120
    const val WAX_POOL_LOBES: Int = 10
    const val GOLD_GUILLOCHE_RING_COUNT: Int = 14
    const val FOX_CREST_FACET_COUNT: Int = 14
    const val GOLD_EMBER_COUNT: Int = 18

    private fun clampUnit(v: Double, lo: Double = 0.02, hi: Double = 0.98): Double =
        min(hi, max(lo, v))

    fun wrapUnitPhase(rawPhase: Double): Double {
        if (!rawPhase.isFinite()) return REDUCED_MOTION_KEYFRAME
        val wrapped = rawPhase - floor(rawPhase)
        return if (wrapped >= 1.0) 0.0 else max(0.0, wrapped)
    }

    /**
     * Resolves deterministic render phase:
     * - If `reduceMotion` or `thermalCritical` is true, locks cleanly to [REDUCED_MOTION_KEYFRAME] (`0.25`)
     *   with zero oscillation (unless an explicit `deterministicPhaseOverride` is supplied by unit tests).
     * - Otherwise applies `deterministicPhaseOverride` if finite, or wraps `clockPhase * speedMultiplier`.
     */
    fun resolvePhase(
        clockPhase: Double,
        reduceMotion: Boolean,
        thermalCritical: Boolean = false,
        deterministicPhaseOverride: Double? = null,
        speedMultiplier: Double = 1.0
    ): Double {
        if (deterministicPhaseOverride != null && deterministicPhaseOverride.isFinite()) {
            return wrapUnitPhase(deterministicPhaseOverride)
        }
        if (reduceMotion || thermalCritical) {
            return REDUCED_MOTION_KEYFRAME
        }
        val mult = if (speedMultiplier.isFinite() && speedMultiplier > 0.0) speedMultiplier else 1.0
        return wrapUnitPhase(clockPhase * mult)
    }

    /** Layer 1: 8 radial brass compass calipers pulsing in harmonic lock around the mitered frame. */
    fun radialCalipers(
        phase: Double,
        reduceMotion: Boolean = false
    ): List<NanoBananaCaliperPose> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val tau = 2.0 * PI * p
        return List(CALIPER_COUNT) { idx ->
            val angle = -PI / 2.0 + idx * (2.0 * PI / CALIPER_COUNT.toDouble())
            val pulse = 0.008 * sin(tau + idx * (PI / 4.0))
            val pivotR = 0.438 + pulse
            val needleR = 0.308 + pulse * 0.65
            val jawR = 0.362 + pulse * 0.8
            val jawSpread = 0.082
            NanoBananaCaliperPose(
                index = idx,
                angleRad = angle,
                pivot = NanoBananaPoint(
                    clampUnit(0.5 + pivotR * cos(angle)),
                    clampUnit(0.5 + pivotR * sin(angle))
                ),
                needleTip = NanoBananaPoint(
                    clampUnit(0.5 + needleR * cos(angle)),
                    clampUnit(0.5 + needleR * sin(angle))
                ),
                leftJawTip = NanoBananaPoint(
                    clampUnit(0.5 + jawR * cos(angle - jawSpread)),
                    clampUnit(0.5 + jawR * sin(angle - jawSpread))
                ),
                rightJawTip = NanoBananaPoint(
                    clampUnit(0.5 + jawR * cos(angle + jawSpread)),
                    clampUnit(0.5 + jawR * sin(angle + jawSpread))
                ),
                harmonicPulse = pulse
            )
        }
    }

    /** Layer 2: Prussian-cobalt triple-sine guilloché ring rotating smoothly clockwise. */
    fun guillocheWavePoints(
        waveIndex: Int,
        phase: Double,
        reduceMotion: Boolean = false,
        sampleCount: Int = 144
    ): List<NanoBananaPoint> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val count = max(36, sampleCount)
        val rot = 2.0 * PI * p
        val phaseShift = (waveIndex % 3) * (2.0 * PI / 3.0)
        return List(count) { i ->
            val theta = (i.toDouble() / count.toDouble()) * 2.0 * PI
            val r = 0.352 + 0.011 * sin(24.0 * (theta - rot * 0.35) + phaseShift)
            NanoBananaPoint(
                clampUnit(0.5 + r * cos(theta)),
                clampUnit(0.5 + r * sin(theta))
            )
        }
    }

    /** Layer 3: 8 satellite Swiss escapement brass gears orbiting counter-clockwise around the ring gear. */
    fun planetaryEscapementGears(
        phase: Double,
        reduceMotion: Boolean = false
    ): List<NanoBananaPlanetaryGearPose> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val orbitShift = -2.0 * PI * p * 0.5
        val orbitRadius = 0.292
        return List(PLANETARY_GEAR_COUNT) { idx ->
            val isMajor = (idx % 2 == 1)
            val baseAngle = -PI / 2.0 + idx * (2.0 * PI / PLANETARY_GEAR_COUNT.toDouble())
            val orbitAngle = baseAngle + orbitShift
            val pitchR = if (isMajor) 0.044 else 0.028
            val teeth = if (isMajor) 16 else 11
            val gearRatio = if (isMajor) 4.0 else -6.0
            val spin = gearRatio * 2.0 * PI * p + idx * 0.4
            NanoBananaPlanetaryGearPose(
                index = idx,
                center = NanoBananaPoint(
                    clampUnit(0.5 + orbitRadius * cos(orbitAngle)),
                    clampUnit(0.5 + orbitRadius * sin(orbitAngle))
                ),
                pitchRadius = pitchR,
                toothCount = teeth,
                orbitAngleRad = orbitAngle,
                spinAngleRad = spin,
                isMajorSpokedWheel = isMajor
            )
        }
    }

    /** Layer 4a: Molten Venetian cinnabar 10-lobe sealing-wax pool contour. */
    fun moltenWaxPoolContour(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Boolean = false,
        sampleCount: Int = 100
    ): List<NanoBananaPoint> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val imp = if (reduceMotion) 0.0 else stampImpulse.coerceIn(0.0, 1.0)
        val count = max(40, sampleCount)
        val tau = 2.0 * PI * p
        val pressSquash = 1.0 + 0.045 * sin(PI * imp)
        return List(count) { i ->
            val theta = (i.toDouble() / count.toDouble()) * 2.0 * PI
            val lobeWave = 0.014 * sin(WAX_POOL_LOBES.toDouble() * theta + 0.35 * sin(tau))
            val secondary = 0.006 * cos(5.0 * theta - tau)
            val r = (0.192 + lobeWave + secondary) * pressSquash
            NanoBananaPoint(
                clampUnit(0.5 + r * cos(theta)),
                clampUnit(0.5 + r * sin(theta))
            )
        }
    }

    /** Layer 4b: Golden shockwave ripple radius propagating outward across the 14 wavy gold guilloché rings. */
    fun waxShockwaveRadius(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Boolean = false
    ): Double {
        if (reduceMotion) return 0.215
        val imp = stampImpulse.coerceIn(0.0, 1.0)
        if (imp > 0.001) {
            return 0.165 + 0.185 * imp
        }
        val p = wrapUnitPhase(phase)
        return 0.165 + 0.170 * p
    }

    /** Layer 4c: 14 concentric wavy gold-leaf guilloché rings modulated by the molten-wax shockwave. */
    fun wavyGoldGuillocheRing(
        ringIndex: Int,
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Boolean = false,
        sampleCount: Int = 96
    ): List<NanoBananaPoint> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val idx = ringIndex.coerceIn(0, GOLD_GUILLOCHE_RING_COUNT - 1)
        val count = max(36, sampleCount)
        val baseR = 0.198 + idx * 0.0062
        val shockR = waxShockwaveRadius(p, stampImpulse, reduceMotion)
        val distToShock = abs(baseR - shockR)
        val shockBoost = if (reduceMotion) 0.0 else max(0.0, 1.0 - distToShock / 0.035) * 0.0045
        val rot = 2.0 * PI * p * 0.25
        return List(count) { i ->
            val theta = (i.toDouble() / count.toDouble()) * 2.0 * PI
            val wave = (0.0028 + shockBoost) * sin(28.0 * theta + idx * 0.55 + rot)
            val r = baseR + wave
            NanoBananaPoint(
                clampUnit(0.5 + r * cos(theta)),
                clampUnit(0.5 + r * sin(theta))
            )
        }
    }

    /** Layer 4d: Exact 14-facet geometric origami Fox crest stamped in gold leaf at the center of the wax seal. */
    fun origamiFoxCrestFacets(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Boolean = false
    ): List<NanoBananaFoxFacet> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val imp = if (reduceMotion) 0.0 else stampImpulse.coerceIn(0.0, 1.0)
        val breathe = if (reduceMotion) 1.0 else (1.0 + 0.015 * sin(2.0 * PI * p) - 0.05 * sin(PI * imp))
        fun tx(nx: Double, ny: Double): NanoBananaPoint {
            val sx = 0.5 + (nx - 0.5) * breathe
            val sy = 0.5 + (ny - 0.5) * breathe
            return NanoBananaPoint(clampUnit(sx), clampUnit(sy))
        }

        // Canonical local fox coordinates centered around (0.5, 0.5) inside radius <= 0.145
        return listOf(
            // 1. Left outer ear
            NanoBananaFoxFacet("ear_outer_left", listOf(tx(0.422, 0.392), tx(0.436, 0.448), tx(0.456, 0.432)), 0.92),
            // 2. Left inner ear
            NanoBananaFoxFacet("ear_inner_left", listOf(tx(0.428, 0.404), tx(0.442, 0.444), tx(0.452, 0.434)), 0.72),
            // 3. Right outer ear
            NanoBananaFoxFacet("ear_outer_right", listOf(tx(0.578, 0.392), tx(0.544, 0.432), tx(0.564, 0.448)), 1.00),
            // 4. Right inner ear
            NanoBananaFoxFacet("ear_inner_right", listOf(tx(0.572, 0.404), tx(0.548, 0.434), tx(0.558, 0.444)), 0.76),
            // 5. Brow diamond
            NanoBananaFoxFacet("brow_diamond", listOf(tx(0.500, 0.424), tx(0.464, 0.452), tx(0.500, 0.474), tx(0.536, 0.452)), 0.98),
            // 6. Left temple facet
            NanoBananaFoxFacet("temple_left", listOf(tx(0.436, 0.448), tx(0.418, 0.482), tx(0.464, 0.452)), 0.84),
            // 7. Right temple facet
            NanoBananaFoxFacet("temple_right", listOf(tx(0.564, 0.448), tx(0.536, 0.452), tx(0.582, 0.482)), 0.95),
            // 8. Nasal bridge
            NanoBananaFoxFacet("nasal_bridge", listOf(tx(0.500, 0.474), tx(0.484, 0.518), tx(0.500, 0.532), tx(0.516, 0.518)), 1.00),
            // 9. Left cheek plane
            NanoBananaFoxFacet("cheek_left", listOf(tx(0.418, 0.482), tx(0.464, 0.452), tx(0.484, 0.518), tx(0.448, 0.512)), 0.78),
            // 10. Right cheek plane
            NanoBananaFoxFacet("cheek_right", listOf(tx(0.582, 0.482), tx(0.552, 0.512), tx(0.516, 0.518), tx(0.536, 0.452)), 0.89),
            // 11. Chest shield
            NanoBananaFoxFacet("chest_shield", listOf(tx(0.470, 0.528), tx(0.500, 0.536), tx(0.530, 0.528), tx(0.500, 0.576)), 0.96),
            // 12. Left foreleg pillar
            NanoBananaFoxFacet("foreleg_left", listOf(tx(0.466, 0.536), tx(0.488, 0.566), tx(0.484, 0.614), tx(0.456, 0.614)), 0.82),
            // 13. Right foreleg pillar
            NanoBananaFoxFacet("foreleg_right", listOf(tx(0.534, 0.536), tx(0.544, 0.614), tx(0.516, 0.614), tx(0.512, 0.566)), 0.90),
            // 14. Faceted right tail plume
            NanoBananaFoxFacet("tail_plume", listOf(tx(0.540, 0.598), tx(0.588, 0.534), tx(0.602, 0.566), tx(0.566, 0.612)), 0.94)
        )
    }

    /** Layer 4e: 18 drifting 24k gold-leaf spark embers around the molten wax press. */
    fun goldLeafEmbers(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Boolean = false
    ): List<NanoBananaGoldEmber> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val imp = if (reduceMotion) 0.0 else stampImpulse.coerceIn(0.0, 1.0)
        return List(GOLD_EMBER_COUNT) { idx ->
            val goldenAngle = idx * 2.399963229728653
            val radialCycle = ((p + idx * 0.0618) % 1.0)
            val r = 0.185 + 0.155 * radialCycle + 0.045 * imp
            val theta = goldenAngle + 0.45 * sin(2.0 * PI * p + idx)
            val alpha = (1.0 - radialCycle * 0.72).coerceIn(0.18, 0.95)
            NanoBananaGoldEmber(
                index = idx,
                position = NanoBananaPoint(
                    clampUnit(0.5 + r * cos(theta)),
                    clampUnit(0.5 + r * sin(theta))
                ),
                radius = 0.0032 + (idx % 3) * 0.0014 + 0.0018 * imp,
                alpha = alpha
            )
        }
    }

    /** Nocturne Scene: 3-axis tilted 3D armillary astrolabe orbital ellipses (0..2). */
    fun astrolabeArmillaryRing(
        axisIndex: Int,
        phase: Double,
        reduceMotion: Boolean = false,
        sampleCount: Int = 96
    ): List<NanoBananaPoint> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val count = max(36, sampleCount)
        val idx = abs(axisIndex) % 3
        val majorR = 0.365 - idx * 0.048
        val minorRatio = when (idx) {
            0 -> 0.56 + 0.08 * cos(2.0 * PI * p)
            1 -> 0.48 + 0.10 * sin(2.0 * PI * p + 1.0)
            else -> 0.64 - 0.07 * sin(2.0 * PI * p)
        }
        val dir = if (idx % 2 == 0) 1.0 else -1.0
        val tilt = (idx * PI / 3.0) + dir * 2.0 * PI * p * 0.5
        val cosT = cos(tilt)
        val sinT = sin(tilt)
        return List(count) { i ->
            val u = (i.toDouble() / count.toDouble()) * 2.0 * PI
            val lx = majorR * cos(u)
            val ly = majorR * minorRatio * sin(u)
            NanoBananaPoint(
                clampUnit(0.5 + lx * cosT - ly * sinT),
                clampUnit(0.5 + lx * sinT + ly * cosT)
            )
        }
    }

    /** Nocturne Scene: Sweeping radar alidade vernier needle endpoint. */
    fun astrolabeAlidadeEndpoint(
        phase: Double,
        reduceMotion: Boolean = false
    ): NanoBananaPoint {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val angle = -PI / 3.0 + 2.0 * PI * p
        val r = 0.415
        return NanoBananaPoint(
            clampUnit(0.5 + r * cos(angle)),
            clampUnit(0.5 + r * sin(angle))
        )
    }

    /** Hydration Scene: 12-vertex chamfered optical crystal prism rotating subtly on the chronograph turbine. */
    fun prismCrystalVertices(
        phase: Double,
        reduceMotion: Boolean = false
    ): List<NanoBananaPoint> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val rot = 0.12 * sin(2.0 * PI * p)
        val radius = 0.195
        return List(12) { i ->
            val theta = rot + i * (2.0 * PI / 12.0)
            NanoBananaPoint(
                clampUnit(0.5 + radius * cos(theta)),
                clampUnit(0.5 + radius * sin(theta))
            )
        }
    }

    /** Hydration Scene: 4 dispersing Kaleido mineral pigment ribbons fanning across the bottom-right obsidian field. */
    fun prismDispersionRibbons(
        phase: Double,
        phaseProgress: Double? = null,
        reduceMotion: Boolean = false
    ): List<NanoBananaDispersionRibbon> {
        val p = if (reduceMotion) REDUCED_MOTION_KEYFRAME else wrapUnitPhase(phase)
        val reach = phaseProgress?.takeIf { it.isFinite() }?.coerceIn(0.25, 1.0) ?: 1.0
        val specs = listOf(
            Triple("Venetian Cinnabar", "#A62B22", "#D6493E"),
            Triple("Horological Gold", "#C89B3C", "#DFB45A"),
            Triple("Verdigris Celadon", "#1E5647", "#72BEAA"),
            Triple("Prussian Ultramarine", "#19445C", "#6E9BC5")
        )
        // Fan angles from +10 deg to +66 deg (pointing into bottom-right obsidian half)
        return specs.mapIndexed { idx, (name, rootHex, tipHex) ->
            val shimmer = if (reduceMotion) 0.0 else 0.018 * sin(2.0 * PI * p + idx * 0.85)
            val baseAngleDeg = 11.0 + idx * 17.5
            val a0 = (baseAngleDeg - 3.2) * (PI / 180.0) + shimmer
            val a1 = (baseAngleDeg + 5.8) * (PI / 180.0) + shimmer
            val innerR = 0.145
            val outerR = 0.195 + 0.285 * reach
            val poly = listOf(
                NanoBananaPoint(clampUnit(0.5 + innerR * cos(a0)), clampUnit(0.5 + innerR * sin(a0))),
                NanoBananaPoint(clampUnit(0.5 + outerR * cos(a0 - 0.025)), clampUnit(0.5 + outerR * sin(a0 - 0.025))),
                NanoBananaPoint(clampUnit(0.5 + outerR * cos(a1 + 0.025)), clampUnit(0.5 + outerR * sin(a1 + 0.025))),
                NanoBananaPoint(clampUnit(0.5 + innerR * cos(a1)), clampUnit(0.5 + innerR * sin(a1)))
            )
            NanoBananaDispersionRibbon(
                index = idx,
                pigmentName = name,
                rootHex = rootHex,
                tipHex = tipHex,
                polygon = poly
            )
        }
    }
}

// MARK: - 4. System Accessibility Motion Detector & Neo-Archival UI Chrome Helpers

@Composable
private fun rememberSystemReduceMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        runCatching {
            val scale = Settings.Global.getFloat(
                context.contentResolver,
                Settings.Global.ANIMATOR_DURATION_SCALE,
                1f
            )
            scale == 0f
        }.getOrDefault(false)
    }
}

/**
 * Neo-Archival sharp rectangular box (`0-2dp` corner radius) with a hard `2dp` offset letterpress shadow.
 */
@Composable
private fun NeoArchivalPlateButton(
    label: String,
    selected: Boolean,
    surfaceColor: Color,
    inkColor: Color,
    accentColor: Color,
    borderColor: Color,
    testTag: String,
    onClick: () -> Unit,
    expandWidth: Boolean = false,
    modifier: Modifier = Modifier
) {
    val shape = RoundedCornerShape(1.dp)
    val fill = if (selected) accentColor.copy(alpha = 0.20f) else surfaceColor
    val stroke = if (selected) accentColor else borderColor
    val strokeW = if (selected) 1.8.dp else 1.dp
    val plateWidthMod = if (expandWidth) Modifier.fillMaxWidth() else Modifier

    Box(modifier = modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)) {
        // Hard 2dp offset letterpress shadow
        Box(
            modifier = Modifier
                .matchParentSize()
                .offset(x = 2.dp, y = 2.dp)
                .background(stroke.copy(alpha = 0.55f), shape)
        )
        Box(
            modifier = plateWidthMod
                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                .background(fill, shape)
                .border(strokeW, stroke, shape)
                .testTag(testTag)
                .semantics {
                    role = Role.Tab
                    this.selected = selected
                }
                .clickable(onClick = onClick)
                .padding(horizontal = 10.dp, vertical = 10.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = label,
                color = inkColor,
                fontSize = 11.sp,
                fontWeight = if (selected) FontWeight.Bold else FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

// MARK: - 5. Reusable Inline / Overlay Kinetic Waitscreen Component (`NanoBananaKineticWaitCanvas`)

@Composable
fun NanoBananaKineticWaitCanvas(
    scene: NanoBananaWaitScene = NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY,
    phaseProgress: Float? = null,
    statusHeadline: String = scene.defaultHeadline,
    telemetryCaption: String = scene.defaultTelemetryCaption,
    reduceMotionOverride: Boolean? = null,
    deterministicPhaseOverride: Float? = null,
    thermalCritical: Boolean = false,
    cadence: NanoBananaKineticCadence = NanoBananaKineticCadence.HOROLOGICAL_FLASH,
    stampImpulseProgress: Float = 0f,
    modifier: Modifier = Modifier
) {
    val systemReduceMotion = rememberSystemReduceMotion()
    val effectiveReduceMotion = (reduceMotionOverride ?: systemReduceMotion) || thermalCritical

    val clockPhase: Double = if (effectiveReduceMotion || deterministicPhaseOverride != null) {
        NanoBananaHorologicalMath.REDUCED_MOTION_KEYFRAME
    } else {
        val durationMs = max(
            1200,
            (scene.baseCycleDurationMs / cadence.speedMultiplier).roundToInt()
        )
        val transition = rememberInfiniteTransition(label = "nano_banana_${scene.wireId}")
        val anim by transition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = durationMs, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "nano_banana_phase_${scene.wireId}"
        )
        anim.toDouble()
    }

    val resolvedPhase = NanoBananaHorologicalMath.resolvePhase(
        clockPhase = clockPhase,
        reduceMotion = effectiveReduceMotion,
        thermalCritical = thermalCritical,
        deterministicPhaseOverride = deterministicPhaseOverride?.toDouble(),
        speedMultiplier = 1.0
    )

    val clampedProgress = phaseProgress?.takeIf { it.isFinite() && it >= 0f }?.coerceIn(0f, 1f)
    val activeStage = NanoBananaHydrationStage.forProgress(clampedProgress)
    val frameShape = RoundedCornerShape(1.dp)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(scene.surfaceColor, frameShape)
            .border(1.5.dp, scene.borderRuleColor, frameShape)
            .padding(14.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        val a11yDesc = buildString {
            append("${scene.displayName}. $statusHeadline. ")
            append(
                if (effectiveReduceMotion) {
                    "Static horological keyframe (Reduce Motion active)."
                } else {
                    "60 to 120 Hz multi-layer kinetic engraving."
                }
            )
        }

        Canvas(
            modifier = Modifier
                .widthIn(max = 420.dp)
                .fillMaxWidth()
                .aspectRatio(1f)
                .background(scene.surfaceAltColor, frameShape)
                .border(1.dp, scene.borderRuleColor, frameShape)
                .semantics { contentDescription = a11yDesc }
                .testTag(NanoBananaTestTags.KINETIC_CANVAS)
        ) {
            when (scene) {
                NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY ->
                    drawKaleidoWaxPressDay(
                        phase = resolvedPhase,
                        stampImpulse = stampImpulseProgress.toDouble(),
                        reduceMotion = effectiveReduceMotion
                    )
                NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT ->
                    drawNocturneAstrolabeNight(
                        phase = resolvedPhase,
                        stampImpulse = stampImpulseProgress.toDouble(),
                        reduceMotion = effectiveReduceMotion
                    )
                NanoBananaWaitScene.TENSOR_PRISM_CHRONOGRAPH ->
                    drawTensorPrismChronograph(
                        phase = resolvedPhase,
                        phaseProgress = clampedProgress?.toDouble(),
                        stampImpulse = stampImpulseProgress.toDouble(),
                        reduceMotion = effectiveReduceMotion
                    )
            }
        }

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .semantics { liveRegion = LiveRegionMode.Polite },
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(5.dp)
        ) {
            Text(
                text = statusHeadline,
                color = scene.inkColor,
                fontSize = 18.sp,
                fontWeight = FontWeight.Bold,
                fontFamily = FontFamily.Serif,
                textAlign = TextAlign.Center,
                modifier = Modifier.semantics { heading() }
            )
            Text(
                text = telemetryCaption,
                color = scene.mutedInkColor,
                fontSize = 12.sp,
                fontFamily = FontFamily.Monospace,
                lineHeight = 17.sp,
                textAlign = TextAlign.Center
            )

            if (scene == NanoBananaWaitScene.TENSOR_PRISM_CHRONOGRAPH || clampedProgress != null) {
                val stageSummary = if (clampedProgress != null) {
                    val pct = (clampedProgress * 100f).roundToInt()
                    "${activeStage.label.uppercase(Locale.US)} · $pct% MEASURED"
                } else {
                    "${activeStage.label.uppercase(Locale.US)} · INDETERMINATE STREAM"
                }
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 4.dp)
                        .background(scene.surfaceAltColor, frameShape)
                        .border(1.dp, scene.borderRuleColor, frameShape)
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    contentAlignment = Alignment.Center
                ) {
                    Text(
                        text = stageSummary,
                        color = scene.inkColor,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        fontFamily = FontFamily.Monospace,
                        textAlign = TextAlign.Center
                    )
                }
            }
        }
    }
}

// MARK: - 6. Interactive Full-Screen Studio / Gallery Sheet (`NanoBananaWaitScreenStudioSheet`)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NanoBananaWaitScreenStudioSheet(
    initialScene: NanoBananaWaitScene = NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY,
    initialCadence: NanoBananaKineticCadence = NanoBananaKineticCadence.HOROLOGICAL_FLASH,
    phaseProgress: Float? = null,
    reduceMotionOverride: Boolean? = null,
    deterministicPhaseOverride: Float? = null,
    thermalCritical: Boolean = false,
    onClose: () -> Unit = {},
    modifier: Modifier = Modifier
) {
    var selectedScene by remember { mutableStateOf(initialScene) }
    var selectedCadence by remember { mutableStateOf(initialCadence) }
    var stampCount by remember { mutableIntStateOf(0) }
    val stampAnim = remember { Animatable(0f) }
    val coroutineScope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val systemReduceMotion = rememberSystemReduceMotion()
    val effectiveReduceMotion = (reduceMotionOverride ?: systemReduceMotion) || thermalCritical

    val surface = selectedScene.surfaceColor
    val surfaceAlt = selectedScene.surfaceAltColor
    val ink = selectedScene.inkColor
    val muted = selectedScene.mutedInkColor
    val borderRule = selectedScene.borderRuleColor
    val accent = selectedScene.primaryAccentColor
    val sharpShape = RoundedCornerShape(1.dp)

    // Compose P3 rule: opaque edge-to-edge background BEFORE .safeDrawingPadding()
    Box(
        modifier = modifier
            .fillMaxSize()
            .background(surface)
            .safeDrawingPadding()
            .testTag(NanoBananaTestTags.STUDIO_ROOT)
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 14.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            // Architectural Masthead + Close Button
            Row(
                modifier = Modifier
                    .widthIn(max = 620.dp)
                    .fillMaxWidth()
                    .background(surfaceAlt, sharpShape)
                    .border(1.5.dp, borderRule, sharpShape)
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "NANO BANANA · KINETIC CHRONOMETER STUDIO",
                        color = muted,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace
                    )
                    Text(
                        text = selectedScene.displayName,
                        color = ink,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Serif,
                        modifier = Modifier.semantics { heading() }
                    )
                }

                NeoArchivalPlateButton(
                    label = "CLOSE [X]",
                    selected = false,
                    surfaceColor = surface,
                    inkColor = ink,
                    accentColor = accent,
                    borderColor = borderRule,
                    testTag = NanoBananaTestTags.CLOSE_BUTTON,
                    onClick = onClose
                )
            }

            // Top Scene Switcher Tabs
            Row(
                modifier = Modifier
                    .widthIn(max = 620.dp)
                    .fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                NanoBananaWaitScene.entries.forEach { candidate ->
                    NeoArchivalPlateButton(
                        label = candidate.tabLabel,
                        selected = selectedScene == candidate,
                        surfaceColor = surfaceAlt,
                        inkColor = ink,
                        accentColor = accent,
                        borderColor = borderRule,
                        testTag = candidate.tabTestTag,
                        onClick = { selectedScene = candidate },
                        expandWidth = true,
                        modifier = Modifier.weight(1f)
                    )
                }
            }

            // Kinetic Cadence / Flashiness Selector
            FlowRow(
                modifier = Modifier
                    .widthIn(max = 620.dp)
                    .fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                NanoBananaKineticCadence.entries.forEach { tier ->
                    NeoArchivalPlateButton(
                        label = tier.badgeLabel,
                        selected = selectedCadence == tier,
                        surfaceColor = surfaceAlt,
                        inkColor = ink,
                        accentColor = selectedScene.claspAccentColor,
                        borderColor = borderRule,
                        testTag = tier.testTag,
                        onClick = { selectedCadence = tier }
                    )
                }
            }

            // Main Multi-Layer 60/120 Hz Vector Kinetic Waitscreen Canvas
            NanoBananaKineticWaitCanvas(
                scene = selectedScene,
                phaseProgress = phaseProgress,
                statusHeadline = selectedScene.defaultHeadline,
                telemetryCaption = selectedScene.defaultTelemetryCaption,
                reduceMotionOverride = reduceMotionOverride,
                deterministicPhaseOverride = deterministicPhaseOverride,
                thermalCritical = thermalCritical,
                cadence = selectedCadence,
                stampImpulseProgress = stampAnim.value,
                modifier = Modifier.widthIn(max = 620.dp)
            )

            // Interactive Molten-Wax Shockwave & Gold-Leaf Spark Impulse Trigger
            Box(
                modifier = Modifier
                    .widthIn(max = 620.dp)
                    .fillMaxWidth()
                    .sizeIn(minHeight = 48.dp)
            ) {
                Box(
                    modifier = Modifier
                        .matchParentSize()
                        .offset(x = 2.dp, y = 2.dp)
                        .background(borderRule.copy(alpha = 0.65f), sharpShape)
                )
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .sizeIn(minHeight = 48.dp)
                        .background(selectedScene.waxCoreColor, sharpShape)
                        .border(1.8.dp, borderRule, sharpShape)
                        .clickable {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            stampCount += 1
                            if (!effectiveReduceMotion) {
                                coroutineScope.launch {
                                    stampAnim.snapTo(0.02f)
                                    stampAnim.animateTo(
                                        targetValue = 1f,
                                        animationSpec = tween(
                                            durationMillis = 760,
                                            easing = FastOutSlowInEasing
                                        )
                                    )
                                    stampAnim.snapTo(0f)
                                }
                            }
                        }
                        .testTag(NanoBananaTestTags.STAMP_TRIGGER)
                        .semantics { role = Role.Button }
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    contentAlignment = Alignment.Center
                ) {
                    val stampText = if (stampCount > 0) {
                        "STAMP FOX SEAL · EMBOSSED #$stampCount"
                    } else {
                        "STAMP FOX SEAL"
                    }
                    Text(
                        text = stampText,
                        color = Color(0xFFFAF7F0),
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace,
                        textAlign = TextAlign.Center
                    )
                }
            }

            // Live Zero-Egress Horological Telemetry Strip
            Box(
                modifier = Modifier
                    .widthIn(max = 620.dp)
                    .fillMaxWidth()
                    .background(surfaceAlt, sharpShape)
                    .border(1.dp, borderRule, sharpShape)
                    .padding(horizontal = 12.dp, vertical = 8.dp)
                    .testTag(NanoBananaTestTags.TELEMETRY_STRIP),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    text = NanoBananaTestTags.TELEMETRY_STRIP_TEXT,
                    color = ink,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    textAlign = TextAlign.Center
                )
            }

            Spacer(modifier = Modifier.height(6.dp))
        }
    }
}

// MARK: - 7. Multi-Layer 60/120 Hz Horological Canvas Renderers (Distilled from Nano Banana Plates)

private fun DrawScope.toSquarePx(pt: NanoBananaPoint): Offset {
    val side = min(size.width, size.height)
    val ox = (size.width - side) * 0.5f
    val oy = (size.height - side) * 0.5f
    return Offset(ox + (pt.x * side).toFloat(), oy + (pt.y * side).toFloat())
}

private fun DrawScope.buildPolygonPath(points: List<NanoBananaPoint>, closed: Boolean = true): Path {
    val path = Path()
    if (points.isEmpty()) return path
    val first = toSquarePx(points.first())
    path.moveTo(first.x, first.y)
    for (i in 1 until points.size) {
        val p = toSquarePx(points[i])
        path.lineTo(p.x, p.y)
    }
    if (closed) path.close()
    return path
}

/**
 * Scene 1: `kaleido_fox_wax_press_day` — Cotton-vellum field, mitered verdigris/brass clasps,
 * 8 radial brass calipers, Prussian-cobalt guilloché wave, 8 planetary escapement gears,
 * 14 wavy gold-leaf guilloché rings, molten Venetian cinnabar wax stamp, and 14-facet origami Fox crest.
 */
private fun DrawScope.drawKaleidoWaxPressDay(
    phase: Double,
    stampImpulse: Double,
    reduceMotion: Boolean
) {
    val side = min(size.width, size.height)
    val center = Offset(size.width * 0.5f, size.height * 0.5f)

    val vellum = Color(0xFFF4EFE4)
    val vellumHi = Color(0xFFFAF7F0)
    val verdigris = Color(0xFF1E5647)
    val cobalt = Color(0xFF19445C)
    val brassLight = Color(0xFFC89B3C)
    val brassMid = Color(0xFF9E7B2F)
    val brassDark = Color(0xFF6E4B11)
    val waxCore = Color(0xFFA62B22)
    val waxHi = Color(0xFFD6493E)
    val waxShadow = Color(0xFF5C140F)
    val goldLeaf = Color(0xFFDFB45A)

    drawRect(
        brush = Brush.radialGradient(
            colors = listOf(vellumHi, vellum),
            center = center,
            radius = side * 0.65f
        )
    )

    // Layer 1a: Mitered double architectural frame + verdigris corner clasps
    val padOuter = side * 0.042f
    val padInner = side * 0.068f
    drawRect(
        color = brassDark,
        topLeft = Offset(padOuter, padOuter),
        size = Size(size.width - padOuter * 2f, size.height - padOuter * 2f),
        style = Stroke(width = max(1.2f, side * 0.0035f))
    )
    drawRect(
        color = verdigris.copy(alpha = 0.85f),
        topLeft = Offset(padInner, padInner),
        size = Size(size.width - padInner * 2f, size.height - padInner * 2f),
        style = Stroke(width = max(1f, side * 0.0025f))
    )

    // 4 Mitered corner verdigris triangles + diagonal brass clasp straps
    val claspSpan = side * 0.088f
    val corners = listOf(
        Triple(Offset(padOuter, padOuter), 1f, 1f),
        Triple(Offset(size.width - padOuter, padOuter), -1f, 1f),
        Triple(Offset(padOuter, size.height - padOuter), 1f, -1f),
        Triple(Offset(size.width - padOuter, size.height - padOuter), -1f, -1f)
    )
    corners.forEach { (origin, sx, sy) ->
        val tri = Path().apply {
            moveTo(origin.x, origin.y)
            lineTo(origin.x + sx * claspSpan, origin.y)
            lineTo(origin.x, origin.y + sy * claspSpan)
            close()
        }
        drawPath(path = tri, color = verdigris)
        drawPath(path = tri, color = brassDark, style = Stroke(width = max(1f, side * 0.0024f)))
        // Diagonal brass ribbon clasp
        drawLine(
            color = brassLight,
            start = Offset(origin.x + sx * claspSpan * 1.12f, origin.y),
            end = Offset(origin.x, origin.y + sy * claspSpan * 1.12f),
            strokeWidth = max(2.2f, side * 0.011f),
            cap = StrokeCap.Square
        )
    }

    // Layer 2: Counter-rotating 120 micro-engraved degree ticks + Prussian-cobalt triple-sine guilloché
    val tickRot = if (reduceMotion) 0.0 else 2.0 * PI * phase * 0.25
    for (i in 0 until NanoBananaHorologicalMath.VERNIER_TICK_COUNT) {
        val theta = tickRot + i * (2.0 * PI / NanoBananaHorologicalMath.VERNIER_TICK_COUNT.toDouble())
        val isMajor = (i % 10 == 0)
        val isMid = (i % 5 == 0)
        val r0 = side * 0.382f
        val r1 = side * (if (isMajor) 0.420f else if (isMid) 0.408f else 0.398f)
        drawLine(
            color = if (isMajor) cobalt else brassDark.copy(alpha = 0.72f),
            start = Offset(center.x + (r0 * cos(theta)).toFloat(), center.y + (r0 * sin(theta)).toFloat()),
            end = Offset(center.x + (r1 * cos(theta)).toFloat(), center.y + (r1 * sin(theta)).toFloat()),
            strokeWidth = if (isMajor) max(1.4f, side * 0.0036f) else max(0.8f, side * 0.0018f)
        )
    }

    drawCircle(color = cobalt, radius = side * 0.376f, center = center, style = Stroke(width = max(1.2f, side * 0.003f)))
    drawCircle(color = cobalt, radius = side * 0.330f, center = center, style = Stroke(width = max(1.2f, side * 0.003f)))
    for (wIdx in 0 until 3) {
        val wavePts = NanoBananaHorologicalMath.guillocheWavePoints(wIdx, phase, reduceMotion)
        drawPath(
            path = buildPolygonPath(wavePts, closed = true),
            color = cobalt.copy(alpha = 0.86f),
            style = Stroke(width = max(1.0f, side * 0.0024f))
        )
    }

    // Layer 3: Planetary Swiss Escapement Gear Train
    drawCircle(color = brassDark, radius = side * 0.316f, center = center, style = Stroke(width = max(1.4f, side * 0.004f)))
    val gears = NanoBananaHorologicalMath.planetaryEscapementGears(phase, reduceMotion)
    gears.forEach { gear ->
        val gCenter = toSquarePx(gear.center)
        val gRadius = (gear.pitchRadius * side).toFloat()
        // Gear teeth
        for (t in 0 until gear.toothCount) {
            val a = gear.spinAngleRad + t * (2.0 * PI / gear.toothCount.toDouble())
            val p0 = Offset(gCenter.x + ((gRadius * 0.88f) * cos(a)).toFloat(), gCenter.y + ((gRadius * 0.88f) * sin(a)).toFloat())
            val p1 = Offset(gCenter.x + ((gRadius * 1.14f) * cos(a)).toFloat(), gCenter.y + ((gRadius * 1.14f) * sin(a)).toFloat())
            drawLine(color = brassDark, start = p0, end = p1, strokeWidth = max(1.3f, side * 0.0042f))
        }
        drawCircle(color = brassLight, radius = gRadius * 0.92f, center = gCenter)
        drawCircle(color = brassDark, radius = gRadius * 0.92f, center = gCenter, style = Stroke(width = max(1.1f, side * 0.0028f)))
        if (gear.isMajorSpokedWheel) {
            drawCircle(color = vellum, radius = gRadius * 0.62f, center = gCenter)
            for (sp in 0 until 5) {
                val sa = gear.spinAngleRad + sp * (2.0 * PI / 5.0)
                drawLine(
                    color = brassMid,
                    start = gCenter,
                    end = Offset(gCenter.x + ((gRadius * 0.66f) * cos(sa)).toFloat(), gCenter.y + ((gRadius * 0.66f) * sin(sa)).toFloat()),
                    strokeWidth = max(1.4f, side * 0.0045f)
                )
            }
        }
        drawCircle(color = brassDark, radius = gRadius * 0.22f, center = gCenter)
    }

    // Layer 1b: 8 Radial Brass Compass Calipers (drawn above outer rings like physical compass arms)
    val calipers = NanoBananaHorologicalMath.radialCalipers(phase, reduceMotion)
    calipers.forEach { cal ->
        val pivot = toSquarePx(cal.pivot)
        val leftJaw = toSquarePx(cal.leftJawTip)
        val rightJaw = toSquarePx(cal.rightJawTip)
        val needle = toSquarePx(cal.needleTip)

        drawLine(color = brassDark, start = pivot, end = leftJaw, strokeWidth = max(2.2f, side * 0.007f), cap = StrokeCap.Round)
        drawLine(color = brassLight, start = pivot, end = leftJaw, strokeWidth = max(1.2f, side * 0.0038f), cap = StrokeCap.Round)
        drawLine(color = brassDark, start = pivot, end = rightJaw, strokeWidth = max(2.2f, side * 0.007f), cap = StrokeCap.Round)
        drawLine(color = brassLight, start = pivot, end = rightJaw, strokeWidth = max(1.2f, side * 0.0038f), cap = StrokeCap.Round)
        drawLine(color = verdigris, start = pivot, end = needle, strokeWidth = max(1.8f, side * 0.0052f), cap = StrokeCap.Round)
        drawCircle(color = brassLight, radius = side * 0.014f, center = pivot)
        drawCircle(color = brassDark, radius = side * 0.014f, center = pivot, style = Stroke(width = max(1f, side * 0.0025f)))
    }

    // Layer 4a: 14 Concentric Wavy Gold-Leaf Guilloché Rings + Golden Shockwave Ripple
    for (rIdx in 0 until NanoBananaHorologicalMath.GOLD_GUILLOCHE_RING_COUNT) {
        val ringPts = NanoBananaHorologicalMath.wavyGoldGuillocheRing(rIdx, phase, stampImpulse, reduceMotion)
        drawPath(
            path = buildPolygonPath(ringPts, closed = true),
            color = brassMid.copy(alpha = 0.62f),
            style = Stroke(width = max(0.9f, side * 0.002f))
        )
    }
    if (!reduceMotion) {
        val shockR = (NanoBananaHorologicalMath.waxShockwaveRadius(phase, stampImpulse, false) * side).toFloat()
        val shockAlpha = if (stampImpulse > 0.001) (1.0 - stampImpulse * 0.65).toFloat() else 0.38f
        drawCircle(
            color = goldLeaf.copy(alpha = shockAlpha.coerceIn(0.12f, 0.85f)),
            radius = shockR,
            center = center,
            style = Stroke(width = max(1.6f, side * 0.0045f))
        )
    }

    // Layer 4b: Molten Venetian Cinnabar Sealing-Wax Pool
    val waxPts = NanoBananaHorologicalMath.moltenWaxPoolContour(phase, stampImpulse, reduceMotion)
    val waxPath = buildPolygonPath(waxPts, closed = true)
    drawPath(path = waxPath, color = waxShadow.copy(alpha = 0.45f))
    drawPath(
        path = waxPath,
        brush = Brush.radialGradient(
            colors = listOf(waxHi, waxCore, waxShadow),
            center = Offset(center.x - side * 0.045f, center.y - side * 0.045f),
            radius = side * 0.24f
        )
    )
    drawCircle(
        color = waxShadow.copy(alpha = 0.65f),
        radius = side * 0.150f,
        center = center,
        style = Stroke(width = max(2.2f, side * 0.007f))
    )
    drawCircle(
        color = waxHi.copy(alpha = 0.72f),
        radius = side * 0.146f,
        center = center,
        style = Stroke(width = max(1.1f, side * 0.0028f))
    )

    // Layer 4c: Gold Laurel Sprigs + 14-Facet Origami Fox Crest + 18 Gold-Leaf Spark Embers
    for (sideSign in listOf(-1f, 1f)) {
        for (leaf in 0 until 5) {
            val a = (PI * 0.68) + leaf * 0.22
            val lx = center.x + sideSign * (side * 0.118f * sin(a)).toFloat()
            val ly = center.y + (side * 0.105f * cos(a)).toFloat() - side * 0.01f
            drawCircle(color = goldLeaf, radius = side * 0.0075f, center = Offset(lx, ly))
        }
    }

    val facets = NanoBananaHorologicalMath.origamiFoxCrestFacets(phase, stampImpulse, reduceMotion)
    facets.forEach { facet ->
        val fPath = buildPolygonPath(facet.vertices, closed = true)
        val shade = facet.shadeFactor.toFloat()
        val fill = Color(
            red = (goldLeaf.red * shade).coerceIn(0f, 1f),
            green = (goldLeaf.green * shade).coerceIn(0f, 1f),
            blue = (goldLeaf.blue * shade * 0.92f).coerceIn(0f, 1f),
            alpha = 1f
        )
        drawPath(path = fPath, color = fill)
        drawPath(
            path = fPath,
            color = waxShadow.copy(alpha = 0.65f),
            style = Stroke(width = max(0.8f, side * 0.0018f), join = StrokeJoin.Miter)
        )
    }

    val embers = NanoBananaHorologicalMath.goldLeafEmbers(phase, stampImpulse, reduceMotion)
    embers.forEach { ember ->
        drawCircle(
            color = goldLeaf.copy(alpha = ember.alpha.toFloat()),
            radius = max(1.2f, (ember.radius * side).toFloat()),
            center = toSquarePx(ember.position)
        )
    }
}

/**
 * Scene 2: `nocturne_astrolabe_fox_night` — Lampblack obsidian field, etched antique-brass vernier rim,
 * 72 intaglio copperplate radial rays, 3-axis tilted armillary astrolabe rings in Lumen Gold, Mineral Celadon,
 * and Slate Ultramarine, sweeping radar alidade needle, and glowing Sealing-Wax Ember Fox core.
 */
private fun DrawScope.drawNocturneAstrolabeNight(
    phase: Double,
    stampImpulse: Double,
    reduceMotion: Boolean
) {
    val side = min(size.width, size.height)
    val center = Offset(size.width * 0.5f, size.height * 0.5f)

    val obsidian = Color(0xFF101210)
    val obsidianElevated = Color(0xFF171A17)
    val antiqueBrass = Color(0xFF7A6C4D)
    val lumenGold = Color(0xFFDFB45A)
    val celadon = Color(0xFF72BEAA)
    val ultramarine = Color(0xFF6E9BC5)
    val waxEmber = Color(0xFFE06D58)
    val waxDeep = Color(0xFFA62B22)
    val parchment = Color(0xFFECE6D8)

    drawRect(
        brush = Brush.radialGradient(
            colors = listOf(obsidianElevated, obsidian),
            center = center,
            radius = side * 0.60f
        )
    )

    // Outer concentric brass astrolabe bezel & 120 degree ticks
    val bezelRadii = listOf(0.455f, 0.422f, 0.378f, 0.258f)
    bezelRadii.forEachIndexed { idx, rFrac ->
        drawCircle(
            color = if (idx == 0 || idx == 3) lumenGold.copy(alpha = 0.82f) else antiqueBrass,
            radius = side * rFrac,
            center = center,
            style = Stroke(width = max(1.1f, side * (if (idx == 0) 0.0042f else 0.0026f)))
        )
    }

    for (i in 0 until NanoBananaHorologicalMath.VERNIER_TICK_COUNT) {
        val theta = i * (2.0 * PI / NanoBananaHorologicalMath.VERNIER_TICK_COUNT.toDouble())
        val isMajor = (i % 10 == 0)
        val r0 = side * 0.424f
        val r1 = side * (if (isMajor) 0.450f else 0.436f)
        drawLine(
            color = if (isMajor) lumenGold else antiqueBrass,
            start = Offset(center.x + (r0 * cos(theta)).toFloat(), center.y + (r0 * sin(theta)).toFloat()),
            end = Offset(center.x + (r1 * cos(theta)).toFloat(), center.y + (r1 * sin(theta)).toFloat()),
            strokeWidth = if (isMajor) max(1.3f, side * 0.0034f) else max(0.8f, side * 0.0016f)
        )
    }

    // 72 Intaglio copperplate radial rays
    for (ray in 0 until 72) {
        val theta = ray * (2.0 * PI / 72.0)
        val r0 = side * 0.262f
        val r1 = side * (if (ray % 3 == 0) 0.372f else 0.340f)
        drawLine(
            color = antiqueBrass.copy(alpha = 0.50f),
            start = Offset(center.x + (r0 * cos(theta)).toFloat(), center.y + (r0 * sin(theta)).toFloat()),
            end = Offset(center.x + (r1 * cos(theta)).toFloat(), center.y + (r1 * sin(theta)).toFloat()),
            strokeWidth = max(0.8f, side * 0.0016f)
        )
    }

    // Inner openworked escapement gear bed + cardinal crosshair bridges
    val gears = NanoBananaHorologicalMath.planetaryEscapementGears(phase, reduceMotion)
    gears.forEach { gear ->
        val gPos = Offset(
            center.x + ((gear.center.x - 0.5) * side * 0.62).toFloat(),
            center.y + ((gear.center.y - 0.5) * side * 0.62).toFloat()
        )
        val gr = (gear.pitchRadius * side * 0.85).toFloat()
        drawCircle(color = antiqueBrass.copy(alpha = 0.78f), radius = gr, center = gPos, style = Stroke(width = max(1.2f, side * 0.003f)))
        drawCircle(color = lumenGold.copy(alpha = 0.45f), radius = gr * 0.35f, center = gPos)
    }
    drawLine(
        color = antiqueBrass,
        start = Offset(center.x - side * 0.255f, center.y),
        end = Offset(center.x + side * 0.255f, center.y),
        strokeWidth = max(2f, side * 0.0055f)
    )
    drawLine(
        color = antiqueBrass,
        start = Offset(center.x, center.y - side * 0.255f),
        end = Offset(center.x, center.y + side * 0.255f),
        strokeWidth = max(2f, side * 0.0055f)
    )

    // 3-Axis Tilted Armillary Astrolabe Rings + Orbiting Vernier Star-Nodes
    val ringColors = listOf(lumenGold, celadon, ultramarine)
    for (axis in 0 until 3) {
        val ringPts = NanoBananaHorologicalMath.astrolabeArmillaryRing(axis, phase, reduceMotion)
        val c = ringColors[axis]
        drawPath(
            path = buildPolygonPath(ringPts, closed = true),
            color = c.copy(alpha = 0.88f),
            style = Stroke(width = max(1.5f, side * (if (axis == 0) 0.0052f else 0.0034f)))
        )
        val starIdx = ((phase * ringPts.size).toInt() + axis * 23) % ringPts.size
        val starPt = toSquarePx(ringPts[starIdx])
        drawCircle(color = parchment, radius = max(2.4f, side * 0.008f), center = starPt)
        drawCircle(color = c, radius = max(4.2f, side * 0.014f), center = starPt, style = Stroke(width = max(1f, side * 0.0024f)))
    }

    // Sweeping Radar Alidade Needle
    val alidadeTip = toSquarePx(NanoBananaHorologicalMath.astrolabeAlidadeEndpoint(phase, reduceMotion))
    val oppositeTip = Offset(center.x * 2f - alidadeTip.x, center.y * 2f - alidadeTip.y)
    drawLine(
        color = lumenGold.copy(alpha = 0.90f),
        start = oppositeTip,
        end = alidadeTip,
        strokeWidth = max(1.6f, side * 0.0042f),
        cap = StrokeCap.Round
    )
    drawCircle(color = celadon, radius = max(3f, side * 0.009f), center = alidadeTip)

    // Central Glowing Sealing-Wax Ember Medallion & Harmonic Standing-Wave Rings
    val pulse = if (reduceMotion) 1f else (1f + 0.05f * sin(2.0 * PI * phase).toFloat() + 0.08f * stampImpulse.toFloat())
    drawCircle(
        color = waxEmber.copy(alpha = 0.35f),
        radius = side * 0.145f * pulse,
        center = center,
        style = Stroke(width = max(1.4f, side * 0.0035f))
    )
    drawCircle(
        brush = Brush.radialGradient(
            colors = listOf(waxEmber, waxDeep),
            center = Offset(center.x - side * 0.02f, center.y - side * 0.02f),
            radius = side * 0.115f
        ),
        radius = side * 0.110f,
        center = center
    )
    drawCircle(
        color = lumenGold,
        radius = side * 0.112f,
        center = center,
        style = Stroke(width = max(1.8f, side * 0.0048f))
    )

    // Faceted Fox core inside the ember medallion
    val facets = NanoBananaHorologicalMath.origamiFoxCrestFacets(phase, stampImpulse, reduceMotion)
    facets.forEach { facet ->
        val scaled = facet.vertices.map {
            NanoBananaPoint(0.5 + (it.x - 0.5) * 0.68, 0.5 + (it.y - 0.5) * 0.68)
        }
        val fPath = buildPolygonPath(scaled, closed = true)
        drawPath(path = fPath, color = parchment.copy(alpha = (0.72 + 0.26 * facet.shadeFactor).toFloat()))
    }
}

/**
 * Scene 3: `tensor_prism_chronograph` — 45° chiaroscuro cotton-vellum / lampblack-obsidian split
 * divided by a `1.5px` burnished brass rule, 4 screwed mitered brass corner clasps, guilloché wave ring,
 * brass chronograph turbine, collimated top-left parchment light beam, chamfered crystal prism with
 * geometric Fox wireframe, and 4 dispersing Kaleido mineral pigment ribbons.
 */
private fun DrawScope.drawTensorPrismChronograph(
    phase: Double,
    phaseProgress: Double?,
    stampImpulse: Double,
    reduceMotion: Boolean
) {
    val side = min(size.width, size.height)
    val center = Offset(size.width * 0.5f, size.height * 0.5f)

    val vellum = Color(0xFFF4EFE4)
    val obsidian = Color(0xFF101210)
    val brassLight = Color(0xFFDFB45A)
    val brassMid = Color(0xFFC89B3C)
    val brassDark = Color(0xFF6E4B11)
    val crystalIce = Color(0xFFFAF7F0)
    val crystalSlate = Color(0xFF6E9BC5)

    // 45-degree Chiaroscuro Split: Top-Left Vellum (#F4EFE4), Bottom-Right Obsidian (#101210)
    val topLeftHalf = Path().apply {
        moveTo(0f, 0f)
        lineTo(size.width, 0f)
        lineTo(0f, size.height)
        close()
    }
    val bottomRightHalf = Path().apply {
        moveTo(size.width, 0f)
        lineTo(size.width, size.height)
        lineTo(0f, size.height)
        close()
    }
    drawPath(path = topLeftHalf, color = vellum)
    drawPath(path = bottomRightHalf, color = obsidian)

    // Vernier & Guilloché rings rendered with polarity-matched brass contrast on each half
    fun drawVernierAndGuilloche(ringColor: Color) {
        for (i in 0 until NanoBananaHorologicalMath.VERNIER_TICK_COUNT) {
            val theta = i * (2.0 * PI / NanoBananaHorologicalMath.VERNIER_TICK_COUNT.toDouble())
            val isMajor = (i % 10 == 0)
            val r0 = side * 0.355f
            val r1 = side * (if (isMajor) 0.402f else 0.378f)
            drawLine(
                color = ringColor,
                start = Offset(center.x + (r0 * cos(theta)).toFloat(), center.y + (r0 * sin(theta)).toFloat()),
                end = Offset(center.x + (r1 * cos(theta)).toFloat(), center.y + (r1 * sin(theta)).toFloat()),
                strokeWidth = if (isMajor) max(1.3f, side * 0.0032f) else max(0.8f, side * 0.0016f)
            )
        }
        for (wIdx in 0 until 4) {
            val ringPts = NanoBananaHorologicalMath.wavyGoldGuillocheRing(wIdx * 3, phase, stampImpulse, reduceMotion)
            val expanded = ringPts.map {
                NanoBananaPoint(0.5 + (it.x - 0.5) * 1.52, 0.5 + (it.y - 0.5) * 1.52)
            }
            drawPath(
                path = buildPolygonPath(expanded, closed = true),
                color = ringColor.copy(alpha = 0.72f),
                style = Stroke(width = max(0.9f, side * 0.0020f))
            )
        }
    }
    clipPath(topLeftHalf) {
        drawVernierAndGuilloche(brassDark)
    }
    clipPath(bottomRightHalf) {
        drawVernierAndGuilloche(brassLight.copy(alpha = 0.80f))
    }

    // 1.5px Burnished Brass 45-degree Dividing Rule
    drawLine(
        color = brassMid,
        start = Offset(0f, size.height),
        end = Offset(size.width, 0f),
        strokeWidth = max(1.5f, side * 0.004f)
    )

    // Incoming Collimated Warm Parchment Light Beam from Top-Left
    val beamPath = Path().apply {
        moveTo(0f, side * 0.08f)
        lineTo(side * 0.08f, 0f)
        lineTo(center.x + side * 0.04f, center.y - side * 0.04f)
        lineTo(center.x - side * 0.04f, center.y + side * 0.04f)
        close()
    }
    drawPath(
        path = beamPath,
        brush = Brush.linearGradient(
            colors = listOf(Color(0xFFFFFFFF).copy(alpha = 0.82f), brassLight.copy(alpha = 0.32f)),
            start = Offset(0f, 0f),
            end = center
        )
    )

    // 4 Dispersing Kaleido Mineral Pigment Ribbons emerging across the dark obsidian half
    val ribbons = NanoBananaHorologicalMath.prismDispersionRibbons(phase, phaseProgress, reduceMotion)
    ribbons.forEach { rib ->
        val rootC = NanoBananaColorAudit.parseComposeColor(rib.rootHex)
        val tipC = NanoBananaColorAudit.parseComposeColor(rib.tipHex)
        val rPath = buildPolygonPath(rib.polygon, closed = true)
        drawPath(
            path = rPath,
            brush = Brush.linearGradient(
                colors = listOf(rootC, tipC),
                start = center,
                end = toSquarePx(rib.polygon[1])
            )
        )
        drawPath(
            path = rPath,
            color = tipC.copy(alpha = 0.85f),
            style = Stroke(width = max(1f, side * 0.0022f))
        )
    }

    // Toothed Brass Chronograph Turbine Ring
    val turbineR = side * 0.238f
    val turbineRot = if (reduceMotion) 0.0 else -2.0 * PI * phase * 0.4
    for (t in 0 until 72) {
        val a = turbineRot + t * (2.0 * PI / 72.0)
        drawLine(
            color = brassMid,
            start = Offset(center.x + (turbineR * 0.96f * cos(a)).toFloat(), center.y + (turbineR * 0.96f * sin(a)).toFloat()),
            end = Offset(center.x + (turbineR * 1.05f * cos(a)).toFloat(), center.y + (turbineR * 1.05f * sin(a)).toFloat()),
            strokeWidth = max(1.3f, side * 0.0038f)
        )
    }
    drawCircle(color = obsidian, radius = turbineR * 0.95f, center = center)
    drawCircle(color = brassLight, radius = turbineR * 0.95f, center = center, style = Stroke(width = max(3.5f, side * 0.015f)))
    drawCircle(color = brassDark, radius = turbineR * 0.88f, center = center, style = Stroke(width = max(1.2f, side * 0.003f)))

    // Multifaceted 12-Vertex Chamfered Optical Crystal Prism + Internal Gold Wireframe Fox
    val crystalPts = NanoBananaHorologicalMath.prismCrystalVertices(phase, reduceMotion)
    val crystalPath = buildPolygonPath(crystalPts, closed = true)
    drawPath(
        path = crystalPath,
        brush = Brush.linearGradient(
            colors = listOf(
                crystalIce.copy(alpha = 0.86f),
                crystalSlate.copy(alpha = 0.34f),
                crystalIce.copy(alpha = 0.72f)
            ),
            start = Offset(center.x - turbineR, center.y - turbineR),
            end = Offset(center.x + turbineR, center.y + turbineR)
        )
    )
    // Chamfer facet lines
    for (i in crystalPts.indices) {
        val pOuter = toSquarePx(crystalPts[i])
        val pInner = Offset(
            center.x + (pOuter.x - center.x) * 0.72f,
            center.y + (pOuter.y - center.y) * 0.72f
        )
        drawLine(color = crystalIce.copy(alpha = 0.70f), start = pOuter, end = pInner, strokeWidth = max(1f, side * 0.0022f))
    }
    drawPath(
        path = crystalPath,
        color = crystalIce,
        style = Stroke(width = max(1.6f, side * 0.0042f))
    )

    // Internal Geometric Fox Wireframe inside Crystal Prism
    val foxFacets = NanoBananaHorologicalMath.origamiFoxCrestFacets(phase, stampImpulse, reduceMotion)
    foxFacets.forEach { facet ->
        val fPath = buildPolygonPath(facet.vertices, closed = true)
        drawPath(path = fPath, color = crystalIce.copy(alpha = 0.24f))
        drawPath(
            path = fPath,
            color = brassLight,
            style = Stroke(width = max(1.2f, side * 0.0028f), join = StrokeJoin.Miter)
        )
    }

    // Outer Architectural Brass Rule + 4 Screwed L-Shaped Brass Corner Clasps
    val framePad = side * 0.036f
    drawRect(
        color = brassMid,
        topLeft = Offset(framePad, framePad),
        size = Size(size.width - framePad * 2f, size.height - framePad * 2f),
        style = Stroke(width = max(1.4f, side * 0.0036f))
    )
    val bracketLen = side * 0.115f
    val bracketThick = side * 0.032f
    val cornerSpecs = listOf(
        Triple(Offset(framePad, framePad), 1f, 1f),
        Triple(Offset(size.width - framePad, framePad), -1f, 1f),
        Triple(Offset(framePad, size.height - framePad), 1f, -1f),
        Triple(Offset(size.width - framePad, size.height - framePad), -1f, -1f)
    )
    cornerSpecs.forEach { (orig, sx, sy) ->
        val lPath = Path().apply {
            moveTo(orig.x, orig.y)
            lineTo(orig.x + sx * bracketLen, orig.y)
            lineTo(orig.x + sx * (bracketLen - bracketThick * 0.6f), orig.y + sy * bracketThick)
            lineTo(orig.x + sx * bracketThick, orig.y + sy * bracketThick)
            lineTo(orig.x + sx * bracketThick, orig.y + sy * (bracketLen - bracketThick * 0.6f))
            lineTo(orig.x, orig.y + sy * bracketLen)
            close()
        }
        drawPath(path = lPath, color = brassMid)
        drawPath(path = lPath, color = brassDark, style = Stroke(width = max(1f, side * 0.0025f)))
        val screwCenter = Offset(orig.x + sx * bracketThick * 0.55f, orig.y + sy * bracketThick * 0.55f)
        drawCircle(color = brassLight, radius = side * 0.009f, center = screwCenter)
        drawCircle(color = brassDark, radius = side * 0.009f, center = screwCenter, style = Stroke(width = max(0.9f, side * 0.002f)))
    }
}
