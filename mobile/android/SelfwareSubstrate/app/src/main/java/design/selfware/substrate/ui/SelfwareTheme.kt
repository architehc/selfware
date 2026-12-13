package design.selfware.substrate.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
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
import androidx.core.view.WindowCompat
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.MascotExpressionState

/**
 * Architectural Light + Dark ("Less Phi") color palette:
 * - Light: Crisp Paper (`#F8F9FA` / `#FFFFFF`) + Cool Steel-Cobalt (`#2563EB`) + Emerald (`#059669`) + Muted Rose (`#E11D48`)
 * - Dark: Studio Carbon (`#0A0C0F` / `#111418`, `#1F242C` hairline) + Cool Steel-Cobalt (`#60A5FA`) + Emerald (`#34D399`) + Muted Rose (`#FB7185`)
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

/** CompositionLocal-backed Architectural Light + Dark token facade. */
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
}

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
        maxLines = maxLines,
        softWrap = true,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier
            .background(badgeColor.copy(alpha = bgAlpha), RoundedCornerShape(6.dp))
            .border(BorderStroke(1.dp, badgeColor.copy(alpha = 0.45f)), RoundedCornerShape(6.dp))
            .padding(horizontal = 8.dp, vertical = 4.dp)
    )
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
    content: @Composable () -> Unit
) {
    val basePalette = if (darkTheme) SelfwarePalette.Dark else SelfwarePalette.Light
    val accentColor = Color(HexColor.parseArgb(accentHex, basePalette.accent.toArgb().toLong()))
    val effectivePalette = basePalette.copy(accent = accentColor)
    val onAccent = contrastContentColor(accentColor)

    SyncSystemBarAppearance(isDarkSurface = darkTheme)

    val colorScheme = if (darkTheme) {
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
            content = content
        )
    }
}
