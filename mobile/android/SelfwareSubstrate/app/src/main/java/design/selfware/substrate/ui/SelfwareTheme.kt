package design.selfware.substrate.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.BrightnessAuto
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import java.util.Locale
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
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

        /**
         * Verifies both Night Mode (strictly low-glare `L <= 0.03`, zero blinding surfaces,
         * WCAG AA text) and Day Mode (crisp daylight `L >= 0.80`, WCAG AA text) plus
         * non-blinding studio defaults (`NOCTURNE_NIGHT` in Night, `ARCHIVAL_DAY` in Day).
         */
        fun verifyDayAndNightLegibilityContract(): DayNightAntiGlareAudit {
            val failures = mutableListOf<String>()
            val nightSurfaces = listOf(
                "darkCanvas" to Dark.canvas,
                "darkPanel" to Dark.panel,
                "darkPanelAlt" to Dark.panelAlt,
                "oledCanvas" to OledDark.canvas,
                "oledSurface" to OledDark.surface,
                "oledElevated" to OledDark.surfaceElevated,
                "nocturneCanvas" to Color(0xFF101210)
            )
            val daySurfaces = listOf(
                "lightCanvas" to Light.canvas,
                "lightPanel" to Light.panel,
                "lightPanelAlt" to Light.panelAlt,
                "archivalDayCanvas" to Color(0xFFF4EFE4)
            )
            val maxNightLum = nightSurfaces.maxOf { it.second.luminance().toDouble() }
            val minDayLum = daySurfaces.minOf { it.second.luminance().toDouble() }
            if (maxNightLum > 0.03) {
                failures += "Night surface luminance $maxNightLum exceeds anti-glare ceiling 0.03"
            }
            if (minDayLum < 0.80) {
                failures += "Day surface luminance $minDayLum below daylight floor 0.80"
            }

            val nightInks = listOf(
                "oledTextPrimary" to OledDark.textPrimary,
                "oledTextSecondary" to OledDark.textSecondary,
                "oledTextMuted" to OledDark.textMuted,
                "darkTextPrimary" to Dark.textPrimary,
                "darkAccent" to Dark.accent,
                "oledStatusVerified" to OledDark.statusVerified,
                "oledStatusPartial" to OledDark.statusPartial,
                "oledStatusBlocked" to OledDark.statusBlocked,
                "oledStatusInfo" to OledDark.statusInfo
            )
            val dayInks = listOf(
                "lightTextPrimary" to Light.textPrimary,
                "lightTextSecondary" to Light.textSecondary,
                "lightTextMuted" to Light.textMuted,
                "lightAccentInk" to accessibleAccentInk(Light.accent, Light.panelAlt, isDark = false),
                "lightStatusVerified" to Color(0xFF065F46),
                "lightStatusPartial" to Color(0xFF92400E),
                "lightStatusBlocked" to Color(0xFFBE123C)
            )

            var minNightContrast = Double.MAX_VALUE
            for ((sName, bg) in nightSurfaces.take(6)) {
                for ((iName, fg) in nightInks) {
                    val cr = SelfwareColors.contrastRatio(fg, bg)
                    if (cr < minNightContrast) minNightContrast = cr
                    if (cr < 4.5) {
                        failures += "Night WCAG AA fail: $iName on $sName = $cr"
                    }
                }
            }

            var minDayContrast = Double.MAX_VALUE
            for ((sName, bg) in daySurfaces.take(3)) {
                for ((iName, fg) in dayInks) {
                    val cr = SelfwareColors.contrastRatio(fg, bg)
                    if (cr < minDayContrast) minDayContrast = cr
                    if (cr < 4.5) {
                        failures += "Day WCAG AA fail: $iName on $sName = $cr"
                    }
                }
            }

            val nightUsesNocturne =
                SubstrateAppearanceMode.NIGHT.defaultKaleidoMode(systemDark = false) == KaleidoEditionMode.NOCTURNE_NIGHT &&
                    SubstrateAppearanceMode.SYSTEM.defaultKaleidoMode(systemDark = true) == KaleidoEditionMode.NOCTURNE_NIGHT &&
                    SubstrateAppearanceMode.NIGHT.defaultNanoBananaScene(systemDark = false) == NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT &&
                    SubstrateAppearanceMode.SYSTEM.defaultNanoBananaScene(systemDark = true) == NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT
            val dayUsesArchival =
                SubstrateAppearanceMode.DAY.defaultKaleidoMode(systemDark = true) == KaleidoEditionMode.ARCHIVAL_DAY &&
                    SubstrateAppearanceMode.SYSTEM.defaultKaleidoMode(systemDark = false) == KaleidoEditionMode.ARCHIVAL_DAY &&
                    SubstrateAppearanceMode.DAY.defaultNanoBananaScene(systemDark = true) == NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY &&
                    SubstrateAppearanceMode.SYSTEM.defaultNanoBananaScene(systemDark = false) == NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY
            if (!nightUsesNocturne) {
                failures += "Night mode studio default failed to resolve NOCTURNE_NIGHT"
            }
            if (!dayUsesArchival) {
                failures += "Day mode studio default failed to resolve ARCHIVAL_DAY"
            }

            return DayNightAntiGlareAudit(
                passed = failures.isEmpty(),
                maxNightSurfaceLuminance = maxNightLum,
                minDaySurfaceLuminance = minDayLum,
                minNightTextContrast = minNightContrast,
                minDayTextContrast = minDayContrast,
                nightStudioUsesNocturne = nightUsesNocturne,
                dayStudioUsesArchivalDay = dayUsesArchival,
                failureReasons = failures
            )
        }
    }
}

/**
 * Canonical 3-state app appearance mode shared 1:1 with iOS (`SubstrateAppearanceMode`):
 * - [SYSTEM]: Follows Android system Day/Night automatically (default).
 * - [NIGHT]: Forces low-glare obsidian/nocturne surfaces (`relativeLuminance <= 0.03`).
 * - [DAY]: Forces crisp architectural daylight surfaces (`>= 4.5:1` WCAG AA).
 */
enum class SubstrateAppearanceMode(
    val wireId: String,
    val displayName: String,
    val shortLabel: String
) {
    SYSTEM("system", "Auto (System)", "Auto"),
    NIGHT("night", "Night Mode", "Night"),
    DAY("day", "Day Mode", "Day");

    fun nextMode(): SubstrateAppearanceMode = when (this) {
        SYSTEM -> NIGHT
        NIGHT -> DAY
        DAY -> SYSTEM
    }

    /**
     * Immediate 2-state Day ↔ Night toggle for the quick header pill so every single tap
     * produces a visible polarity switch (never two consecutive identical bright/dark frames).
     * `"Follow System"` remains available via Settings, long-press, or [nextMode].
     */
    fun quickToggle(systemDark: Boolean): SubstrateAppearanceMode =
        if (resolveDarkTheme(systemDark)) DAY else NIGHT

    fun effectiveShortLabel(systemDark: Boolean): String =
        if (resolveDarkTheme(systemDark)) NIGHT.shortLabel else DAY.shortLabel

    fun effectiveDisplayName(systemDark: Boolean): String =
        if (resolveDarkTheme(systemDark)) NIGHT.displayName else DAY.displayName

    fun resolveDarkTheme(systemDark: Boolean): Boolean = when (this) {
        SYSTEM -> systemDark
        NIGHT -> true
        DAY -> false
    }

    fun defaultKaleidoMode(systemDark: Boolean): KaleidoEditionMode =
        if (resolveDarkTheme(systemDark)) KaleidoEditionMode.NOCTURNE_NIGHT else KaleidoEditionMode.ARCHIVAL_DAY

    fun defaultNanoBananaScene(systemDark: Boolean): NanoBananaWaitScene =
        if (resolveDarkTheme(systemDark)) {
            NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT
        } else {
            NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY
        }

    fun rustUserPrefThemeValue(): String? = when (this) {
        SYSTEM -> null
        NIGHT -> "dark"
        DAY -> "light"
    }

    companion object {
        const val PREFS_NAME = "selfware_substrate_appearance_prefs"
        const val PREFS_KEY = "appearance_mode_v1"

        fun parse(raw: String?): SubstrateAppearanceMode? {
            val cleaned = raw?.trim()?.lowercase(Locale.US).orEmpty()
            return when (cleaned) {
                "system", "auto", "os" -> SYSTEM
                "night", "dark", "nocturne", "oled" -> NIGHT
                "day", "light", "archival" -> DAY
                else -> null
            }
        }

        fun loadPersisted(context: Context): SubstrateAppearanceMode {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            return parse(prefs.getString(PREFS_KEY, null)) ?: SYSTEM
        }

        fun persist(context: Context, mode: SubstrateAppearanceMode) {
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(PREFS_KEY, mode.wireId)
                .apply()
        }
    }
}

/** Measured Day & Night anti-glare luminance and WCAG 2.1 AA contrast audit snapshot. */
data class DayNightAntiGlareAudit(
    val passed: Boolean,
    val maxNightSurfaceLuminance: Double,
    val minDaySurfaceLuminance: Double,
    val minNightTextContrast: Double,
    val minDayTextContrast: Double,
    val nightStudioUsesNocturne: Boolean,
    val dayStudioUsesArchivalDay: Boolean,
    val failureReasons: List<String>
)

/**
 * 1-tap Material 3 (`>= 48dp`) immediate Day ↔ Night appearance toggle pill with WCAG AA contrast.
 * Long-pressing (when [onResetToSystem] is wired) resets back to Follow System (`Auto`).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun AppearanceModeTogglePill(
    mode: SubstrateAppearanceMode,
    onCycleMode: () -> Unit,
    modifier: Modifier = Modifier,
    onResetToSystem: (() -> Unit)? = null
) {
    val palette = LocalSelfwarePalette.current
    val effectiveDark = palette.isDark
    val nextTarget = mode.quickToggle(systemDark = effectiveDark)
    val icon = if (effectiveDark) Icons.Default.DarkMode else Icons.Default.LightMode
    val effectiveLabel = if (effectiveDark) {
        SubstrateAppearanceMode.NIGHT.shortLabel
    } else {
        SubstrateAppearanceMode.DAY.shortLabel
    }
    val effectiveName = if (effectiveDark) {
        SubstrateAppearanceMode.NIGHT.displayName
    } else {
        SubstrateAppearanceMode.DAY.displayName
    }
    val tint = accessibleAccentInk(palette.accent, palette.panelAlt, palette.isDark)
    val shape = RoundedCornerShape(24.dp)
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        modifier = modifier
            .heightIn(min = SelfwareMetrics.MinTouchTarget)
            .clip(shape)
            .background(palette.panelAlt)
            .border(BorderStroke(1.dp, palette.hairline), shape)
            .combinedClickable(
                role = Role.Button,
                onClick = onCycleMode,
                onLongClick = onResetToSystem,
                onLongClickLabel = if (onResetToSystem != null) "Follow system appearance" else null
            )
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .semantics {
                val autoSuffix = if (mode == SubstrateAppearanceMode.SYSTEM) " (Auto)" else ""
                contentDescription =
                    "Appearance mode: $effectiveName$autoSuffix. Tap to switch to ${nextTarget.displayName}."
            }
            .testTag("substrate_appearance_toggle_btn")
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = tint,
            modifier = Modifier.size(16.dp)
        )
        Text(
            text = effectiveLabel,
            style = SelfwareTypography.MonoBadge,
            color = palette.textPrimary,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis
        )
    }
}

val LocalSelfwarePalette = staticCompositionLocalOf { SelfwarePalette.OledDark }

private var activeThemePaletteState by mutableStateOf(SelfwarePalette.OledDark)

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

/** Safe `#RRGGBB` Compose Color parser falling back to the active theme accent. */
fun parseHexColorOrAccent(
    hex: String?,
    fallback: Color = SelfwareColors.Accent
): Color = Color(HexColor.parseArgb(hex, fallback.toArgb().toLong()))

/** Legacy `#RRGGBB` parser preserving Amber fallback for non-UI tests if referenced. */
fun parseHexColorOrAmber(hex: String?): Color = Color(HexColor.parseArgb(hex))

/**
 * Snapshot-reactive Architectural Light + Dark + Pass A Semantic OLED Dark token facade.
 * Works both inside `@Composable` surfaces (tracking theme updates automatically via Compose
 * Snapshot state) AND inside pure JVM accessibility/honesty unit tests (`#0D1117 -> #161B22 -> #1C232D`,
 * `#8B98A8` TextMuted >= 5.39:1 WCAG AA).
 */
object SelfwareColors {
    val Canvas: Color
        get() = activeThemePaletteState.canvas
    val Panel: Color
        get() = activeThemePaletteState.panel
    val PanelAlt: Color
        get() = activeThemePaletteState.panelAlt
    val Hairline: Color
        get() = activeThemePaletteState.hairline

    val TextPrimary: Color
        get() = activeThemePaletteState.textPrimary
    val TextSecondary: Color
        get() = activeThemePaletteState.textSecondary
    val TextMuted: Color
        get() = activeThemePaletteState.textMuted

    val Accent: Color
        get() = activeThemePaletteState.accent
    val AccentAlt: Color
        get() = activeThemePaletteState.accentAlt

    val StatusVerified: Color
        get() = activeThemePaletteState.statusVerified
    val StatusPartial: Color
        get() = activeThemePaletteState.statusPartial
    val StatusBlocked: Color
        get() = activeThemePaletteState.statusBlocked
    val StatusInfo: Color
        get() = activeThemePaletteState.statusInfo
    val StatusNeutral: Color
        get() = activeThemePaletteState.statusNeutral
    val StatusRose: Color
        get() = activeThemePaletteState.statusRose

    val IsDark: Boolean
        get() = activeThemePaletteState.isDark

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
 * Cool Steel-Cobalt, Emerald, Monochrome Slate, and Muted Rose.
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
 * Wraps a technical LTR token in Unicode Left-to-Right Isolate controls (`U+2066` ... `U+2069`)
 * so UAX #9 BiDi reordering never scrambles numerals, arrows, or punctuation inside RTL paragraphs.
 */
fun ltrIsolate(text: String): String {
    if (text.isEmpty()) return text
    if (text.startsWith("\u2066") && text.endsWith("\u2069")) return text
    return "\u2066$text\u2069"
}

/**
 * Applies [ltrIsolate] whenever the active Compose [LocalLayoutDirection] is [LayoutDirection.Rtl].
 */
@Composable
@ReadOnlyComposable
fun ltrToken(text: String): String =
    if (LocalLayoutDirection.current == LayoutDirection.Rtl) ltrIsolate(text) else text

/**
 * Dynamically scales a circular badge diameter with [LocalDensity.fontScale] (`>= 1.0f`).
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
    val palette = LocalSelfwarePalette.current
    val badgeColor = level.resolveColor(palette)
    val labelColor = level.resolveTextColor(palette)
    val bgAlpha = if (palette.isDark) 0.14f else 0.06f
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
 * currently visible surface luminance.
 */
@Composable
fun SyncSystemBarAppearance(isDarkSurface: Boolean) {
    val view = LocalView.current
    if (!view.isInEditMode) {
        DisposableEffect(view, isDarkSurface) {
            val window = view.context.findHostActivity()?.window
            if (window != null) {
                val controller = WindowCompat.getInsetsController(window, view)
                controller.isAppearanceLightStatusBars = !isDarkSurface
                controller.isAppearanceLightNavigationBars = !isDarkSurface
                window.decorView.setBackgroundColor(
                    if (isDarkSurface) SelfwarePalette.OledDark.canvas.toArgb()
                    else SelfwarePalette.Light.canvas.toArgb()
                )
            }
            onDispose {}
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
        darkTheme -> SelfwarePalette.OledDark
        else -> SelfwarePalette.Light
    }
    val accentColor = Color(HexColor.parseArgb(accentHex, basePalette.accent.toArgb().toLong()))
    val effectivePalette = basePalette.copy(accent = accentColor)
    if (activeThemePaletteState != effectivePalette) {
        activeThemePaletteState = effectivePalette
    }
    val onAccent = contrastContentColor(accentColor)
    val isDarkEffective = darkTheme || usePassAOledDark

    SyncSystemBarAppearance(isDarkSurface = isDarkEffective)

    val colorScheme = remember(effectivePalette, isDarkEffective, onAccent) {
        if (isDarkEffective) {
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
    }

    CompositionLocalProvider(LocalSelfwarePalette provides effectivePalette) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = SelfwareTypography.Material3Typography,
            content = content
        )
    }
}
