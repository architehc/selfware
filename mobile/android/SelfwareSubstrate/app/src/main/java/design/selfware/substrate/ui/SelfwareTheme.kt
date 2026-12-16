package design.selfware.substrate.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.MascotExpressionState
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

/**
 * Architectural Light + Dark + Pass A Semantic OLED Dark color palettes:
 * - Light: Crisp Paper (`#F8F9FA` / `#FFFFFF`) + Cool Steel-Cobalt (`#2563EB`) + Emerald (`#059669`) + Muted Rose (`#E11D48`)
 * - Dark: Studio Carbon (`#0A0C0F` / `#111418`, `#1F242C` hairline) + Cool Steel-Cobalt (`#60A5FA`) + Emerald (`#34D399`) + Muted Rose (`#FB7185`)
 * - PassAOledDark / OledDark: Pass A Elevated Obsidian Ladder (`#0D1117` Canvas -> `#161B22` Surface -> `#1C232D` SurfaceElevated,
 *   `#8B98A8` TextMuted >= 4.8:1 WCAG AA, semantic state tokens `#58A6FF` / `#E5A93B` / `#3FB950` / `#F85149`).
 */
@Immutable
data class SelfwarePalette(
    val canvas: Color,
    val panel: Color,
    val panelAlt: Color,
    val hairline: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val textMuted: Color,
    val accent: Color,
    val accentAlt: Color,
    val statusVerified: Color,
    val statusPartial: Color,
    val statusBlocked: Color,
    val statusInfo: Color,
    val isDark: Boolean,
    val statusNeutral: Color = if (isDark) Color(0xFF94A3B8) else Color(0xFF64748B),
    val statusRose: Color = statusBlocked
) {
    /** Pass A alias for `panel` (`#161B22` in `OledDark`). */
    val surface: Color
        get() = panel

    /** Pass A alias for `panelAlt` (`#1C232D` in `OledDark`). */
    val surfaceElevated: Color
        get() = panelAlt

    companion object {
        val Light = SelfwarePalette(
            canvas = Color(0xFFF8F9FA),
            panel = Color(0xFFFFFFFF),
            panelAlt = Color(0xFFF1F3F5),
            hairline = Color(0xFFE2E8F0),
            textPrimary = Color(0xFF0F172A),
            textSecondary = Color(0xFF475569),
            textMuted = Color(0xFF526071),
            accent = Color(0xFF2563EB),
            accentAlt = Color(0xFF3B82F6),
            statusVerified = Color(0xFF059669),
            statusPartial = Color(0xFFB45309),
            statusBlocked = Color(0xFFE11D48),
            statusInfo = Color(0xFF2563EB),
            isDark = false,
            statusNeutral = Color(0xFF64748B),
            statusRose = Color(0xFFE11D48)
        )

        val Dark = SelfwarePalette(
            canvas = Color(0xFF0A0C0F),
            panel = Color(0xFF111418),
            panelAlt = Color(0xFF161B22),
            hairline = Color(0xFF1F242C),
            textPrimary = Color(0xFFF0F4F8),
            textSecondary = Color(0xFF9FB0C0),
            textMuted = Color(0xFF7D8E9F),
            accent = Color(0xFF60A5FA),
            accentAlt = Color(0xFF3B82F6),
            statusVerified = Color(0xFF34D399),
            statusPartial = Color(0xFFFBBF24),
            statusBlocked = Color(0xFFFB7185),
            statusInfo = Color(0xFF60A5FA),
            isDark = true,
            statusNeutral = Color(0xFF94A3B8),
            statusRose = Color(0xFFFB7185)
        )

        /**
         * Pass A semantic OLED-friendly elevated dark surface ladder (`#0D1117 -> #161B22 -> #1C232D`)
         * with `>= 4.8:1` WCAG AA muted text (`#8B98A8` clears `5.39:1` on `#1C232D`) and honest
         * control-plane state tokens (`StateRunning #58A6FF`, `StateApproval #E5A93B`,
         * `StateVerified #3FB950`, `StateGuardrail #F85149`).
         */
        val OledDark = SelfwarePalette(
            canvas = Color(0xFF0D1117),
            panel = Color(0xFF161B22),
            panelAlt = Color(0xFF1C232D),
            hairline = Color(0xFF2D3642),
            textPrimary = Color(0xFFF0F6FC),
            textSecondary = Color(0xFFA6B5C6),
            textMuted = Color(0xFF8B98A8),
            accent = Color(0xFFE8832A),
            accentAlt = Color(0xFF58A6FF),
            statusVerified = Color(0xFF3FB950),
            statusPartial = Color(0xFFE5A93B),
            statusBlocked = Color(0xFFF85149),
            statusInfo = Color(0xFF58A6FF),
            isDark = true,
            statusNeutral = Color(0xFF94A3B8),
            statusRose = Color(0xFFF85149)
        )

        val PassAOledDark: SelfwarePalette = OledDark
    }
}

val LocalSelfwarePalette = staticCompositionLocalOf { SelfwarePalette.Dark }

/**
 * Luminance-aware foreground text/icon color using the WCAG crossover (`L ≈ 0.179`)
 * so every accent button/badge maximizes contrast.
 */
fun contrastContentColor(background: Color): Color =
    if (background.luminance() > 0.179f) Color(0xFF0A0C0F) else Color.White

/** Porter-Duff source-over composite of [foreground] onto [background] (opaque result). */
fun compositeColorOver(foreground: Color, background: Color): Color {
    val alpha = foreground.alpha.coerceIn(0f, 1f)
    val inv = 1f - alpha
    return Color(
        red = (foreground.red * alpha + background.red * inv).coerceIn(0f, 1f),
        green = (foreground.green * alpha + background.green * inv).coerceIn(0f, 1f),
        blue = (foreground.blue * alpha + background.blue * inv).coerceIn(0f, 1f),
        alpha = 1f
    )
}

/** Computes WCAG 2.1 relative-luminance contrast ratio between [foreground] and [background]. */
fun wcagContrastRatio(foreground: Color, background: Color): Double {
    val fgOpaque = if (foreground.alpha < 0.999f) compositeColorOver(foreground, background) else foreground
    val l1 = fgOpaque.luminance().toDouble()
    val l2 = background.luminance().toDouble()
    return (maxOf(l1, l2) + 0.05) / (minOf(l1, l2) + 0.05)
}

/**
 * Resolves a WCAG AA (`>= 4.5:1`) foreground ink color for [accent] rendered on [background].
 * - In Light mode, maps default Steel-Cobalt (`#2563EB` / `#3B82F6`) to darkened `#1D4ED8` when
 *   sufficient, and otherwise progressively blends toward Studio Ink (`#0F172A`).
 * - In Dark mode, preserves [accent] when it already clears [minContrast], and otherwise blends
 *   toward Chalk Ink (`#F0F4F8`).
 */
fun accessibleAccentInk(
    accent: Color,
    background: Color,
    isDark: Boolean,
    minContrast: Double = 4.5
): Color {
    if (!isDark && (accent == SelfwarePalette.Light.accent || accent == SelfwarePalette.Light.accentAlt)) {
        val steelCobaltInk = Color(0xFF1D4ED8)
        if (wcagContrastRatio(steelCobaltInk, background) >= minContrast) {
            return steelCobaltInk
        }
    }
    if (wcagContrastRatio(accent, background) >= minContrast) {
        return accent
    }
    val target = if (isDark) Color(0xFFF0F4F8) else Color(0xFF0F172A)
    var lo = 0f
    var hi = 1f
    var best = target
    repeat(24) {
        val mid = (lo + hi) * 0.5f
        val candidate = Color(
            red = (accent.red + (target.red - accent.red) * mid).coerceIn(0f, 1f),
            green = (accent.green + (target.green - accent.green) * mid).coerceIn(0f, 1f),
            blue = (accent.blue + (target.blue - accent.blue) * mid).coerceIn(0f, 1f),
            alpha = 1f
        )
        if (wcagContrastRatio(candidate, background) >= minContrast) {
            best = candidate
            hi = mid
        } else {
            lo = mid
        }
    }
    return best
}

/** Safe `#RRGGBB` Compose Color parser falling back to the active Steel-Cobalt accent. */
@Composable
@ReadOnlyComposable
fun parseHexColorOrAccent(
    hex: String?,
    fallback: Color = SelfwareColors.Accent
): Color = Color(HexColor.parseArgb(hex, fallback.toArgb().toLong()))

/** Legacy `#RRGGBB` parser preserving Amber fallback for non-UI tests if referenced. */
fun parseHexColorOrAmber(hex: String?): Color = Color(HexColor.parseArgb(hex))

/**
 * CompositionLocal-backed Architectural Light + Dark token facade, extended with Pass A
 * semantic OLED dark tokens (`#0D1117` -> `#161B22` -> `#1C232D`, `#8B98A8` TextMuted >= 4.8:1 AA,
 * `StateRunning`, `StateApproval`, `StateVerified`, `StateGuardrail`).
 */
object SelfwareColors {
    val Canvas: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.canvas
    val Panel: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.panel
    val PanelAlt: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.panelAlt
    val Hairline: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.hairline

    val TextPrimary: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.textPrimary
    val TextSecondary: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.textSecondary
    val TextMuted: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.textMuted

    val Accent: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.accent
    val AccentAlt: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.accentAlt

    val StatusVerified: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.statusVerified
    val StatusPartial: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.statusPartial
    val StatusBlocked: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.statusBlocked
    val StatusInfo: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.statusInfo
    val StatusNeutral: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.statusNeutral
    val StatusRose: Color
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.statusRose

    val IsDark: Boolean
        @Composable @ReadOnlyComposable get() = LocalSelfwarePalette.current.isDark

    // Pass A elevated OLED dark surface ladder & high-contrast text constants
    val OledCanvas: Color = Color(0xFF0D1117)
    val Surface: Color = Color(0xFF161B22)
    val SurfaceElevated: Color = Color(0xFF1C232D)
    val OledHairline: Color = Color(0xFF2D3642)
    val OledTextPrimary: Color = Color(0xFFF0F6FC)
    val OledTextSecondary: Color = Color(0xFFA6B5C6)
    val OledTextMuted: Color = Color(0xFF8B98A8)

    // Brand accents
    val PhiAmber: Color = Color(0xFFE8832A)
    val PhiGold: Color = Color(0xFFF5B027)

    // Pass A semantic control-plane state tokens
    val StateRunning: Color = Color(0xFF58A6FF)
    val StateApproval: Color = Color(0xFFE5A93B)
    val StateVerified: Color = Color(0xFF3FB950)
    val StateGuardrail: Color = Color(0xFFF85149)

    /** Computes WCAG 2.1 contrast ratio between two sRGB colors for automated accessibility tests. */
    fun contrastRatio(fg: Color, bg: Color): Double {
        fun linear(c: Float): Double {
            val d = c.toDouble()
            return if (d <= 0.03928) d / 12.92 else ((d + 0.055) / 1.055).pow(2.4)
        }
        fun relLuminance(color: Color): Double =
            0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)

        val effectiveFg = if (fg.alpha < 0.999f) compositeColorOver(fg, bg) else fg
        val l1 = max(relLuminance(effectiveFg), relLuminance(bg))
        val l2 = min(relLuminance(effectiveFg), relLuminance(bg))
        return (l1 + 0.05) / (l2 + 0.05)
    }
}

/** Ergonomic Material 3 spacing, `48x48 dp` touch targets, and `150–300 ms` motion bounds (Pass A). */
object SelfwareMetrics {
    val MinTouchTarget: Dp = 48.dp
    val ScreenPadding: Dp = 16.dp
    val CardPadding: Dp = 16.dp
    val SectionSpacing: Dp = 16.dp
    val ElementSpacing: Dp = 10.dp
    val CardRadius: Dp = 14.dp
    val ChipRadius: Dp = 10.dp

    const val FastTransitionMs: Int = 180
    const val StandardTransitionMs: Int = 240

    const val MinBodySp: Float = 16f
    const val MinMonoSp: Float = 13f
}

/**
 * Dual-font Material 3 typography (Pass A):
 * - Clean sans-serif (`>= 16.sp` body)
 * - Crisp monospace (`>= 13.sp`, `fontFeatureSettings = "\"liga\" 0, \"calt\" 0, \"tnum\" 1"`).
 */
object SelfwareTypography {
    const val MONO_FONT_FEATURE_SETTINGS: String = "\"liga\" 0, \"calt\" 0, \"tnum\" 1"

    val MonoCode = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontSize = 13.sp,
        lineHeight = 18.sp,
        fontFeatureSettings = MONO_FONT_FEATURE_SETTINGS
    )

    val MonoBadge = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.SemiBold,
        fontSize = 13.sp,
        lineHeight = 16.sp,
        fontFeatureSettings = MONO_FONT_FEATURE_SETTINGS
    )

    val SectionLabel = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.SemiBold,
        fontSize = 13.sp,
        lineHeight = 16.sp,
        letterSpacing = 0.6.sp,
        fontFeatureSettings = MONO_FONT_FEATURE_SETTINGS
    )

    val MonoMetric = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Bold,
        fontSize = 22.sp,
        lineHeight = 28.sp,
        fontFeatureSettings = MONO_FONT_FEATURE_SETTINGS
    )

    val Material3Typography = Typography(
        headlineSmall = TextStyle(
            fontFamily = FontFamily.SansSerif,
            fontWeight = FontWeight.Bold,
            fontSize = 22.sp,
            lineHeight = 28.sp
        ),
        titleMedium = TextStyle(
            fontFamily = FontFamily.SansSerif,
            fontWeight = FontWeight.SemiBold,
            fontSize = 17.sp,
            lineHeight = 22.sp
        ),
        bodyLarge = TextStyle(
            fontFamily = FontFamily.SansSerif,
            fontWeight = FontWeight.Normal,
            fontSize = 16.sp,
            lineHeight = 23.sp
        ),
        bodyMedium = TextStyle(
            fontFamily = FontFamily.SansSerif,
            fontWeight = FontWeight.Normal,
            fontSize = 16.sp,
            lineHeight = 22.sp
        ),
        bodySmall = TextStyle(
            fontFamily = FontFamily.SansSerif,
            fontWeight = FontWeight.Normal,
            fontSize = 14.sp,
            lineHeight = 20.sp
        ),
        labelLarge = TextStyle(
            fontFamily = FontFamily.SansSerif,
            fontWeight = FontWeight.SemiBold,
            fontSize = 15.sp,
            lineHeight = 20.sp
        ),
        labelMedium = TextStyle(
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.SemiBold,
            fontSize = 13.sp,
            lineHeight = 16.sp,
            fontFeatureSettings = MONO_FONT_FEATURE_SETTINGS
        )
    )
}

/** Immediate `< 100 ms` Android tactile feedback and attention-only milestone haptics (Pass A). */
object SelfwareHaptics {
    const val MAX_FEEDBACK_LATENCY_MS: Int = 100

    fun tap(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
    }

    fun selection(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
    }

    fun milestoneVerified(view: View) {
        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            HapticFeedbackConstants.CONFIRM
        } else {
            HapticFeedbackConstants.CONTEXT_CLICK
        }
        view.performHapticFeedback(code)
    }

    fun milestoneApproval(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
    }

    fun milestoneGuardrail(view: View) {
        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            HapticFeedbackConstants.REJECT
        } else {
            HapticFeedbackConstants.LONG_PRESS
        }
        view.performHapticFeedback(code)
    }
}

/** Guarantees Material 3 minimum `48x48 dp` touch target (Pass A). */
fun Modifier.m3TouchTarget(): Modifier =
    defaultMinSize(minWidth = SelfwareMetrics.MinTouchTarget, minHeight = SelfwareMetrics.MinTouchTarget)

/**
 * Resolves the Floating Phi Orb ring border color across the 6 expression states using
 * Cool Steel-Cobalt, Emerald, Monochrome Slate, and Muted Rose (zero orange/amber chrome).
 */
fun orbRingColor(state: MascotExpressionState, palette: SelfwarePalette): Color = when (state) {
    MascotExpressionState.IDLE -> palette.statusNeutral
    MascotExpressionState.LISTENING -> palette.statusVerified
    MascotExpressionState.THINKING -> palette.accent
    MascotExpressionState.ACTIVE_PERIPHERAL -> palette.accentAlt
    MascotExpressionState.SUCCESS -> palette.statusVerified
    MascotExpressionState.SKEPTICAL_ERROR -> palette.statusRose
}

enum class HonestStatusLevel {
    VERIFIED,
    PARTIAL,
    BLOCKED,
    INFO,
    NEUTRAL;

    fun resolveColor(palette: SelfwarePalette): Color = when (this) {
        VERIFIED -> palette.statusVerified
        PARTIAL -> palette.statusPartial
        BLOCKED -> palette.statusBlocked
        INFO -> palette.statusInfo
        NEUTRAL -> palette.statusNeutral
    }

    /**
     * WCAG AA (`>= 4.5:1`) label color for small status badges & inline text across
     * `panel` (`#FFFFFF`), `panelAlt` (`#F1F3F5`), `6%` tinted badge chips, and `12%` selected rows.
     * Preserves `#059669` Emerald, `#2563EB` Cobalt, `#B45309` Amber, and `#E11D48` Rose on
     * dots/borders in Light mode while darkening badge text for crisp AA contrast.
     */
    fun resolveTextColor(palette: SelfwarePalette): Color = if (palette.isDark) {
        resolveColor(palette)
    } else {
        when (this) {
            VERIFIED -> Color(0xFF065F46)
            PARTIAL -> Color(0xFF92400E)
            BLOCKED -> Color(0xFFBE123C)
            INFO -> Color(0xFF1D4ED8)
            NEUTRAL -> palette.textMuted
        }
    }

    @Composable
    @ReadOnlyComposable
    fun color(): Color = resolveColor(LocalSelfwarePalette.current)

    @Composable
    @ReadOnlyComposable
    fun textColor(): Color = resolveTextColor(LocalSelfwarePalette.current)
}

/**
 * Wraps a technical LTR token (byte/ms counters, `$LAST_APP_ID`, `HEAD~1`, `vN -> vN-1`,
 * `sel=...`, SHA-256 hashes, `[[record:ULID]]`, `ML-DSA-65`, `ML-KEM-768`, `swpq1`) in
 * Unicode Left-to-Right Isolate controls (`U+2066` LRI ... `U+2069` PDI) so UAX #9 BiDi
 * reordering never scrambles numerals, arrows, or punctuation inside RTL paragraphs.
 */
fun ltrIsolate(text: String): String {
    if (text.isEmpty()) return text
    if (text.startsWith("\u2066") && text.endsWith("\u2069")) return text
    return "\u2066$text\u2069"
}

/**
 * Applies [ltrIsolate] whenever the active Compose [LocalLayoutDirection] is [LayoutDirection.Rtl],
 * preserving exact raw strings in [LayoutDirection.Ltr] while preventing UAX #9 token scrambling
 * under RTL layouts (Arabic, Hebrew, Persian, Urdu, Force-RTL).
 */
@Composable
@ReadOnlyComposable
fun ltrToken(text: String): String =
    if (LocalLayoutDirection.current == LayoutDirection.Rtl) ltrIsolate(text) else text

/**
 * Dynamically scales a circular badge diameter with [LocalDensity.fontScale] (`>= 1.0f`) so
 * `sp`-sized numerals inside circular step badges never clip at `fontScale = 2.0f`.
 */
@Composable
@ReadOnlyComposable
fun scaledCircularBadgeSize(baseDiameter: Dp = 24.dp): Dp {
    val scale = maxOf(1f, LocalDensity.current.fontScale)
    return (baseDiameter.value * scale).dp
}

@Composable
fun HonestStatusBadge(
    label: String,
    level: HonestStatusLevel,
    modifier: Modifier = Modifier,
    maxLines: Int = 2
) {
    val badgeColor = level.color()
    val labelColor = level.textColor()
    val bgAlpha = if (SelfwareColors.IsDark) 0.14f else 0.06f
    Text(
        text = ltrToken(label),
        color = labelColor,
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.SemiBold,
        fontSize = 11.sp,
        style = SelfwareTypography.MonoBadge.copy(fontSize = 11.sp, lineHeight = 14.sp),
        maxLines = maxLines,
        softWrap = true,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier
            .background(badgeColor.copy(alpha = bgAlpha), RoundedCornerShape(6.dp))
            .border(BorderStroke(1.dp, badgeColor.copy(alpha = 0.45f)), RoundedCornerShape(6.dp))
            .padding(horizontal = 8.dp, vertical = 4.dp)
    )
}

/** Wraps [content] in the Pass A semantic OLED Dark surface ladder (`#0D1117 -> #161B22 -> #1C232D`). */
@Composable
fun ProvidePassAOledDarkPalette(
    content: @Composable () -> Unit
) {
    CompositionLocalProvider(LocalSelfwarePalette provides SelfwarePalette.OledDark) {
        MaterialTheme(
            colorScheme = darkColorScheme(
                primary = SelfwarePalette.OledDark.accent,
                onPrimary = contrastContentColor(SelfwarePalette.OledDark.accent),
                secondary = SelfwarePalette.OledDark.accentAlt,
                onSecondary = contrastContentColor(SelfwarePalette.OledDark.accentAlt),
                background = SelfwarePalette.OledDark.canvas,
                onBackground = SelfwarePalette.OledDark.textPrimary,
                surface = SelfwarePalette.OledDark.panel,
                onSurface = SelfwarePalette.OledDark.textPrimary,
                surfaceVariant = SelfwarePalette.OledDark.panelAlt,
                onSurfaceVariant = SelfwarePalette.OledDark.textSecondary,
                outline = SelfwarePalette.OledDark.hairline,
                error = SelfwarePalette.OledDark.statusBlocked
            ),
            typography = SelfwareTypography.Material3Typography,
            content = content
        )
    }
}

private tailrec fun Context.findHostActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findHostActivity()
    else -> null
}

/**
 * Synchronizes Android system status-bar and navigation-bar icon polarity with the
 * currently visible surface luminance (`isDarkSurface = false` -> dark status icons on light paper),
 * preventing low-contrast white-on-white status text across EMUI, One UI, OxygenOS, and Pixel.
 * Safely no-ops inside headless Compose tests or preview edit mode.
 */
@Composable
fun SyncSystemBarAppearance(isDarkSurface: Boolean) {
    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val window = view.context.findHostActivity()?.window ?: return@SideEffect
            val controller = WindowCompat.getInsetsController(window, view)
            controller.isAppearanceLightStatusBars = !isDarkSurface
            controller.isAppearanceLightNavigationBars = !isDarkSurface
        }
    }
}

@Composable
fun SelfwareSubstrateTheme(
    accentHex: String? = null,
    darkTheme: Boolean = isSystemInDarkTheme(),
    usePassAOledDark: Boolean = false,
    content: @Composable () -> Unit
) {
    val basePalette = when {
        usePassAOledDark -> SelfwarePalette.OledDark
        darkTheme -> SelfwarePalette.Dark
        else -> SelfwarePalette.Light
    }
    val accentColor = Color(HexColor.parseArgb(accentHex, basePalette.accent.toArgb().toLong()))
    val effectivePalette = basePalette.copy(accent = accentColor)
    val onAccent = contrastContentColor(accentColor)
    val isDarkEffective = darkTheme || usePassAOledDark

    SyncSystemBarAppearance(isDarkSurface = isDarkEffective)

    val colorScheme = if (isDarkEffective) {
        darkColorScheme(
            primary = accentColor,
            onPrimary = onAccent,
            secondary = effectivePalette.accentAlt,
            onSecondary = contrastContentColor(effectivePalette.accentAlt),
            background = effectivePalette.canvas,
            onBackground = effectivePalette.textPrimary,
            surface = effectivePalette.panel,
            onSurface = effectivePalette.textPrimary,
            surfaceVariant = effectivePalette.panelAlt,
            onSurfaceVariant = effectivePalette.textSecondary,
            outline = effectivePalette.hairline,
            error = effectivePalette.statusBlocked
        )
    } else {
        lightColorScheme(
            primary = accentColor,
            onPrimary = onAccent,
            secondary = effectivePalette.accentAlt,
            onSecondary = contrastContentColor(effectivePalette.accentAlt),
            background = effectivePalette.canvas,
            onBackground = effectivePalette.textPrimary,
            surface = effectivePalette.panel,
            onSurface = effectivePalette.textPrimary,
            surfaceVariant = effectivePalette.panelAlt,
            onSurfaceVariant = effectivePalette.textSecondary,
            outline = effectivePalette.hairline,
            error = effectivePalette.statusBlocked
        )
    }

    CompositionLocalProvider(LocalSelfwarePalette provides effectivePalette) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = SelfwareTypography.Material3Typography,
            content = content
        )
    }
}
