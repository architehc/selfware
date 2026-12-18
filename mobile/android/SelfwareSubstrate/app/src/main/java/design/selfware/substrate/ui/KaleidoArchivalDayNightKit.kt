package design.selfware.substrate.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.SharedPreferences
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CompassCalibration
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.Verified
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import design.selfware.substrate.bridge.HexColor
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin

// MARK: - 1. Architectural Constants & Neo-Archival Sharp-Edge Invariants

object KaleidoArchivalConstants {
    const val SCHEMA_VERSION: String = "selfware.kaleido_archival.v1"

    /** Razor-mitered 0dp folio plate corners (zero rounded cards). */
    const val PLATE_CORNER_RADIUS_DP: Int = 0

    /** Micro-chamfered 2dp letterpress stamp/button corners (zero rounded pills). */
    const val STAMP_CORNER_RADIUS_DP: Int = 2

    /** Strict upper bound across every primitive in the Kaleido Day/Night kit (`<= 2dp`). */
    const val MAX_ALLOWED_CORNER_RADIUS_DP: Int = 2

    /** Sharp 1dp outer architectural frame stroke. */
    const val FRAME_BORDER_WIDTH_DP: Int = 1

    /** Hard zero-blur 2dp offset letterpress / intaglio shadow. */
    const val LETTERPRESS_SHADOW_OFFSET_DP: Int = 2

    /** Engraver corner registration tick arm length in dp. */
    const val REGISTRATION_TICK_LENGTH_DP: Int = 7

    /** WCAG 2.1 AAA contrast threshold enforced on all text & stamp labels. */
    const val MIN_WCAG_AAA_CONTRAST: Double = 7.0

    /** WCAG 2.1 SC 1.4.11 non-text UI border & graphical object threshold. */
    const val MIN_NON_TEXT_BORDER_CONTRAST: Double = 3.0

    /** Minimum Day <-> Night canvas relative luminance delta (`|L_day - L_night| >= 0.72`). */
    const val MIN_DAY_NIGHT_LUMINANCE_DELTA: Double = 0.72

    /** Responsive 2-column Folio Spread breakpoint on Android tablets/foldables (`>= 600dp`). */
    const val TABLET_FOLIO_SPREAD_BREAKPOINT_DP: Float = 600f

    /** Font scale threshold above which narrow tablets collapse to 1 column to prevent clipping. */
    const val EXTREME_FONT_SCALE_SINGLE_COL_THRESHOLD: Float = 1.75f

    /** Strict zero-cloud-egress invariant (`0 B`). */
    const val CLOUD_EGRESS_BYTES: Long = 0L

    // Canonical test tags shared 1:1 with iOS accessibilityIdentifiers
    const val TAG_STUDIO_SCREEN: String = "kaleido_day_night_studio_screen"
    const val TAG_STUDIO_SCROLL: String = "kaleido_day_night_scroll_view"
    const val TAG_CLOSE_BUTTON: String = "kaleido_close_button"
    const val TAG_MODE_DAY_BTN: String = "kaleido_mode_day_btn"
    const val TAG_MODE_NIGHT_BTN: String = "kaleido_mode_night_btn"
    const val TAG_SUBPLATE_FLORENTINE_BTN: String = "kaleido_subplate_florentine_btn"
    const val TAG_SUBPLATE_OBSERVATORY_BTN: String = "kaleido_subplate_observatory_btn"
    const val TAG_FOLIO_ENABLEMENT_CARD: String = "kaleido_folio_enablement_card"
    const val TAG_FOLIO_CHRONOMETER_CARD: String = "kaleido_folio_chronometer_card"
    const val TAG_WCAG_PROOF_CARD: String = "kaleido_wcag_proof_card"
    const val TAG_VERIFY_LEDGER_BTN: String = "kaleido_verify_ledger_btn"
    const val TAG_CHRONOMETER_STEP_BTN: String = "kaleido_chronometer_step_btn"
    const val TAG_APPLY_EDITION_BTN: String = "kaleido_apply_edition_btn"
    const val TAG_MODE_OLED_BTN: String = "kaleido_mode_oled_dark_btn"

    const val GLOBAL_THEME_PREFS_NAME: String = "selfware_global_theme_prefs"
    const val PREF_KEY_GLOBAL_THEME: String = "global_shell_theme"
    const val PREF_KEY_KALEIDO_SUBPLATE: String = "kaleido_accent_subplate"
}

// MARK: - 2. Primary Day / Night Edition Mode & Switchable Sub-Plates

/**
 * Primary 1-tap Neo-Archival Color E-Ink polarity editions:
 * - [ARCHIVAL_DAY]: Cotton-vellum `#F4EFE4` paper, `#FAF7F0` folio plates, `#161513` iron-gall ink.
 * - [NOCTURNE_NIGHT]: Lampblack obsidian `#101210` canvas, `#171A17` intaglio plates, `#ECE6D8` bone-vellum ink.
 */
enum class KaleidoEditionMode(
    val wireId: String,
    val displayName: String,
    val shortLabel: String,
    val plateCode: String,
    val editorialTagline: String
) {
    ARCHIVAL_DAY(
        wireId = "archival_day",
        displayName = "Kaleido Archival Day",
        shortLabel = "Archival Day",
        plateCode = "FOLIO I · DAY",
        editorialTagline = "Cotton-vellum #F4EFE4 · Iron-gall ink #161513 · Venetian wax & letterpress"
    ),
    NOCTURNE_NIGHT(
        wireId = "nocturne_night",
        displayName = "Nocturne Intaglio Night",
        shortLabel = "Nocturne Night",
        plateCode = "FOLIO II · NIGHT",
        editorialTagline = "Lampblack #101210 · Bone-vellum #ECE6D8 · Etched brass & horological lumen"
    );

    val isNight: Boolean
        get() = this == NOCTURNE_NIGHT

    /** Dark OS status-bar icons on Cotton-Vellum Day (`true`); light icons on Lampblack Night (`false`). */
    val prefersDarkStatusBarIcons: Boolean
        get() = this == ARCHIVAL_DAY

    fun toggled(): KaleidoEditionMode =
        if (this == ARCHIVAL_DAY) NOCTURNE_NIGHT else ARCHIVAL_DAY

    companion object {
        fun parse(raw: String?): KaleidoEditionMode? {
            if (raw.isNullOrBlank()) return null
            return when (raw.trim().lowercase(Locale.US).replace('-', '_')) {
                "archival_day", "day", "kaleido_day", "light" -> ARCHIVAL_DAY
                "nocturne_night", "night", "kaleido_night", "nocturne", "dark" -> NOCTURNE_NIGHT
                else -> null
            }
        }
    }
}

/**
 * Two switchable Neo-Archival accent sub-plates layered onto the primary Day / Night toggle:
 * - [FLORENTINE_LETTERPRESS]: Renaissance folio lead-type & Prussian Cobalt / Horological Lumen Gold stamps.
 * - [HOROLOGICAL_OBSERVATORY]: Maritime chronometer & Verdigris Patina / Slate Ultramarine instruments.
 */
enum class KaleidoAccentSubPlate(
    val wireId: String,
    val displayName: String,
    val shortLabel: String,
    val subtitle: String
) {
    FLORENTINE_LETTERPRESS(
        wireId = "florentine_letterpress",
        displayName = "Florentine Letterpress",
        shortLabel = "Florentine",
        subtitle = "Cinnabar Wax Seal · Prussian Cobalt · Lead-Type Double Rules"
    ),
    HOROLOGICAL_OBSERVATORY(
        wireId = "horological_observatory",
        displayName = "Horological Observatory",
        shortLabel = "Observatory",
        subtitle = "Engraved Compass Bezel · Verdigris Patina · Brass Vernier"
    );

    companion object {
        fun parse(raw: String?): KaleidoAccentSubPlate? {
            if (raw.isNullOrBlank()) return null
            return when (raw.trim().lowercase(Locale.US).replace('-', '_')) {
                "florentine_letterpress", "florentine", "letterpress" -> FLORENTINE_LETTERPRESS
                "horological_observatory", "horological", "observatory", "chronometer" -> HOROLOGICAL_OBSERVATORY
                else -> null
            }
        }
    }
}

/**
 * Persisted global shell theme across the `MainActivity` root surface (`SharedPreferences("selfware_global_theme_prefs")`):
 * - [OLED_DARK]: Pass A Elevated Obsidian OLED Dark (`#0D1117`).
 * - [KALEIDO_DAY]: Kaleido Archival Day Cotton-Vellum (`#F4EFE4`).
 * - [NOCTURNE_NIGHT]: Nocturne Intaglio Night Lampblack (`#101210`).
 */
enum class SovereignGlobalShellTheme(
    val prefValue: String,
    val displayName: String,
    val shortLabel: String,
    val canvasHex: String,
    val isDarkSurface: Boolean
) {
    OLED_DARK(
        prefValue = "oled_dark",
        displayName = "Pass A OLED Dark",
        shortLabel = "OLED",
        canvasHex = "#0D1117",
        isDarkSurface = true
    ),
    KALEIDO_DAY(
        prefValue = "kaleido_day",
        displayName = "Kaleido Archival Day",
        shortLabel = "Kaleido Day",
        canvasHex = "#F4EFE4",
        isDarkSurface = false
    ),
    NOCTURNE_NIGHT(
        prefValue = "nocturne_night",
        displayName = "Nocturne Intaglio Night",
        shortLabel = "Nocturne Night",
        canvasHex = "#101210",
        isDarkSurface = true
    );

    fun toKaleidoEditionModeOrNull(): KaleidoEditionMode? = when (this) {
        OLED_DARK -> null
        KALEIDO_DAY -> KaleidoEditionMode.ARCHIVAL_DAY
        NOCTURNE_NIGHT -> KaleidoEditionMode.NOCTURNE_NIGHT
    }

    fun toSelfwarePalette(
        subPlate: KaleidoAccentSubPlate = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS,
        dynamicAccentHex: String? = null
    ): SelfwarePalette {
        val base = when (this) {
            OLED_DARK -> SelfwarePalette.OledDark
            KALEIDO_DAY -> {
                val t = KaleidoPaletteTokens.resolve(KaleidoEditionMode.ARCHIVAL_DAY, subPlate)
                SelfwarePalette(
                    canvas = t.canvasColor,
                    panel = t.plateColor,
                    panelAlt = t.wellColor,
                    hairline = t.frameColor,
                    textPrimary = t.primaryInkColor,
                    textSecondary = t.secondaryInkColor,
                    textMuted = t.secondaryInkColor,
                    accent = t.accentInkColor,
                    accentAlt = t.cobaltOrUltramarineColor,
                    statusVerified = t.verifiedInkColor,
                    statusPartial = t.brassOrLumenGoldColor,
                    statusBlocked = t.foxSealColor,
                    statusInfo = t.cobaltOrUltramarineColor,
                    isDark = false,
                    statusNeutral = t.secondaryInkColor,
                    statusRose = t.foxSealColor
                )
            }
            NOCTURNE_NIGHT -> {
                val t = KaleidoPaletteTokens.resolve(KaleidoEditionMode.NOCTURNE_NIGHT, subPlate)
                SelfwarePalette(
                    canvas = t.canvasColor,
                    panel = t.plateColor,
                    panelAlt = t.wellColor,
                    hairline = t.frameColor,
                    textPrimary = t.primaryInkColor,
                    textSecondary = t.secondaryInkColor,
                    textMuted = t.secondaryInkColor,
                    accent = t.accentInkColor,
                    accentAlt = t.cobaltOrUltramarineColor,
                    statusVerified = t.verifiedInkColor,
                    statusPartial = t.brassOrLumenGoldColor,
                    statusBlocked = t.foxSealColor,
                    statusInfo = t.cobaltOrUltramarineColor,
                    isDark = true,
                    statusNeutral = t.secondaryInkColor,
                    statusRose = t.foxSealColor
                )
            }
        }
        if (dynamicAccentHex.isNullOrBlank()) return base
        val resolvedAccent = Color(HexColor.parseArgb(dynamicAccentHex, base.accent.toArgb().toLong()))
        return base.copy(accent = resolvedAccent)
    }

    companion object {
        fun parse(raw: String?): SovereignGlobalShellTheme {
            if (raw.isNullOrBlank()) return OLED_DARK
            return when (raw.trim().lowercase(Locale.US).replace('-', '_')) {
                "kaleido_day", "archival_day", "day", "light" -> KALEIDO_DAY
                "nocturne_night", "kaleido_night", "nocturne", "night" -> NOCTURNE_NIGHT
                "oled_dark", "oled", "dark" -> OLED_DARK
                else -> OLED_DARK
            }
        }

        fun fromKaleidoEditionMode(mode: KaleidoEditionMode): SovereignGlobalShellTheme = when (mode) {
            KaleidoEditionMode.ARCHIVAL_DAY -> KALEIDO_DAY
            KaleidoEditionMode.NOCTURNE_NIGHT -> NOCTURNE_NIGHT
        }
    }
}

/**
 * Persistent `SharedPreferences("selfware_global_theme_prefs")` store ensuring global shell theme
 * selection (`"oled_dark"`, `"kaleido_day"`, `"nocturne_night"`) survives `MainActivity` recreation.
 */
object KaleidoGlobalThemeStore {
    const val PREFS_NAME: String = KaleidoArchivalConstants.GLOBAL_THEME_PREFS_NAME
    const val KEY_GLOBAL_THEME: String = KaleidoArchivalConstants.PREF_KEY_GLOBAL_THEME
    const val KEY_KALEIDO_SUBPLATE: String = KaleidoArchivalConstants.PREF_KEY_KALEIDO_SUBPLATE

    fun prefs(context: Context): SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun readTheme(context: Context): SovereignGlobalShellTheme =
        readThemeFromPrefs(prefs(context))

    fun readThemeFromPrefs(sharedPreferences: SharedPreferences): SovereignGlobalShellTheme =
        SovereignGlobalShellTheme.parse(
            sharedPreferences.getString(KEY_GLOBAL_THEME, SovereignGlobalShellTheme.OLED_DARK.prefValue)
        )

    fun readSubPlate(context: Context): KaleidoAccentSubPlate =
        readSubPlateFromPrefs(prefs(context))

    fun readSubPlateFromPrefs(sharedPreferences: SharedPreferences): KaleidoAccentSubPlate =
        KaleidoAccentSubPlate.parse(
            sharedPreferences.getString(
                KEY_KALEIDO_SUBPLATE,
                KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS.wireId
            )
        ) ?: KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS

    fun persistSelection(
        context: Context,
        theme: SovereignGlobalShellTheme,
        subPlate: KaleidoAccentSubPlate? = null
    ) {
        persistSelectionToPrefs(prefs(context), theme, subPlate)
    }

    fun persistSelectionToPrefs(
        sharedPreferences: SharedPreferences,
        theme: SovereignGlobalShellTheme,
        subPlate: KaleidoAccentSubPlate? = null
    ) {
        sharedPreferences.edit().apply {
            putString(KEY_GLOBAL_THEME, theme.prefValue)
            if (subPlate != null) {
                putString(KEY_KALEIDO_SUBPLATE, subPlate.wireId)
            }
            apply()
        }
    }
}

/**
 * Propagates the persisted [SovereignGlobalShellTheme] (`"oled_dark"`, `"kaleido_day"` `#F4EFE4`,
 * or `"nocturne_night"` `#101210`) across `SelfwareSubstrateTheme`, [LocalSelfwarePalette],
 * Material 3 `colorScheme`, and Android system status/navigation bar icon polarity.
 */
@Composable
fun ProvideSovereignGlobalShellTheme(
    globalTheme: SovereignGlobalShellTheme,
    subPlate: KaleidoAccentSubPlate = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS,
    dynamicAccentHex: String? = null,
    content: @Composable () -> Unit
) {
    SelfwareSubstrateTheme(
        accentHex = dynamicAccentHex,
        darkTheme = globalTheme.isDarkSurface,
        usePassAOledDark = globalTheme == SovereignGlobalShellTheme.OLED_DARK
    ) {
        if (globalTheme == SovereignGlobalShellTheme.OLED_DARK) {
            content()
        } else {
            val shellPalette = remember(globalTheme, subPlate, dynamicAccentHex) {
                globalTheme.toSelfwarePalette(subPlate = subPlate, dynamicAccentHex = dynamicAccentHex)
            }
            val onPrimary = contrastContentColor(shellPalette.accent)
            val onSecondary = contrastContentColor(shellPalette.accentAlt)
            val scheme = if (shellPalette.isDark) {
                darkColorScheme(
                    primary = shellPalette.accent,
                    onPrimary = onPrimary,
                    secondary = shellPalette.accentAlt,
                    onSecondary = onSecondary,
                    background = shellPalette.canvas,
                    onBackground = shellPalette.textPrimary,
                    surface = shellPalette.panel,
                    onSurface = shellPalette.textPrimary,
                    surfaceVariant = shellPalette.panelAlt,
                    onSurfaceVariant = shellPalette.textSecondary,
                    outline = shellPalette.hairline,
                    error = shellPalette.statusBlocked
                )
            } else {
                lightColorScheme(
                    primary = shellPalette.accent,
                    onPrimary = onPrimary,
                    secondary = shellPalette.accentAlt,
                    onSecondary = onSecondary,
                    background = shellPalette.canvas,
                    onBackground = shellPalette.textPrimary,
                    surface = shellPalette.panel,
                    onSurface = shellPalette.textPrimary,
                    surfaceVariant = shellPalette.panelAlt,
                    onSurfaceVariant = shellPalette.textSecondary,
                    outline = shellPalette.hairline,
                    error = shellPalette.statusBlocked
                )
            }
            SyncSystemBarAppearance(isDarkSurface = shellPalette.isDark)
            CompositionLocalProvider(LocalSelfwarePalette provides shellPalette) {
                MaterialTheme(
                    colorScheme = scheme,
                    typography = SelfwareTypography.Material3Typography,
                    content = content
                )
            }
        }
    }
}

// MARK: - 3. Deterministic WCAG 2.1 Color Algebra & Cross-Platform SHA-256 Digest

@Immutable
data class KaleidoRgb(val r: Double, val g: Double, val b: Double)

object KaleidoColorMath {
    /** Strictly parses uppercase/lowercase `#RRGGBB` into normalized `[0, 1]` sRGB channels. */
    fun parseHexRgb(hex: String): KaleidoRgb? {
        val clean = hex.trim().removePrefix("#")
        if (clean.length != 6) return null
        val rInt = clean.substring(0, 2).toIntOrNull(16) ?: return null
        val gInt = clean.substring(2, 4).toIntOrNull(16) ?: return null
        val bInt = clean.substring(4, 6).toIntOrNull(16) ?: return null
        return KaleidoRgb(
            r = rInt / 255.0,
            g = gInt / 255.0,
            b = bInt / 255.0
        )
    }

    private fun linearizeChannel(c: Double): Double =
        if (c <= 0.03928) c / 12.92 else ((c + 0.055) / 1.055).pow(2.4)

    /** Exact WCAG 2.1 relative luminance (`0.0` = pure black ... `1.0` = pure white). */
    fun relativeLuminance(hex: String): Double {
        val rgb = parseHexRgb(hex) ?: return 0.0
        return 0.2126 * linearizeChannel(rgb.r) +
            0.7152 * linearizeChannel(rgb.g) +
            0.0722 * linearizeChannel(rgb.b)
    }

    /** Exact WCAG 2.1 contrast ratio `(L1 + 0.05) / (L2 + 0.05)` in `[1.0, 21.0]`. */
    fun wcagContrastRatio(foregroundHex: String, backgroundHex: String): Double {
        val l1 = relativeLuminance(foregroundHex)
        val l2 = relativeLuminance(backgroundHex)
        val lighter = max(l1, l2)
        val darker = min(l1, l2)
        return (lighter + 0.05) / (darker + 0.05)
    }

    /** Absolute relative-luminance delta between two hex surfaces (`0.0`..`1.0`). */
    fun luminanceDelta(hexA: String, hexB: String): Double =
        abs(relativeLuminance(hexA) - relativeLuminance(hexB))

    /** Measured Day-to-Night canvas luminance delta (`|#F4EFE4 - #101210| ≈ 0.8599 >= 0.72`). */
    val dayNightCanvasLuminanceDelta: Double
        get() = luminanceDelta(
            KaleidoPaletteTokens.resolve(KaleidoEditionMode.ARCHIVAL_DAY).canvasHex,
            KaleidoPaletteTokens.resolve(KaleidoEditionMode.NOCTURNE_NIGHT).canvasHex
        )

    /** Measured Day-to-Night folio plate luminance delta (`|#FAF7F0 - #171A17| ≈ 0.9215 >= 0.72`). */
    val dayNightPlateLuminanceDelta: Double
        get() = luminanceDelta(
            KaleidoPaletteTokens.resolve(KaleidoEditionMode.ARCHIVAL_DAY).plateHex,
            KaleidoPaletteTokens.resolve(KaleidoEditionMode.NOCTURNE_NIGHT).plateHex
        )

    /** Canonical pipe-delimited token payload shared bit-for-bit with iOS `KaleidoColorMath`. */
    val canonicalTokenCatalogPayload: String by lazy {
        buildString {
            append(KaleidoArchivalConstants.SCHEMA_VERSION)
            append("|plate_r=").append(KaleidoArchivalConstants.PLATE_CORNER_RADIUS_DP)
            append("|stamp_r=").append(KaleidoArchivalConstants.STAMP_CORNER_RADIUS_DP)
            append("|frame_w=").append(KaleidoArchivalConstants.FRAME_BORDER_WIDTH_DP)
            append("|shadow_off=").append(KaleidoArchivalConstants.LETTERPRESS_SHADOW_OFFSET_DP)
            for (mode in KaleidoEditionMode.entries) {
                for (sub in KaleidoAccentSubPlate.entries) {
                    val t = KaleidoPaletteTokens.resolve(mode, sub)
                    append('\n')
                    append("K|").append(mode.wireId)
                    append('|').append(sub.wireId)
                    append('|').append(t.canvasHex)
                    append('|').append(t.plateHex)
                    append('|').append(t.wellHex)
                    append('|').append(t.primaryInkHex)
                    append('|').append(t.secondaryInkHex)
                    append('|').append(t.frameHex)
                    append('|').append(t.shadowHex)
                    append('|').append(t.foxSealHex)
                    append('|').append(t.foxSealReliefHex)
                    append('|').append(t.cobaltOrUltramarineHex)
                    append('|').append(t.verdigrisOrCeladonHex)
                    append('|').append(t.brassOrLumenGoldHex)
                    append('|').append(t.activeStampFillHex)
                    append('|').append(t.onActiveStampHex)
                    append('|').append(t.accentInkHex)
                    append('|').append(t.verifiedInkHex)
                    append('|').append(t.chronometerInkHex)
                }
            }
        }
    }

    /** 64-char lowercase SHA-256 hex digest of [canonicalTokenCatalogPayload]. */
    val catalogSha256Hex: String by lazy {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(canonicalTokenCatalogPayload.toByteArray(Charsets.UTF_8))
        digest.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }

    val catalogSha256Short: String
        get() = catalogSha256Hex.take(12)
}

// MARK: - 4. Kaleido Archival Day & Nocturne Intaglio Night Token Set

@Immutable
data class KaleidoPaletteTokens(
    val mode: KaleidoEditionMode,
    val subPlate: KaleidoAccentSubPlate,
    val canvasHex: String,
    val plateHex: String,
    val wellHex: String,
    val primaryInkHex: String,
    val secondaryInkHex: String,
    val frameHex: String,
    val shadowHex: String,
    val foxSealHex: String,
    val foxSealReliefHex: String,
    val cobaltOrUltramarineHex: String,
    val verdigrisOrCeladonHex: String,
    val brassOrLumenGoldHex: String,
    val activeStampFillHex: String,
    val onActiveStampHex: String,
    val accentInkHex: String,
    val verifiedInkHex: String,
    val chronometerInkHex: String,
    val plateCornerRadiusDp: Int = KaleidoArchivalConstants.PLATE_CORNER_RADIUS_DP,
    val stampCornerRadiusDp: Int = KaleidoArchivalConstants.STAMP_CORNER_RADIUS_DP,
    val frameBorderWidthDp: Int = KaleidoArchivalConstants.FRAME_BORDER_WIDTH_DP,
    val shadowOffsetDp: Int = KaleidoArchivalConstants.LETTERPRESS_SHADOW_OFFSET_DP
) {
    val allHexTokens: List<String>
        get() = listOf(
            canvasHex,
            plateHex,
            wellHex,
            primaryInkHex,
            secondaryInkHex,
            frameHex,
            shadowHex,
            foxSealHex,
            foxSealReliefHex,
            cobaltOrUltramarineHex,
            verdigrisOrCeladonHex,
            brassOrLumenGoldHex,
            activeStampFillHex,
            onActiveStampHex,
            accentInkHex,
            verifiedInkHex,
            chronometerInkHex
        )

    val canvasColor: Color get() = Color(HexColor.parseArgb(canvasHex, 0xFFF4EFE4))
    val plateColor: Color get() = Color(HexColor.parseArgb(plateHex, 0xFFFAF7F0))
    val wellColor: Color get() = Color(HexColor.parseArgb(wellHex, 0xFFEFE9DC))
    val primaryInkColor: Color get() = Color(HexColor.parseArgb(primaryInkHex, 0xFF161513))
    val secondaryInkColor: Color get() = Color(HexColor.parseArgb(secondaryInkHex, 0xFF3D3932))
    val frameColor: Color get() = Color(HexColor.parseArgb(frameHex, 0xFF1B1917))
    val shadowColor: Color get() = Color(HexColor.parseArgb(shadowHex, 0xFF1B1917))
    val foxSealColor: Color get() = Color(HexColor.parseArgb(foxSealHex, 0xFFA62B22))
    val foxSealReliefColor: Color get() = Color(HexColor.parseArgb(foxSealReliefHex, 0xFFFFFFFF))
    val cobaltOrUltramarineColor: Color get() = Color(HexColor.parseArgb(cobaltOrUltramarineHex, 0xFF19445C))
    val verdigrisOrCeladonColor: Color get() = Color(HexColor.parseArgb(verdigrisOrCeladonHex, 0xFF1E5647))
    val brassOrLumenGoldColor: Color get() = Color(HexColor.parseArgb(brassOrLumenGoldHex, 0xFF6E4B11))
    val activeStampFillColor: Color get() = Color(HexColor.parseArgb(activeStampFillHex, 0xFF19445C))
    val onActiveStampColor: Color get() = Color(HexColor.parseArgb(onActiveStampHex, 0xFFFAF7F0))
    val accentInkColor: Color get() = Color(HexColor.parseArgb(accentInkHex, 0xFF19445C))
    val verifiedInkColor: Color get() = Color(HexColor.parseArgb(verifiedInkHex, 0xFF1E5647))
    val chronometerInkColor: Color get() = Color(HexColor.parseArgb(chronometerInkHex, 0xFF6E4B11))

    val prefersDarkStatusBarIcons: Boolean
        get() = KaleidoColorMath.relativeLuminance(canvasHex) > 0.179

    val canvasRelativeLuminance: Double
        get() = KaleidoColorMath.relativeLuminance(canvasHex)

    val plateRelativeLuminance: Double
        get() = KaleidoColorMath.relativeLuminance(plateHex)

    val primaryOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(primaryInkHex, plateHex)

    val primaryOnCanvasContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(primaryInkHex, canvasHex)

    val secondaryOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(secondaryInkHex, plateHex)

    val secondaryOnCanvasContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(secondaryInkHex, canvasHex)

    val activeStampContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(onActiveStampHex, activeStampFillHex)

    val accentOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(accentInkHex, plateHex)

    val verifiedOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(verifiedInkHex, plateHex)

    val chronometerOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(chronometerInkHex, plateHex)

    val frameOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(frameHex, plateHex)

    /** Worst-case contrast ratio across all text & interactive stamp foregrounds (`>= 7.0:1` WCAG AAA). */
    val minimumTextContrastRatio: Double
        get() = listOf(
            primaryOnPlateContrast,
            primaryOnCanvasContrast,
            KaleidoColorMath.wcagContrastRatio(primaryInkHex, wellHex),
            secondaryOnPlateContrast,
            secondaryOnCanvasContrast,
            KaleidoColorMath.wcagContrastRatio(secondaryInkHex, wellHex),
            activeStampContrast,
            accentOnPlateContrast,
            verifiedOnPlateContrast,
            chronometerOnPlateContrast
        ).minOrNull() ?: 1.0

    val isWcagAaaCompliant: Boolean
        get() = minimumTextContrastRatio >= KaleidoArchivalConstants.MIN_WCAG_AAA_CONTRAST &&
            frameOnPlateContrast >= KaleidoArchivalConstants.MIN_NON_TEXT_BORDER_CONTRAST &&
            plateCornerRadiusDp <= KaleidoArchivalConstants.MAX_ALLOWED_CORNER_RADIUS_DP &&
            stampCornerRadiusDp <= KaleidoArchivalConstants.MAX_ALLOWED_CORNER_RADIUS_DP

    companion object {
        fun resolve(
            mode: KaleidoEditionMode,
            subPlate: KaleidoAccentSubPlate = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
        ): KaleidoPaletteTokens = when (mode) {
            KaleidoEditionMode.ARCHIVAL_DAY -> {
                val isFlorentine = subPlate == KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
                KaleidoPaletteTokens(
                    mode = mode,
                    subPlate = subPlate,
                    canvasHex = "#F4EFE4",
                    plateHex = "#FAF7F0",
                    wellHex = "#EFE9DC",
                    primaryInkHex = "#161513",
                    secondaryInkHex = "#3D3932",
                    frameHex = "#1B1917",
                    shadowHex = "#1B1917",
                    foxSealHex = "#A62B22",
                    foxSealReliefHex = "#FFFFFF",
                    cobaltOrUltramarineHex = "#19445C",
                    verdigrisOrCeladonHex = "#1E5647",
                    brassOrLumenGoldHex = "#6E4B11",
                    activeStampFillHex = if (isFlorentine) "#19445C" else "#1E5647",
                    onActiveStampHex = "#FAF7F0",
                    accentInkHex = if (isFlorentine) "#19445C" else "#6E4B11",
                    verifiedInkHex = "#1E5647",
                    chronometerInkHex = if (isFlorentine) "#6E4B11" else "#19445C"
                )
            }

            KaleidoEditionMode.NOCTURNE_NIGHT -> {
                val isFlorentine = subPlate == KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
                KaleidoPaletteTokens(
                    mode = mode,
                    subPlate = subPlate,
                    canvasHex = "#101210",
                    plateHex = "#171A17",
                    wellHex = "#121512",
                    primaryInkHex = "#ECE6D8",
                    secondaryInkHex = "#BDB5A2",
                    frameHex = "#7A6C4D",
                    shadowHex = "#070807",
                    foxSealHex = "#E06D58",
                    foxSealReliefHex = "#070807",
                    cobaltOrUltramarineHex = "#85B2D6",
                    verdigrisOrCeladonHex = "#72BEAA",
                    brassOrLumenGoldHex = "#DFB45A",
                    activeStampFillHex = if (isFlorentine) "#DFB45A" else "#85B2D6",
                    onActiveStampHex = "#101210",
                    accentInkHex = if (isFlorentine) "#DFB45A" else "#85B2D6",
                    verifiedInkHex = "#72BEAA",
                    chronometerInkHex = if (isFlorentine) "#85B2D6" else "#DFB45A"
                )
            }
        }
    }
}

// MARK: - 5. Responsive Folio Spread Resolver & Engraved Octagonal Fox Seal Geometry

object KaleidoFolioLayoutResolver {
    /**
     * Resolves 2-column Folio Spread on tablets (`>= 600dp`) and single-column Folio on
     * compact/flagship phones (`360dp`, `375dp`, `< 600dp`). Collapses narrow tablets (`< 840dp`)
     * to 1 column at extreme accessibility `fontScale >= 1.75f` so `fontScale = 2.0f` never clips.
     */
    fun resolveFolioColumns(widthDp: Float, fontScale: Float = 1.0f): Int {
        if (!widthDp.isFinite() || widthDp < KaleidoArchivalConstants.TABLET_FOLIO_SPREAD_BREAKPOINT_DP) {
            return 1
        }
        val safeScale = if (fontScale.isFinite() && fontScale > 0f) fontScale else 1.0f
        if (safeScale >= KaleidoArchivalConstants.EXTREME_FONT_SCALE_SINGLE_COL_THRESHOLD && widthDp < 840f) {
            return 1
        }
        return 2
    }

    fun isTwoColumnFolioSpread(widthDp: Float, fontScale: Float = 1.0f): Boolean =
        resolveFolioColumns(widthDp = widthDp, fontScale = fontScale) >= 2
}

@Immutable
data class KaleidoNormalizedPoint(val x: Double, val y: Double)

/** Deterministic sharp-edged octagonal Fox Seal crest & horological bezel geometry (1:1 with iOS). */
object KaleidoOctagonalCrestGeometry {
    const val OCTAGON_VERTICES: Int = 8
    const val CHRONOMETER_TOTAL_TICKS: Int = 60
    const val CHRONOMETER_HOUR_TICKS: Int = 12
    const val CHRONOMETER_CARDINAL_TICKS: Int = 4

    /** Regular sharp-mitered octagon vertices in `[0, 1]` unit square centered at `(0.5, 0.5)`. */
    fun octagonVertices(radius: Double = 0.46): List<KaleidoNormalizedPoint> {
        val r = radius.coerceIn(0.1, 0.5)
        return List(OCTAGON_VERTICES) { idx ->
            // Offset by pi/8 so top, bottom, left, right edges are flat architectural planes
            val theta = (PI / 8.0) + idx * (2.0 * PI / OCTAGON_VERTICES.toDouble())
            KaleidoNormalizedPoint(
                x = 0.5 + r * cos(theta),
                y = 0.5 + r * sin(theta)
            )
        }
    }

    /** Sharp geometric Selfware Fox relief head inside the octagonal brass bezel. */
    val foxReliefPolygon: List<KaleidoNormalizedPoint> = listOf(
        KaleidoNormalizedPoint(0.50, 0.75),
        KaleidoNormalizedPoint(0.35, 0.58),
        KaleidoNormalizedPoint(0.28, 0.45),
        KaleidoNormalizedPoint(0.31, 0.26),
        KaleidoNormalizedPoint(0.43, 0.37),
        KaleidoNormalizedPoint(0.50, 0.35),
        KaleidoNormalizedPoint(0.57, 0.37),
        KaleidoNormalizedPoint(0.69, 0.26),
        KaleidoNormalizedPoint(0.72, 0.45),
        KaleidoNormalizedPoint(0.65, 0.58)
    )
}

// MARK: - 6. Pure-Value Folio Ledger, Horological Chronometer & WCAG Proof Models

@Immutable
data class KaleidoEnablementEntry(
    val id: String,
    val endpointToken: String,
    val roleTitle: String,
    val statusStamp: String,
    val isFailClosedDeny: Boolean
) {
    companion object {
        val canonicalLocalStackLedger: List<KaleidoEnablementEntry> = listOf(
            KaleidoEnablementEntry(
                id = "rust_substrate",
                endpointToken = "127.0.0.1:8787 RUST",
                roleTitle = "Rust Core Substrate FFI & Local Loopback",
                statusStamp = "LOOPBACK VERIFIED",
                isFailClosedDeny = false
            ),
            KaleidoEnablementEntry(
                id = "ollama_local",
                endpointToken = "127.0.0.1:11434 OLLAMA",
                roleTitle = "Local FunctionGemma / GGUF Inference Pool",
                statusStamp = "LOCAL PINNED",
                isFailClosedDeny = false
            ),
            KaleidoEnablementEntry(
                id = "openrouter_zdr",
                endpointToken = "OPENROUTER ZDR [DENY]",
                roleTitle = "Zero-Data-Retention Remote Cloud Airlock",
                statusStamp = "EGRESS BLOCKED · 0 B",
                isFailClosedDeny = true
            ),
            KaleidoEnablementEntry(
                id = "kv_4bit_locked",
                endpointToken = "4-BIT KV LOCKED",
                roleTitle = "4-Bit GSQ KV Cache Residency & Page Alignment",
                statusStamp = "4-BIT LOCKED",
                isFailClosedDeny = false
            )
        )
    }
}

@Immutable
data class KaleidoChronometerReading(
    val azimuthDegrees: Int,
    val cardinalDirection: String,
    val barometricHpa: Double,
    val beatSequence: Int,
    val plateLuminance: Double
) {
    val formattedBearing: String
        get() = String.format(Locale.US, "%03d° %s", ((azimuthDegrees % 360) + 360) % 360, cardinalDirection)

    val formattedPressure: String
        get() = String.format(Locale.US, "%.1f hPa", barometricHpa)

    val formattedBeat: String
        get() = String.format(Locale.US, "BEAT #%02d", beatSequence)

    val formattedLuminance: String
        get() = String.format(Locale.US, "L=%.3f", plateLuminance)

    companion object {
        fun cardinalForAzimuth(deg: Int): String {
            val norm = ((deg % 360) + 360) % 360
            return when {
                norm < 23 || norm >= 338 -> "N"
                norm < 68 -> "NE"
                norm < 113 -> "E"
                norm < 158 -> "SE"
                norm < 203 -> "S"
                norm < 248 -> "SW"
                norm < 293 -> "W"
                else -> "NW"
            }
        }
    }
}

@Immutable
data class KaleidoWcagProofRow(
    val id: String,
    val tokenPairLabel: String,
    val foregroundHex: String,
    val backgroundHex: String,
    val measuredRatio: Double,
    val passesAaa: Boolean
) {
    val formattedRatio: String
        get() = String.format(Locale.US, "%.1f:1", measuredRatio)

    val verdictStamp: String
        get() = if (passesAaa) "AAA PASS" else "CHECK"
}

@Immutable
data class KaleidoStudioSelection(
    val mode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    val subPlate: KaleidoAccentSubPlate = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
) {
    val tokens: KaleidoPaletteTokens
        get() = KaleidoPaletteTokens.resolve(mode, subPlate)

    val wireSignature: String
        get() = "edition=${mode.wireId} subplate=${subPlate.wireId}"
}

@Immutable
data class KaleidoStudioState(
    val mode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    val subPlate: KaleidoAccentSubPlate = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS,
    val azimuthDegrees: Int = 45,
    val beatSequence: Int = 1,
    val ledgerVerificationCount: Int = 1,
    val appliedSelection: KaleidoStudioSelection = KaleidoStudioSelection(mode, subPlate),
    val cloudEgressBytes: Long = KaleidoArchivalConstants.CLOUD_EGRESS_BYTES
) {
    val selection: KaleidoStudioSelection
        get() = KaleidoStudioSelection(mode, subPlate)

    val tokens: KaleidoPaletteTokens
        get() = KaleidoPaletteTokens.resolve(mode, subPlate)

    val isCurrentSelectionApplied: Boolean
        get() = appliedSelection == selection

    val chronometerReading: KaleidoChronometerReading
        get() = KaleidoChronometerReading(
            azimuthDegrees = azimuthDegrees,
            cardinalDirection = KaleidoChronometerReading.cardinalForAzimuth(azimuthDegrees),
            barometricHpa = 1013.2,
            beatSequence = beatSequence,
            plateLuminance = tokens.canvasRelativeLuminance
        )

    val wcagProofRows: List<KaleidoWcagProofRow>
        get() {
            val t = tokens
            val pairs = listOf(
                Triple("primary_plate", "Primary Ink / Folio Plate", t.primaryInkHex to t.plateHex),
                Triple("primary_canvas", "Primary Ink / Vellum Canvas", t.primaryInkHex to t.canvasHex),
                Triple("secondary_plate", "Secondary Ink / Folio Plate", t.secondaryInkHex to t.plateHex),
                Triple("active_stamp", "Stamp Ink / Active Keycap", t.onActiveStampHex to t.activeStampFillHex),
                Triple("verified_plate", "Patina Ink / Folio Plate", t.verifiedInkHex to t.plateHex),
                Triple("chrono_plate", "Horological Ink / Folio Plate", t.chronometerInkHex to t.plateHex)
            )
            return pairs.map { (id, label, pair) ->
                val ratio = KaleidoColorMath.wcagContrastRatio(pair.first, pair.second)
                KaleidoWcagProofRow(
                    id = id,
                    tokenPairLabel = label,
                    foregroundHex = pair.first,
                    backgroundHex = pair.second,
                    measuredRatio = ratio,
                    passesAaa = ratio >= KaleidoArchivalConstants.MIN_WCAG_AAA_CONTRAST
                )
            }
        }

    fun selectMode(nextMode: KaleidoEditionMode): KaleidoStudioState =
        copy(mode = nextMode)

    fun toggleDayNight(): KaleidoStudioState =
        copy(mode = mode.toggled())

    fun selectSubPlate(nextSubPlate: KaleidoAccentSubPlate): KaleidoStudioState =
        copy(subPlate = nextSubPlate)

    fun stepChronometer(deltaDegrees: Int = 15): KaleidoStudioState =
        copy(
            azimuthDegrees = ((azimuthDegrees + deltaDegrees) % 360 + 360) % 360,
            beatSequence = beatSequence + 1
        )

    fun verifyLocalEnablementLedger(): KaleidoStudioState =
        copy(
            ledgerVerificationCount = ledgerVerificationCount + 1,
            cloudEgressBytes = 0L
        )

    fun applyEdition(): KaleidoStudioState =
        copy(appliedSelection = selection)
}

// MARK: - 7. Sharp-Edge Architectural Compose Primitives (0-2dp Miter, Hard Shadow, Corner Ticks)

private val TabularMonospaceStyle = TextStyle(
    fontFamily = FontFamily.Monospace,
    fontFeatureSettings = "tnum"
)

/** Hard zero-blur offset letterpress / intaglio shadow modifier (`2dp` offset, `0dp` corner radius). */
private fun Modifier.kaleidoHardOffsetShadow(
    shadowColor: Color,
    offsetDp: Dp = KaleidoArchivalConstants.LETTERPRESS_SHADOW_OFFSET_DP.dp
): Modifier = this.drawBehind {
    val px = offsetDp.toPx()
    drawRect(
        color = shadowColor,
        topLeft = Offset(px, px),
        size = Size(size.width, size.height)
    )
}

/**
 * Sharp-edged archival folio plate (`0dp` corner radius, `1dp` architectural frame, `2dp` hard
 * letterpress/intaglio offset shadow, and 4 engraved L-shaped corner registration ticks).
 */
@Composable
fun KaleidoFolioPlateCard(
    tokens: KaleidoPaletteTokens,
    modifier: Modifier = Modifier,
    contentPadding: Dp = 14.dp,
    content: @Composable () -> Unit
) {
    val frameColor = tokens.frameColor
    val tickColor = tokens.brassOrLumenGoldColor
    Box(
        modifier = modifier
            .padding(end = 2.dp, bottom = 2.dp)
            .kaleidoHardOffsetShadow(
                shadowColor = tokens.shadowColor,
                offsetDp = tokens.shadowOffsetDp.dp
            )
            .background(tokens.plateColor, RectangleShape)
            .border(BorderStroke(tokens.frameBorderWidthDp.dp, frameColor), RectangleShape)
            .drawBehind {
                val inset = 4.dp.toPx()
                val arm = KaleidoArchivalConstants.REGISTRATION_TICK_LENGTH_DP.dp.toPx()
                val stroke = 1.dp.toPx()
                val w = size.width
                val h = size.height
                if (w > arm * 3f && h > arm * 3f) {
                    // Top-left registration tick
                    drawLine(tickColor, Offset(inset, inset), Offset(inset + arm, inset), stroke)
                    drawLine(tickColor, Offset(inset, inset), Offset(inset, inset + arm), stroke)
                    // Top-right registration tick
                    drawLine(tickColor, Offset(w - inset - arm, inset), Offset(w - inset, inset), stroke)
                    drawLine(tickColor, Offset(w - inset, inset), Offset(w - inset, inset + arm), stroke)
                    // Bottom-left registration tick
                    drawLine(tickColor, Offset(inset, h - inset), Offset(inset + arm, h - inset), stroke)
                    drawLine(tickColor, Offset(inset, h - inset - arm), Offset(inset, h - inset), stroke)
                    // Bottom-right registration tick
                    drawLine(tickColor, Offset(w - inset - arm, h - inset), Offset(w - inset, h - inset), stroke)
                    drawLine(tickColor, Offset(w - inset, h - inset - arm), Offset(w - inset, h - inset), stroke)
                }
            }
            .padding(contentPadding)
    ) {
        content()
    }
}

/** Architectural double-hairline letterpress rule with centered diamond printers' fleuron. */
@Composable
fun KaleidoDoubleHairlineRule(
    tokens: KaleidoPaletteTokens,
    modifier: Modifier = Modifier
) {
    val ruleColor = tokens.frameColor.copy(alpha = 0.55f)
    val fleuronColor = tokens.brassOrLumenGoldColor
    Canvas(
        modifier = modifier
            .fillMaxWidth()
            .height(8.dp)
    ) {
        val yTop = 2.dp.toPx()
        val yBottom = 5.dp.toPx()
        val stroke = 1.dp.toPx()
        val cx = size.width * 0.5f
        val cy = (yTop + yBottom) * 0.5f
        val gap = 10.dp.toPx()

        if (size.width > gap * 3f) {
            drawLine(ruleColor, Offset(0f, yTop), Offset(cx - gap, yTop), stroke)
            drawLine(ruleColor, Offset(0f, yBottom), Offset(cx - gap, yBottom), stroke)
            drawLine(ruleColor, Offset(cx + gap, yTop), Offset(size.width, yTop), stroke)
            drawLine(ruleColor, Offset(cx + gap, yBottom), Offset(size.width, yBottom), stroke)
        } else {
            drawLine(ruleColor, Offset(0f, yTop), Offset(size.width, yTop), stroke)
            drawLine(ruleColor, Offset(0f, yBottom), Offset(size.width, yBottom), stroke)
        }

        val r = 3.2.dp.toPx()
        val diamond = Path().apply {
            moveTo(cx, cy - r)
            lineTo(cx + r, cy)
            lineTo(cx, cy + r)
            lineTo(cx - r, cy)
            close()
        }
        drawPath(diamond, color = fleuronColor)
    }
}

/** Engraved sharp-edged octagonal Fox Wax Seal crest (`#A62B22` Day Cinnabar / `#E06D58` Night Ember). */
@Composable
fun KaleidoOctagonalFoxCrest(
    tokens: KaleidoPaletteTokens,
    sizeDp: Dp = 44.dp,
    modifier: Modifier = Modifier
) {
    val waxFill = tokens.foxSealColor
    val reliefInk = tokens.foxSealReliefColor
    val frameInk = tokens.frameColor
    val shadowInk = tokens.shadowColor
    val innerRing = if (tokens.mode.isNight) tokens.shadowColor else tokens.plateColor

    Canvas(
        modifier = modifier
            .size(sizeDp)
            .semantics {
                contentDescription = "Engraved octagonal Selfware Fox wax seal crest"
            }
    ) {
        val side = min(size.width, size.height)
        val shadowShift = 1.5.dp.toPx()

        fun buildOctagonPath(radiusRatio: Double, dx: Float = 0f, dy: Float = 0f): Path {
            val pts = KaleidoOctagonalCrestGeometry.octagonVertices(radius = radiusRatio)
            return Path().apply {
                pts.forEachIndexed { idx, pt ->
                    val px = (pt.x * side).toFloat() + dx
                    val py = (pt.y * side).toFloat() + dy
                    if (idx == 0) moveTo(px, py) else lineTo(px, py)
                }
                close()
            }
        }

        // Hard offset shadow octagon
        drawPath(buildOctagonPath(0.45, shadowShift, shadowShift), color = shadowInk)
        // Primary wax octagon body
        val outerOct = buildOctagonPath(0.45)
        drawPath(outerOct, color = waxFill)
        drawPath(outerOct, color = frameInk, style = Stroke(width = 1.4.dp.toPx()))
        // Engraved inner octagon bezel
        drawPath(buildOctagonPath(0.37), color = innerRing, style = Stroke(width = 1.dp.toPx()))

        // Geometric Selfware Fox relief head
        val foxPath = Path().apply {
            KaleidoOctagonalCrestGeometry.foxReliefPolygon.forEachIndexed { idx, pt ->
                val px = (pt.x * side).toFloat()
                val py = (pt.y * side).toFloat()
                if (idx == 0) moveTo(px, py) else lineTo(px, py)
            }
            close()
        }
        drawPath(foxPath, color = reliefInk)
    }
}

/** Sharp-edged `2dp` micro-chamfered letterpress keycap button (`>= 48dp` touch target, zero pills). */
@Composable
private fun KaleidoSharpStampButton(
    label: String,
    tokens: KaleidoPaletteTokens,
    selected: Boolean,
    testTagId: String,
    accessibilityText: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    leadingIcon: (@Composable (Color) -> Unit)? = null
) {
    val shape = RoundedCornerShape(tokens.stampCornerRadiusDp.dp)
    val bgColor = if (selected) tokens.activeStampFillColor else tokens.plateColor
    val fgColor = if (selected) tokens.onActiveStampColor else tokens.primaryInkColor
    val borderColor = if (selected) tokens.frameColor else tokens.frameColor
    val borderWidth = if (selected) 2.dp else 1.dp

    Row(
        modifier = modifier
            .padding(end = 2.dp, bottom = 2.dp)
            .kaleidoHardOffsetShadow(tokens.shadowColor, offsetDp = 2.dp)
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clip(shape)
            .background(bgColor, shape)
            .border(BorderStroke(borderWidth, borderColor), shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp)
            .testTag(testTagId)
            .semantics {
                role = Role.Button
                this.selected = selected
                contentDescription = accessibilityText
            },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (leadingIcon != null) {
            leadingIcon(fgColor)
            Spacer(modifier = Modifier.width(6.dp))
        }
        Text(
            text = label,
            color = fgColor,
            fontFamily = FontFamily.Serif,
            fontWeight = FontWeight.Bold,
            fontSize = 13.sp
        )
    }
}

// MARK: - 8. Full-Screen Native Compose Studio (`KaleidoArchivalDayNightStudioScreen`)

/**
 * Museum-grade Neo-Archival Color E-Ink Day & Nocturne Intaglio Night Design Studio.
 *
 * - Edge-to-edge opaque [KaleidoPaletteTokens.canvasColor] fill behind OS status/navigation bars
 *   with inner [safeDrawingPadding].
 * - Instant 1-tap flip between [KaleidoEditionMode.ARCHIVAL_DAY] (`#F4EFE4`) and
 *   [KaleidoEditionMode.NOCTURNE_NIGHT] (`#101210`) with measured luminance delta `>= 0.72`.
 * - Two switchable Neo-Archival accent sub-plates ([KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS]
 *   & [KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY]).
 * - Responsive 2-column Folio Spread on tablets (`>= 600dp`) and single-column Folio on `360dp`
 *   phones (`fontScale = 2.0f` safe, zero horizontal clipping).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun KaleidoArchivalDayNightStudioScreen(
    initialMode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    initialSubPlate: KaleidoAccentSubPlate = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS,
    syncSystemBars: Boolean = true,
    onModeChanged: ((KaleidoEditionMode) -> Unit)? = null,
    onApplyEdition: ((KaleidoStudioSelection) -> Unit)? = null,
    activeGlobalShellTheme: SovereignGlobalShellTheme? = null,
    onSelectGlobalShellTheme: ((SovereignGlobalShellTheme, KaleidoAccentSubPlate) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    var studioState by remember(initialMode, initialSubPlate) {
        mutableStateOf(
            KaleidoStudioState(
                mode = initialMode,
                subPlate = initialSubPlate
            )
        )
    }
    val tokens = studioState.tokens
    val density = LocalDensity.current
    val isLargeFontScale = density.fontScale >= 1.45f

    if (syncSystemBars) {
        val view = LocalView.current
        if (!view.isInEditMode) {
            SideEffect {
                runCatching {
                    var ctx = view.context
                    while (ctx is ContextWrapper && ctx !is Activity) {
                        ctx = ctx.baseContext
                    }
                    val window = (ctx as? Activity)?.window ?: return@runCatching
                    val controller = WindowCompat.getInsetsController(window, view)
                    controller.isAppearanceLightStatusBars = tokens.prefersDarkStatusBarIcons
                    controller.isAppearanceLightNavigationBars = tokens.prefersDarkStatusBarIcons
                }
            }
        }
    }

    // Outer full-bleed opaque canvas background behind status and navigation bars
    Box(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvasColor)
            .testTag(KaleidoArchivalConstants.TAG_STUDIO_SCREEN)
    ) {
        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
        ) {
            val isTwoColumnSpread = KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(
                widthDp = maxWidth.value,
                fontScale = density.fontScale
            )

            Column(
                modifier = Modifier.fillMaxSize()
            ) {
                KaleidoMastheadHeader(
                    studioState = studioState,
                    tokens = tokens,
                    isLargeFontScale = isLargeFontScale,
                    onClose = { onClose?.invoke() }
                )

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 14.dp, vertical = 14.dp)
                        .testTag(KaleidoArchivalConstants.TAG_STUDIO_SCROLL),
                    verticalArrangement = Arrangement.spacedBy(14.dp)
                ) {
                    KaleidoEditionTogglePlate(
                        studioState = studioState,
                        tokens = tokens,
                        isLargeFontScale = isLargeFontScale,
                        activeGlobalShellTheme = activeGlobalShellTheme,
                        onSelectMode = { next ->
                            studioState = studioState.selectMode(next)
                            onModeChanged?.invoke(next)
                            onSelectGlobalShellTheme?.invoke(
                                SovereignGlobalShellTheme.fromKaleidoEditionMode(next),
                                studioState.subPlate
                            )
                        },
                        onSelectSubPlate = { nextSub ->
                            studioState = studioState.selectSubPlate(nextSub)
                            if (activeGlobalShellTheme != null && activeGlobalShellTheme != SovereignGlobalShellTheme.OLED_DARK) {
                                onSelectGlobalShellTheme?.invoke(activeGlobalShellTheme, nextSub)
                            }
                        },
                        onApplyEdition = {
                            studioState = studioState.applyEdition()
                            onApplyEdition?.invoke(studioState.selection)
                            onSelectGlobalShellTheme?.invoke(
                                SovereignGlobalShellTheme.fromKaleidoEditionMode(studioState.mode),
                                studioState.subPlate
                            )
                        },
                        onResetOledShell = if (onSelectGlobalShellTheme != null) {
                            {
                                onSelectGlobalShellTheme(
                                    SovereignGlobalShellTheme.OLED_DARK,
                                    studioState.subPlate
                                )
                            }
                        } else {
                            null
                        }
                    )

                    KaleidoDoubleHairlineRule(tokens = tokens)

                    if (isTwoColumnSpread) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(14.dp),
                            verticalAlignment = Alignment.Top
                        ) {
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(14.dp)
                            ) {
                                KaleidoFolioEnablementLedgerCard(
                                    studioState = studioState,
                                    tokens = tokens,
                                    onVerifyLedger = {
                                        studioState = studioState.verifyLocalEnablementLedger()
                                    }
                                )
                            }
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(14.dp)
                            ) {
                                KaleidoFolioChronometerCard(
                                    studioState = studioState,
                                    tokens = tokens,
                                    isLargeFontScale = isLargeFontScale,
                                    onStepChronometer = {
                                        studioState = studioState.stepChronometer(15)
                                    }
                                )
                            }
                        }
                        KaleidoWcagProofCard(
                            studioState = studioState,
                            tokens = tokens
                        )
                    } else {
                        KaleidoFolioEnablementLedgerCard(
                            studioState = studioState,
                            tokens = tokens,
                            onVerifyLedger = {
                                studioState = studioState.verifyLocalEnablementLedger()
                            }
                        )
                        KaleidoFolioChronometerCard(
                            studioState = studioState,
                            tokens = tokens,
                            isLargeFontScale = isLargeFontScale,
                            onStepChronometer = {
                                studioState = studioState.stepChronometer(15)
                            }
                        )
                        KaleidoWcagProofCard(
                            studioState = studioState,
                            tokens = tokens
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun KaleidoMastheadHeader(
    studioState: KaleidoStudioState,
    tokens: KaleidoPaletteTokens,
    isLargeFontScale: Boolean,
    onClose: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.plateColor)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (!isLargeFontScale) {
                KaleidoOctagonalFoxCrest(tokens = tokens, sizeDp = 42.dp)
            }

            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp)
            ) {
                Text(
                    text = "${studioState.mode.plateCode} · NEO-ARCHIVAL E-INK",
                    style = TabularMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.accentInkColor
                )
                Text(
                    text = studioState.mode.displayName,
                    fontFamily = FontFamily.Serif,
                    fontWeight = FontWeight.Bold,
                    fontSize = 18.sp,
                    color = tokens.primaryInkColor,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = "${studioState.subPlate.displayName} · 0 B Cloud",
                    style = TabularMonospaceStyle,
                    fontSize = 11.sp,
                    color = tokens.secondaryInkColor
                )
            }

            // Sharp-edged >= 48dp close stamp button (always present for deterministic test & shell dismissal)
            val closeShape = RoundedCornerShape(tokens.stampCornerRadiusDp.dp)
            Row(
                modifier = Modifier
                    .padding(end = 2.dp, bottom = 2.dp)
                    .kaleidoHardOffsetShadow(tokens.shadowColor, offsetDp = 2.dp)
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .clip(closeShape)
                    .background(tokens.wellColor, closeShape)
                    .border(BorderStroke(1.dp, tokens.frameColor), closeShape)
                    .clickable(role = Role.Button, onClick = onClose)
                    .padding(horizontal = 10.dp, vertical = 8.dp)
                    .testTag(KaleidoArchivalConstants.TAG_CLOSE_BUTTON)
                    .semantics {
                        role = Role.Button
                        contentDescription = "Close Kaleido Day and Nocturne Night Studio"
                    },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center
            ) {
                Icon(
                    imageVector = Icons.Default.Close,
                    contentDescription = null,
                    tint = tokens.primaryInkColor,
                    modifier = Modifier.size(16.dp)
                )
                if (!isLargeFontScale) {
                    Spacer(modifier = Modifier.width(4.dp))
                    Text(
                        text = "CLOSE",
                        style = TabularMonospaceStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = tokens.primaryInkColor
                    )
                }
            }
        }

        // Sharp architectural double bottom rule
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(tokens.frameColor)
        )
        Spacer(
            modifier = Modifier
                .fillMaxWidth()
                .height(2.dp)
                .background(tokens.canvasColor)
        )
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(tokens.frameColor)
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KaleidoEditionTogglePlate(
    studioState: KaleidoStudioState,
    tokens: KaleidoPaletteTokens,
    isLargeFontScale: Boolean,
    activeGlobalShellTheme: SovereignGlobalShellTheme? = null,
    onSelectMode: (KaleidoEditionMode) -> Unit,
    onSelectSubPlate: (KaleidoAccentSubPlate) -> Unit,
    onApplyEdition: () -> Unit,
    onResetOledShell: (() -> Unit)? = null
) {
    val lumDelta = String.format(Locale.US, "ΔL %.3f", KaleidoColorMath.dayNightCanvasLuminanceDelta)
    KaleidoFolioPlateCard(tokens = tokens) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "PRIMARY 1-TAP EDITION POLARITY",
                    style = TabularMonospaceStyle,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.accentInkColor,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = "$lumDelta · 0–2dp MITER",
                    style = TabularMonospaceStyle,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.verifiedInkColor
                )
            }

            Text(
                text = studioState.mode.editorialTagline,
                fontFamily = FontFamily.Serif,
                fontSize = 13.sp,
                color = tokens.secondaryInkColor
            )

            // Primary 1-tap Day <-> Night toggle
            if (isLargeFontScale) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    KaleidoSharpStampButton(
                        label = "Archival Day (#F4EFE4)",
                        tokens = tokens,
                        selected = studioState.mode == KaleidoEditionMode.ARCHIVAL_DAY,
                        testTagId = KaleidoArchivalConstants.TAG_MODE_DAY_BTN,
                        accessibilityText = "Switch to Kaleido Archival Day edition",
                        onClick = { onSelectMode(KaleidoEditionMode.ARCHIVAL_DAY) },
                        modifier = Modifier.fillMaxWidth(),
                        leadingIcon = { tint ->
                            Icon(Icons.Default.LightMode, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                        }
                    )
                    KaleidoSharpStampButton(
                        label = "Nocturne Night (#101210)",
                        tokens = tokens,
                        selected = studioState.mode == KaleidoEditionMode.NOCTURNE_NIGHT,
                        testTagId = KaleidoArchivalConstants.TAG_MODE_NIGHT_BTN,
                        accessibilityText = "Switch to Nocturne Intaglio Night edition",
                        onClick = { onSelectMode(KaleidoEditionMode.NOCTURNE_NIGHT) },
                        modifier = Modifier.fillMaxWidth(),
                        leadingIcon = { tint ->
                            Icon(Icons.Default.DarkMode, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                        }
                    )
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    KaleidoSharpStampButton(
                        label = "Archival Day",
                        tokens = tokens,
                        selected = studioState.mode == KaleidoEditionMode.ARCHIVAL_DAY,
                        testTagId = KaleidoArchivalConstants.TAG_MODE_DAY_BTN,
                        accessibilityText = "Switch to Kaleido Archival Day edition",
                        onClick = { onSelectMode(KaleidoEditionMode.ARCHIVAL_DAY) },
                        modifier = Modifier.weight(1f),
                        leadingIcon = { tint ->
                            Icon(Icons.Default.LightMode, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                        }
                    )
                    KaleidoSharpStampButton(
                        label = "Nocturne Night",
                        tokens = tokens,
                        selected = studioState.mode == KaleidoEditionMode.NOCTURNE_NIGHT,
                        testTagId = KaleidoArchivalConstants.TAG_MODE_NIGHT_BTN,
                        accessibilityText = "Switch to Nocturne Intaglio Night edition",
                        onClick = { onSelectMode(KaleidoEditionMode.NOCTURNE_NIGHT) },
                        modifier = Modifier.weight(1f),
                        leadingIcon = { tint ->
                            Icon(Icons.Default.DarkMode, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                        }
                    )
                }
            }

            KaleidoDoubleHairlineRule(tokens = tokens)

            // Secondary 2 switchable accent sub-plates
            Text(
                text = "ACCENT SUB-PLATE REGISTER (2 ENGRAVINGS)",
                style = TabularMonospaceStyle,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                color = tokens.secondaryInkColor
            )

            if (isLargeFontScale) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    KaleidoSharpStampButton(
                        label = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS.displayName,
                        tokens = tokens,
                        selected = studioState.subPlate == KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS,
                        testTagId = KaleidoArchivalConstants.TAG_SUBPLATE_FLORENTINE_BTN,
                        accessibilityText = "Select Florentine Letterpress accent sub-plate",
                        onClick = { onSelectSubPlate(KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS) },
                        modifier = Modifier.fillMaxWidth()
                    )
                    KaleidoSharpStampButton(
                        label = KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY.displayName,
                        tokens = tokens,
                        selected = studioState.subPlate == KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY,
                        testTagId = KaleidoArchivalConstants.TAG_SUBPLATE_OBSERVATORY_BTN,
                        accessibilityText = "Select Horological Observatory accent sub-plate",
                        onClick = { onSelectSubPlate(KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY) },
                        modifier = Modifier.fillMaxWidth()
                    )
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    KaleidoSharpStampButton(
                        label = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS.shortLabel,
                        tokens = tokens,
                        selected = studioState.subPlate == KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS,
                        testTagId = KaleidoArchivalConstants.TAG_SUBPLATE_FLORENTINE_BTN,
                        accessibilityText = "Select Florentine Letterpress accent sub-plate",
                        onClick = { onSelectSubPlate(KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS) },
                        modifier = Modifier.weight(1f)
                    )
                    KaleidoSharpStampButton(
                        label = KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY.shortLabel,
                        tokens = tokens,
                        selected = studioState.subPlate == KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY,
                        testTagId = KaleidoArchivalConstants.TAG_SUBPLATE_OBSERVATORY_BTN,
                        accessibilityText = "Select Horological Observatory accent sub-plate",
                        onClick = { onSelectSubPlate(KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY) },
                        modifier = Modifier.weight(1f)
                    )
                }
            }

            KaleidoSharpStampButton(
                label = if (studioState.isCurrentSelectionApplied) {
                    "Edition Stamped · ${studioState.mode.shortLabel}"
                } else {
                    "Stamp Active Folio Edition"
                },
                tokens = tokens,
                selected = true,
                testTagId = KaleidoArchivalConstants.TAG_APPLY_EDITION_BTN,
                accessibilityText = "Stamp and apply ${studioState.mode.displayName} with ${studioState.subPlate.displayName}",
                onClick = onApplyEdition,
                modifier = Modifier.fillMaxWidth(),
                leadingIcon = { tint ->
                    Icon(Icons.Default.Verified, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                }
            )

            if (onResetOledShell != null) {
                val isOledActive = activeGlobalShellTheme == SovereignGlobalShellTheme.OLED_DARK
                KaleidoSharpStampButton(
                    label = if (isOledActive) {
                        "Global Shell · OLED Dark (#0D1117) Active"
                    } else {
                        "Restore Global Shell · OLED Dark (#0D1117)"
                    },
                    tokens = tokens,
                    selected = isOledActive,
                    testTagId = KaleidoArchivalConstants.TAG_MODE_OLED_BTN,
                    accessibilityText = "Restore global MainActivity shell theme to Pass A OLED Dark",
                    onClick = onResetOledShell,
                    modifier = Modifier.fillMaxWidth()
                )
            }
        }
    }
}

// MARK: - 9. Card 1: Endpoint & Local-Stack Enablement Ledger (`kaleido_folio_enablement_card`)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KaleidoFolioEnablementLedgerCard(
    studioState: KaleidoStudioState,
    tokens: KaleidoPaletteTokens,
    onVerifyLedger: () -> Unit
) {
    KaleidoFolioPlateCard(
        tokens = tokens,
        modifier = Modifier
            .fillMaxWidth()
            .testTag(KaleidoArchivalConstants.TAG_FOLIO_ENABLEMENT_CARD)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Text(
                    text = "I. ENDPOINT & LOCAL-STACK ENABLEMENT LEDGER",
                    style = TabularMonospaceStyle,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.accentInkColor,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = "PASS #${studioState.ledgerVerificationCount} · 0 B EGRESS",
                    style = TabularMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.verifiedInkColor
                )
            }

            KaleidoDoubleHairlineRule(tokens = tokens)

            for (entry in KaleidoEnablementEntry.canonicalLocalStackLedger) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.wellColor, RectangleShape)
                        .border(BorderStroke(1.dp, tokens.frameColor), RectangleShape)
                        .padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            text = entry.endpointToken,
                            style = TabularMonospaceStyle,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Bold,
                            color = tokens.primaryInkColor
                        )
                        Text(
                            text = entry.statusStamp,
                            style = TabularMonospaceStyle,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.Bold,
                            color = if (entry.isFailClosedDeny) tokens.accentInkColor else tokens.verifiedInkColor
                        )
                    }
                    Text(
                        text = entry.roleTitle,
                        fontFamily = FontFamily.Serif,
                        fontSize = 12.sp,
                        color = tokens.secondaryInkColor
                    )
                }
            }

            KaleidoSharpStampButton(
                label = "Verify Local Loopback Ledger (0 B)",
                tokens = tokens,
                selected = false,
                testTagId = KaleidoArchivalConstants.TAG_VERIFY_LEDGER_BTN,
                accessibilityText = "Verify local Rust and Ollama loopback ledger with zero cloud egress",
                onClick = onVerifyLedger,
                modifier = Modifier.fillMaxWidth()
            )
        }
    }
}

// MARK: - 10. Card 2: Horological Chronometer & Field Folio (`kaleido_folio_chronometer_card`)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KaleidoFolioChronometerCard(
    studioState: KaleidoStudioState,
    tokens: KaleidoPaletteTokens,
    isLargeFontScale: Boolean,
    onStepChronometer: () -> Unit
) {
    val reading = studioState.chronometerReading
    KaleidoFolioPlateCard(
        tokens = tokens,
        modifier = Modifier
            .fillMaxWidth()
            .testTag(KaleidoArchivalConstants.TAG_FOLIO_CHRONOMETER_CARD)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Text(
                    text = "II. HOROLOGICAL CHRONOMETER & FIELD FOLIO",
                    style = TabularMonospaceStyle,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.chronometerInkColor,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = reading.formattedBeat,
                    style = TabularMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.secondaryInkColor
                )
            }

            KaleidoDoubleHairlineRule(tokens = tokens)

            if (isLargeFontScale) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    KaleidoHorologicalDialCanvas(
                        tokens = tokens,
                        azimuthDegrees = reading.azimuthDegrees,
                        dialSize = 132.dp
                    )
                    KaleidoChronometerReadoutColumn(reading = reading, tokens = tokens)
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    KaleidoHorologicalDialCanvas(
                        tokens = tokens,
                        azimuthDegrees = reading.azimuthDegrees,
                        dialSize = 118.dp
                    )
                    Box(modifier = Modifier.weight(1f)) {
                        KaleidoChronometerReadoutColumn(reading = reading, tokens = tokens)
                    }
                }
            }

            KaleidoSharpStampButton(
                label = "Advance Bezel +15° (${reading.formattedBearing})",
                tokens = tokens,
                selected = false,
                testTagId = KaleidoArchivalConstants.TAG_CHRONOMETER_STEP_BTN,
                accessibilityText = "Advance horological compass bezel by 15 degrees",
                onClick = onStepChronometer,
                modifier = Modifier.fillMaxWidth(),
                leadingIcon = { tint ->
                    Icon(Icons.Default.CompassCalibration, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                }
            )
        }
    }
}

@Composable
private fun KaleidoChronometerReadoutColumn(
    reading: KaleidoChronometerReading,
    tokens: KaleidoPaletteTokens
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.wellColor, RectangleShape)
            .border(BorderStroke(1.dp, tokens.frameColor), RectangleShape)
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(5.dp)
    ) {
        Text(
            text = "AZIMUTH ${reading.formattedBearing}",
            style = TabularMonospaceStyle,
            fontSize = 14.sp,
            fontWeight = FontWeight.Bold,
            color = tokens.primaryInkColor
        )
        Text(
            text = "BARO ${reading.formattedPressure}",
            style = TabularMonospaceStyle,
            fontSize = 12.sp,
            fontWeight = FontWeight.SemiBold,
            color = tokens.chronometerInkColor
        )
        Text(
            text = "SURFACE ${reading.formattedLuminance} · 60-TICK BEZEL",
            style = TabularMonospaceStyle,
            fontSize = 11.sp,
            color = tokens.secondaryInkColor
        )
    }
}

/**
 * Native `Canvas`-drawn engraved square horological compass & chronometer bezel with mitered
 * corner registration ticks, 60 etched radial graduations, crosshairs, and diamond azimuth hand.
 */
@Composable
private fun KaleidoHorologicalDialCanvas(
    tokens: KaleidoPaletteTokens,
    azimuthDegrees: Int,
    dialSize: Dp
) {
    val wellFill = tokens.wellColor
    val frameInk = tokens.frameColor
    val majorInk = tokens.primaryInkColor
    val brassInk = tokens.brassOrLumenGoldColor
    val needleInk = tokens.foxSealColor

    Canvas(
        modifier = Modifier
            .size(dialSize)
            .background(wellFill, RectangleShape)
            .border(BorderStroke(1.dp, frameInk), RectangleShape)
            .semantics {
                contentDescription = "Engraved 60-tick horological compass bezel at $azimuthDegrees degrees"
            }
    ) {
        val w = size.width
        val h = size.height
        val cx = w * 0.5f
        val cy = h * 0.5f
        val outerR = min(w, h) * 0.42f
        val innerR = outerR * 0.76f
        val stroke1 = 1.dp.toPx()

        // Mitered corner ticks inside square bezel housing
        val inset = 4.dp.toPx()
        val tickArm = 6.dp.toPx()
        drawLine(brassInk, Offset(inset, inset), Offset(inset + tickArm, inset), stroke1)
        drawLine(brassInk, Offset(inset, inset), Offset(inset, inset + tickArm), stroke1)
        drawLine(brassInk, Offset(w - inset - tickArm, inset), Offset(w - inset, inset), stroke1)
        drawLine(brassInk, Offset(w - inset, inset), Offset(w - inset, inset + tickArm), stroke1)
        drawLine(brassInk, Offset(inset, h - inset), Offset(inset + tickArm, h - inset), stroke1)
        drawLine(brassInk, Offset(inset, h - inset - tickArm), Offset(inset, h - inset), stroke1)
        drawLine(brassInk, Offset(w - inset - tickArm, h - inset), Offset(w - inset, h - inset), stroke1)
        drawLine(brassInk, Offset(w - inset, h - inset - tickArm), Offset(w - inset, h - inset), stroke1)

        // Engraved concentric bezel circles
        drawCircle(color = frameInk, radius = outerR, center = Offset(cx, cy), style = Stroke(width = stroke1))
        drawCircle(color = brassInk.copy(alpha = 0.7f), radius = innerR, center = Offset(cx, cy), style = Stroke(width = stroke1))

        // Crosshair meridian lines
        drawLine(frameInk.copy(alpha = 0.35f), Offset(cx - innerR, cy), Offset(cx + innerR, cy), stroke1)
        drawLine(frameInk.copy(alpha = 0.35f), Offset(cx, cy - innerR), Offset(cx, cy + innerR), stroke1)

        // 60 radial chronometer/degree graduation ticks
        for (i in 0 until KaleidoOctagonalCrestGeometry.CHRONOMETER_TOTAL_TICKS) {
            val angleRad = (i * 6.0 - 90.0) * (PI / 180.0)
            val isCardinal = i % 15 == 0
            val isHour = i % 5 == 0
            val tickInner = when {
                isCardinal -> outerR * 0.78f
                isHour -> outerR * 0.85f
                else -> outerR * 0.91f
            }
            val tickWidth = when {
                isCardinal -> 1.8.dp.toPx()
                isHour -> 1.2.dp.toPx()
                else -> 0.8.dp.toPx()
            }
            val tickColor = if (isCardinal) majorInk else if (isHour) brassInk else frameInk.copy(alpha = 0.65f)
            val cosA = cos(angleRad).toFloat()
            val sinA = sin(angleRad).toFloat()
            drawLine(
                color = tickColor,
                start = Offset(cx + tickInner * cosA, cy + tickInner * sinA),
                end = Offset(cx + outerR * cosA, cy + outerR * sinA),
                strokeWidth = tickWidth
            )
        }

        // Sharp diamond-tipped azimuth hand
        val handRad = (azimuthDegrees.toDouble() - 90.0) * (PI / 180.0)
        val hx = cos(handRad).toFloat()
        val hy = sin(handRad).toFloat()
        val px = -hy
        val py = hx
        val tipLen = outerR * 0.74f
        val tailLen = outerR * 0.24f
        val halfWing = 3.2.dp.toPx()

        val needlePath = Path().apply {
            moveTo(cx + tipLen * hx, cy + tipLen * hy)
            lineTo(cx + halfWing * px, cy + halfWing * py)
            lineTo(cx - tailLen * hx, cy - tailLen * hy)
            lineTo(cx - halfWing * px, cy - halfWing * py)
            close()
        }
        drawPath(needlePath, color = needleInk)

        // Center octagonal/square brass cap jewel
        val cap = 3.dp.toPx()
        drawRect(
            color = majorInk,
            topLeft = Offset(cx - cap, cy - cap),
            size = Size(cap * 2f, cap * 2f)
        )
    }
}

// MARK: - 11. Card 3: WCAG AAA Contrast & Sharp-Miter Proof Ledger (`kaleido_wcag_proof_card`)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KaleidoWcagProofCard(
    studioState: KaleidoStudioState,
    tokens: KaleidoPaletteTokens
) {
    val rows = studioState.wcagProofRows
    val minMeasured = String.format(Locale.US, "%.1f:1", tokens.minimumTextContrastRatio)

    KaleidoFolioPlateCard(
        tokens = tokens,
        modifier = Modifier
            .fillMaxWidth()
            .testTag(KaleidoArchivalConstants.TAG_WCAG_PROOF_CARD)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Text(
                    text = "III. WCAG AAA CONTRAST & TOKEN PROOF LEDGER",
                    style = TabularMonospaceStyle,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.accentInkColor,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = "MIN $minMeasured AAA",
                    style = TabularMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = tokens.verifiedInkColor
                )
            }

            // Canonical proof summary chips (0-2dp sharp miter, zero rounded pills)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                KaleidoProofStampTag("14.8:1 Day / 13.8:1 Night", tokens)
                KaleidoProofStampTag("0-2px Sharp Miter", tokens)
                KaleidoProofStampTag("0 B Cloud", tokens)
                KaleidoProofStampTag("SHA ${KaleidoColorMath.catalogSha256Short}", tokens)
            }

            KaleidoDoubleHairlineRule(tokens = tokens)

            for (row in rows) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.wellColor, RectangleShape)
                        .border(BorderStroke(1.dp, tokens.frameColor), RectangleShape)
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(2.dp)
                    ) {
                        Text(
                            text = row.tokenPairLabel,
                            fontFamily = FontFamily.Serif,
                            fontWeight = FontWeight.Bold,
                            fontSize = 12.sp,
                            color = tokens.primaryInkColor
                        )
                        Text(
                            text = "${row.foregroundHex} on ${row.backgroundHex}",
                            style = TabularMonospaceStyle,
                            fontSize = 11.sp,
                            color = tokens.secondaryInkColor
                        )
                    }

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        // Sharp square ink/surface swatch pair (0dp corners)
                        Box(
                            modifier = Modifier
                                .size(14.dp)
                                .background(Color(HexColor.parseArgb(row.foregroundHex, 0xFF161513)), RectangleShape)
                                .border(1.dp, tokens.frameColor, RectangleShape)
                        )
                        Text(
                            text = "${row.formattedRatio} ${row.verdictStamp}",
                            style = TabularMonospaceStyle,
                            fontWeight = FontWeight.Bold,
                            fontSize = 11.sp,
                            color = tokens.verifiedInkColor
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun KaleidoProofStampTag(
    label: String,
    tokens: KaleidoPaletteTokens
) {
    val shape = RoundedCornerShape(tokens.stampCornerRadiusDp.dp)
    Text(
        text = label,
        style = TabularMonospaceStyle,
        fontSize = 11.sp,
        fontWeight = FontWeight.Bold,
        color = tokens.primaryInkColor,
        modifier = Modifier
            .background(tokens.wellColor, shape)
            .border(BorderStroke(1.dp, tokens.frameColor), shape)
            .padding(horizontal = 8.dp, vertical = 4.dp)
    )
}
