package design.selfware.substrate.ui

import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.SpringSpec
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AccessibilityNew
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Contrast
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.Hearing
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.Lightbulb
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Nfc
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.QrCode2
import androidx.compose.material.icons.filled.Security
import androidx.compose.material.icons.filled.Sensors
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Subtitles
import androidx.compose.material.icons.filled.Timer
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.WbSunny
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt

// =================================================================================================
// 1. Canonical Tags, Viewport Buckets & Material 3 Expressive Spring Physics Tokens
// =================================================================================================

object MultimodalStudioTags {
    const val STUDIO_ROOT = "mm_studio_root"
    const val STUDIO_SCROLL = "mm_studio_scroll"
    const val STYLE_STRIP = "mm_style_strip"
    const val GLASS_OPACITY_SLIDER = "mm_glass_opacity_slider"
    const val REDUCE_TRANSPARENCY_TOGGLE = "mm_reduce_transparency_toggle"
    const val INCREASE_CONTRAST_TOGGLE = "mm_increase_contrast_toggle"
    const val SUNRISE_RAMP_TOGGLE = "mm_sunrise_ramp_toggle"
    const val BENTO_GRID = "mm_bento_grid"

    const val CARD_LIVE_PROGRESS = "mm_card_live_progress"
    const val CARD_NOTIFICATION_TRIAGE = "mm_card_notification_triage"
    const val CARD_VOICE_CAPTURE = "mm_card_voice_capture"
    const val CARD_PASSKEY_AIRLOCK = "mm_card_passkey_airlock"
    const val CARD_AMBIENT_HOME = "mm_card_ambient_home"
    const val CARD_CURB_CUT_SENSORY = "mm_card_curb_cut_sensory"

    const val SHIELD_LOCKED_BANNER = "mm_shield_locked_banner"
    const val LIVE_PROGRESS_STEP_BTN = "mm_live_progress_step_btn"
    const val VOICE_RECORD_BTN = "mm_voice_record_btn"
    const val PASSKEY_VERIFY_BTN = "mm_passkey_verify_btn"
    const val AMBIENT_DIM_SLIDER = "mm_ambient_dim_slider"
    const val BEDTIME_QUICK_BTN = "mm_bedtime_quick_btn"

    const val THUMB_ARC_BAR = "mm_thumb_arc_bar"
    const val THUMB_CORNER_LEFT = "mm_thumb_corner_left"
    const val THUMB_CENTER_PRIMARY = "mm_thumb_center_primary"
    const val THUMB_CORNER_RIGHT = "mm_thumb_corner_right"

    fun styleChip(style: MultimodalVisualStyle): String = "mm_style_${style.wireId}"
    fun shieldBadge(categoryWireId: String): String = "mm_shield_$categoryWireId"
}

/** Adaptive viewport classes validated across JVM rasterizer and Compose real-device suites. */
enum class MultimodalViewportBucket(
    val wireId: String,
    val displayName: String,
    val widthDp: Int,
    val heightDp: Int,
    val bentoColumns: Int
) {
    COMPACT_360("compact_360", "Compact 360dp", 360, 780, 1),
    FLAGSHIP_412("flagship_412", "Flagship 412dp", 412, 915, 1),
    TABLET_840("tablet_840", "Tablet 840dp", 840, 1180, 2);

    companion object {
        const val TABLET_BENTO_BREAKPOINT_DP: Int = 720

        fun forWidthDp(widthDp: Float): MultimodalViewportBucket = when {
            widthDp >= TABLET_BENTO_BREAKPOINT_DP -> TABLET_840
            widthDp >= 400f -> FLAGSHIP_412
            else -> COMPACT_360
        }

        fun resolveBentoColumns(widthDp: Float): Int =
            if (widthDp >= TABLET_BENTO_BREAKPOINT_DP) 2 else 1
    }
}

/** Android 16/17 Material 3 Expressive spring physics presets. */
@Immutable
data class MultimodalSpringParams(
    val wireId: String,
    val displayName: String,
    val dampingRatio: Float,
    val stiffness: Float,
    val allowsOvershoot: Boolean
) {
    fun <T> toSpringSpec(visibilityThreshold: T? = null): SpringSpec<T> =
        spring(
            dampingRatio = dampingRatio,
            stiffness = stiffness,
            visibilityThreshold = visibilityThreshold
        )
}

/** Canonical Android 16/17 Material 3 Expressive motion physics tokens. */
object MultimodalMotionTokens {
    /** Snappy expressive spatial spring for switches, chips, and tactile card lifts. */
    val ExpressiveFast = MultimodalSpringParams(
        wireId = "expressive_fast",
        displayName = "ExpressiveFast",
        dampingRatio = 0.60f,
        stiffness = 1400f,
        allowsOvershoot = true
    )

    /** Primary Material 3 Expressive spatial spring for container groups & layout morphs. */
    val ExpressiveDefault = MultimodalSpringParams(
        wireId = "expressive_default",
        displayName = "ExpressiveDefault",
        dampingRatio = 0.68f,
        stiffness = 700f,
        allowsOvershoot = true
    )

    /** Calm critically-damped spring for color/opacity, bedtime circadian, e-ink, and Reduce Motion. */
    val StandardCalm = MultimodalSpringParams(
        wireId = "standard_calm",
        displayName = "StandardCalm",
        dampingRatio = 0.92f,
        stiffness = 460f,
        allowsOvershoot = false
    )

    fun resolveSpatial(style: MultimodalVisualStyle, reduceMotion: Boolean): MultimodalSpringParams {
        if (reduceMotion) return StandardCalm
        return when (style) {
            MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY,
            MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_NIGHT -> ExpressiveDefault
            MultimodalVisualStyle.TINTED_LIQUID_GLASS_DAY,
            MultimodalVisualStyle.TINTED_LIQUID_GLASS_NOCTURNE -> ExpressiveFast
            MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT,
            MultimodalVisualStyle.ARCHIVAL_EINK_SUNLIGHT_DAY -> StandardCalm
        }
    }

    fun resolveFast(style: MultimodalVisualStyle, reduceMotion: Boolean): MultimodalSpringParams {
        if (reduceMotion) return StandardCalm
        return when (style) {
            MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT,
            MultimodalVisualStyle.ARCHIVAL_EINK_SUNLIGHT_DAY -> StandardCalm
            else -> ExpressiveFast
        }
    }
}

// =================================================================================================
// 2. Six Cool Day & Night Multimodal Visual Style Presets & Token Resolution
// =================================================================================================

/** Six high-craft Day & Night multimodal visual presets engineered for Android 16/17. */
enum class MultimodalVisualStyle(
    val wireId: String,
    val displayName: String,
    val shortLabel: String,
    val isNight: Boolean,
    val isGlassStyle: Boolean,
    val isCircadianGrayscale: Boolean,
    val isArchivalEink: Boolean,
    val maxSurfaceLuminance: Double?,
    val minSurfaceLuminance: Double?,
    val minRequiredContrast: Double,
    val maxAllowedChromaSpread: Double?,
    val cardCornerRadiusDp: Int,
    val badgeTagline: String
) {
    MATERIAL3_EXPRESSIVE_SPRING_DAY(
        wireId = "material3_expressive_spring_day",
        displayName = "Material 3 Expressive Day",
        shortLabel = "M3 Day",
        isNight = false,
        isGlassStyle = false,
        isCircadianGrayscale = false,
        isArchivalEink = false,
        maxSurfaceLuminance = null,
        minSurfaceLuminance = 0.70,
        minRequiredContrast = 4.5,
        maxAllowedChromaSpread = null,
        cardCornerRadiusDp = 24,
        badgeTagline = "Android 16/17 Expressive Spring · Bold Tonal Groups"
    ),
    MATERIAL3_EXPRESSIVE_SPRING_NIGHT(
        wireId = "material3_expressive_spring_night",
        displayName = "Material 3 Expressive Night",
        shortLabel = "M3 Night",
        isNight = true,
        isGlassStyle = false,
        isCircadianGrayscale = false,
        isArchivalEink = false,
        maxSurfaceLuminance = 0.022,
        minSurfaceLuminance = null,
        minRequiredContrast = 4.5,
        maxAllowedChromaSpread = null,
        cardCornerRadiusDp = 24,
        badgeTagline = "OLED Night L <= 0.022 · Zero-Halation Ink"
    ),
    TINTED_LIQUID_GLASS_DAY(
        wireId = "tinted_liquid_glass_day",
        displayName = "Tinted Liquid Glass Day",
        shortLabel = "Glass Day",
        isNight = false,
        isGlassStyle = true,
        isCircadianGrayscale = false,
        isArchivalEink = false,
        maxSurfaceLuminance = null,
        minSurfaceLuminance = 0.60,
        minRequiredContrast = 4.5,
        maxAllowedChromaSpread = null,
        cardCornerRadiusDp = 26,
        badgeTagline = "Clamped 72–96% Frosted Tint · Anti-1.5:1 Safeguard"
    ),
    TINTED_LIQUID_GLASS_NOCTURNE(
        wireId = "tinted_liquid_glass_nocturne",
        displayName = "Tinted Liquid Glass Nocturne",
        shortLabel = "Glass Night",
        isNight = true,
        isGlassStyle = true,
        isCircadianGrayscale = false,
        isArchivalEink = false,
        maxSurfaceLuminance = 0.022,
        minSurfaceLuminance = null,
        minRequiredContrast = 4.5,
        maxAllowedChromaSpread = null,
        cardCornerRadiusDp = 26,
        badgeTagline = "Nocturne Obsidian Glass · Clamped 72–96% Opacity"
    ),
    BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT(
        wireId = "bedtime_grayscale_circadian_night",
        displayName = "Bedtime Grayscale Circadian",
        shortLabel = "Bedtime",
        isNight = true,
        isGlassStyle = false,
        isCircadianGrayscale = true,
        isArchivalEink = false,
        maxSurfaceLuminance = 0.018,
        minSurfaceLuminance = null,
        minRequiredContrast = 4.5,
        maxAllowedChromaSpread = 0.06,
        cardCornerRadiusDp = 18,
        badgeTagline = "Zero-Glare Grayscale L <= 0.018 · Chroma <= 0.06"
    ),
    ARCHIVAL_EINK_SUNLIGHT_DAY(
        wireId = "archival_eink_sunlight_day",
        displayName = "Archival E-Ink Sunlight",
        shortLabel = "E-Ink Day",
        isNight = false,
        isGlassStyle = false,
        isCircadianGrayscale = false,
        isArchivalEink = true,
        maxSurfaceLuminance = null,
        minSurfaceLuminance = 0.88,
        minRequiredContrast = 9.0,
        maxAllowedChromaSpread = null,
        cardCornerRadiusDp = 4,
        badgeTagline = "Outdoor Paper L >= 0.88 · Ink Contrast >= 9.0:1"
    );

    val icon: ImageVector
        get() = when (this) {
            MATERIAL3_EXPRESSIVE_SPRING_DAY -> Icons.Default.AutoAwesome
            MATERIAL3_EXPRESSIVE_SPRING_NIGHT -> Icons.Default.DarkMode
            TINTED_LIQUID_GLASS_DAY -> Icons.Default.LightMode
            TINTED_LIQUID_GLASS_NOCTURNE -> Icons.Default.Contrast
            BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT -> Icons.Default.Bedtime
            ARCHIVAL_EINK_SUNLIGHT_DAY -> Icons.Default.WbSunny
        }

    companion object {
        const val MIN_GLASS_TINT_OPACITY: Float = 0.72f
        const val MAX_GLASS_TINT_OPACITY: Float = 0.96f
        const val DEFAULT_GLASS_TINT_OPACITY: Float = 0.84f

        fun clampGlassTintOpacity(requestedOpacity: Float): Float {
            if (!requestedOpacity.isFinite()) return DEFAULT_GLASS_TINT_OPACITY
            return requestedOpacity.coerceIn(MIN_GLASS_TINT_OPACITY, MAX_GLASS_TINT_OPACITY)
        }
    }
}

/** Fully resolved ARGB & Compose color tokens for a [MultimodalVisualStyle] configuration. */
@Immutable
data class MultimodalResolvedPaletteTokens(
    val style: MultimodalVisualStyle,
    val requestedGlassTintOpacity: Float,
    val effectiveGlassTintOpacity: Float,
    val reduceTransparency: Boolean,
    val increaseContrast: Boolean,
    val sunriseWarmRamp: Boolean,
    val canvasArgb: Int,
    val canvasAccentBandArgb: Int,
    val worstCaseBackdropArgb: Int,
    val surfaceRawArgb: Int,
    val surfaceCompositedArgb: Int,
    val surfaceElevatedRawArgb: Int,
    val surfaceElevatedCompositedArgb: Int,
    val borderArgb: Int,
    val specularRimArgb: Int,
    val primaryInkArgb: Int,
    val secondaryInkArgb: Int,
    val accentArgb: Int,
    val onAccentArgb: Int,
    val statusOkArgb: Int,
    val statusWarnArgb: Int,
    val statusBlockedArgb: Int
) {
    val canvas: Color get() = Color(canvasArgb)
    val canvasAccentBand: Color get() = Color(canvasAccentBandArgb)
    val surface: Color get() = Color(surfaceCompositedArgb)
    val surfaceElevated: Color get() = Color(surfaceElevatedCompositedArgb)
    val border: Color get() = Color(borderArgb)
    val specularRim: Color get() = Color(specularRimArgb)
    val primaryInk: Color get() = Color(primaryInkArgb)
    val secondaryInk: Color get() = Color(secondaryInkArgb)
    val accent: Color get() = Color(accentArgb)
    val onAccent: Color get() = Color(onAccentArgb)
    val statusOk: Color get() = Color(statusOkArgb)
    val statusWarn: Color get() = Color(statusWarnArgb)
    val statusBlocked: Color get() = Color(statusBlockedArgb)

    val glassSurfaceFill: Color
        get() = if (style.isGlassStyle && !reduceTransparency && !increaseContrast) {
            Color(surfaceRawArgb).copy(alpha = effectiveGlassTintOpacity)
        } else {
            Color(surfaceCompositedArgb)
        }

    val glassElevatedFill: Color
        get() = if (style.isGlassStyle && !reduceTransparency && !increaseContrast) {
            Color(surfaceElevatedRawArgb).copy(alpha = effectiveGlassTintOpacity)
        } else {
            Color(surfaceElevatedCompositedArgb)
        }

    val allOpaqueColorTokensArgb: List<Int>
        get() = listOf(
            canvasArgb,
            canvasAccentBandArgb,
            surfaceCompositedArgb,
            surfaceElevatedCompositedArgb,
            borderArgb,
            specularRimArgb,
            primaryInkArgb,
            secondaryInkArgb,
            accentArgb,
            onAccentArgb,
            statusOkArgb,
            statusWarnArgb,
            statusBlockedArgb
        )

    fun toMaterialColorScheme() = if (style.isNight) {
        darkColorScheme(
            primary = accent,
            onPrimary = onAccent,
            secondary = statusOk,
            onSecondary = onAccent,
            background = canvas,
            onBackground = primaryInk,
            surface = surface,
            onSurface = primaryInk,
            surfaceVariant = surfaceElevated,
            onSurfaceVariant = secondaryInk,
            outline = border,
            error = statusBlocked,
            onError = onAccent
        )
    } else {
        lightColorScheme(
            primary = accent,
            onPrimary = onAccent,
            secondary = statusOk,
            onSecondary = onAccent,
            background = canvas,
            onBackground = primaryInk,
            surface = surface,
            onSurface = primaryInk,
            surfaceVariant = surfaceElevated,
            onSurfaceVariant = secondaryInk,
            outline = border,
            error = statusBlocked,
            onError = onAccent
        )
    }

    companion object {
        fun resolve(
            style: MultimodalVisualStyle,
            glassTintOpacity: Float = MultimodalVisualStyle.DEFAULT_GLASS_TINT_OPACITY,
            reduceTransparency: Boolean = false,
            increaseContrast: Boolean = false,
            sunriseWarmRamp: Boolean = false
        ): MultimodalResolvedPaletteTokens {
            val clamped = MultimodalVisualStyle.clampGlassTintOpacity(glassTintOpacity)
            val effectiveOpacity = if (!style.isGlassStyle || reduceTransparency || increaseContrast) {
                1.0f
            } else {
                clamped
            }

            fun withAlpha(opaqueRgb: Int, alphaFraction: Float): Int {
                val a = (alphaFraction.coerceIn(0f, 1f) * 255f).roundToInt().coerceIn(0, 255)
                return (a shl 24) or (opaqueRgb and 0x00FFFFFF)
            }

            return when (style) {
                MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY -> {
                    val canvas = 0xFFF3F5FC.toInt()
                    val band = 0xFFE8EEFA.toInt()
                    val surface = 0xFFFFFFFF.toInt()
                    val elevated = if (increaseContrast) 0xFFECEFF8.toInt() else 0xFFE5ECFA.toInt()
                    MultimodalResolvedPaletteTokens(
                        style = style,
                        requestedGlassTintOpacity = glassTintOpacity,
                        effectiveGlassTintOpacity = 1.0f,
                        reduceTransparency = reduceTransparency,
                        increaseContrast = increaseContrast,
                        sunriseWarmRamp = false,
                        canvasArgb = canvas,
                        canvasAccentBandArgb = band,
                        worstCaseBackdropArgb = canvas,
                        surfaceRawArgb = surface,
                        surfaceCompositedArgb = surface,
                        surfaceElevatedRawArgb = elevated,
                        surfaceElevatedCompositedArgb = elevated,
                        borderArgb = if (increaseContrast) 0xFF2B3548.toInt() else 0xFF5D6B82.toInt(),
                        specularRimArgb = 0xFFD4DFF5.toInt(),
                        primaryInkArgb = if (increaseContrast) 0xFF070B14.toInt() else 0xFF111622.toInt(),
                        secondaryInkArgb = if (increaseContrast) 0xFF1E2636.toInt() else 0xFF343E52.toInt(),
                        accentArgb = if (increaseContrast) 0xFF1038A8.toInt() else 0xFF1849C6.toInt(),
                        onAccentArgb = 0xFFFFFFFF.toInt(),
                        statusOkArgb = 0xFF0B5D47.toInt(),
                        statusWarnArgb = 0xFF7A4200.toInt(),
                        statusBlockedArgb = 0xFFA5192E.toInt()
                    )
                }

                MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_NIGHT -> {
                    val canvas = 0xFF0B0D12.toInt()
                    val band = 0xFF10141E.toInt()
                    val surface = 0xFF141822.toInt()
                    val elevated = 0xFF1C2230.toInt()
                    MultimodalResolvedPaletteTokens(
                        style = style,
                        requestedGlassTintOpacity = glassTintOpacity,
                        effectiveGlassTintOpacity = 1.0f,
                        reduceTransparency = reduceTransparency,
                        increaseContrast = increaseContrast,
                        sunriseWarmRamp = false,
                        canvasArgb = canvas,
                        canvasAccentBandArgb = band,
                        worstCaseBackdropArgb = canvas,
                        surfaceRawArgb = surface,
                        surfaceCompositedArgb = surface,
                        surfaceElevatedRawArgb = elevated,
                        surfaceElevatedCompositedArgb = elevated,
                        borderArgb = if (increaseContrast) 0xFF8394B5.toInt() else 0xFF54617A.toInt(),
                        specularRimArgb = 0xFF38445E.toInt(),
                        primaryInkArgb = if (increaseContrast) 0xFFE5EAF5.toInt() else 0xFFDDE3F0.toInt(),
                        secondaryInkArgb = if (increaseContrast) 0xFFC2CDE0.toInt() else 0xFFA7B3C9.toInt(),
                        accentArgb = if (increaseContrast) 0xFFA3C6FC.toInt() else 0xFF8CB4F8.toInt(),
                        onAccentArgb = 0xFF091326.toInt(),
                        statusOkArgb = 0xFF6AD3A7.toInt(),
                        statusWarnArgb = 0xFFE0B45A.toInt(),
                        statusBlockedArgb = 0xFFE88496.toInt()
                    )
                }

                MultimodalVisualStyle.TINTED_LIQUID_GLASS_DAY -> {
                    val canvas = 0xFFD8E7F5.toInt()
                    val band = 0xFFC7DCF0.toInt()
                    val worstBackdrop = 0xFF6889AE.toInt()
                    val surfaceRaw = if (increaseContrast) 0xFFFAFDFE.toInt() else 0xFFF6FAFE.toInt()
                    val elevatedRaw = if (increaseContrast) 0xFFF2F7FD.toInt() else 0xFFEBF3FC.toInt()
                    val surfaceComp = MultimodalColorAudit.compositeSrcOver(
                        withAlpha(surfaceRaw, effectiveOpacity),
                        canvas
                    )
                    val elevatedComp = MultimodalColorAudit.compositeSrcOver(
                        withAlpha(elevatedRaw, effectiveOpacity),
                        canvas
                    )
                    MultimodalResolvedPaletteTokens(
                        style = style,
                        requestedGlassTintOpacity = glassTintOpacity,
                        effectiveGlassTintOpacity = effectiveOpacity,
                        reduceTransparency = reduceTransparency,
                        increaseContrast = increaseContrast,
                        sunriseWarmRamp = false,
                        canvasArgb = canvas,
                        canvasAccentBandArgb = band,
                        worstCaseBackdropArgb = worstBackdrop,
                        surfaceRawArgb = surfaceRaw,
                        surfaceCompositedArgb = surfaceComp,
                        surfaceElevatedRawArgb = elevatedRaw,
                        surfaceElevatedCompositedArgb = elevatedComp,
                        borderArgb = if (increaseContrast) 0xFF1F3B57.toInt() else 0xFF48698A.toInt(),
                        specularRimArgb = 0xFFEAF4FD.toInt(),
                        primaryInkArgb = if (increaseContrast) 0xFF060E1A.toInt() else 0xFF0C1829.toInt(),
                        secondaryInkArgb = if (increaseContrast) 0xFF17283D.toInt() else 0xFF24374E.toInt(),
                        accentArgb = if (increaseContrast) 0xFF073E57.toInt() else 0xFF0B5370.toInt(),
                        onAccentArgb = 0xFFF5FAFF.toInt(),
                        statusOkArgb = 0xFF0B5A46.toInt(),
                        statusWarnArgb = 0xFF754100.toInt(),
                        statusBlockedArgb = 0xFF9E1B32.toInt()
                    )
                }

                MultimodalVisualStyle.TINTED_LIQUID_GLASS_NOCTURNE -> {
                    val canvas = 0xFF070D14.toInt()
                    val band = 0xFF0C1726.toInt()
                    val worstBackdrop = 0xFF122133.toInt()
                    val surfaceRaw = 0xFF101B29.toInt()
                    val elevatedRaw = 0xFF152334.toInt()
                    val surfaceComp = MultimodalColorAudit.compositeSrcOver(
                        withAlpha(surfaceRaw, effectiveOpacity),
                        canvas
                    )
                    val elevatedComp = MultimodalColorAudit.compositeSrcOver(
                        withAlpha(elevatedRaw, effectiveOpacity),
                        canvas
                    )
                    MultimodalResolvedPaletteTokens(
                        style = style,
                        requestedGlassTintOpacity = glassTintOpacity,
                        effectiveGlassTintOpacity = effectiveOpacity,
                        reduceTransparency = reduceTransparency,
                        increaseContrast = increaseContrast,
                        sunriseWarmRamp = false,
                        canvasArgb = canvas,
                        canvasAccentBandArgb = band,
                        worstCaseBackdropArgb = worstBackdrop,
                        surfaceRawArgb = surfaceRaw,
                        surfaceCompositedArgb = surfaceComp,
                        surfaceElevatedRawArgb = elevatedRaw,
                        surfaceElevatedCompositedArgb = elevatedComp,
                        borderArgb = if (increaseContrast) 0xFF7FA6CF.toInt() else 0xFF4B6D91.toInt(),
                        specularRimArgb = 0xFF2E4A69.toInt(),
                        primaryInkArgb = if (increaseContrast) 0xFFE3EEF9.toInt() else 0xFFDAE8F6.toInt(),
                        secondaryInkArgb = if (increaseContrast) 0xFFBDD0E6.toInt() else 0xFFA3B9D1.toInt(),
                        accentArgb = if (increaseContrast) 0xFF93D8F3.toInt() else 0xFF76CBEB.toInt(),
                        onAccentArgb = 0xFF071824.toInt(),
                        statusOkArgb = 0xFF68D2AC.toInt(),
                        statusWarnArgb = 0xFFDFB662.toInt(),
                        statusBlockedArgb = 0xFFE68799.toInt()
                    )
                }

                MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT -> {
                    if (sunriseWarmRamp) {
                        // Gentle warm sunrise shift strictly bounded to RGB chroma spread <= 10/255 (~0.039 <= 0.06)
                        val canvas = 0xFF0A0908.toInt()
                        val band = 0xFF0F0E0C.toInt()
                        val surface = 0xFF141210.toInt()
                        val elevated = 0xFF1C1A17.toInt()
                        MultimodalResolvedPaletteTokens(
                            style = style,
                            requestedGlassTintOpacity = glassTintOpacity,
                            effectiveGlassTintOpacity = 1.0f,
                            reduceTransparency = reduceTransparency,
                            increaseContrast = increaseContrast,
                            sunriseWarmRamp = true,
                            canvasArgb = canvas,
                            canvasAccentBandArgb = band,
                            worstCaseBackdropArgb = canvas,
                            surfaceRawArgb = surface,
                            surfaceCompositedArgb = surface,
                            surfaceElevatedRawArgb = elevated,
                            surfaceElevatedCompositedArgb = elevated,
                            borderArgb = if (increaseContrast) 0xFF7A7671.toInt() else 0xFF4F4B47.toInt(),
                            specularRimArgb = 0xFF2C2A27.toInt(),
                            primaryInkArgb = if (increaseContrast) 0xFFD4CFC9.toInt() else 0xFFCAC5C0.toInt(),
                            secondaryInkArgb = if (increaseContrast) 0xFFB8B3AE.toInt() else 0xFFA39E99.toInt(),
                            accentArgb = 0xFFB8B3AE.toInt(),
                            onAccentArgb = 0xFF0C0B0A.toInt(),
                            statusOkArgb = 0xFFB4AFAA.toInt(),
                            statusWarnArgb = 0xFFABA6A1.toInt(),
                            statusBlockedArgb = 0xFFC2BDB8.toInt()
                        )
                    } else {
                        // Pure zero-chroma desaturated grayscale (spread == 0/255)
                        val canvas = 0xFF080808.toInt()
                        val band = 0xFF0D0D0D.toInt()
                        val surface = 0xFF121212.toInt()
                        val elevated = 0xFF1A1A1A.toInt()
                        MultimodalResolvedPaletteTokens(
                            style = style,
                            requestedGlassTintOpacity = glassTintOpacity,
                            effectiveGlassTintOpacity = 1.0f,
                            reduceTransparency = reduceTransparency,
                            increaseContrast = increaseContrast,
                            sunriseWarmRamp = false,
                            canvasArgb = canvas,
                            canvasAccentBandArgb = band,
                            worstCaseBackdropArgb = canvas,
                            surfaceRawArgb = surface,
                            surfaceCompositedArgb = surface,
                            surfaceElevatedRawArgb = elevated,
                            surfaceElevatedCompositedArgb = elevated,
                            borderArgb = if (increaseContrast) 0xFF767676.toInt() else 0xFF4A4A4A.toInt(),
                            specularRimArgb = 0xFF2A2A2A.toInt(),
                            primaryInkArgb = if (increaseContrast) 0xFFD2D2D2.toInt() else 0xFFC6C6C6.toInt(),
                            secondaryInkArgb = if (increaseContrast) 0xFFB5B5B5.toInt() else 0xFF9E9E9E.toInt(),
                            accentArgb = 0xFFB4B4B4.toInt(),
                            onAccentArgb = 0xFF0A0A0A.toInt(),
                            statusOkArgb = 0xFFB0B0B0.toInt(),
                            statusWarnArgb = 0xFFA6A6A6.toInt(),
                            statusBlockedArgb = 0xFFC0C0C0.toInt()
                        )
                    }
                }

                MultimodalVisualStyle.ARCHIVAL_EINK_SUNLIGHT_DAY -> {
                    val canvas = 0xFFF7F5EE.toInt()
                    val band = 0xFFF4F2EA.toInt()
                    val surface = 0xFFFCFBF7.toInt()
                    val elevated = 0xFFF4F2EA.toInt()
                    MultimodalResolvedPaletteTokens(
                        style = style,
                        requestedGlassTintOpacity = glassTintOpacity,
                        effectiveGlassTintOpacity = 1.0f,
                        reduceTransparency = reduceTransparency,
                        increaseContrast = increaseContrast,
                        sunriseWarmRamp = false,
                        canvasArgb = canvas,
                        canvasAccentBandArgb = band,
                        worstCaseBackdropArgb = canvas,
                        surfaceRawArgb = surface,
                        surfaceCompositedArgb = surface,
                        surfaceElevatedRawArgb = elevated,
                        surfaceElevatedCompositedArgb = elevated,
                        borderArgb = 0xFF1F1E1C.toInt(),
                        specularRimArgb = 0xFF3E3C37.toInt(),
                        primaryInkArgb = 0xFF0E0E0D.toInt(),
                        secondaryInkArgb = 0xFF262522.toInt(),
                        accentArgb = 0xFF161614.toInt(),
                        onAccentArgb = 0xFFFCFBF7.toInt(),
                        statusOkArgb = 0xFF0F3B2E.toInt(),
                        statusWarnArgb = 0xFF4A2B00.toInt(),
                        statusBlockedArgb = 0xFF611510.toInt()
                    )
                }
            }
        }
    }
}

// =================================================================================================
// 3. Exact sRGB Relative Luminance & WCAG Contrast Engine (`MultimodalColorAudit`)
// =================================================================================================

@Immutable
data class MultimodalPaletteAuditReport(
    val style: MultimodalVisualStyle,
    val passed: Boolean,
    val canvasLuminance: Double,
    val surfaceLuminance: Double,
    val elevatedLuminance: Double,
    val primaryOnSurfaceContrast: Double,
    val secondaryOnSurfaceContrast: Double,
    val accentOnSurfaceContrast: Double,
    val onAccentContrast: Double,
    val worstCaseGlassPrimaryContrast: Double,
    val worstCaseGlassSecondaryContrast: Double,
    val maxChromaSpread: Double,
    val maxChromaSpread8Bit: Int,
    val failures: List<String>
)

object MultimodalColorAudit {
    const val WCAG_AA_NORMAL_TEXT: Double = 4.5
    const val WCAG_ENHANCED_GLASS_CONTRAST: Double = 5.5
    const val ARCHIVAL_EINK_MIN_CONTRAST: Double = 9.0
    const val ARCHIVAL_EINK_MIN_LUMINANCE: Double = 0.88
    const val NIGHT_MAX_SURFACE_LUMINANCE: Double = 0.022
    const val BEDTIME_MAX_SURFACE_LUMINANCE: Double = 0.018
    const val BEDTIME_MAX_CHROMA_SPREAD: Double = 0.06
    const val BEDTIME_MAX_CHROMA_SPREAD_8BIT: Int = 12

    /** Exact IEC 61966-2-1 sRGB channel linearization for an 8-bit component (`0..255`). */
    fun srgbChannelToLinear(channel8Bit: Int): Double {
        val c = channel8Bit.coerceIn(0, 255) / 255.0
        return if (c <= 0.04045) c / 12.92 else ((c + 0.055) / 1.055).pow(2.4)
    }

    /** Exact WCAG 2.1 sRGB relative luminance (`0.0..1.0`) for an ARGB 32-bit int. */
    fun relativeLuminance(argb: Int): Double {
        val r = (argb ushr 16) and 0xFF
        val g = (argb ushr 8) and 0xFF
        val b = argb and 0xFF
        return 0.2126 * srgbChannelToLinear(r) +
            0.7152 * srgbChannelToLinear(g) +
            0.0722 * srgbChannelToLinear(b)
    }

    fun relativeLuminance(color: Color): Double = relativeLuminance(color.toArgb())

    /** Exact Porter-Duff SRC_OVER alpha compositing returning an opaque `0xFFRRGGBB` int. */
    fun compositeSrcOver(fgArgb: Int, bgArgb: Int): Int {
        val fgAlpha = ((fgArgb ushr 24) and 0xFF) / 255.0
        if (fgAlpha >= 1.0) return (0xFF shl 24) or (fgArgb and 0x00FFFFFF)
        val invAlpha = 1.0 - fgAlpha
        val r = (fgAlpha * ((fgArgb ushr 16) and 0xFF) + invAlpha * ((bgArgb ushr 16) and 0xFF)).roundToInt().coerceIn(0, 255)
        val g = (fgAlpha * ((fgArgb ushr 8) and 0xFF) + invAlpha * ((bgArgb ushr 8) and 0xFF)).roundToInt().coerceIn(0, 255)
        val b = (fgAlpha * (fgArgb and 0xFF) + invAlpha * (bgArgb and 0xFF)).roundToInt().coerceIn(0, 255)
        return (0xFF shl 24) or (r shl 16) or (g shl 8) or b
    }

    /** Exact WCAG 2.1 contrast ratio (`1.0..21.0`), auto-compositing translucent foregrounds over [bgArgb]. */
    fun contrastRatio(fgArgb: Int, bgArgb: Int): Double {
        val effectiveFg = if (((fgArgb ushr 24) and 0xFF) < 255) compositeSrcOver(fgArgb, bgArgb) else fgArgb
        val l1 = relativeLuminance(effectiveFg)
        val l2 = relativeLuminance(bgArgb)
        val lighter = max(l1, l2)
        val darker = min(l1, l2)
        return (lighter + 0.05) / (darker + 0.05)
    }

    fun contrastRatio(fg: Color, bg: Color): Double = contrastRatio(fg.toArgb(), bg.toArgb())

    /** 8-bit RGB chroma spread `max(R,G,B) - min(R,G,B)` (`0..255`). */
    fun chromaSpread8Bit(argb: Int): Int {
        val r = (argb ushr 16) and 0xFF
        val g = (argb ushr 8) and 0xFF
        val b = argb and 0xFF
        return max(r, max(g, b)) - min(r, min(g, b))
    }

    /** Normalized RGB chroma spread (`0.0..1.0`). */
    fun chromaSpread(argb: Int): Double = chromaSpread8Bit(argb) / 255.0

    /** Comprehensive mathematical audit of a resolved [MultimodalResolvedPaletteTokens] bundle. */
    fun auditStylePalette(tokens: MultimodalResolvedPaletteTokens): MultimodalPaletteAuditReport {
        val failures = mutableListOf<String>()
        val style = tokens.style

        val canvasL = relativeLuminance(tokens.canvasArgb)
        val surfaceL = relativeLuminance(tokens.surfaceCompositedArgb)
        val elevatedL = relativeLuminance(tokens.surfaceElevatedCompositedArgb)

        val primaryCr = contrastRatio(tokens.primaryInkArgb, tokens.surfaceCompositedArgb)
        val secondaryCr = contrastRatio(tokens.secondaryInkArgb, tokens.surfaceCompositedArgb)
        val accentCr = contrastRatio(tokens.accentArgb, tokens.surfaceCompositedArgb)
        val onAccentCr = contrastRatio(tokens.onAccentArgb, tokens.accentArgb)

        val alphaByte = (tokens.effectiveGlassTintOpacity.coerceIn(0f, 1f) * 255f).roundToInt().coerceIn(0, 255)
        val worstGlassSurface = compositeSrcOver(
            (alphaByte shl 24) or (tokens.surfaceRawArgb and 0x00FFFFFF),
            tokens.worstCaseBackdropArgb
        )
        val worstPrimaryCr = contrastRatio(tokens.primaryInkArgb, worstGlassSurface)
        val worstSecondaryCr = contrastRatio(tokens.secondaryInkArgb, worstGlassSurface)

        val maxSpread8 = tokens.allOpaqueColorTokensArgb.maxOf { chromaSpread8Bit(it) }
        val maxSpread = maxSpread8 / 255.0

        val minContrast = when {
            style.isArchivalEink -> ARCHIVAL_EINK_MIN_CONTRAST
            tokens.increaseContrast -> WCAG_ENHANCED_GLASS_CONTRAST
            else -> style.minRequiredContrast
        }

        if (primaryCr < minContrast) {
            failures.add("primaryInk contrast ${"%.2f".format(Locale.US, primaryCr)} < $minContrast")
        }
        if (secondaryCr < minContrast) {
            failures.add("secondaryInk contrast ${"%.2f".format(Locale.US, secondaryCr)} < $minContrast")
        }
        if (accentCr < minContrast) {
            failures.add("accent contrast ${"%.2f".format(Locale.US, accentCr)} < $minContrast")
        }
        if (onAccentCr < minContrast) {
            failures.add("onAccent contrast ${"%.2f".format(Locale.US, onAccentCr)} < $minContrast")
        }
        if (style.isGlassStyle) {
            if (tokens.effectiveGlassTintOpacity < MultimodalVisualStyle.MIN_GLASS_TINT_OPACITY) {
                failures.add("glass opacity ${tokens.effectiveGlassTintOpacity} < ${MultimodalVisualStyle.MIN_GLASS_TINT_OPACITY}")
            }
            val glassFloor = if (tokens.increaseContrast) WCAG_ENHANCED_GLASS_CONTRAST else WCAG_AA_NORMAL_TEXT
            if (worstPrimaryCr < glassFloor) {
                failures.add("worst-case glass primary contrast ${"%.2f".format(Locale.US, worstPrimaryCr)} < $glassFloor")
            }
            if (worstSecondaryCr < glassFloor) {
                failures.add("worst-case glass secondary contrast ${"%.2f".format(Locale.US, worstSecondaryCr)} < $glassFloor")
            }
        }
        style.maxSurfaceLuminance?.let { maxL ->
            if (surfaceL > maxL) {
                failures.add("surface luminance ${"%.4f".format(Locale.US, surfaceL)} > $maxL")
            }
            if (elevatedL > maxL) {
                failures.add("elevated luminance ${"%.4f".format(Locale.US, elevatedL)} > $maxL")
            }
        }
        style.minSurfaceLuminance?.let { minL ->
            if (canvasL < minL) {
                failures.add("canvas luminance ${"%.4f".format(Locale.US, canvasL)} < $minL")
            }
            if (surfaceL < minL) {
                failures.add("surface luminance ${"%.4f".format(Locale.US, surfaceL)} < $minL")
            }
        }
        style.maxAllowedChromaSpread?.let { maxChroma ->
            if (maxSpread > maxChroma) {
                failures.add("chroma spread ${"%.4f".format(Locale.US, maxSpread)} > $maxChroma")
            }
            if (maxSpread8 > BEDTIME_MAX_CHROMA_SPREAD_8BIT) {
                failures.add("chroma spread 8-bit $maxSpread8 > $BEDTIME_MAX_CHROMA_SPREAD_8BIT")
            }
        }

        return MultimodalPaletteAuditReport(
            style = style,
            passed = failures.isEmpty(),
            canvasLuminance = canvasL,
            surfaceLuminance = surfaceL,
            elevatedLuminance = elevatedL,
            primaryOnSurfaceContrast = primaryCr,
            secondaryOnSurfaceContrast = secondaryCr,
            accentOnSurfaceContrast = accentCr,
            onAccentContrast = onAccentCr,
            worstCaseGlassPrimaryContrast = worstPrimaryCr,
            worstCaseGlassSecondaryContrast = worstSecondaryCr,
            maxChromaSpread = maxSpread,
            maxChromaSpread8Bit = maxSpread8,
            failures = failures
        )
    }
}

// =================================================================================================
// 4. Hoober Inverted-Fitts's-Law Ergonomics Validator (48dp / 52dp / 56dp)
// =================================================================================================

/** Hoober mobile thumb accuracy zones (Inverted Fitts's Law: outer edges/corners need LARGER targets). */
enum class HooberScreenZone(
    val wireId: String,
    val displayName: String,
    val minTouchTargetDp: Float
) {
    CENTER("center", "Center Zone", 48f),
    EDGE("edge", "Edge Zone", 52f),
    CORNER("corner", "Corner Zone", 56f)
}

@Immutable
data class HooberTouchTargetSpec(
    val id: String,
    val zone: HooberScreenZone,
    val widthDp: Float,
    val heightDp: Float,
    val spacingDp: Float = 8f
)

@Immutable
data class HooberErgonomicsAuditResult(
    val valid: Boolean,
    val targetId: String,
    val zone: HooberScreenZone,
    val requiredMinDp: Float,
    val measuredMinDimDp: Float,
    val spacingDp: Float,
    val reason: String
)

object HooberErgonomicsValidator {
    const val ANDROID_MIN_TOUCH_FLOOR_DP: Float = 48f
    const val CENTER_MIN_DP: Float = 48f
    const val EDGE_MIN_DP: Float = 52f
    const val CORNER_MIN_DP: Float = 56f
    const val MIN_INTER_TARGET_SPACING_DP: Float = 8f

    fun minimumTargetDpFor(zone: HooberScreenZone): Float =
        max(ANDROID_MIN_TOUCH_FLOOR_DP, zone.minTouchTargetDp)

    /** Classify a normalized `(x, y)` in `0f..1f` screen center coordinate into a Hoober zone. */
    fun classifyZone(centerXFraction: Float, centerYFraction: Float): HooberScreenZone {
        val x = centerXFraction.coerceIn(0f, 1f)
        val y = centerYFraction.coerceIn(0f, 1f)
        val nearHorizontalEdge = x < 0.22f || x > 0.78f
        val nearVerticalEdge = y < 0.22f || y > 0.78f
        return when {
            nearHorizontalEdge && nearVerticalEdge -> HooberScreenZone.CORNER
            nearHorizontalEdge || nearVerticalEdge -> HooberScreenZone.EDGE
            else -> HooberScreenZone.CENTER
        }
    }

    fun validate(spec: HooberTouchTargetSpec): HooberErgonomicsAuditResult {
        val required = minimumTargetDpFor(spec.zone)
        val finiteDims = spec.widthDp.isFinite() && spec.heightDp.isFinite() && spec.spacingDp.isFinite()
        val minDim = if (finiteDims) min(spec.widthDp, spec.heightDp) else 0f

        val issues = mutableListOf<String>()
        if (!finiteDims) {
            issues.add("non-finite touch target dimensions")
        }
        if (minDim < ANDROID_MIN_TOUCH_FLOOR_DP) {
            issues.add("violates Android 48dp floor (${minDim}dp < ${ANDROID_MIN_TOUCH_FLOOR_DP}dp)")
        }
        if (minDim < required) {
            issues.add("violates Hoober ${spec.zone.wireId} minimum (${minDim}dp < ${required}dp)")
        }
        if (spec.spacingDp < MIN_INTER_TARGET_SPACING_DP) {
            issues.add("inter-target spacing ${spec.spacingDp}dp < ${MIN_INTER_TARGET_SPACING_DP}dp")
        }

        return HooberErgonomicsAuditResult(
            valid = issues.isEmpty(),
            targetId = spec.id,
            zone = spec.zone,
            requiredMinDp = required,
            measuredMinDimDp = minDim,
            spacingDp = spec.spacingDp,
            reason = if (issues.isEmpty()) "OK (${minDim}dp >= ${required}dp in ${spec.zone.wireId})" else issues.joinToString("; ")
        )
    }

    fun validateAll(specs: List<HooberTouchTargetSpec>): List<HooberErgonomicsAuditResult> =
        specs.map(::validate)

    /** Canonical Thumb-Arc bottom bar target specification enforced by [MultimodalHighImpactStudioScreen]. */
    val canonicalThumbArcTargets: List<HooberTouchTargetSpec> = listOf(
        HooberTouchTargetSpec(
            id = MultimodalStudioTags.THUMB_CORNER_LEFT,
            zone = HooberScreenZone.CORNER,
            widthDp = 56f,
            heightDp = 56f,
            spacingDp = 12f
        ),
        HooberTouchTargetSpec(
            id = MultimodalStudioTags.THUMB_CENTER_PRIMARY,
            zone = HooberScreenZone.EDGE,
            widthDp = 124f,
            heightDp = 52f,
            spacingDp = 12f
        ),
        HooberTouchTargetSpec(
            id = MultimodalStudioTags.THUMB_CORNER_RIGHT,
            zone = HooberScreenZone.CORNER,
            widthDp = 56f,
            heightDp = 56f,
            spacingDp = 12f
        )
    )
}

// =================================================================================================
// 5. Android 16/17 Semantic Haptics & Envelope Contract (`AndroidSemanticHapticsContract`)
// =================================================================================================

/** Semantic user-interaction intents mapped to Android `HapticFeedbackConstants`. */
enum class SemanticHapticAction(
    val wireId: String,
    val canonicalConstant: Int,
    val constantName: String,
    val minApiLevel: Int,
    val allowsConfirmConstant: Boolean
) {
    COMMIT_CONFIRMATION(
        wireId = "commit_confirmation",
        canonicalConstant = HapticFeedbackConstants.CONFIRM,
        constantName = "CONFIRM",
        minApiLevel = 30,
        allowsConfirmConstant = true
    ),
    ERROR_OR_BLOCKED(
        wireId = "error_or_blocked",
        canonicalConstant = HapticFeedbackConstants.REJECT,
        constantName = "REJECT",
        minApiLevel = 30,
        allowsConfirmConstant = false
    ),
    SWITCH_ENABLE(
        wireId = "switch_enable",
        canonicalConstant = HapticFeedbackConstants.TOGGLE_ON,
        constantName = "TOGGLE_ON",
        minApiLevel = 34,
        allowsConfirmConstant = false
    ),
    SWITCH_DISABLE(
        wireId = "switch_disable",
        canonicalConstant = HapticFeedbackConstants.TOGGLE_OFF,
        constantName = "TOGGLE_OFF",
        minApiLevel = 34,
        allowsConfirmConstant = false
    ),
    DISCRETE_STEP_TICK(
        wireId = "discrete_step_tick",
        canonicalConstant = HapticFeedbackConstants.SEGMENT_TICK,
        constantName = "SEGMENT_TICK",
        minApiLevel = 34,
        allowsConfirmConstant = false
    ),
    GESTURE_THRESHOLD_CROSS(
        wireId = "gesture_threshold_cross",
        canonicalConstant = HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE,
        constantName = "GESTURE_THRESHOLD_ACTIVATE",
        minApiLevel = 34,
        allowsConfirmConstant = false
    ),
    GENERIC_TAP(
        wireId = "generic_tap",
        canonicalConstant = HapticFeedbackConstants.CLOCK_TICK,
        constantName = "CLOCK_TICK",
        minApiLevel = 29,
        allowsConfirmConstant = false
    )
}

@Immutable
data class SemanticHapticBindingAudit(
    val valid: Boolean,
    val action: SemanticHapticAction,
    val requestedConstant: Int,
    val expectedConstant: Int,
    val reason: String
)

/** Control point for Android 16/17 `VibrationEffect.BasicEnvelopeBuilder`. */
@Immutable
data class BasicEnvelopeControlPoint(
    val intensity: Float,
    val sharpness: Float,
    val durationMs: Long
)

/** Hardware-agnostic specification for Android 16/17 `VibrationEffect.BasicEnvelopeBuilder`. */
@Immutable
data class BasicEnvelopeSpec(
    val initialSharpness: Float,
    val controlPoints: List<BasicEnvelopeControlPoint>
)

/** Control point for Android 16/17 `VibrationEffect.WaveformEnvelopeBuilder`. */
@Immutable
data class WaveformEnvelopeControlPoint(
    val amplitude: Float,
    val frequencyHz: Float,
    val durationMs: Long
)

/** Frequency-and-amplitude specification for Android 16/17 `VibrationEffect.WaveformEnvelopeBuilder`. */
@Immutable
data class WaveformEnvelopeSpec(
    val initialFrequencyHz: Float,
    val controlPoints: List<WaveformEnvelopeControlPoint>
)

/** Hardware capability snapshot corresponding to `Vibrator.areEnvelopeEffectsSupported()` + frequency profile. */
@Immutable
data class VibratorEnvelopeCapabilities(
    val supportsEnvelopeEffects: Boolean,
    val minControlPointDurationMs: Long = 20L,
    val maxEnvelopeControlPoints: Int = 16,
    val minFrequencyHz: Float = 50f,
    val maxFrequencyHz: Float = 300f
)

@Immutable
data class EnvelopeValidationResult(
    val valid: Boolean,
    val envelopeKind: String,
    val controlPointCount: Int,
    val totalDurationMs: Long,
    val fallbackRecommendation: String?,
    val violations: List<String>
)

object AndroidSemanticHapticsContract {
    /** Android 16/17 minimum spacing between envelope control points (`>= 20 ms`). */
    const val MIN_CONTROL_POINT_SPACING_MS: Long = 20L

    /** Minimum hardware control-point capacity required to engage `WaveformEnvelopeBuilder` (`>= 16`). */
    const val MIN_WAVEFORM_HARDWARE_CONTROL_POINTS: Int = 16

    fun resolveConstant(action: SemanticHapticAction): Int = action.canonicalConstant

    /** Validate that a semantic action uses the proper haptic constant and NEVER misuses `CONFIRM`. */
    fun validateHapticBinding(
        action: SemanticHapticAction,
        hapticConstant: Int
    ): SemanticHapticBindingAudit {
        if (hapticConstant == HapticFeedbackConstants.CONFIRM && !action.allowsConfirmConstant) {
            return SemanticHapticBindingAudit(
                valid = false,
                action = action,
                requestedConstant = hapticConstant,
                expectedConstant = action.canonicalConstant,
                reason = "CONFIRM misuse rejected on ${action.wireId}; expected ${action.constantName}"
            )
        }
        if (hapticConstant != action.canonicalConstant) {
            return SemanticHapticBindingAudit(
                valid = false,
                action = action,
                requestedConstant = hapticConstant,
                expectedConstant = action.canonicalConstant,
                reason = "Haptic constant mismatch for ${action.wireId}: got $hapticConstant, expected ${action.canonicalConstant} (${action.constantName})"
            )
        }
        return SemanticHapticBindingAudit(
            valid = true,
            action = action,
            requestedConstant = hapticConstant,
            expectedConstant = action.canonicalConstant,
            reason = "Verified semantic binding ${action.wireId} -> ${action.constantName}"
        )
    }

    /** Runtime API-safe haptic dispatch respecting API 30 (`CONFIRM`/`REJECT`) and API 34 (`TOGGLE_*`/`SEGMENT_TICK`/`GESTURE_*`). */
    fun performSemanticHaptic(view: View?, action: SemanticHapticAction): Boolean {
        if (view == null) return false
        val constant = when (action) {
            SemanticHapticAction.COMMIT_CONFIRMATION ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.CONTEXT_CLICK
            SemanticHapticAction.ERROR_OR_BLOCKED ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS
            SemanticHapticAction.SWITCH_ENABLE ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) HapticFeedbackConstants.TOGGLE_ON else HapticFeedbackConstants.CLOCK_TICK
            SemanticHapticAction.SWITCH_DISABLE ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) HapticFeedbackConstants.TOGGLE_OFF else HapticFeedbackConstants.CLOCK_TICK
            SemanticHapticAction.DISCRETE_STEP_TICK ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) HapticFeedbackConstants.SEGMENT_TICK else HapticFeedbackConstants.CLOCK_TICK
            SemanticHapticAction.GESTURE_THRESHOLD_CROSS ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE else HapticFeedbackConstants.CONTEXT_CLICK
            SemanticHapticAction.GENERIC_TAP -> HapticFeedbackConstants.CLOCK_TICK
        }
        return view.performHapticFeedback(constant)
    }

    /** Validate an Android 16/17 `BasicEnvelopeSpec` against hardware capabilities and `>= 20 ms` spacing. */
    fun validateBasicEnvelope(
        spec: BasicEnvelopeSpec,
        capabilities: VibratorEnvelopeCapabilities = VibratorEnvelopeCapabilities(supportsEnvelopeEffects = true)
    ): EnvelopeValidationResult {
        val violations = mutableListOf<String>()
        val minSpacing = max(MIN_CONTROL_POINT_SPACING_MS, capabilities.minControlPointDurationMs)

        if (!capabilities.supportsEnvelopeEffects) {
            violations.add("Hardware does not report envelope effect support")
        }
        if (!spec.initialSharpness.isFinite() || spec.initialSharpness !in 0f..1f) {
            violations.add("initialSharpness ${spec.initialSharpness} out of [0.0, 1.0]")
        }
        if (spec.controlPoints.isEmpty()) {
            violations.add("BasicEnvelopeSpec requires at least 1 control point")
        }
        if (spec.controlPoints.size > capabilities.maxEnvelopeControlPoints) {
            violations.add("control point count ${spec.controlPoints.size} exceeds hardware max ${capabilities.maxEnvelopeControlPoints}")
        }
        spec.controlPoints.forEachIndexed { idx, pt ->
            if (!pt.intensity.isFinite() || pt.intensity !in 0f..1f) {
                violations.add("point[$idx].intensity ${pt.intensity} out of [0.0, 1.0]")
            }
            if (!pt.sharpness.isFinite() || pt.sharpness !in 0f..1f) {
                violations.add("point[$idx].sharpness ${pt.sharpness} out of [0.0, 1.0]")
            }
            if (pt.durationMs < minSpacing) {
                violations.add("point[$idx].durationMs ${pt.durationMs}ms < minimum spacing ${minSpacing}ms")
            }
        }
        val totalMs = spec.controlPoints.sumOf { it.durationMs.coerceAtLeast(0L) }
        return EnvelopeValidationResult(
            valid = violations.isEmpty(),
            envelopeKind = "BasicEnvelopeBuilder",
            controlPointCount = spec.controlPoints.size,
            totalDurationMs = totalMs,
            fallbackRecommendation = if (violations.isEmpty()) null else "SEGMENT_TICK",
            violations = violations
        )
    }

    /**
     * Validate an Android 16/17 `WaveformEnvelopeSpec`:
     * - Enforces `>= 20 ms` inter-point spacing on every control point.
     * - Enforces hardware gate `supportsEnvelopeEffects == true` AND `maxEnvelopeControlPoints >= 16`.
     * - Enforces valid `[0, 1]` amplitude and device `[minFrequencyHz, maxFrequencyHz]` bounds.
     */
    fun validateWaveformEnvelope(
        spec: WaveformEnvelopeSpec,
        capabilities: VibratorEnvelopeCapabilities = VibratorEnvelopeCapabilities(supportsEnvelopeEffects = true)
    ): EnvelopeValidationResult {
        val violations = mutableListOf<String>()
        val minSpacing = max(MIN_CONTROL_POINT_SPACING_MS, capabilities.minControlPointDurationMs)

        if (!capabilities.supportsEnvelopeEffects) {
            violations.add("Hardware does not report WaveformEnvelopeBuilder support")
        }
        if (capabilities.maxEnvelopeControlPoints < MIN_WAVEFORM_HARDWARE_CONTROL_POINTS) {
            violations.add(
                "Hardware control-point capacity ${capabilities.maxEnvelopeControlPoints} < required $MIN_WAVEFORM_HARDWARE_CONTROL_POINTS for WaveformEnvelopeBuilder"
            )
        }
        if (!spec.initialFrequencyHz.isFinite() || spec.initialFrequencyHz !in capabilities.minFrequencyHz..capabilities.maxFrequencyHz) {
            violations.add(
                "initialFrequencyHz ${spec.initialFrequencyHz} out of hardware band [${capabilities.minFrequencyHz}, ${capabilities.maxFrequencyHz}]"
            )
        }
        if (spec.controlPoints.isEmpty()) {
            violations.add("WaveformEnvelopeSpec requires at least 1 control point")
        }
        if (spec.controlPoints.size > capabilities.maxEnvelopeControlPoints) {
            violations.add("control point count ${spec.controlPoints.size} exceeds hardware max ${capabilities.maxEnvelopeControlPoints}")
        }
        spec.controlPoints.forEachIndexed { idx, pt ->
            if (!pt.amplitude.isFinite() || pt.amplitude !in 0f..1f) {
                violations.add("point[$idx].amplitude ${pt.amplitude} out of [0.0, 1.0]")
            }
            if (!pt.frequencyHz.isFinite() || pt.frequencyHz !in capabilities.minFrequencyHz..capabilities.maxFrequencyHz) {
                violations.add(
                    "point[$idx].frequencyHz ${pt.frequencyHz} out of [${capabilities.minFrequencyHz}, ${capabilities.maxFrequencyHz}]"
                )
            }
            if (pt.durationMs < minSpacing) {
                violations.add("point[$idx].durationMs ${pt.durationMs}ms < minimum spacing ${minSpacing}ms")
            }
        }
        val totalMs = spec.controlPoints.sumOf { it.durationMs.coerceAtLeast(0L) }
        return EnvelopeValidationResult(
            valid = violations.isEmpty(),
            envelopeKind = "WaveformEnvelopeBuilder",
            controlPointCount = spec.controlPoints.size,
            totalDurationMs = totalMs,
            fallbackRecommendation = if (violations.isEmpty()) null else "BasicEnvelopeBuilder_or_SEGMENT_TICK",
            violations = violations
        )
    }

    /** Continuous Matter/Thread luminaire Swipe-to-Dim haptic waveform envelope (`>= 20 ms` spacing). */
    fun ambientDimmerWaveformEnvelope(dimFraction: Float): WaveformEnvelopeSpec {
        val level = dimFraction.coerceIn(0f, 1f)
        val startFreq = 85f + level * 55f
        val peakFreq = 115f + level * 120f
        val peakAmp = (0.22f + level * 0.68f).coerceIn(0.15f, 0.92f)
        return WaveformEnvelopeSpec(
            initialFrequencyHz = startFreq,
            controlPoints = listOf(
                WaveformEnvelopeControlPoint(amplitude = peakAmp * 0.55f, frequencyHz = startFreq + 15f, durationMs = 24L),
                WaveformEnvelopeControlPoint(amplitude = peakAmp, frequencyHz = peakFreq, durationMs = 36L),
                WaveformEnvelopeControlPoint(amplitude = peakAmp * 0.40f, frequencyHz = startFreq + 10f, durationMs = 28L),
                WaveformEnvelopeControlPoint(amplitude = 0.0f, frequencyHz = startFreq, durationMs = 24L)
            )
        )
    }

    /** Hardware-portable `BasicEnvelopeSpec` fallback for Swipe-to-Dim tiles (`>= 20 ms` spacing). */
    fun ambientDimmerBasicEnvelope(dimFraction: Float): BasicEnvelopeSpec {
        val level = dimFraction.coerceIn(0f, 1f)
        val peakIntensity = (0.25f + level * 0.65f).coerceIn(0.2f, 0.90f)
        val peakSharpness = (0.30f + level * 0.55f).coerceIn(0.25f, 0.85f)
        return BasicEnvelopeSpec(
            initialSharpness = 0.35f,
            controlPoints = listOf(
                BasicEnvelopeControlPoint(intensity = peakIntensity, sharpness = peakSharpness, durationMs = 28L),
                BasicEnvelopeControlPoint(intensity = 0.0f, sharpness = 0.25f, durationMs = 24L)
            )
        )
    }
}

// =================================================================================================
// 6. High-Stakes AI Notification Summary Shield (`NotificationSummarySafetyPolicy`)
// =================================================================================================

enum class NotificationRiskCategory(
    val wireId: String,
    val displayName: String,
    val hardBlockedFromAiSummary: Boolean,
    val policyRationale: String
) {
    BREAKING_NEWS(
        wireId = "breaking_news",
        displayName = "Breaking News",
        hardBlockedFromAiSummary = true,
        policyRationale = "Hard-blocked (BBC 19% AI factual-error safeguard): render verbatim publisher headline."
    ),
    BANKING(
        wireId = "banking",
        displayName = "Banking & Payments",
        hardBlockedFromAiSummary = true,
        policyRationale = "Hard-blocked (financial integrity safeguard): amounts, OTPs & fraud alerts stay verbatim."
    ),
    MEDICAL(
        wireId = "medical",
        displayName = "Medical & Clinical",
        hardBlockedFromAiSummary = true,
        policyRationale = "Hard-blocked (clinical safety safeguard): dosage, lab & triage notices never summarized by AI."
    ),
    LEGAL(
        wireId = "legal",
        displayName = "Legal & Compliance",
        hardBlockedFromAiSummary = true,
        policyRationale = "Hard-blocked (legal liability safeguard): deadlines, filings & court notices stay verbatim."
    ),
    SOCIAL_CHAT(
        wireId = "social_chat",
        displayName = "Social & Messaging",
        hardBlockedFromAiSummary = false,
        policyRationale = "Eligible for opt-in on-device 3x/day focus batching."
    ),
    DELIVERY_LOGISTICS(
        wireId = "delivery_logistics",
        displayName = "Delivery & Transit",
        hardBlockedFromAiSummary = false,
        policyRationale = "Eligible for opt-in on-device summary or ProgressStyle Live Update."
    ),
    CALENDAR_REMINDER(
        wireId = "calendar_reminder",
        displayName = "Calendar & Focus",
        hardBlockedFromAiSummary = false,
        policyRationale = "Eligible for opt-in on-device agenda grouping."
    ),
    SMART_HOME(
        wireId = "smart_home",
        displayName = "Ambient Home",
        hardBlockedFromAiSummary = false,
        policyRationale = "Eligible for opt-in on-device routine digest."
    );

    companion object {
        fun parse(raw: String): NotificationRiskCategory? {
            val norm = raw.trim().lowercase(Locale.US).replace('-', '_').replace(' ', '_')
            return entries.firstOrNull { it.wireId == norm } ?: when (norm) {
                "news", "headline", "journalism", "alert_news" -> BREAKING_NEWS
                "finance", "financial", "bank", "payment", "payments", "fraud" -> BANKING
                "health", "clinical", "healthcare", "pharmacy", "prescription" -> MEDICAL
                "law", "court", "compliance", "contract", "government" -> LEGAL
                else -> null
            }
        }
    }
}

@Immutable
data class NotificationSummaryDecision(
    val categoryWireId: String,
    val aiSummaryAllowed: Boolean,
    val shieldLockedOff: Boolean,
    val userRequestedEnable: Boolean,
    val fallbackMode: String,
    val rationale: String
)

object NotificationSummarySafetyPolicy {
    const val BBC_FACTUAL_ERROR_BENCHMARK_PCT: Int = 19

    val HARD_BLOCKED_CATEGORIES: Set<String> = setOf(
        "breaking_news",
        "banking",
        "medical",
        "legal"
    )

    fun isHardBlocked(categoryWireId: String): Boolean {
        val norm = categoryWireId.trim().lowercase(Locale.US).replace('-', '_').replace(' ', '_')
        if (norm.isEmpty()) return true // fail closed
        if (norm in HARD_BLOCKED_CATEGORIES) return true
        val parsed = NotificationRiskCategory.parse(norm) ?: return true // fail closed on unknown categories
        return parsed.hardBlockedFromAiSummary
    }

    fun evaluate(
        category: NotificationRiskCategory,
        userRequestedAiSummary: Boolean
    ): NotificationSummaryDecision = evaluate(category.wireId, userRequestedAiSummary)

    fun evaluate(
        categoryWireId: String,
        userRequestedAiSummary: Boolean
    ): NotificationSummaryDecision {
        val norm = categoryWireId.trim().lowercase(Locale.US).replace('-', '_').replace(' ', '_')
        val parsed = NotificationRiskCategory.parse(norm)
        if (parsed == null) {
            return NotificationSummaryDecision(
                categoryWireId = norm.ifEmpty { "unknown" },
                aiSummaryAllowed = false,
                shieldLockedOff = true,
                userRequestedEnable = userRequestedAiSummary,
                fallbackMode = "verbatim_original_notification",
                rationale = "Unclassified category fail-closed: AI summary locked OFF (BBC ${BBC_FACTUAL_ERROR_BENCHMARK_PCT}% factual-error safeguard)."
            )
        }
        if (parsed.hardBlockedFromAiSummary) {
            return NotificationSummaryDecision(
                categoryWireId = parsed.wireId,
                aiSummaryAllowed = false,
                shieldLockedOff = true,
                userRequestedEnable = userRequestedAiSummary,
                fallbackMode = "verbatim_original_notification",
                rationale = "${parsed.policyRationale} [BBC ${BBC_FACTUAL_ERROR_BENCHMARK_PCT}% error benchmark]"
            )
        }
        return NotificationSummaryDecision(
            categoryWireId = parsed.wireId,
            aiSummaryAllowed = userRequestedAiSummary,
            shieldLockedOff = false,
            userRequestedEnable = userRequestedAiSummary,
            fallbackMode = if (userRequestedAiSummary) "local_on_device_summary" else "verbatim_original_notification",
            rationale = parsed.policyRationale
        )
    }
}

// =================================================================================================
// 7. Pure-Kotlin Pixel-Level Visual Validation Oracle (`MultimodalRgbaPixelOracle`)
// =================================================================================================

@Immutable
data class MultimodalPixelOracleExpectation(
    val label: String,
    val isNight: Boolean,
    val requireOpaqueAlpha: Boolean = true,
    val minContrastRatio: Double = 4.5,
    val maxMedianLuminance: Double? = null,
    val minMedianLuminance: Double? = null,
    val maxGlareFraction: Double? = null,
    val maxChromaSpread8Bit: Int? = null
)

@Immutable
data class MultimodalPixelOracleReport(
    val label: String,
    val width: Int,
    val height: Int,
    val sampledPixels: Int,
    val p01Luminance: Double,
    val p10Luminance: Double,
    val p50Luminance: Double,
    val p90Luminance: Double,
    val p95Luminance: Double,
    val p99Luminance: Double,
    val meanLuminance: Double,
    val glareFraction: Double,
    val renderedForegroundLuminance: Double,
    val renderedBackgroundLuminance: Double,
    val renderedContrastRatio: Double,
    val meanChromaSpread: Double,
    val p95ChromaSpread: Double,
    val maxChromaSpread: Double,
    val maxChromaSpread8Bit: Int,
    val p95ChromaSpread8Bit: Int,
    val allOpaque: Boolean,
    val minAlpha: Int,
    val nonOpaquePixelCount: Int,
    val pixelHashSha256: String,
    val passed: Boolean,
    val failures: List<String>
)

/**
 * Pure-Kotlin ARGB pixel validation oracle executable identically in JVM unit tests
 * (via [MultimodalSoftwareFrameRasterizer]) and on real Android hardware (via Compose
 * `ImageBitmap.readPixels()`).
 */
object MultimodalRgbaPixelOracle {
    const val GLARE_LUMINANCE_THRESHOLD: Double = 0.85
    const val NIGHT_MAX_MEDIAN_LUMINANCE: Double = 0.04
    const val NIGHT_MAX_GLARE_FRACTION: Double = 0.02
    const val BEDTIME_MAX_CHROMA_SPREAD_8BIT: Int = 12

    fun expectationFor(
        style: MultimodalVisualStyle,
        increaseContrast: Boolean = false
    ): MultimodalPixelOracleExpectation {
        val contrastFloor = when {
            style.isArchivalEink -> MultimodalColorAudit.ARCHIVAL_EINK_MIN_CONTRAST
            increaseContrast -> MultimodalColorAudit.WCAG_ENHANCED_GLASS_CONTRAST
            else -> MultimodalColorAudit.WCAG_AA_NORMAL_TEXT
        }
        return MultimodalPixelOracleExpectation(
            label = style.wireId,
            isNight = style.isNight,
            requireOpaqueAlpha = true,
            minContrastRatio = contrastFloor,
            maxMedianLuminance = if (style.isNight) NIGHT_MAX_MEDIAN_LUMINANCE else null,
            minMedianLuminance = when {
                style.isArchivalEink -> MultimodalColorAudit.ARCHIVAL_EINK_MIN_LUMINANCE
                !style.isNight -> 0.50
                else -> null
            },
            maxGlareFraction = if (style.isNight) NIGHT_MAX_GLARE_FRACTION else null,
            maxChromaSpread8Bit = if (style.isCircadianGrayscale) BEDTIME_MAX_CHROMA_SPREAD_8BIT else null
        )
    }

    fun evaluate(
        pixels: IntArray,
        width: Int,
        height: Int,
        expectation: MultimodalPixelOracleExpectation
    ): MultimodalPixelOracleReport {
        val failures = mutableListOf<String>()
        if (width <= 0 || height <= 0 || pixels.size < width * height) {
            failures.add("Invalid pixel buffer dimensions (${width}x${height}, len=${pixels.size})")
            return MultimodalPixelOracleReport(
                label = expectation.label,
                width = width,
                height = height,
                sampledPixels = 0,
                p01Luminance = 0.0,
                p10Luminance = 0.0,
                p50Luminance = 0.0,
                p90Luminance = 0.0,
                p95Luminance = 0.0,
                p99Luminance = 0.0,
                meanLuminance = 0.0,
                glareFraction = 1.0,
                renderedForegroundLuminance = 0.0,
                renderedBackgroundLuminance = 0.0,
                renderedContrastRatio = 1.0,
                meanChromaSpread = 1.0,
                p95ChromaSpread = 1.0,
                maxChromaSpread = 1.0,
                maxChromaSpread8Bit = 255,
                p95ChromaSpread8Bit = 255,
                allOpaque = false,
                minAlpha = 0,
                nonOpaquePixelCount = max(1, width * height),
                pixelHashSha256 = "",
                passed = false,
                failures = failures
            )
        }

        val totalPixels = width * height
        // Compute exact opaque verification & distinctness hash across ALL pixels, while
        // subsampling deterministically if massive (> 360k pixels) only for sorting quantiles.
        val digest = MessageDigest.getInstance("SHA-256")
        val headerBytes = byteArrayOf(
            (width ushr 24).toByte(), (width ushr 16).toByte(), (width ushr 8).toByte(), width.toByte(),
            (height ushr 24).toByte(), (height ushr 16).toByte(), (height ushr 8).toByte(), height.toByte()
        )
        digest.update(headerBytes)

        var nonOpaqueCount = 0
        var minAlpha = 255
        var maxChroma8All = 0
        var glareCountAll = 0L
        var sumLumaAll = 0.0
        var sumChromaAll = 0.0

        val stride = if (totalPixels > 250_000) ceil(totalPixels / 250_000.0).toInt().coerceAtLeast(1) else 1
        val sampleCount = (totalPixels + stride - 1) / stride
        val lumas = DoubleArray(sampleCount)
        val chromas8 = IntArray(sampleCount)
        var sIdx = 0

        // Lookup table for exact sRGB channel linearization (0..255) for fast pixel scanning.
        val linLut = DoubleArray(256) { MultimodalColorAudit.srgbChannelToLinear(it) }
        val hashChunk = ByteArray(4096)
        var hashPos = 0

        for (i in 0 until totalPixels) {
            val px = pixels[i]
            val a = (px ushr 24) and 0xFF
            val r = (px ushr 16) and 0xFF
            val g = (px ushr 8) and 0xFF
            val b = px and 0xFF

            if (a != 0xFF) {
                nonOpaqueCount++
                if (a < minAlpha) minAlpha = a
            }

            hashChunk[hashPos++] = a.toByte()
            hashChunk[hashPos++] = r.toByte()
            hashChunk[hashPos++] = g.toByte()
            hashChunk[hashPos++] = b.toByte()
            if (hashPos == hashChunk.size) {
                digest.update(hashChunk, 0, hashPos)
                hashPos = 0
            }

            val luma = 0.2126 * linLut[r] + 0.7152 * linLut[g] + 0.0722 * linLut[b]
            sumLumaAll += luma
            if (luma > GLARE_LUMINANCE_THRESHOLD) {
                glareCountAll++
            }

            val spread8 = max(r, max(g, b)) - min(r, min(g, b))
            if (spread8 > maxChroma8All) maxChroma8All = spread8
            sumChromaAll += spread8 / 255.0

            if (i % stride == 0 && sIdx < sampleCount) {
                lumas[sIdx] = luma
                chromas8[sIdx] = spread8
                sIdx++
            }
        }
        if (hashPos > 0) {
            digest.update(hashChunk, 0, hashPos)
        }
        val hashHex = digest.digest().joinToString("") { "%02x".format(Locale.US, it) }

        val effectiveSamples = sIdx.coerceAtLeast(1)
        lumas.sort(0, effectiveSamples)
        chromas8.sort(0, effectiveSamples)

        fun quantileDouble(sorted: DoubleArray, count: Int, q: Double): Double {
            val idx = ((count - 1) * q.coerceIn(0.0, 1.0)).roundToInt().coerceIn(0, count - 1)
            return sorted[idx]
        }

        fun quantileInt(sorted: IntArray, count: Int, q: Double): Int {
            val idx = ((count - 1) * q.coerceIn(0.0, 1.0)).roundToInt().coerceIn(0, count - 1)
            return sorted[idx]
        }

        val p01 = quantileDouble(lumas, effectiveSamples, 0.01)
        val p10 = quantileDouble(lumas, effectiveSamples, 0.10)
        val p50 = quantileDouble(lumas, effectiveSamples, 0.50)
        val p90 = quantileDouble(lumas, effectiveSamples, 0.90)
        val p95 = quantileDouble(lumas, effectiveSamples, 0.95)
        val p99 = quantileDouble(lumas, effectiveSamples, 0.99)
        val meanL = sumLumaAll / totalPixels.toDouble()
        val glareFrac = glareCountAll.toDouble() / totalPixels.toDouble()
        val meanChroma = sumChromaAll / totalPixels.toDouble()
        val p95Chroma8 = quantileInt(chromas8, effectiveSamples, 0.95)
        val p95Chroma = p95Chroma8 / 255.0
        val maxChroma = maxChroma8All / 255.0

        // Dominant surface is median (p50); foreground ink sits in opposite luminance tail (p99 on dark, p01 on light).
        val bgL = p50
        val fgL = if (p50 < 0.35) p99 else p01
        val contrast = (max(fgL, bgL) + 0.05) / (min(fgL, bgL) + 0.05)
        val allOpaque = nonOpaqueCount == 0

        if (expectation.requireOpaqueAlpha && !allOpaque) {
            failures.add("Non-opaque pixels detected: count=$nonOpaqueCount, minAlpha=$minAlpha")
        }
        if (contrast < expectation.minContrastRatio) {
            failures.add(
                "Rendered contrast ${"%.2f".format(Locale.US, contrast)}:1 < required ${expectation.minContrastRatio}:1 (fgL=${"%.4f".format(Locale.US, fgL)}, bgL=${"%.4f".format(Locale.US, bgL)})"
            )
        }
        expectation.maxMedianLuminance?.let { maxP50 ->
            if (p50 > maxP50) {
                failures.add("Blinding night render: median p50=${"%.4f".format(Locale.US, p50)} > $maxP50")
            }
        }
        expectation.minMedianLuminance?.let { minP50 ->
            if (p50 < minP50) {
                failures.add("Day render too dark: median p50=${"%.4f".format(Locale.US, p50)} < $minP50")
            }
        }
        expectation.maxGlareFraction?.let { maxGlare ->
            if (glareFrac >= maxGlare) {
                failures.add(
                    "Night glare fraction ${"%.4f".format(Locale.US, glareFrac)} >= allowed ${"%.4f".format(Locale.US, maxGlare)}"
                )
            }
        }
        expectation.maxChromaSpread8Bit?.let { maxC8 ->
            if (maxChroma8All > maxC8) {
                failures.add("Grayscale chroma spread $maxChroma8All/255 > allowed $maxC8/255")
            }
        }

        return MultimodalPixelOracleReport(
            label = expectation.label,
            width = width,
            height = height,
            sampledPixels = totalPixels,
            p01Luminance = p01,
            p10Luminance = p10,
            p50Luminance = p50,
            p90Luminance = p90,
            p95Luminance = p95,
            p99Luminance = p99,
            meanLuminance = meanL,
            glareFraction = glareFrac,
            renderedForegroundLuminance = fgL,
            renderedBackgroundLuminance = bgL,
            renderedContrastRatio = contrast,
            meanChromaSpread = meanChroma,
            p95ChromaSpread = p95Chroma,
            maxChromaSpread = maxChroma,
            maxChromaSpread8Bit = maxChroma8All,
            p95ChromaSpread8Bit = p95Chroma8,
            allOpaque = allOpaque,
            minAlpha = minAlpha,
            nonOpaquePixelCount = nonOpaqueCount,
            pixelHashSha256 = hashHex,
            passed = failures.isEmpty(),
            failures = failures
        )
    }

    /**
     * Machado (2009) severity-1.0 linear-sRGB color-vision deficiency simulation matrices.
     * Proves status badges, alerts, and foreground typography retain `>= minContrastRatio`
     * luminance separation under dichromatic color perception without relying on red/green hue.
     */
    enum class ColorVisionDeficiencyProfile(
        val wireId: String,
        val m00: Double, val m01: Double, val m02: Double,
        val m10: Double, val m11: Double, val m12: Double,
        val m20: Double, val m21: Double, val m22: Double
    ) {
        DEUTERANOPIA(
            "deuteranopia",
            0.367322, 0.860646, -0.227968,
            0.280085, 0.672501, 0.047413,
            -0.011820, 0.042940, 0.968881
        ),
        PROTANOPIA(
            "protanopia",
            0.152286, 1.052583, -0.204868,
            0.114503, 0.786281, 0.099216,
            -0.003882, -0.048116, 1.051998
        ),
        TRITANOPIA(
            "tritanopia",
            1.255528, -0.076749, -0.178779,
            -0.078411, 0.930809, 0.147602,
            0.004733, 0.691367, 0.303900
        )
    }

    @Immutable
    data class ColorVisionDeficiencyOracleReport(
        val profile: ColorVisionDeficiencyProfile,
        val baseLabel: String,
        val p50Luminance: Double,
        val renderedContrastRatio: Double,
        val glareFraction: Double,
        val passed: Boolean,
        val failures: List<String>
    )

    fun evaluateColorVisionDeficiency(
        pixels: IntArray,
        width: Int,
        height: Int,
        expectation: MultimodalPixelOracleExpectation,
        profile: ColorVisionDeficiencyProfile
    ): ColorVisionDeficiencyOracleReport {
        val totalPixels = if (width > 0 && height > 0) min(pixels.size, width * height) else 0
        if (totalPixels == 0) {
            return ColorVisionDeficiencyOracleReport(
                profile = profile,
                baseLabel = expectation.label,
                p50Luminance = 0.0,
                renderedContrastRatio = 1.0,
                glareFraction = 1.0,
                passed = false,
                failures = listOf("Empty pixel buffer for CVD audit (${profile.wireId})")
            )
        }

        val linLut = DoubleArray(256) { MultimodalColorAudit.srgbChannelToLinear(it) }
        val stride = if (totalPixels > 200_000) ceil(totalPixels / 200_000.0).toInt().coerceAtLeast(1) else 1
        val sampleCount = (totalPixels + stride - 1) / stride
        val lumas = DoubleArray(sampleCount)
        var sIdx = 0
        var glareCount = 0L

        for (i in 0 until totalPixels step stride) {
            val px = pixels[i]
            val rLin = linLut[(px ushr 16) and 0xFF]
            val gLin = linLut[(px ushr 8) and 0xFF]
            val bLin = linLut[px and 0xFF]

            val sr = (profile.m00 * rLin + profile.m01 * gLin + profile.m02 * bLin).coerceIn(0.0, 1.0)
            val sg = (profile.m10 * rLin + profile.m11 * gLin + profile.m12 * bLin).coerceIn(0.0, 1.0)
            val sb = (profile.m20 * rLin + profile.m21 * gLin + profile.m22 * bLin).coerceIn(0.0, 1.0)

            val luma = 0.2126 * sr + 0.7152 * sg + 0.0722 * sb
            if (luma > GLARE_LUMINANCE_THRESHOLD) glareCount++
            if (sIdx < sampleCount) {
                lumas[sIdx++] = luma
            }
        }
        val n = sIdx.coerceAtLeast(1)
        lumas.sort(0, n)
        fun q(p: Double): Double = lumas[((n - 1) * p).roundToInt().coerceIn(0, n - 1)]

        val p01 = q(0.01)
        val p50 = q(0.50)
        val p99 = q(0.99)
        val bgL = p50
        val fgL = if (p50 < 0.35) p99 else p01
        val contrast = (max(fgL, bgL) + 0.05) / (min(fgL, bgL) + 0.05)
        val glareFrac = glareCount.toDouble() / n.toDouble()

        val failures = mutableListOf<String>()
        if (contrast < expectation.minContrastRatio) {
            failures.add(
                "CVD ${profile.wireId} contrast ${"%.2f".format(Locale.US, contrast)}:1 < required ${expectation.minContrastRatio}:1"
            )
        }
        expectation.maxMedianLuminance?.let { maxP50 ->
            if (p50 > maxP50 + 0.005) {
                failures.add("CVD ${profile.wireId} night p50=${"%.4f".format(Locale.US, p50)} > ${maxP50 + 0.005}")
            }
        }
        expectation.maxGlareFraction?.let { maxGlare ->
            if (glareFrac >= maxGlare) {
                failures.add("CVD ${profile.wireId} glare=${"%.4f".format(Locale.US, glareFrac)} >= $maxGlare")
            }
        }
        return ColorVisionDeficiencyOracleReport(
            profile = profile,
            baseLabel = expectation.label,
            p50Luminance = p50,
            renderedContrastRatio = contrast,
            glareFraction = glareFrac,
            passed = failures.isEmpty(),
            failures = failures
        )
    }

    fun formatDatasetReceiptJson(
        deviceModel: String,
        sdkInt: Int,
        styleWireId: String,
        fontScale: Float,
        layoutDirection: String,
        report: MultimodalPixelOracleReport,
        cvdReports: List<ColorVisionDeficiencyOracleReport> = emptyList()
    ): String {
        fun esc(s: String): String = s.replace("\\", "\\\\").replace("\"", "\\\"")
        val cvdJson = cvdReports.joinToString(",") { c ->
            "{\"profile\":\"${c.profile.wireId}\"," +
                "\"p50\":${"%.5f".format(Locale.US, c.p50Luminance)}," +
                "\"contrast\":${"%.3f".format(Locale.US, c.renderedContrastRatio)}," +
                "\"glare\":${"%.5f".format(Locale.US, c.glareFraction)}," +
                "\"passed\":${c.passed}}"
        }
        return "{" +
            "\"schema\":\"selfware.visual_oracle_receipt.v1\"," +
            "\"platform\":\"android\"," +
            "\"device_model\":\"${esc(deviceModel)}\"," +
            "\"sdk_int\":$sdkInt," +
            "\"style\":\"${esc(styleWireId)}\"," +
            "\"width_px\":${report.width}," +
            "\"height_px\":${report.height}," +
            "\"font_scale\":${"%.2f".format(Locale.US, fontScale)}," +
            "\"layout_direction\":\"${esc(layoutDirection)}\"," +
            "\"p50_luminance\":${"%.5f".format(Locale.US, report.p50Luminance)}," +
            "\"glare_fraction\":${"%.5f".format(Locale.US, report.glareFraction)}," +
            "\"rendered_contrast_ratio\":${"%.3f".format(Locale.US, report.renderedContrastRatio)}," +
            "\"max_chroma_spread_8bit\":${report.maxChromaSpread8Bit}," +
            "\"all_opaque\":${report.allOpaque}," +
            "\"pixel_hash_sha256\":\"${report.pixelHashSha256}\"," +
            "\"passed\":${report.passed}," +
            "\"cvd_audits\":[$cvdJson]" +
            "}"
    }
}

// =================================================================================================
// 8. Deterministic Pure-Kotlin Software Frame Rasterizer (JVM + Cross-Check Oracle)
// =================================================================================================

@Immutable
data class RasterizedFrameBuffer(
    val width: Int,
    val height: Int,
    val viewport: MultimodalViewportBucket,
    val bentoColumns: Int,
    val pixels: IntArray
)

/**
 * Deterministic pure-Kotlin software rasterizer rendering the exact layout geometry,
 * SRC_OVER frosted glass compositing, 6 use-case Bento cards, headline/body glyph strokes,
 * and Hoober Thumb-Arc bar into an opaque ARGB `IntArray(width * height)`.
 */
object MultimodalSoftwareFrameRasterizer {

    fun rasterizeStudioFrame(
        style: MultimodalVisualStyle,
        viewport: MultimodalViewportBucket,
        glassTintOpacity: Float = MultimodalVisualStyle.DEFAULT_GLASS_TINT_OPACITY,
        reduceTransparency: Boolean = false,
        increaseContrast: Boolean = false,
        sunriseWarmRamp: Boolean = false
    ): RasterizedFrameBuffer {
        val tokens = MultimodalResolvedPaletteTokens.resolve(
            style = style,
            glassTintOpacity = glassTintOpacity,
            reduceTransparency = reduceTransparency,
            increaseContrast = increaseContrast,
            sunriseWarmRamp = sunriseWarmRamp
        )
        // Render at 0.5 px/dp deterministic scale so 360x780 -> 180x390, 412x915 -> 206x458, 840x1180 -> 420x590
        val w = (viewport.widthDp / 2).coerceAtLeast(160)
        val h = (viewport.heightDp / 2).coerceAtLeast(320)
        val buf = IntArray(w * h)

        // 1. Opaque canvas backdrop (+ subtle atmospheric tint bands for Liquid Glass)
        for (y in 0 until h) {
            val rowColor = if (style.isGlassStyle && (y % 48 < 18)) {
                tokens.canvasAccentBandArgb
            } else {
                tokens.canvasArgb
            }
            val rowOff = y * w
            for (x in 0 until w) {
                buf[rowOff + x] = rowColor
            }
        }

        val glassAlphaByte = (tokens.effectiveGlassTintOpacity.coerceIn(0f, 1f) * 255f).roundToInt().coerceIn(0, 255)
        val cardFillArgb = if (style.isGlassStyle && !reduceTransparency && !increaseContrast) {
            (glassAlphaByte shl 24) or (tokens.surfaceRawArgb and 0x00FFFFFF)
        } else {
            tokens.surfaceCompositedArgb
        }
        val elevFillArgb = if (style.isGlassStyle && !reduceTransparency && !increaseContrast) {
            (glassAlphaByte shl 24) or (tokens.surfaceElevatedRawArgb and 0x00FFFFFF)
        } else {
            tokens.surfaceElevatedCompositedArgb
        }

        val pad = 8
        // 2. Top studio header + style chip strip
        fillRect(buf, w, h, pad, pad, w - pad * 2, 34, cardFillArgb)
        strokeRect(buf, w, h, pad, pad, w - pad * 2, 34, tokens.borderArgb)
        drawGlyphBands(buf, w, h, pad + 6, pad + 6, (w - pad * 2 - 12), 8, tokens.primaryInkArgb)
        drawGlyphBands(buf, w, h, pad + 6, pad + 19, (w - pad * 2 - 28), 5, tokens.secondaryInkArgb)

        // Style chips strip (6 style pills)
        val stripY = pad + 40
        val chipGap = 4
        val chipW = ((w - pad * 2 - chipGap * 5) / 6).coerceAtLeast(16)
        for (i in 0 until 6) {
            val cx = pad + i * (chipW + chipGap)
            val isSelected = i == style.ordinal
            val chipBg = if (isSelected) tokens.accentArgb else elevFillArgb
            val chipInk = if (isSelected) tokens.onAccentArgb else tokens.primaryInkArgb
            fillRect(buf, w, h, cx, stripY, chipW, 24, chipBg)
            strokeRect(buf, w, h, cx, stripY, chipW, 24, tokens.borderArgb)
            drawGlyphBands(buf, w, h, cx + 3, stripY + 9, (chipW - 6).coerceAtLeast(4), 6, chipInk)
        }

        // 3. Adaptive 6 Use-Case Bento Grid (1 col on 360dp/412dp, 2 cols on 840dp tablet)
        val cols = viewport.bentoColumns
        val rows = (6 + cols - 1) / cols
        val gridTop = stripY + 32
        val thumbBarH = 38
        val gridBottom = h - thumbBarH - pad * 2
        val gridAvailH = (gridBottom - gridTop).coerceAtLeast(120)
        val gap = 6
        val cardW = ((w - pad * 2 - gap * (cols - 1)) / cols).coerceAtLeast(48)
        val cardH = ((gridAvailH - gap * (rows - 1)) / rows).coerceAtLeast(24)

        val cardAccents = intArrayOf(
            tokens.accentArgb,
            tokens.statusBlockedArgb,
            tokens.statusOkArgb,
            tokens.accentArgb,
            tokens.statusWarnArgb,
            tokens.statusOkArgb
        )

        for (idx in 0 until 6) {
            val col = idx % cols
            val row = idx / cols
            val x0 = pad + col * (cardW + gap)
            val y0 = gridTop + row * (cardH + gap)
            fillRect(buf, w, h, x0, y0, cardW, cardH, cardFillArgb)
            strokeRect(buf, w, h, x0, y0, cardW, cardH, tokens.borderArgb)
            if (style.isGlassStyle) {
                // Crisp specular top highlight rim inside glass card
                fillRect(buf, w, h, x0 + 1, y0 + 1, (cardW - 2).coerceAtLeast(1), 1, tokens.specularRimArgb)
            }
            // Status pill + headline ink + body ink
            val pillW = (cardW / 4).coerceAtLeast(16)
            fillRect(buf, w, h, x0 + 6, y0 + 5, pillW, 6, cardAccents[idx])
            drawGlyphBands(buf, w, h, x0 + 6, y0 + 14, (cardW - 14).coerceAtLeast(12), 6, tokens.primaryInkArgb)
            if (cardH >= 34) {
                drawGlyphBands(buf, w, h, x0 + 6, y0 + 23, (cardW - 20).coerceAtLeast(10), 5, tokens.secondaryInkArgb)
            }
        }

        // 4. Bottom Thumb-Arc Action Bar (Corner 56dp -> 28px, Center 52dp -> 26px)
        val barY = h - thumbBarH - pad
        fillRect(buf, w, h, pad, barY, w - pad * 2, thumbBarH, elevFillArgb)
        strokeRect(buf, w, h, pad, barY, w - pad * 2, thumbBarH, tokens.borderArgb)
        // Left corner button (56dp -> 28px)
        fillRect(buf, w, h, pad + 5, barY + 5, 28, 28, cardFillArgb)
        strokeRect(buf, w, h, pad + 5, barY + 5, 28, 28, tokens.borderArgb)
        drawGlyphBands(buf, w, h, pad + 9, barY + 15, 20, 6, tokens.primaryInkArgb)
        // Center primary pill
        val centerW = (w - pad * 2 - 84).coerceAtLeast(36)
        fillRect(buf, w, h, pad + 42, barY + 6, centerW, 26, tokens.accentArgb)
        drawGlyphBands(buf, w, h, pad + 48, barY + 15, (centerW - 12).coerceAtLeast(12), 6, tokens.onAccentArgb)
        // Right corner button (56dp -> 28px)
        val rightX = w - pad - 33
        fillRect(buf, w, h, rightX, barY + 5, 28, 28, cardFillArgb)
        strokeRect(buf, w, h, rightX, barY + 5, 28, 28, tokens.borderArgb)
        drawGlyphBands(buf, w, h, rightX + 4, barY + 15, 20, 6, tokens.primaryInkArgb)

        return RasterizedFrameBuffer(
            width = w,
            height = h,
            viewport = viewport,
            bentoColumns = cols,
            pixels = buf
        )
    }

    /**
     * Deliberate 1.5:1 translucent Liquid Glass beta failure fixture:
     * unclamped low opacity (`alpha = 0.18f`) over a mid-slate backdrop with washed-out silver ink,
     * yielding ~1.5:1 rendered contrast so [MultimodalRgbaPixelOracle] proves fail-closed rejection.
     */
    fun rasterizeLowContrastGlassNegativeControl(
        viewport: MultimodalViewportBucket = MultimodalViewportBucket.FLAGSHIP_412
    ): RasterizedFrameBuffer {
        val w = (viewport.widthDp / 2).coerceAtLeast(160)
        val h = (viewport.heightDp / 2).coerceAtLeast(320)
        val buf = IntArray(w * h)
        val murkyBackdrop = 0xFF647488.toInt() // mid slate L ~ 0.165
        buf.fill(murkyBackdrop)

        // Unclamped 18% frosted pane over mid slate -> composited ~#7D8A9B (L ~ 0.247)
        val unclampedGlass = 0x2EFFFFFF
        fillRect(buf, w, h, 8, 8, w - 16, h - 16, unclampedGlass)

        // Washed-out frosted silver ink (#9EA9B6 L ~ 0.391) -> contrast ~ (0.391+0.05)/(0.247+0.05) = 1.48:1!
        val lowContrastInk = 0xFF9EA9B6.toInt()
        for (row in 0 until 8) {
            val y = 20 + row * 48
            drawGlyphBands(buf, w, h, 18, y, w - 36, 12, lowContrastInk)
        }
        return RasterizedFrameBuffer(
            width = w,
            height = h,
            viewport = viewport,
            bentoColumns = viewport.bentoColumns,
            pixels = buf
        )
    }

    private fun fillRect(buf: IntArray, w: Int, h: Int, x0: Int, y0: Int, rw: Int, rh: Int, argb: Int) {
        val xStart = x0.coerceIn(0, w)
        val yStart = y0.coerceIn(0, h)
        val xEnd = (x0 + rw).coerceIn(0, w)
        val yEnd = (y0 + rh).coerceIn(0, h)
        val isOpaque = ((argb ushr 24) and 0xFF) == 0xFF
        for (y in yStart until yEnd) {
            val rowOff = y * w
            for (x in xStart until xEnd) {
                val idx = rowOff + x
                buf[idx] = if (isOpaque) argb else MultimodalColorAudit.compositeSrcOver(argb, buf[idx])
            }
        }
    }

    private fun strokeRect(buf: IntArray, w: Int, h: Int, x0: Int, y0: Int, rw: Int, rh: Int, argb: Int) {
        if (rw <= 0 || rh <= 0) return
        fillRect(buf, w, h, x0, y0, rw, 1, argb)
        fillRect(buf, w, h, x0, y0 + rh - 1, rw, 1, argb)
        fillRect(buf, w, h, x0, y0, 1, rh, argb)
        fillRect(buf, w, h, x0 + rw - 1, y0, 1, rh, argb)
    }

    /** Crisp segmented glyph stroke bars mimicking rendered text density (~4–8% of card area). */
    private fun drawGlyphBands(buf: IntArray, w: Int, h: Int, x0: Int, y0: Int, rw: Int, rh: Int, argb: Int) {
        var x = x0
        val xMax = (x0 + rw).coerceAtMost(w)
        var glyphIdx = 0
        while (x + 3 < xMax) {
            val segW = if (glyphIdx % 3 == 0) 8 else 5
            fillRect(buf, w, h, x, y0, min(segW, xMax - x), rh.coerceAtLeast(2), argb)
            x += segW + 3
            glyphIdx++
        }
    }
}

// =================================================================================================
// 9. Interactive Jetpack Compose Studio (`MultimodalHighImpactStudioScreen`)
// =================================================================================================

/** Interactive UI state for [MultimodalHighImpactStudioScreen]. */
@Immutable
data class MultimodalStudioUiState(
    val selectedStyle: MultimodalVisualStyle = MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY,
    val glassTintOpacity: Float = MultimodalVisualStyle.DEFAULT_GLASS_TINT_OPACITY,
    val reduceTransparency: Boolean = false,
    val increaseContrast: Boolean = false,
    val sunriseWarmRamp: Boolean = false,
    val reduceMotion: Boolean = false,
    val liveProgressFraction: Float = 0.68f,
    val focusBatchSlotIndex: Int = 1,
    val voiceRecordingActive: Boolean = false,
    val passkeyTransport: String = "NFC_HCE",
    val airlockVerifiedCount: Int = 0,
    val ambientDimLevel: Float = 0.64f,
    val expressiveCaptionsEnabled: Boolean = true,
    val vehicleMotionCuesEnabled: Boolean = true,
    val soundNameAlertsEnabled: Boolean = true,
    val lastShieldFeedback: String = "AI Summary Shield locked OFF on breaking_news, banking, medical, legal (BBC 19% safeguard)."
)

/**
 * Interactive Android 16/17 Multimodal UX Studio:
 * - Live 6-style switcher (Material 3 Expressive Day/Night, Tinted Liquid Glass Day/Nocturne,
 *   Bedtime Grayscale Circadian, Archival E-Ink Sunlight)
 * - Live Tinted Glass Opacity Slider (`72%–96%`) + Reduce Transparency / Increase Contrast toggles
 * - Adaptive 1-column (`Compact 360dp`, `Flagship 412dp`) & 2-column Bento grid (`Tablet 840dp`)
 * - All 6 High-Impact Multimodal Use-Case Composable Cards
 * - Hoober Inverted-Fitts's-Law Thumb-Arc Bottom Action Bar (`>= 48dp` floor, `>= 56dp` corners)
 */
@Composable
fun MultimodalHighImpactStudioScreen(
    initialStyle: MultimodalVisualStyle = MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY,
    initialGlassTintOpacity: Float = MultimodalVisualStyle.DEFAULT_GLASS_TINT_OPACITY,
    initialReduceTransparency: Boolean = false,
    initialIncreaseContrast: Boolean = false,
    initialSunriseWarmRamp: Boolean = false,
    initialReduceMotion: Boolean = false,
    onStyleChanged: ((MultimodalVisualStyle) -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val view = LocalView.current

    var selectedStyle by remember(initialStyle) { mutableStateOf(initialStyle) }
    var glassTintOpacity by remember(initialGlassTintOpacity) {
        mutableFloatStateOf(MultimodalVisualStyle.clampGlassTintOpacity(initialGlassTintOpacity))
    }
    var reduceTransparency by remember(initialReduceTransparency) { mutableStateOf(initialReduceTransparency) }
    var increaseContrast by remember(initialIncreaseContrast) { mutableStateOf(initialIncreaseContrast) }
    var sunriseWarmRamp by remember(initialSunriseWarmRamp) { mutableStateOf(initialSunriseWarmRamp) }
    var liveProgress by remember { mutableFloatStateOf(0.68f) }
    var focusBatchSlot by remember { mutableIntStateOf(1) }
    var voiceRecording by remember { mutableStateOf(false) }
    var passkeyTransport by remember { mutableStateOf("NFC_HCE") }
    var airlockVerifiedCount by remember { mutableIntStateOf(0) }
    var ambientDimLevel by remember { mutableFloatStateOf(0.64f) }
    var expressiveCaptions by remember { mutableStateOf(true) }
    var vehicleMotionCues by remember { mutableStateOf(true) }
    var soundNameAlerts by remember { mutableStateOf(true) }
    var shieldStatusNote by remember {
        mutableStateOf("Shield locked OFF on breaking_news, banking, medical, legal (BBC 19% error safeguard).")
    }

    val tokens = remember(selectedStyle, glassTintOpacity, reduceTransparency, increaseContrast, sunriseWarmRamp) {
        MultimodalResolvedPaletteTokens.resolve(
            style = selectedStyle,
            glassTintOpacity = glassTintOpacity,
            reduceTransparency = reduceTransparency,
            increaseContrast = increaseContrast,
            sunriseWarmRamp = sunriseWarmRamp
        )
    }
    val paletteAudit = remember(tokens) { MultimodalColorAudit.auditStylePalette(tokens) }
    val spatialSpring = remember(selectedStyle, initialReduceMotion) {
        MultimodalMotionTokens.resolveSpatial(selectedStyle, initialReduceMotion)
    }
    val fastSpring = remember(selectedStyle, initialReduceMotion) {
        MultimodalMotionTokens.resolveFast(selectedStyle, initialReduceMotion)
    }

    val animatedCanvas by animateColorAsState(
        targetValue = tokens.canvas,
        animationSpec = MultimodalMotionTokens.StandardCalm.toSpringSpec(),
        label = "mm_canvas_color"
    )
    val animatedCornerDp by animateDpAsState(
        targetValue = selectedStyle.cardCornerRadiusDp.dp,
        animationSpec = spatialSpring.toSpringSpec(),
        label = "mm_card_corner_dp"
    )

    MaterialTheme(colorScheme = tokens.toMaterialColorScheme()) {
        BoxWithConstraints(
            modifier = modifier
                .fillMaxSize()
                .testTag(MultimodalStudioTags.STUDIO_ROOT)
                .background(animatedCanvas)
                .let { base ->
                    if (selectedStyle.isGlassStyle && !reduceTransparency) {
                        base.background(
                            Brush.verticalGradient(
                                colors = listOf(
                                    tokens.canvas,
                                    tokens.canvasAccentBand,
                                    tokens.canvas
                                )
                            )
                        )
                    } else {
                        base
                    }
                }
        ) {
            val bentoColumns = MultimodalViewportBucket.resolveBentoColumns(maxWidth.value)
            val cardShape = RoundedCornerShape(animatedCornerDp)

            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .statusBarsPadding()
            ) {
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .testTag(MultimodalStudioTags.STUDIO_SCROLL)
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    // Header Banner
                    MultimodalStudioHeaderCard(
                        tokens = tokens,
                        audit = paletteAudit,
                        spatialSpring = spatialSpring,
                        bentoColumns = bentoColumns,
                        shape = cardShape
                    )

                    // Interactive 6-Style Switcher Strip
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag(MultimodalStudioTags.STYLE_STRIP)
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        MultimodalVisualStyle.entries.forEach { style ->
                            val isSelected = style == selectedStyle
                            MultimodalStyleChip(
                                style = style,
                                selected = isSelected,
                                tokens = tokens,
                                shape = RoundedCornerShape(
                                    if (selectedStyle.isArchivalEink) 4.dp else 16.dp
                                ),
                                onClick = {
                                    selectedStyle = style
                                    onStyleChanged?.invoke(style)
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        SemanticHapticAction.DISCRETE_STEP_TICK
                                    )
                                }
                            )
                        }
                    }

                    // Interactive Glass Opacity & Accessibility Controls
                    MultimodalGlassAndA11yControlsCard(
                        tokens = tokens,
                        audit = paletteAudit,
                        glassTintOpacity = glassTintOpacity,
                        reduceTransparency = reduceTransparency,
                        increaseContrast = increaseContrast,
                        sunriseWarmRamp = sunriseWarmRamp,
                        shape = cardShape,
                        onGlassOpacityChange = { raw ->
                            glassTintOpacity = MultimodalVisualStyle.clampGlassTintOpacity(raw)
                            AndroidSemanticHapticsContract.performSemanticHaptic(
                                view,
                                SemanticHapticAction.DISCRETE_STEP_TICK
                            )
                        },
                        onReduceTransparencyChange = { enabled ->
                            reduceTransparency = enabled
                            AndroidSemanticHapticsContract.performSemanticHaptic(
                                view,
                                if (enabled) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                            )
                        },
                        onIncreaseContrastChange = { enabled ->
                            increaseContrast = enabled
                            AndroidSemanticHapticsContract.performSemanticHaptic(
                                view,
                                if (enabled) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                            )
                        },
                        onSunriseRampChange = { enabled ->
                            sunriseWarmRamp = enabled
                            AndroidSemanticHapticsContract.performSemanticHaptic(
                                view,
                                if (enabled) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                            )
                        }
                    )

                    // Adaptive 6 High-Impact Multimodal Use-Case Cards (1-col Phone / 2-col 840dp Tablet Bento)
                    val cards: List<@Composable (Modifier) -> Unit> = listOf(
                        { cardMod ->
                            LiveProgressUseCaseCard(
                                tokens = tokens,
                                shape = cardShape,
                                progress = liveProgress,
                                onStepProgress = {
                                    liveProgress = if (liveProgress >= 0.95f) 0.25f else (liveProgress + 0.12f).coerceAtMost(1f)
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        SemanticHapticAction.DISCRETE_STEP_TICK
                                    )
                                },
                                modifier = cardMod
                            )
                        },
                        { cardMod ->
                            NotificationTriageShieldCard(
                                tokens = tokens,
                                shape = cardShape,
                                activeBatchSlot = focusBatchSlot,
                                shieldStatusNote = shieldStatusNote,
                                onSelectBatchSlot = { slot ->
                                    focusBatchSlot = slot
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        SemanticHapticAction.DISCRETE_STEP_TICK
                                    )
                                },
                                onTapBlockedShield = { category ->
                                    val decision = NotificationSummarySafetyPolicy.evaluate(category, true)
                                    shieldStatusNote = decision.rationale
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        SemanticHapticAction.ERROR_OR_BLOCKED
                                    )
                                },
                                modifier = cardMod
                            )
                        },
                        { cardMod ->
                            OfflineVoiceCaptureUseCaseCard(
                                tokens = tokens,
                                shape = cardShape,
                                isRecording = voiceRecording,
                                onToggleRecording = {
                                    voiceRecording = !voiceRecording
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        if (voiceRecording) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                                    )
                                },
                                modifier = cardMod
                            )
                        },
                        { cardMod ->
                            SovereignPasskeyAirlockCard(
                                tokens = tokens,
                                shape = cardShape,
                                activeTransport = passkeyTransport,
                                verifiedCount = airlockVerifiedCount,
                                onSelectTransport = { transport ->
                                    passkeyTransport = transport
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        SemanticHapticAction.DISCRETE_STEP_TICK
                                    )
                                },
                                onVerifyAirlock = {
                                    airlockVerifiedCount += 1
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        SemanticHapticAction.COMMIT_CONFIRMATION
                                    )
                                },
                                modifier = cardMod
                            )
                        },
                        { cardMod ->
                            AmbientHomeMatterDimmerCard(
                                tokens = tokens,
                                shape = cardShape,
                                dimLevel = ambientDimLevel,
                                onDimLevelChange = { level ->
                                    val crossedThreshold = abs(level - 0.5f) < 0.04f && abs(ambientDimLevel - 0.5f) >= 0.04f
                                    ambientDimLevel = level.coerceIn(0f, 1f)
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        if (crossedThreshold) SemanticHapticAction.GESTURE_THRESHOLD_CROSS else SemanticHapticAction.DISCRETE_STEP_TICK
                                    )
                                },
                                modifier = cardMod
                            )
                        },
                        { cardMod ->
                            CurbCutSensoryCompanionCard(
                                tokens = tokens,
                                shape = cardShape,
                                expressiveCaptions = expressiveCaptions,
                                vehicleMotionCues = vehicleMotionCues,
                                soundNameAlerts = soundNameAlerts,
                                isBedtimeActive = selectedStyle == MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT,
                                onToggleCaptions = {
                                    expressiveCaptions = !expressiveCaptions
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        if (expressiveCaptions) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                                    )
                                },
                                onToggleMotionCues = {
                                    vehicleMotionCues = !vehicleMotionCues
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        if (vehicleMotionCues) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                                    )
                                },
                                onToggleSoundAlerts = {
                                    soundNameAlerts = !soundNameAlerts
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        if (soundNameAlerts) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                                    )
                                },
                                onActivateBedtime = {
                                    selectedStyle = MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT
                                    onStyleChanged?.invoke(selectedStyle)
                                    AndroidSemanticHapticsContract.performSemanticHaptic(
                                        view,
                                        SemanticHapticAction.COMMIT_CONFIRMATION
                                    )
                                },
                                modifier = cardMod
                            )
                        }
                    )

                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag(MultimodalStudioTags.BENTO_GRID),
                        verticalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        if (bentoColumns == 2) {
                            cards.chunked(2).forEach { pair ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(12.dp)
                                ) {
                                    pair[0](Modifier.weight(1f))
                                    if (pair.size > 1) {
                                        pair[1](Modifier.weight(1f))
                                    } else {
                                        Spacer(Modifier.weight(1f))
                                    }
                                }
                            }
                        } else {
                            cards.forEach { card ->
                                card(Modifier.fillMaxWidth())
                            }
                        }
                    }

                    Spacer(modifier = Modifier.height(6.dp))
                }

                // Hoober Inverted-Fitts's-Law Thumb-Arc Bottom Action Bar (>= 56dp corners, >= 52dp edge center)
                MultimodalThumbArcBottomBar(
                    tokens = tokens,
                    fastSpring = fastSpring,
                    isBedtime = selectedStyle == MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT,
                    onToggleBedtimeOrDay = {
                        selectedStyle = if (selectedStyle.isNight) {
                            MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY
                        } else {
                            MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT
                        }
                        onStyleChanged?.invoke(selectedStyle)
                        AndroidSemanticHapticsContract.performSemanticHaptic(
                            view,
                            SemanticHapticAction.DISCRETE_STEP_TICK
                        )
                    },
                    onPrimaryVoiceToggle = {
                        voiceRecording = !voiceRecording
                        AndroidSemanticHapticsContract.performSemanticHaptic(
                            view,
                            if (voiceRecording) SemanticHapticAction.SWITCH_ENABLE else SemanticHapticAction.SWITCH_DISABLE
                        )
                    },
                    onConfirmAirlock = {
                        airlockVerifiedCount += 1
                        AndroidSemanticHapticsContract.performSemanticHaptic(
                            view,
                            SemanticHapticAction.COMMIT_CONFIRMATION
                        )
                    }
                )
            }
        }
    }
}

// =================================================================================================
// 10. Studio Composable Components & Six High-Impact Use-Case Cards
// =================================================================================================

@Composable
private fun MultimodalGlassCard(
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = shape,
        color = tokens.glassSurfaceFill,
        border = BorderStroke(
            width = if (tokens.style.isArchivalEink || tokens.increaseContrast) 1.5.dp else 1.dp,
            color = tokens.border
        ),
        shadowElevation = 0.dp
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun MultimodalStudioHeaderCard(
    tokens: MultimodalResolvedPaletteTokens,
    audit: MultimodalPaletteAuditReport,
    spatialSpring: MultimodalSpringParams,
    bentoColumns: Int,
    shape: RoundedCornerShape
) {
    MultimodalGlassCard(tokens = tokens, shape = shape) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = tokens.style.displayName,
                    color = tokens.primaryInk,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.Bold,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = tokens.style.badgeTagline,
                    color = tokens.secondaryInk,
                    fontSize = 12.sp,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis
                )
            }
            Spacer(modifier = Modifier.width(8.dp))
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(10.dp))
                    .background(tokens.accent)
                    .padding(horizontal = 10.dp, vertical = 6.dp)
            ) {
                Text(
                    text = "${"%.1f".format(Locale.US, audit.primaryOnSurfaceContrast)}:1",
                    color = tokens.onAccent,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                    fontSize = 12.sp
                )
            }
        }
        Text(
            text = "Spring: ${spatialSpring.displayName} (ζ=${spatialSpring.dampingRatio}, k=${spatialSpring.stiffness.toInt()}) · Bento ${bentoColumns}col · Surface L=${"%.3f".format(Locale.US, audit.surfaceLuminance)}",
            color = tokens.secondaryInk,
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp
        )
    }
}

@Composable
private fun MultimodalStyleChip(
    style: MultimodalVisualStyle,
    selected: Boolean,
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    onClick: () -> Unit
) {
    val bg = if (selected) tokens.accent else tokens.glassElevatedFill
    val fg = if (selected) tokens.onAccent else tokens.primaryInk
    Row(
        modifier = Modifier
            .testTag(MultimodalStudioTags.styleChip(style))
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clip(shape)
            .background(bg)
            .border(1.dp, if (selected) tokens.accent else tokens.border, shape)
            .clickable(onClick = onClick)
            .semantics {
                this.selected = selected
                this.role = Role.RadioButton
                this.contentDescription = style.displayName
            }
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Icon(
            imageVector = style.icon,
            contentDescription = null,
            tint = fg,
            modifier = Modifier.size(16.dp)
        )
        Text(
            text = style.shortLabel,
            color = fg,
            fontSize = 13.sp,
            fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium
        )
    }
}

@Composable
private fun MultimodalGlassAndA11yControlsCard(
    tokens: MultimodalResolvedPaletteTokens,
    audit: MultimodalPaletteAuditReport,
    glassTintOpacity: Float,
    reduceTransparency: Boolean,
    increaseContrast: Boolean,
    sunriseWarmRamp: Boolean,
    shape: RoundedCornerShape,
    onGlassOpacityChange: (Float) -> Unit,
    onReduceTransparencyChange: (Boolean) -> Unit,
    onIncreaseContrastChange: (Boolean) -> Unit,
    onSunriseRampChange: (Boolean) -> Unit
) {
    val opacityPct = (tokens.effectiveGlassTintOpacity * 100f).roundToInt()
    MultimodalGlassCard(tokens = tokens, shape = shape) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Default.Tune, contentDescription = null, tint = tokens.accent, modifier = Modifier.size(18.dp))
                Text(
                    text = "Tinted Glass & Accessibility Controls",
                    color = tokens.primaryInk,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold
                )
            }
            Text(
                text = "Tint $opacityPct% · Worst ${"%.1f".format(Locale.US, audit.worstCaseGlassPrimaryContrast)}:1",
                color = tokens.secondaryInk,
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp
            )
        }

        Slider(
            value = glassTintOpacity,
            onValueChange = onGlassOpacityChange,
            valueRange = MultimodalVisualStyle.MIN_GLASS_TINT_OPACITY..MultimodalVisualStyle.MAX_GLASS_TINT_OPACITY,
            enabled = !reduceTransparency && !increaseContrast,
            colors = SliderDefaults.colors(
                thumbColor = tokens.accent,
                activeTrackColor = tokens.accent,
                inactiveTrackColor = tokens.border,
                disabledThumbColor = tokens.secondaryInk,
                disabledActiveTrackColor = tokens.secondaryInk,
                disabledInactiveTrackColor = tokens.border
            ),
            modifier = Modifier
                .fillMaxWidth()
                .defaultMinSize(minHeight = 48.dp)
                .testTag(MultimodalStudioTags.GLASS_OPACITY_SLIDER)
        )

        MultimodalSwitchRow(
            label = "Reduce Transparency (Opaque Glass)",
            checked = reduceTransparency,
            tokens = tokens,
            tag = MultimodalStudioTags.REDUCE_TRANSPARENCY_TOGGLE,
            onCheckedChange = onReduceTransparencyChange
        )
        MultimodalSwitchRow(
            label = "Increase Contrast (>= 5.5:1 Safeguard)",
            checked = increaseContrast,
            tokens = tokens,
            tag = MultimodalStudioTags.INCREASE_CONTRAST_TOGGLE,
            onCheckedChange = onIncreaseContrastChange
        )
        if (tokens.style.isCircadianGrayscale) {
            MultimodalSwitchRow(
                label = "Sunrise Warm Ramp (Chroma <= 0.06)",
                checked = sunriseWarmRamp,
                tokens = tokens,
                tag = MultimodalStudioTags.SUNRISE_RAMP_TOGGLE,
                onCheckedChange = onSunriseRampChange
            )
        }
    }
}

@Composable
private fun MultimodalSwitchRow(
    label: String,
    checked: Boolean,
    tokens: MultimodalResolvedPaletteTokens,
    tag: String,
    onCheckedChange: (Boolean) -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .defaultMinSize(minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable { onCheckedChange(!checked) }
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Text(
            text = label,
            color = tokens.primaryInk,
            fontSize = 13.sp,
            modifier = Modifier.weight(1f)
        )
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            modifier = Modifier.testTag(tag),
            colors = SwitchDefaults.colors(
                checkedThumbColor = tokens.onAccent,
                checkedTrackColor = tokens.accent,
                uncheckedThumbColor = tokens.secondaryInk,
                uncheckedTrackColor = tokens.surfaceElevated,
                uncheckedBorderColor = tokens.border
            )
        )
    }
}

@Composable
private fun LiveProgressUseCaseCard(
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    progress: Float,
    onStepProgress: () -> Unit,
    modifier: Modifier = Modifier
) {
    val pct = (progress * 100f).roundToInt()
    MultimodalGlassCard(
        tokens = tokens,
        shape = shape,
        modifier = modifier.testTag(MultimodalStudioTags.CARD_LIVE_PROGRESS)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Default.Timer, contentDescription = null, tint = tokens.accent, modifier = Modifier.size(18.dp))
            Text("1. Zero-Launch Live Progress", color = tokens.primaryInk, fontWeight = FontWeight.Bold, fontSize = 14.sp)
        }
        Text(
            text = "Android 16/17 ProgressStyle & Metric Style Live Update · Now Bar capsule",
            color = tokens.secondaryInk,
            fontSize = 12.sp
        )
        // Segmented ProgressStyle bar
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(10.dp)
                .clip(RoundedCornerShape(5.dp))
                .background(tokens.surfaceElevated)
                .border(1.dp, tokens.border, RoundedCornerShape(5.dp))
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(progress.coerceIn(0.05f, 1f))
                    .height(10.dp)
                    .background(tokens.accent)
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Text(
                text = "Transit ETA · $pct% · 6 min",
                color = tokens.primaryInk,
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp
            )
            MultimodalActionPill(
                label = "Advance +12%",
                tokens = tokens,
                tag = MultimodalStudioTags.LIVE_PROGRESS_STEP_BTN,
                onClick = onStepProgress
            )
        }
    }
}

@Composable
private fun NotificationTriageShieldCard(
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    activeBatchSlot: Int,
    shieldStatusNote: String,
    onSelectBatchSlot: (Int) -> Unit,
    onTapBlockedShield: (NotificationRiskCategory) -> Unit,
    modifier: Modifier = Modifier
) {
    val batchWindows = listOf("08:00", "13:00", "19:00")
    val blockedCategories = listOf(
        NotificationRiskCategory.BREAKING_NEWS,
        NotificationRiskCategory.BANKING,
        NotificationRiskCategory.MEDICAL,
        NotificationRiskCategory.LEGAL
    )
    MultimodalGlassCard(
        tokens = tokens,
        shape = shape,
        modifier = modifier.testTag(MultimodalStudioTags.CARD_NOTIFICATION_TRIAGE)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Default.Notifications, contentDescription = null, tint = tokens.statusBlocked, modifier = Modifier.size(18.dp))
            Text("2. Notification Triage & 3x/Day Batcher", color = tokens.primaryInk, fontWeight = FontWeight.Bold, fontSize = 14.sp)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
            batchWindows.forEachIndexed { index, label ->
                val active = index == activeBatchSlot
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .defaultMinSize(minHeight = 48.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(if (active) tokens.accent else tokens.surfaceElevated)
                        .border(1.dp, tokens.border, RoundedCornerShape(10.dp))
                        .clickable { onSelectBatchSlot(index) },
                    contentAlignment = Alignment.Center
                ) {
                    Text(
                        text = label,
                        color = if (active) tokens.onAccent else tokens.primaryInk,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 12.sp
                    )
                }
            }
        }
        // High-Stakes AI Summary Shield Banner
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .testTag(MultimodalStudioTags.SHIELD_LOCKED_BANNER)
                .clip(RoundedCornerShape(10.dp))
                .background(tokens.surfaceElevated)
                .border(1.dp, tokens.statusBlocked, RoundedCornerShape(10.dp))
                .padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Default.Shield, contentDescription = null, tint = tokens.statusBlocked, modifier = Modifier.size(16.dp))
                Text(
                    text = "AI Summary Shield: LOCKED OFF (BBC 19% Safeguard)",
                    color = tokens.statusBlocked,
                    fontWeight = FontWeight.Bold,
                    fontSize = 12.sp
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                blockedCategories.forEach { cat ->
                    Row(
                        modifier = Modifier
                            .testTag(MultimodalStudioTags.shieldBadge(cat.wireId))
                            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(8.dp))
                            .background(tokens.glassSurfaceFill)
                            .border(1.dp, tokens.statusBlocked, RoundedCornerShape(8.dp))
                            .clickable { onTapBlockedShield(cat) }
                            .padding(horizontal = 8.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Icon(Icons.Default.Lock, contentDescription = null, tint = tokens.statusBlocked, modifier = Modifier.size(14.dp))
                        Text(text = cat.wireId, color = tokens.primaryInk, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                    }
                }
            }
            Text(text = shieldStatusNote, color = tokens.secondaryInk, fontSize = 11.sp)
        }
    }
}

@Composable
private fun OfflineVoiceCaptureUseCaseCard(
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    isRecording: Boolean,
    onToggleRecording: () -> Unit,
    modifier: Modifier = Modifier
) {
    MultimodalGlassCard(
        tokens = tokens,
        shape = shape,
        modifier = modifier.testTag(MultimodalStudioTags.CARD_VOICE_CAPTURE)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Default.Mic, contentDescription = null, tint = tokens.statusOk, modifier = Modifier.size(18.dp))
            Text("3. Offline Lecture & Voice Capture", color = tokens.primaryInk, fontWeight = FontWeight.Bold, fontSize = 14.sp)
        }
        Text(
            text = "18-hr local ring buffer (1,080 min · local only) · Expressive Captions",
            color = tokens.secondaryInk,
            fontSize = 12.sp
        )
        Text(
            text = "[emphatic] \"Notice the spring damping ratio.\"  [applause]  [whisper]",
            color = tokens.primaryInk,
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp
        )
        MultimodalActionPill(
            label = if (isRecording) "Pause Local Capture" else "Start 18-hr Capture",
            tokens = tokens,
            tag = MultimodalStudioTags.VOICE_RECORD_BTN,
            onClick = onToggleRecording
        )
    }
}

@Composable
private fun SovereignPasskeyAirlockCard(
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    activeTransport: String,
    verifiedCount: Int,
    onSelectTransport: (String) -> Unit,
    onVerifyAirlock: () -> Unit,
    modifier: Modifier = Modifier
) {
    val transports = listOf(
        "NFC_HCE" to Pair("Open HCE NFC", Icons.Default.Nfc),
        "QR_OFFLINE" to Pair("QR Fallback", Icons.Default.QrCode2),
        "UWB_CS" to Pair("UWB / CS Airlock", Icons.Default.Sensors)
    )
    MultimodalGlassCard(
        tokens = tokens,
        shape = shape,
        modifier = modifier.testTag(MultimodalStudioTags.CARD_PASSKEY_AIRLOCK)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Default.Security, contentDescription = null, tint = tokens.accent, modifier = Modifier.size(18.dp))
            Text("4. Sovereign Passkey & UWB Airlock", color = tokens.primaryInk, fontWeight = FontWeight.Bold, fontSize = 14.sp)
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            transports.forEach { (id, meta) ->
                val selected = id == activeTransport
                Row(
                    modifier = Modifier
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(if (selected) tokens.accent else tokens.surfaceElevated)
                        .border(1.dp, tokens.border, RoundedCornerShape(10.dp))
                        .clickable { onSelectTransport(id) }
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon(meta.second, contentDescription = null, tint = if (selected) tokens.onAccent else tokens.primaryInk, modifier = Modifier.size(15.dp))
                    Text(meta.first, color = if (selected) tokens.onAccent else tokens.primaryInk, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Text(
                text = "Channel: $activeTransport · Proofs: $verifiedCount",
                color = tokens.secondaryInk,
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp
            )
            MultimodalActionPill(
                label = "Verify (CONFIRM)",
                tokens = tokens,
                tag = MultimodalStudioTags.PASSKEY_VERIFY_BTN,
                onClick = onVerifyAirlock
            )
        }
    }
}

@Composable
private fun AmbientHomeMatterDimmerCard(
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    dimLevel: Float,
    onDimLevelChange: (Float) -> Unit,
    modifier: Modifier = Modifier
) {
    val envelope = remember(dimLevel) { AndroidSemanticHapticsContract.ambientDimmerWaveformEnvelope(dimLevel) }
    val envelopeValidation = remember(envelope) { AndroidSemanticHapticsContract.validateWaveformEnvelope(envelope) }
    val dimPct = (dimLevel * 100f).roundToInt()

    MultimodalGlassCard(
        tokens = tokens,
        shape = shape,
        modifier = modifier.testTag(MultimodalStudioTags.CARD_AMBIENT_HOME)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Default.Lightbulb, contentDescription = null, tint = tokens.statusWarn, modifier = Modifier.size(18.dp))
            Text("5. Ambient Home Matter/Thread Dimmer", color = tokens.primaryInk, fontWeight = FontWeight.Bold, fontSize = 14.sp)
        }
        Text(
            text = "Studio Lamp · $dimPct% · WaveformEnvelope (${envelopeValidation.controlPointCount} pts, ${envelopeValidation.totalDurationMs}ms, >=20ms)",
            color = tokens.secondaryInk,
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp
        )
        Slider(
            value = dimLevel,
            onValueChange = onDimLevelChange,
            valueRange = 0f..1f,
            colors = SliderDefaults.colors(
                thumbColor = tokens.accent,
                activeTrackColor = tokens.accent,
                inactiveTrackColor = tokens.border
            ),
            modifier = Modifier
                .fillMaxWidth()
                .defaultMinSize(minHeight = 48.dp)
                .testTag(MultimodalStudioTags.AMBIENT_DIM_SLIDER)
        )
    }
}

@Composable
private fun CurbCutSensoryCompanionCard(
    tokens: MultimodalResolvedPaletteTokens,
    shape: RoundedCornerShape,
    expressiveCaptions: Boolean,
    vehicleMotionCues: Boolean,
    soundNameAlerts: Boolean,
    isBedtimeActive: Boolean,
    onToggleCaptions: () -> Unit,
    onToggleMotionCues: () -> Unit,
    onToggleSoundAlerts: () -> Unit,
    onActivateBedtime: () -> Unit,
    modifier: Modifier = Modifier
) {
    MultimodalGlassCard(
        tokens = tokens,
        shape = shape,
        modifier = modifier.testTag(MultimodalStudioTags.CARD_CURB_CUT_SENSORY)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Default.AccessibilityNew, contentDescription = null, tint = tokens.statusOk, modifier = Modifier.size(18.dp))
            Text("6. Curb-Cut Sensory Companion", color = tokens.primaryInk, fontWeight = FontWeight.Bold, fontSize = 14.sp)
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            SensoryChip("Captions", Icons.Default.Subtitles, expressiveCaptions, tokens, onToggleCaptions)
            SensoryChip("Motion Cues", Icons.Default.AutoAwesome, vehicleMotionCues, tokens, onToggleMotionCues)
            SensoryChip("Sound/Name", Icons.Default.Hearing, soundNameAlerts, tokens, onToggleSoundAlerts)
        }
        MultimodalActionPill(
            label = if (isBedtimeActive) "Bedtime Grayscale Active" else "Activate Bedtime Grayscale",
            tokens = tokens,
            tag = MultimodalStudioTags.BEDTIME_QUICK_BTN,
            onClick = onActivateBedtime
        )
    }
}

@Composable
private fun SensoryChip(
    label: String,
    icon: ImageVector,
    active: Boolean,
    tokens: MultimodalResolvedPaletteTokens,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(if (active) tokens.accent else tokens.surfaceElevated)
            .border(1.dp, tokens.border, RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        Icon(icon, contentDescription = null, tint = if (active) tokens.onAccent else tokens.primaryInk, modifier = Modifier.size(15.dp))
        Text(label, color = if (active) tokens.onAccent else tokens.primaryInk, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun MultimodalActionPill(
    label: String,
    tokens: MultimodalResolvedPaletteTokens,
    tag: String,
    onClick: () -> Unit
) {
    Box(
        modifier = Modifier
            .testTag(tag)
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(tokens.accent)
            .clickable(onClick = onClick)
            .semantics {
                role = Role.Button
                contentDescription = label
            }
            .padding(horizontal = 14.dp, vertical = 10.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(
            text = label,
            color = tokens.onAccent,
            fontSize = 12.sp,
            fontWeight = FontWeight.Bold
        )
    }
}

@Composable
private fun MultimodalThumbArcBottomBar(
    tokens: MultimodalResolvedPaletteTokens,
    fastSpring: MultimodalSpringParams,
    isBedtime: Boolean,
    onToggleBedtimeOrDay: () -> Unit,
    onPrimaryVoiceToggle: () -> Unit,
    onConfirmAirlock: () -> Unit
) {
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .testTag(MultimodalStudioTags.THUMB_ARC_BAR)
            .navigationBarsPadding()
            .padding(horizontal = 12.dp, vertical = 8.dp),
        shape = RoundedCornerShape(if (tokens.style.isArchivalEink) 6.dp else 28.dp),
        color = tokens.glassElevatedFill,
        border = BorderStroke(1.dp, tokens.border)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 10.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            // Left Corner Target: strictly >= 56dp (Hoober Corner Zone)
            Box(
                modifier = Modifier
                    .testTag(MultimodalStudioTags.THUMB_CORNER_LEFT)
                    .defaultMinSize(minWidth = 56.dp, minHeight = 56.dp)
                    .clip(CircleShape)
                    .background(tokens.glassSurfaceFill)
                    .border(1.dp, tokens.border, CircleShape)
                    .clickable(onClick = onToggleBedtimeOrDay)
                    .semantics {
                        role = Role.Button
                        contentDescription = if (isBedtime) "Switch to Day" else "Switch to Bedtime Grayscale"
                    },
                contentAlignment = Alignment.Center
            ) {
                Icon(
                    imageVector = if (isBedtime) Icons.Default.WbSunny else Icons.Default.Bedtime,
                    contentDescription = null,
                    tint = tokens.primaryInk,
                    modifier = Modifier.size(22.dp)
                )
            }

            // Center-Edge Primary Target: strictly >= 52dp height (Hoober Edge Zone, >= 48dp Android floor)
            Row(
                modifier = Modifier
                    .weight(1f)
                    .testTag(MultimodalStudioTags.THUMB_CENTER_PRIMARY)
                    .defaultMinSize(minWidth = 48.dp, minHeight = 52.dp)
                    .clip(RoundedCornerShape(22.dp))
                    .background(tokens.accent)
                    .clickable(onClick = onPrimaryVoiceToggle)
                    .semantics {
                        role = Role.Button
                        contentDescription = "Thumb-Arc Voice & Multimodal Capture (${fastSpring.displayName})"
                    }
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center
            ) {
                Icon(
                    imageVector = Icons.Default.Mic,
                    contentDescription = null,
                    tint = tokens.onAccent,
                    modifier = Modifier.size(18.dp)
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = "Voice Capture",
                    color = tokens.onAccent,
                    fontWeight = FontWeight.Bold,
                    fontSize = 14.sp
                )
            }

            // Right Corner Target: strictly >= 56dp (Hoober Corner Zone)
            Box(
                modifier = Modifier
                    .testTag(MultimodalStudioTags.THUMB_CORNER_RIGHT)
                    .defaultMinSize(minWidth = 56.dp, minHeight = 56.dp)
                    .clip(CircleShape)
                    .background(tokens.glassSurfaceFill)
                    .border(1.dp, tokens.border, CircleShape)
                    .clickable(onClick = onConfirmAirlock)
                    .semantics {
                        role = Role.Button
                        contentDescription = "Verify Sovereign Passkey Airlock"
                    },
                contentAlignment = Alignment.Center
            ) {
                Icon(
                    imageVector = Icons.Default.CheckCircle,
                    contentDescription = null,
                    tint = tokens.accent,
                    modifier = Modifier.size(22.dp)
                )
            }
        }
    }
}
