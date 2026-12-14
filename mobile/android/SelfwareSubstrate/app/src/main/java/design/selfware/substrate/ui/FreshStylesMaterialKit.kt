package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.AutoFixHigh
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Contrast
import androidx.compose.material.icons.filled.CropSquare
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.GridOn
import androidx.compose.material.icons.filled.Layers
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.MenuBook
import androidx.compose.material.icons.filled.NightsStay
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

// MARK: - 1. Canonical Theme Mode (`dark`, `light`, `night_recovery`, `hc_a11y`)

/** Canonical 4-theme surface polarity contract shared bit-for-bit with iOS SwiftUI & Rust. */
enum class FreshThemeMode(
    val wireId: String,
    val displayName: String,
    val shortLabel: String
) {
    DARK("dark", "Dark", "Dark"),
    LIGHT("light", "Light", "Light"),
    NIGHT_RECOVERY("night_recovery", "Night Recovery", "Night"),
    HC_A11Y("hc_a11y", "HC AAA", "HC AAA");

    val isDarkSurface: Boolean
        get() = this != LIGHT

    /** Recommended OS status-bar icon polarity (`true` = dark icons on light chrome; `false` = light icons on dark chrome). */
    val prefersDarkStatusBarIcons: Boolean
        get() = !isDarkSurface

    val requiresAaa: Boolean
        get() = this == HC_A11Y

    val icon: ImageVector
        get() = when (this) {
            DARK -> Icons.Default.DarkMode
            LIGHT -> Icons.Default.LightMode
            NIGHT_RECOVERY -> Icons.Default.NightsStay
            HC_A11Y -> Icons.Default.Contrast
        }

    companion object {
        fun parse(raw: String): FreshThemeMode? =
            when (raw.trim().lowercase(Locale.US).replace('-', '_')) {
                "dark", "studio_carbon" -> DARK
                "light", "crisp_paper" -> LIGHT
                "night_recovery", "night", "sleep" -> NIGHT_RECOVERY
                "hc_a11y", "hc", "high_contrast", "aaa" -> HC_A11Y
                else -> null
            }
    }
}

// MARK: - 2. Canonical 6 SurfaceMaterial Tokens

/** Canonical 6 tactile surface material treatments paired with all 16 [PalettePreset] tokens. */
enum class SurfaceMaterial(
    val wireId: String,
    val displayName: String,
    val subtitle: String,
    val backdropTreatmentSummary: String,
    val borderWidthTenths: Int,
    val elevationTenths: Int,
    val cornerRadiusTenths: Int,
    val backdropOpacityPct: Int,
    val shadowOpacityPct: Int,
    val bevelOpacityPct: Int,
    val grainOpacityPct: Int,
    val usesPlatformBlur: Boolean,
    val usesTechnicalGrid: Boolean,
    val usesPaperTint: Boolean,
    val prefersReducedMotion: Boolean,
    val defaultPrefersDarkStatusBarIcons: Boolean
) {
    MATTE_FLAT(
        wireId = "matte_flat",
        displayName = "Matte Flat",
        subtitle = "Crisp architectural matte plane",
        backdropTreatmentSummary = "Solid matte fill",
        borderWidthTenths = 10,
        elevationTenths = 0,
        cornerRadiusTenths = 140,
        backdropOpacityPct = 100,
        shadowOpacityPct = 0,
        bevelOpacityPct = 0,
        grainOpacityPct = 0,
        usesPlatformBlur = false,
        usesTechnicalGrid = false,
        usesPaperTint = false,
        prefersReducedMotion = false,
        defaultPrefersDarkStatusBarIcons = false
    ),
    FROSTED_GLASS(
        wireId = "frosted_glass",
        displayName = "Frosted Glass",
        subtitle = "Translucent frosted glass surface",
        backdropTreatmentSummary = "Translucent frosted glass",
        borderWidthTenths = 10,
        elevationTenths = 60,
        cornerRadiusTenths = 180,
        backdropOpacityPct = 78,
        shadowOpacityPct = 14,
        bevelOpacityPct = 24,
        grainOpacityPct = 0,
        usesPlatformBlur = true,
        usesTechnicalGrid = false,
        usesPaperTint = false,
        prefersReducedMotion = false,
        defaultPrefersDarkStatusBarIcons = true
    ),
    HAIRLINE_GRID(
        wireId = "hairline_grid",
        displayName = "Hairline Grid",
        subtitle = "Precision 1dp drafting grid lines",
        backdropTreatmentSummary = "1dp hairline drafting grid",
        borderWidthTenths = 10,
        elevationTenths = 0,
        cornerRadiusTenths = 60,
        backdropOpacityPct = 100,
        shadowOpacityPct = 0,
        bevelOpacityPct = 0,
        grainOpacityPct = 0,
        usesPlatformBlur = false,
        usesTechnicalGrid = true,
        usesPaperTint = false,
        prefersReducedMotion = false,
        defaultPrefersDarkStatusBarIcons = false
    ),
    TACTILE_HARDWARE(
        wireId = "tactile_hardware",
        displayName = "Tactile Hardware",
        subtitle = "Machined chassis bevel & shadow",
        backdropTreatmentSummary = "Tactile machined bevel",
        borderWidthTenths = 15,
        elevationTenths = 40,
        cornerRadiusTenths = 120,
        backdropOpacityPct = 100,
        shadowOpacityPct = 22,
        bevelOpacityPct = 35,
        grainOpacityPct = 0,
        usesPlatformBlur = false,
        usesTechnicalGrid = false,
        usesPaperTint = false,
        prefersReducedMotion = false,
        defaultPrefersDarkStatusBarIcons = true
    ),
    PAPER_GRAIN(
        wireId = "paper_grain",
        displayName = "Paper Grain",
        subtitle = "Warm archival cotton paper grain",
        backdropTreatmentSummary = "Warm paper tint & stipple",
        borderWidthTenths = 10,
        elevationTenths = 20,
        cornerRadiusTenths = 100,
        backdropOpacityPct = 100,
        shadowOpacityPct = 8,
        bevelOpacityPct = 0,
        grainOpacityPct = 6,
        usesPlatformBlur = false,
        usesTechnicalGrid = false,
        usesPaperTint = true,
        prefersReducedMotion = false,
        defaultPrefersDarkStatusBarIcons = true
    ),
    EINK_FLAT(
        wireId = "eink_flat",
        displayName = "E-Ink Flat",
        subtitle = "Zero-blur high-contrast flat e-paper",
        backdropTreatmentSummary = "Flat e-ink zero shadow",
        borderWidthTenths = 15,
        elevationTenths = 0,
        cornerRadiusTenths = 40,
        backdropOpacityPct = 100,
        shadowOpacityPct = 0,
        bevelOpacityPct = 0,
        grainOpacityPct = 0,
        usesPlatformBlur = false,
        usesTechnicalGrid = false,
        usesPaperTint = false,
        prefersReducedMotion = true,
        defaultPrefersDarkStatusBarIcons = true
    );

    val borderWidthDp: Dp get() = (borderWidthTenths / 10f).dp
    val elevationDp: Dp get() = (elevationTenths / 10f).dp
    val cornerRadiusDp: Dp get() = (cornerRadiusTenths / 10f).dp
    val backdropOpacity: Double get() = backdropOpacityPct / 100.0
    val shadowOpacity: Double get() = shadowOpacityPct / 100.0
    val bevelOpacity: Double get() = bevelOpacityPct / 100.0
    val grainOpacity: Double get() = grainOpacityPct / 100.0

    val icon: ImageVector
        get() = when (this) {
            MATTE_FLAT -> Icons.Default.CropSquare
            FROSTED_GLASS -> Icons.Default.Layers
            HAIRLINE_GRID -> Icons.Default.GridOn
            TACTILE_HARDWARE -> Icons.Default.Tune
            PAPER_GRAIN -> Icons.Default.Description
            EINK_FLAT -> Icons.Default.MenuBook
        }

    /**
     * Exact WCAG 2.1 luminance-verified status-bar icon polarity when rendered with [tokens].
     * Returns `true` when the composited surface luminance exceeds `0.179` (dark icons on light bar).
     */
    fun prefersDarkStatusBarIcons(tokens: FreshPaletteTokenSet): Boolean {
        val effectiveLuminance = FreshStylesMaterialKit.compositedSurfaceLuminance(
            panelHex = tokens.panelHex,
            canvasHex = tokens.canvasHex,
            panelAlpha = backdropOpacity
        )
        return effectiveLuminance > 0.179
    }

    /** Measures minimum text contrast (`textPrimary`, `textSecondary`, `accentInk`) over the composited backdrop. */
    fun effectiveSurfaceContrastRatio(tokens: FreshPaletteTokenSet): Double {
        val checks = listOf(
            FreshStylesMaterialKit.wcagContrastRatioOverCompositedSurface(
                foregroundHex = tokens.textPrimaryHex,
                panelHex = tokens.panelHex,
                canvasHex = tokens.canvasHex,
                panelAlpha = backdropOpacity
            ),
            FreshStylesMaterialKit.wcagContrastRatioOverCompositedSurface(
                foregroundHex = tokens.textSecondaryHex,
                panelHex = tokens.panelHex,
                canvasHex = tokens.canvasHex,
                panelAlpha = backdropOpacity
            ),
            FreshStylesMaterialKit.wcagContrastRatioOverCompositedSurface(
                foregroundHex = tokens.accentInkHex,
                panelHex = tokens.panelHex,
                canvasHex = tokens.canvasHex,
                panelAlpha = backdropOpacity
            )
        )
        return checks.minOrNull() ?: 1.0
    }

    companion object {
        fun parse(raw: String): SurfaceMaterial? =
            when (raw.trim().lowercase(Locale.US).replace('-', '_')) {
                "matte_flat", "matte", "flat" -> MATTE_FLAT
                "frosted_glass", "frosted", "glass", "ultra_thin_material" -> FROSTED_GLASS
                "hairline_grid", "hairline", "grid" -> HAIRLINE_GRID
                "tactile_hardware", "tactile", "hardware", "bevel" -> TACTILE_HARDWARE
                "paper_grain", "paper", "grain" -> PAPER_GRAIN
                "eink_flat", "eink", "e_ink", "epaper" -> EINK_FLAT
                else -> null
            }
    }
}

// MARK: - 3. WCAG 2.1 AA/AAA Verified Token Set (`FreshPaletteTokenSet`)

/** Complete WCAG 2.1 AA/AAA verified hex token set for one `(PalettePreset, FreshThemeMode)` pair. */
@Immutable
data class FreshPaletteTokenSet(
    val preset: PalettePreset,
    val themeMode: FreshThemeMode,
    val isDarkSurface: Boolean,
    val canvasHex: String,
    val panelHex: String,
    val panelAltHex: String,
    val hairlineHex: String,
    val textPrimaryHex: String,
    val textSecondaryHex: String,
    val accentHex: String,
    val accentInkHex: String,
    val onAccentHex: String,
    val focusRingHex: String
) {
    val allHexTokens: List<String>
        get() = listOf(
            canvasHex,
            panelHex,
            panelAltHex,
            hairlineHex,
            textPrimaryHex,
            textSecondaryHex,
            accentHex,
            accentInkHex,
            onAccentHex,
            focusRingHex
        )

    val canvasRelativeLuminance: Double
        get() = FreshStylesMaterialKit.wcagRelativeLuminance(canvasHex)

    val panelRelativeLuminance: Double
        get() = FreshStylesMaterialKit.wcagRelativeLuminance(panelHex)

    val prefersDarkStatusBarIcons: Boolean
        get() = canvasRelativeLuminance > 0.179

    fun minimumTextContrastRatio(): Double {
        val checks = listOf(
            FreshStylesMaterialKit.wcagContrastRatio(textPrimaryHex, canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(textPrimaryHex, panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(textPrimaryHex, panelAltHex),
            FreshStylesMaterialKit.wcagContrastRatio(textSecondaryHex, canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(textSecondaryHex, panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(textSecondaryHex, panelAltHex),
            FreshStylesMaterialKit.wcagContrastRatio(accentInkHex, canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(accentInkHex, panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(accentInkHex, panelAltHex),
            FreshStylesMaterialKit.wcagContrastRatio(onAccentHex, accentHex)
        )
        return checks.minOrNull() ?: 1.0
    }

    fun minimumFocusContrastRatio(): Double {
        val checks = listOf(
            FreshStylesMaterialKit.wcagContrastRatio(focusRingHex, canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(focusRingHex, panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(accentHex, panelHex)
        )
        return checks.minOrNull() ?: 1.0
    }

    val isAaCompliant: Boolean
        get() = minimumTextContrastRatio() >= 4.5 && minimumFocusContrastRatio() >= 3.0

    val isAaaCompliant: Boolean
        get() = minimumTextContrastRatio() >= 7.0 && minimumFocusContrastRatio() >= 7.0

    val wcagComplianceBadge: String
        get() = when {
            isAaaCompliant -> "AAA"
            isAaCompliant -> "AA"
            else -> "FAIL"
        }

    val canvasColor: Color get() = Color(HexColor.parseArgb(canvasHex, HexColor.COBALT_ARGB))
    val panelColor: Color get() = Color(HexColor.parseArgb(panelHex, HexColor.COBALT_ARGB))
    val panelAltColor: Color get() = Color(HexColor.parseArgb(panelAltHex, HexColor.COBALT_ARGB))
    val hairlineColor: Color get() = Color(HexColor.parseArgb(hairlineHex, HexColor.COBALT_ARGB))
    val textPrimaryColor: Color get() = Color(HexColor.parseArgb(textPrimaryHex, HexColor.COBALT_ARGB))
    val textSecondaryColor: Color get() = Color(HexColor.parseArgb(textSecondaryHex, HexColor.COBALT_ARGB))
    val accentColor: Color get() = Color(HexColor.parseArgb(accentHex, HexColor.COBALT_ARGB))
    val accentInkColor: Color get() = Color(HexColor.parseArgb(accentInkHex, HexColor.COBALT_ARGB))
    val onAccentColor: Color get() = Color(HexColor.parseArgb(onAccentHex, HexColor.COBALT_ARGB))
    val focusRingColor: Color get() = Color(HexColor.parseArgb(focusRingHex, HexColor.COBALT_ARGB))
}

// MARK: - 4. Canonical 16 PalettePreset Tokens (10 Core + 6 Fresh v0.9.17)

/** Canonical 16 WCAG-verified color-harmony presets (10 core studio palettes + 6 fresh v0.9.17 styles). */
enum class PalettePreset(
    val wireId: String,
    val displayName: String,
    val tagline: String,
    val defaultThemeMode: FreshThemeMode,
    val requiresAaa: Boolean,
    val isFreshPalette: Boolean,
    val recommendedMaterial: SurfaceMaterial
) {
    // Existing 10 canonical studio palettes
    MIDNIGHT_EMERALD(
        "midnight_emerald", "Midnight Emerald", "Obsidian slate & mineral emerald",
        FreshThemeMode.DARK, false, false, SurfaceMaterial.MATTE_FLAT
    ),
    WARM_PAPER(
        "warm_paper", "Warm Paper", "Archival ivory & espresso ink",
        FreshThemeMode.LIGHT, false, false, SurfaceMaterial.PAPER_GRAIN
    ),
    TACTILE_PLAY(
        "tactile_play", "Tactile Play", "Studio cobalt & soft indigo",
        FreshThemeMode.LIGHT, false, false, SurfaceMaterial.TACTILE_HARDWARE
    ),
    SWISS_FINANCE(
        "swiss_finance", "Swiss Finance", "Ledger slate & precision teal",
        FreshThemeMode.LIGHT, false, false, SurfaceMaterial.HAIRLINE_GRID
    ),
    CALM_TIMELINE(
        "calm_timeline", "Calm Timeline", "Low-glare lavender focus",
        FreshThemeMode.LIGHT, false, false, SurfaceMaterial.FROSTED_GLASS
    ),
    BRUTALIST_INK(
        "brutalist_ink", "Brutalist Ink", "Concrete ink & signal vermilion",
        FreshThemeMode.LIGHT, false, false, SurfaceMaterial.HAIRLINE_GRID
    ),
    OLED_FOCUS(
        "oled_focus", "OLED Focus", "True black OLED & glacier cyan",
        FreshThemeMode.DARK, false, false, SurfaceMaterial.MATTE_FLAT
    ),
    SOLAR_AMBER(
        "solar_amber", "Solar Amber", "Warm umber & solar ochre",
        FreshThemeMode.DARK, false, false, SurfaceMaterial.TACTILE_HARDWARE
    ),
    HIGH_LEGIBILITY(
        "high_legibility", "High Legibility", "WCAG AAA >= 7:1 maximum clarity",
        FreshThemeMode.LIGHT, true, false, SurfaceMaterial.EINK_FLAT
    ),
    MATERIAL_YOU_SEED(
        "material_you_seed", "Material You Seed", "Adaptive coastal tonal seed",
        FreshThemeMode.LIGHT, false, false, SurfaceMaterial.FROSTED_GLASS
    ),

    // 6 fresh v0.9.17 palettes
    NORDIC_FROST(
        "nordic_frost", "Nordic Frost", "Scandinavian ice & fjord blue",
        FreshThemeMode.LIGHT, false, true, SurfaceMaterial.FROSTED_GLASS
    ),
    MATCHA_STUDIO(
        "matcha_studio", "Matcha Studio", "Ceremonial matcha & rice paper",
        FreshThemeMode.LIGHT, false, true, SurfaceMaterial.PAPER_GRAIN
    ),
    TERRACOTTA_CLAY(
        "terracotta_clay", "Terracotta Clay", "Sun-baked clay & burnt sienna",
        FreshThemeMode.LIGHT, false, true, SurfaceMaterial.PAPER_GRAIN
    ),
    DIETER_INDUSTRIAL(
        "dieter_industrial", "Dieter Industrial", "Anodized aluminum & signal orange",
        FreshThemeMode.LIGHT, false, true, SurfaceMaterial.TACTILE_HARDWARE
    ),
    CYBER_ACID(
        "cyber_acid", "Cyber Acid", "Carbon midnight & electric lime",
        FreshThemeMode.DARK, false, true, SurfaceMaterial.HAIRLINE_GRID
    ),
    EINK_MONOCHROME(
        "eink_monochrome", "E-Ink Monochrome", "Pure achromatic AAA e-paper",
        FreshThemeMode.LIGHT, true, true, SurfaceMaterial.EINK_FLAT
    );

    val defaultTokens: FreshPaletteTokenSet
        get() = tokens(defaultThemeMode)

    fun prefersDarkStatusBarIcons(themeMode: FreshThemeMode): Boolean =
        tokens(themeMode).prefersDarkStatusBarIcons

    fun tokens(themeMode: FreshThemeMode): FreshPaletteTokenSet = when (this) {
        MIDNIGHT_EMERALD -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#080D10", "#101920", "#16232C", "#243642",
                "#F0FDF4", "#A7C4B8", "#10B981", "#34D399", "#042117", "#34D399"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F2FBF7", "#FFFFFF", "#E4F4ED", "#C2E0D4",
                "#0B241B", "#355447", "#047857", "#065F46", "#FFFFFF", "#047857"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#05090B", "#0C1419", "#111D24", "#1F303B",
                "#DCFCE7", "#9AB9AC", "#34D399", "#6EE7B7", "#031A12", "#6EE7B7"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#6EE7B7",
                "#FFFFFF", "#E2F8EE", "#6EE7B7", "#6EE7B7", "#000000", "#6EE7B7"
            )
        }

        WARM_PAPER -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#14110E", "#1E1914", "#28211B", "#42362B",
                "#FAF4EC", "#D2C1AE", "#F59E0B", "#FBBF24", "#1C1204", "#FBBF24"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#FAF7F2", "#FFFFFF", "#F3ECE1", "#DFD5C5",
                "#1C1917", "#57534E", "#B45309", "#92400E", "#FFFFFF", "#B45309"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0C0A08", "#15110E", "#1E1813", "#362C22",
                "#F5EBE0", "#C5B29E", "#FBBF24", "#FCD34D", "#1A1003", "#FCD34D"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#FDE68A",
                "#FFFFFF", "#F5EDE4", "#FDE68A", "#FDE68A", "#000000", "#FDE68A"
            )
        }

        TACTILE_PLAY -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0B0D17", "#131626", "#1B2036", "#2E3659",
                "#EEF2FF", "#A8B3D8", "#818CF8", "#A5B4FC", "#0F1233", "#A5B4FC"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F6F7FB", "#FFFFFF", "#EEF1FA", "#D8DFF0",
                "#0F172A", "#475569", "#4F46E5", "#3730A3", "#FFFFFF", "#4F46E5"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#070912", "#0E1120", "#151A2E", "#272F4F",
                "#E0E7FF", "#9DA8CE", "#A5B4FC", "#C7D2FE", "#0D102E", "#C7D2FE"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#C7D2FE",
                "#FFFFFF", "#E4E8FA", "#C7D2FE", "#C7D2FE", "#000000", "#C7D2FE"
            )
        }

        SWISS_FINANCE -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#090E11", "#111A1F", "#18242B", "#293B45",
                "#F0FDFA", "#A0BCC0", "#2DD4BF", "#5EEAD4", "#042320", "#5EEAD4"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F4F5F7", "#FFFFFF", "#E9ECEF", "#CFD6DF",
                "#111827", "#4B5563", "#0F766E", "#115E59", "#FFFFFF", "#0F766E"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#060A0D", "#0D1419", "#131D24", "#23333D",
                "#E6FFFA", "#97B4B8", "#5EEAD4", "#99F6E4", "#031D1A", "#99F6E4"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#99F6E4",
                "#FFFFFF", "#E2F2F1", "#99F6E4", "#99F6E4", "#000000", "#99F6E4"
            )
        }

        CALM_TIMELINE -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0E0B18", "#171226", "#201936", "#352A54",
                "#F5F3FF", "#B9B0D8", "#A78BFA", "#C4B5FD", "#1A0E38", "#C4B5FD"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F5F3FF", "#FFFFFF", "#EDE9FE", "#DDD6FE",
                "#1E1B4B", "#4C467A", "#6D28D9", "#5B21B6", "#FFFFFF", "#6D28D9"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#090710", "#110D1D", "#181329", "#2C2347",
                "#EDE9FE", "#ADA3CE", "#C4B5FD", "#DDD6FE", "#160B30", "#DDD6FE"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#DDD6FE",
                "#FFFFFF", "#ECE8FA", "#DDD6FE", "#DDD6FE", "#000000", "#DDD6FE"
            )
        }

        BRUTALIST_INK -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0A0A0B", "#141416", "#1D1D20", "#D4D4D8",
                "#FAFAFA", "#B4B4BC", "#F4F4F5", "#F4F4F5", "#09090B", "#F87171"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F5F5F4", "#FFFFFF", "#E7E5E4", "#27272A",
                "#09090B", "#3F3F46", "#18181B", "#18181B", "#FFFFFF", "#B91C1C"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#060607", "#101012", "#18181B", "#A1A1AA",
                "#F4F4F5", "#A8A8B2", "#E4E4E7", "#E4E4E7", "#09090B", "#FCA5A5"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#FFFFFF",
                "#FFFFFF", "#E4E4E7", "#FFFFFF", "#FFFFFF", "#000000", "#FCA5A5"
            )
        }

        OLED_FOCUS -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0D1117", "#161B22", "#2A3441",
                "#F8FAFC", "#94A3B8", "#38BDF8", "#7DD3FC", "#082F49", "#38BDF8"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F4F9FD", "#FFFFFF", "#E6F1FA", "#C4DCEF",
                "#082032", "#3A556A", "#0369A1", "#075985", "#FFFFFF", "#0369A1"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#080C10", "#10161D", "#222C38",
                "#E2E8F0", "#94A3B8", "#7DD3FC", "#BAE6FD", "#062338", "#7DD3FC"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#BAE6FD",
                "#FFFFFF", "#E2EEF8", "#BAE6FD", "#BAE6FD", "#000000", "#BAE6FD"
            )
        }

        SOLAR_AMBER -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#120E0A", "#1D1710", "#2A2117", "#453726",
                "#FEF3C7", "#D6C2A5", "#F59E0B", "#FBBF24", "#1F1304", "#FBBF24"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#FCF8F0", "#FFFFFF", "#F5ECDA", "#E2D1B3",
                "#23170A", "#5B4631", "#A14B07", "#853D06", "#FFFFFF", "#A14B07"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0A0805", "#14100B", "#1E1810", "#382C1E",
                "#FEF3C7", "#CBB69A", "#FBBF24", "#FCD34D", "#1A1003", "#FCD34D"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#FDE047",
                "#FFFFFF", "#F6EBD4", "#FDE047", "#FDE047", "#000000", "#FDE047"
            )
        }

        HIGH_LEGIBILITY -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0B0E14", "#121720", "#93C5FD",
                "#FFFFFF", "#DCE6F2", "#93C5FD", "#BFDBFE", "#000000", "#BFDBFE"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#FFFFFF", "#F8FAFC", "#E2E8F0", "#0F172A",
                "#000000", "#1E293B", "#1E3A8A", "#1E3A8A", "#FFFFFF", "#1E3A8A"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#080B10", "#10141C", "#BFDBFE",
                "#FFFFFF", "#D8E2EE", "#BFDBFE", "#DBEAFE", "#000000", "#DBEAFE"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#93C5FD",
                "#FFFFFF", "#E2E8F0", "#93C5FD", "#BFDBFE", "#000000", "#BFDBFE"
            )
        }

        MATERIAL_YOU_SEED -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#081113", "#101D20", "#17282C", "#284147",
                "#ECFEFF", "#A2C2C7", "#22D3EE", "#67E8F9", "#052229", "#67E8F9"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F3F7F6", "#FFFFFF", "#E6F0EE", "#C7DDD8",
                "#0F1F1D", "#3F5451", "#0E7490", "#155E75", "#FFFFFF", "#0E7490"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#050C0E", "#0C1619", "#122024", "#22373D",
                "#E0F9FB", "#98B8BD", "#67E8F9", "#A5F3FC", "#041C22", "#A5F3FC"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#A5F3FC",
                "#FFFFFF", "#E0F2F4", "#A5F3FC", "#A5F3FC", "#000000", "#A5F3FC"
            )
        }

        NORDIC_FROST -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0B1219", "#121C26", "#192735", "#2B3F54",
                "#F0F6FC", "#A6BDD4", "#60A5FA", "#93C5FD", "#0A1D36", "#93C5FD"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F2F6FA", "#FFFFFF", "#E5EEF6", "#C7D8E8",
                "#0D1B2A", "#3D546C", "#1D5B9E", "#16467C", "#FFFFFF", "#1D5B9E"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#070C12", "#0E1620", "#14202D", "#243548",
                "#E6F0FA", "#9BB3CC", "#7DD3FC", "#BAE6FD", "#071E30", "#BAE6FD"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#BAE6FD",
                "#FFFFFF", "#E3EEF8", "#BAE6FD", "#BAE6FD", "#000000", "#BAE6FD"
            )
        }

        MATCHA_STUDIO -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0D130B", "#141D12", "#1C2819", "#31422C",
                "#F4FCEB", "#B3C7A6", "#84CC16", "#A3E635", "#132104", "#A3E635"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F5F7F0", "#FFFFFF", "#E9EFE0", "#CBD6BA",
                "#192414", "#44543B", "#3F6212", "#365314", "#FFFFFF", "#3F6212"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#080C07", "#10170E", "#172114", "#293825",
                "#ECF7DF", "#A6BA99", "#A3E635", "#BEF264", "#101D03", "#BEF264"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#D9F99D",
                "#FFFFFF", "#E8F2DF", "#D9F99D", "#D9F99D", "#000000", "#D9F99D"
            )
        }

        TERRACOTTA_CLAY -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#150E0B", "#201612", "#2B1E18", "#473329",
                "#FDF4EE", "#D4B6A4", "#FB923C", "#FDBA74", "#261004", "#FDBA74"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#FBF5F0", "#FFFFFF", "#F3E7DD", "#DEC9B8",
                "#26160E", "#5E4335", "#B4431D", "#9A3412", "#FFFFFF", "#B4431D"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0D0806", "#17100D", "#211712", "#3B2921",
                "#F8ECE4", "#C8AA98", "#FDBA74", "#FED7AA", "#210E03", "#FED7AA"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#FED7AA",
                "#FFFFFF", "#F5E9E0", "#FED7AA", "#FED7AA", "#000000", "#FED7AA"
            )
        }

        DIETER_INDUSTRIAL -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#111312", "#1A1D1B", "#232725", "#3C423F",
                "#F4F5F4", "#B3B9B5", "#F97316", "#FB923C", "#1F0D02", "#FB923C"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#ECEEEB", "#F9FAF8", "#E0E3DF", "#BFC4BE",
                "#141615", "#454A46", "#B8380A", "#9A2D07", "#FFFFFF", "#B8380A"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0A0B0B", "#131514", "#1B1E1D", "#333836",
                "#EAECEB", "#A7ADA9", "#FB923C", "#FDBA74", "#1C0B02", "#FDBA74"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#FDBA74",
                "#FFFFFF", "#E6EAE8", "#FDBA74", "#FDBA74", "#000000", "#FDBA74"
            )
        }

        CYBER_ACID -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#07090B", "#101418", "#171D23", "#27323C",
                "#F4F8EC", "#A8B89F", "#A3E635", "#BEF264", "#0A1402", "#BEF264"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#F5F8EE", "#FFFFFF", "#E8F0DA", "#C2D4A6",
                "#121A0A", "#3B4D2B", "#3F6212", "#324E0E", "#FFFFFF", "#3F6212"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#050708", "#0C1013", "#12181D", "#222C34",
                "#ECF4E2", "#9EAE95", "#BEF264", "#D9F99D", "#081202", "#D9F99D"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#ECFCCB",
                "#FFFFFF", "#E8F2DC", "#ECFCCB", "#ECFCCB", "#000000", "#ECFCCB"
            )
        }

        EINK_MONOCHROME -> when (themeMode) {
            FreshThemeMode.DARK -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#0A0A0A", "#141414", "#1E1E1E", "#E5E5E5",
                "#FFFFFF", "#D4D4D4", "#F5F5F5", "#FFFFFF", "#000000", "#FFFFFF"
            )
            FreshThemeMode.LIGHT -> FreshPaletteTokenSet(
                this, themeMode, false,
                "#FAFAFA", "#FFFFFF", "#ECECEC", "#1A1A1A",
                "#000000", "#262626", "#111111", "#000000", "#FFFFFF", "#000000"
            )
            FreshThemeMode.NIGHT_RECOVERY -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#050505", "#0F0F0F", "#171717", "#D4D4D4",
                "#F2F2F2", "#CCCCCC", "#E5E5E5", "#F2F2F2", "#000000", "#F2F2F2"
            )
            FreshThemeMode.HC_A11Y -> FreshPaletteTokenSet(
                this, themeMode, true,
                "#000000", "#0A0A0A", "#121212", "#FFFFFF",
                "#FFFFFF", "#E5E5E5", "#FFFFFF", "#FFFFFF", "#000000", "#FFFFFF"
            )
        }
    }

    companion object {
        val corePresets: List<PalettePreset> = entries.filter { !it.isFreshPalette }
        val freshPresets: List<PalettePreset> = entries.filter { it.isFreshPalette }

        fun parse(raw: String): PalettePreset? {
            val normalized = raw.trim().lowercase(Locale.US).replace('-', '_')
            entries.firstOrNull { it.wireId == normalized }?.let { return it }
            return when (normalized) {
                "emerald", "midnight" -> MIDNIGHT_EMERALD
                "paper", "ivory" -> WARM_PAPER
                "tactile", "play" -> TACTILE_PLAY
                "swiss", "finance" -> SWISS_FINANCE
                "calm", "timeline" -> CALM_TIMELINE
                "brutalist", "ink" -> BRUTALIST_INK
                "oled", "oled_black" -> OLED_FOCUS
                "solar", "amber" -> SOLAR_AMBER
                "hc_a11y", "high_contrast", "aaa" -> HIGH_LEGIBILITY
                "material_you", "dynamic" -> MATERIAL_YOU_SEED
                "nordic", "frost" -> NORDIC_FROST
                "matcha" -> MATCHA_STUDIO
                "terracotta", "clay" -> TERRACOTTA_CLAY
                "dieter", "industrial", "rams" -> DIETER_INDUSTRIAL
                "cyber", "acid" -> CYBER_ACID
                "eink", "e_ink", "monochrome" -> EINK_MONOCHROME
                else -> null
            }
        }
    }
}

// MARK: - 5. Selection & Deterministic SHA-256 Parity Kit (`FreshStylesMaterialKit`)

/** Immutable live selection combining one of the 16 [PalettePreset]s, 6 [SurfaceMaterial]s, and 4 [FreshThemeMode]s. */
@Immutable
data class FreshStyleSelection(
    val palette: PalettePreset = PalettePreset.NORDIC_FROST,
    val surfaceMaterial: SurfaceMaterial = palette.recommendedMaterial,
    val themeMode: FreshThemeMode = palette.defaultThemeMode
) {
    val tokens: FreshPaletteTokenSet
        get() = palette.tokens(themeMode)

    val prefersDarkStatusBarIcons: Boolean
        get() = surfaceMaterial.prefersDarkStatusBarIcons(tokens)

    val statusBarPolarityLabel: String
        get() = if (prefersDarkStatusBarIcons) {
            "Dark Status Icons · Light Bar"
        } else {
            "Light Status Icons · Dark Bar"
        }

    val wireSignature: String
        get() = "pal=${palette.wireId} mat=${surfaceMaterial.wireId} theme=${themeMode.wireId}"
}

/** Pure RGB tuple in `[0.0, 1.0]` used for platform-independent WCAG 2.1 algebra. */
@Immutable
data class NormalizedRgb(val r: Double, val g: Double, val b: Double)

/** Deterministic Fresh-Styles SurfaceMaterial & 16-Palette kit with bit-exact iOS/Android SHA-256 parity. */
object FreshStylesMaterialKit {
    const val CATALOG_SCHEMA_VERSION: String = "selfware.fresh_styles.catalog.v1"

    val allPalettes: List<PalettePreset> = PalettePreset.entries
    val freshPalettes: List<PalettePreset> = PalettePreset.freshPresets
    val corePalettes: List<PalettePreset> = PalettePreset.corePresets
    val allMaterials: List<SurfaceMaterial> = SurfaceMaterial.entries
    val allThemeModes: List<FreshThemeMode> = FreshThemeMode.entries

    fun parseHexRgb(hex: String): NormalizedRgb? {
        val cleaned = hex.trim().removePrefix("#")
        if (cleaned.length != 6) return null
        val rgb = cleaned.toLongOrNull(16) ?: return null
        return NormalizedRgb(
            r = ((rgb shr 16) and 0xFFL).toDouble() / 255.0,
            g = ((rgb shr 8) and 0xFFL).toDouble() / 255.0,
            b = (rgb and 0xFFL).toDouble() / 255.0
        )
    }

    fun wcagRelativeLuminance(r: Double, g: Double, b: Double): Double {
        fun linearize(channel: Double): Double {
            val clamped = channel.coerceIn(0.0, 1.0)
            return if (clamped <= 0.03928) clamped / 12.92 else ((clamped + 0.055) / 1.055).pow(2.4)
        }
        return 0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b)
    }

    fun wcagRelativeLuminance(hex: String): Double {
        val rgb = parseHexRgb(hex) ?: return 0.0
        return wcagRelativeLuminance(rgb.r, rgb.g, rgb.b)
    }

    fun wcagContrastRatio(foregroundHex: String, backgroundHex: String): Double {
        val l1 = wcagRelativeLuminance(foregroundHex)
        val l2 = wcagRelativeLuminance(backgroundHex)
        val hi = max(l1, l2)
        val lo = min(l1, l2)
        return (hi + 0.05) / (lo + 0.05)
    }

    fun compositedSurfaceLuminance(
        panelHex: String,
        canvasHex: String,
        panelAlpha: Double
    ): Double {
        val fg = parseHexRgb(panelHex) ?: return 0.0
        val bg = parseHexRgb(canvasHex) ?: return 0.0
        val a = panelAlpha.coerceIn(0.0, 1.0)
        val inv = 1.0 - a
        return wcagRelativeLuminance(
            r = fg.r * a + bg.r * inv,
            g = fg.g * a + bg.g * inv,
            b = fg.b * a + bg.b * inv
        )
    }

    fun wcagContrastRatioOverCompositedSurface(
        foregroundHex: String,
        panelHex: String,
        canvasHex: String,
        panelAlpha: Double
    ): Double {
        val fgLum = wcagRelativeLuminance(foregroundHex)
        val bgLum = compositedSurfaceLuminance(panelHex, canvasHex, panelAlpha)
        val hi = max(fgLum, bgLum)
        val lo = min(fgLum, bgLum)
        return (hi + 0.05) / (lo + 0.05)
    }

    fun prefersDarkStatusBarIcons(
        palette: PalettePreset,
        themeMode: FreshThemeMode,
        material: SurfaceMaterial
    ): Boolean = material.prefersDarkStatusBarIcons(palette.tokens(themeMode))

    /**
     * Canonical locale-independent UTF-8 payload serializing all 16 palettes × 4 themes and all 6 materials.
     * Bit-for-bit identical to iOS `FreshStylesMaterialKit.canonicalCatalogPayload`.
     */
    val canonicalCatalogPayload: String by lazy {
        val lines = ArrayList<String>(90)
        lines.add(CATALOG_SCHEMA_VERSION)
        lines.add("palettes=${allPalettes.size}|materials=${allMaterials.size}|themes=${allThemeModes.size}")
        for (palette in allPalettes) {
            val reqAaa = if (palette.requiresAaa) 1 else 0
            val isFresh = if (palette.isFreshPalette) 1 else 0
            lines.add(
                "P|${palette.wireId}|${palette.displayName}|${palette.defaultThemeMode.wireId}|$reqAaa|$isFresh|${palette.recommendedMaterial.wireId}"
            )
            for (theme in allThemeModes) {
                val t = palette.tokens(theme)
                val darkFlag = if (t.isDarkSurface) 1 else 0
                lines.add(
                    "T|${palette.wireId}|${theme.wireId}|$darkFlag|${t.canvasHex}|${t.panelHex}|${t.panelAltHex}|${t.hairlineHex}|${t.textPrimaryHex}|${t.textSecondaryHex}|${t.accentHex}|${t.accentInkHex}|${t.onAccentHex}|${t.focusRingHex}"
                )
            }
        }
        for (material in allMaterials) {
            val blur = if (material.usesPlatformBlur) 1 else 0
            val grid = if (material.usesTechnicalGrid) 1 else 0
            val paper = if (material.usesPaperTint) 1 else 0
            val reducedMotion = if (material.prefersReducedMotion) 1 else 0
            val darkIcons = if (material.defaultPrefersDarkStatusBarIcons) 1 else 0
            lines.add(
                "M|${material.wireId}|${material.displayName}|${material.borderWidthTenths}|${material.elevationTenths}|${material.cornerRadiusTenths}|${material.backdropOpacityPct}|${material.shadowOpacityPct}|${material.bevelOpacityPct}|${material.grainOpacityPct}|$blur|$grid|$paper|$reducedMotion|$darkIcons"
            )
        }
        lines.joinToString("\n")
    }

    /** Deterministic 64-char lowercase SHA-256 catalog fingerprint matching iOS Swift bit-for-bit. */
    val catalogSha256Hex: String by lazy {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(canonicalCatalogPayload.toByteArray(Charsets.UTF_8))
        digest.joinToString("") { byte -> String.format(Locale.US, "%02x", byte.toInt() and 0xFF) }
    }

    val catalogSha256Short: String
        get() = catalogSha256Hex.take(12)
}

// MARK: - 6. Pure-Value Deck State Machine (1-Tap Apply + Lossless Undo)

@Immutable
data class FreshStyleDeckState(
    val selection: FreshStyleSelection = FreshStyleSelection(
        palette = PalettePreset.NORDIC_FROST,
        surfaceMaterial = SurfaceMaterial.FROSTED_GLASS,
        themeMode = FreshThemeMode.LIGHT
    ),
    val appliedSelection: FreshStyleSelection = selection,
    val history: List<FreshStyleSelection> = emptyList()
) {
    val isApplied: Boolean get() = selection == appliedSelection
    val canUndo: Boolean get() = history.isNotEmpty()

    fun selectPalette(palette: PalettePreset, adoptDefaultTheme: Boolean = false): FreshStyleDeckState {
        val nextTheme = if (adoptDefaultTheme) palette.defaultThemeMode else selection.themeMode
        val next = selection.copy(palette = palette, themeMode = nextTheme)
        if (next == selection) return this
        return copy(selection = next, history = (history + selection).takeLast(32))
    }

    fun selectMaterial(material: SurfaceMaterial): FreshStyleDeckState {
        val next = selection.copy(surfaceMaterial = material)
        if (next == selection) return this
        return copy(selection = next, history = (history + selection).takeLast(32))
    }

    fun selectThemeMode(themeMode: FreshThemeMode): FreshStyleDeckState {
        val next = selection.copy(themeMode = themeMode)
        if (next == selection) return this
        return copy(selection = next, history = (history + selection).takeLast(32))
    }

    fun matchRecommendedPair(): FreshStyleDeckState {
        val next = FreshStyleSelection(
            palette = selection.palette,
            surfaceMaterial = selection.palette.recommendedMaterial,
            themeMode = selection.palette.defaultThemeMode
        )
        if (next == selection) return this
        return copy(selection = next, history = (history + selection).takeLast(32))
    }

    fun applyCurrentSelection(): FreshStyleDeckState = copy(appliedSelection = selection)

    fun undo(): FreshStyleDeckState {
        if (history.isEmpty()) return this
        return copy(selection = history.last(), history = history.dropLast(1))
    }
}

// MARK: - 7. FreshStyleSurfaceCard (All 6 Material Backdrop Treatments)

/**
 * Jetpack Compose Material 3 surface container rendering all 6 [SurfaceMaterial] treatments
 * (`matte_flat`, `frosted_glass`, `hairline_grid`, `tactile_hardware`, `paper_grain`, `eink_flat`)
 * with WCAG-verified hairline borders and focus rings.
 */
@Composable
fun FreshStyleSurfaceCard(
    tokens: FreshPaletteTokenSet,
    material: SurfaceMaterial,
    modifier: Modifier = Modifier,
    isSelected: Boolean = false,
    contentPadding: Dp = 14.dp,
    content: @Composable BoxScope.() -> Unit
) {
    val shape = RoundedCornerShape(material.cornerRadiusDp)
    val strokeColor = if (isSelected) tokens.focusRingColor else tokens.hairlineColor
    val strokeWidth = if (isSelected) maxOf(2.dp, material.borderWidthDp + 0.5.dp) else material.borderWidthDp

    val shadowModifier = if (material.elevationDp > 0.dp && material.shadowOpacityPct > 0) {
        Modifier.shadow(
            elevation = material.elevationDp,
            shape = shape,
            clip = false
        )
    } else {
        Modifier
    }

    val baseFill = if (material.usesPlatformBlur) {
        tokens.panelColor.copy(alpha = material.backdropOpacity.toFloat())
    } else {
        tokens.panelColor
    }

    Box(
        modifier = modifier
            .then(shadowModifier)
            .clip(shape)
            .background(baseFill, shape)
            .then(
                if (material.usesPlatformBlur) {
                    Modifier.background(
                        Brush.verticalGradient(
                            colors = listOf(
                                Color.White.copy(alpha = if (tokens.isDarkSurface) 0.08f else 0.34f),
                                Color.Transparent,
                                tokens.panelAltColor.copy(alpha = 0.22f)
                            )
                        ),
                        shape
                    )
                } else {
                    Modifier
                }
            )
            .then(
                if (material.usesPaperTint) {
                    Modifier.background(
                        Color(0xFFF5EBE0).copy(alpha = if (tokens.isDarkSurface) 0.04f else 0.14f),
                        shape
                    )
                } else {
                    Modifier
                }
            )
            .border(BorderStroke(strokeWidth, strokeColor), shape)
    ) {
        if (material.usesTechnicalGrid) {
            val gridColor = tokens.hairlineColor.copy(alpha = if (tokens.isDarkSurface) 0.28f else 0.26f)
            Canvas(modifier = Modifier.matchParentSize()) {
                val stepPx = 16.dp.toPx()
                var x = stepPx
                while (x < size.width) {
                    drawLine(gridColor, Offset(x, 0f), Offset(x, size.height), strokeWidth = 1f)
                    x += stepPx
                }
                var y = stepPx
                while (y < size.height) {
                    drawLine(gridColor, Offset(0f, y), Offset(size.width, y), strokeWidth = 1f)
                    y += stepPx
                }
            }
        }

        if (material.usesPaperTint && material.grainOpacityPct > 0) {
            val dotColor = (if (tokens.isDarkSurface) Color.White else Color.Black)
                .copy(alpha = material.grainOpacity.toFloat())
            Canvas(modifier = Modifier.matchParentSize()) {
                val stridePx = 14.dp.toPx()
                var row = 0
                var y = 4.dp.toPx()
                while (y < size.height) {
                    var col = 0
                    var x = if (row % 2 == 0) 4.dp.toPx() else 11.dp.toPx()
                    while (x < size.width) {
                        val jitterX = ((row * 7 + col * 13) % 5) - 2f
                        val jitterY = ((row * 11 + col * 5) % 5) - 2f
                        drawCircle(
                            color = dotColor,
                            radius = 1.1f,
                            center = Offset(x + jitterX, y + jitterY)
                        )
                        x += stridePx
                        col++
                    }
                    y += stridePx
                    row++
                }
            }
        }

        if (material.bevelOpacityPct > 0) {
            val topAlpha = (if (tokens.isDarkSurface) material.bevelOpacity * 0.65 else material.bevelOpacity).toFloat()
            val bottomAlpha = (if (tokens.isDarkSurface) material.bevelOpacity * 0.8 else material.bevelOpacity * 0.45).toFloat()
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .border(
                        BorderStroke(
                            1.dp,
                            Brush.verticalGradient(
                                listOf(
                                    Color.White.copy(alpha = topAlpha),
                                    Color.Transparent,
                                    Color.Black.copy(alpha = bottomAlpha)
                                )
                            )
                        ),
                        shape
                    )
            )
        }

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(contentPadding),
            content = content
        )
    }
}

// MARK: - 8. FreshStylePreviewDeck (16 Palettes × 6 Surface Materials Live 1-Tap Studio)

/**
 * Interactive Jetpack Compose Material 3 deck letting users preview and 1-tap apply all 16
 * [PalettePreset]s × 6 [SurfaceMaterial]s × 4 [FreshThemeMode]s with 48dp touch targets,
 * `fontScale=2.0` single-column reflow, RTL mirroring, and automatic [SyncSystemBarAppearance].
 */
@Composable
fun FreshStylePreviewDeck(
    modifier: Modifier = Modifier,
    initialSelection: FreshStyleSelection = FreshStyleSelection(
        palette = PalettePreset.NORDIC_FROST,
        surfaceMaterial = SurfaceMaterial.FROSTED_GLASS,
        themeMode = FreshThemeMode.LIGHT
    ),
    scrollable: Boolean = true,
    syncSystemBars: Boolean = true,
    onApply: ((FreshStyleSelection) -> Unit)? = null
) {
    var deckState by remember(initialSelection) { mutableStateOf(FreshStyleDeckState(initialSelection)) }
    val selection = deckState.selection
    val tokens = selection.tokens
    val material = selection.surfaceMaterial
    val fontScale = LocalDensity.current.fontScale
    val isLargeFontScale = fontScale >= 1.5f

    if (syncSystemBars) {
        SyncSystemBarAppearance(isDarkSurface = !selection.prefersDarkStatusBarIcons)
    }

    val scrollModifier = if (scrollable) {
        Modifier.verticalScroll(rememberScrollState())
    } else {
        Modifier
    }

    BoxWithConstraints(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.canvasColor)
            .then(scrollModifier)
            .padding(16.dp)
    ) {
        val useTwoColumnBento = maxWidth >= 700.dp && !isLargeFontScale

        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(16.dp)
        ) {
            FreshDeckHeader(tokens = tokens)

            if (useTwoColumnBento) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                    verticalAlignment = Alignment.Top
                ) {
                    Column(
                        modifier = Modifier.weight(0.44f),
                        verticalArrangement = Arrangement.spacedBy(16.dp)
                    ) {
                        FreshLivePreviewCard(
                            deckState = deckState,
                            isLargeFontScale = false,
                            onApplyClick = {
                                val updated = deckState.applyCurrentSelection()
                                deckState = updated
                                onApply?.invoke(updated.appliedSelection)
                            },
                            onMatchPairClick = { deckState = deckState.matchRecommendedPair() }
                        )
                        FreshThemeModePicker(
                            tokens = tokens,
                            selectedMode = selection.themeMode,
                            isLargeFontScale = false,
                            onSelectMode = { deckState = deckState.selectThemeMode(it) }
                        )
                        FreshSurfaceMaterialPicker(
                            tokens = tokens,
                            selectedMaterial = material,
                            isLargeFontScale = false,
                            onSelectMaterial = { deckState = deckState.selectMaterial(it) }
                        )
                    }

                    Column(
                        modifier = Modifier.weight(0.56f),
                        verticalArrangement = Arrangement.spacedBy(14.dp)
                    ) {
                        FreshPaletteCatalogSection(
                            activeTokens = tokens,
                            selectedPalette = selection.palette,
                            activeThemeMode = selection.themeMode,
                            isLargeFontScale = false,
                            onSelectPalette = { deckState = deckState.selectPalette(it) }
                        )
                    }
                }
            } else {
                FreshLivePreviewCard(
                    deckState = deckState,
                    isLargeFontScale = isLargeFontScale,
                    onApplyClick = {
                        val updated = deckState.applyCurrentSelection()
                        deckState = updated
                        onApply?.invoke(updated.appliedSelection)
                    },
                    onMatchPairClick = { deckState = deckState.matchRecommendedPair() }
                )
                FreshThemeModePicker(
                    tokens = tokens,
                    selectedMode = selection.themeMode,
                    isLargeFontScale = isLargeFontScale,
                    onSelectMode = { deckState = deckState.selectThemeMode(it) }
                )
                FreshSurfaceMaterialPicker(
                    tokens = tokens,
                    selectedMaterial = material,
                    isLargeFontScale = isLargeFontScale,
                    onSelectMaterial = { deckState = deckState.selectMaterial(it) }
                )
                FreshPaletteCatalogSection(
                    activeTokens = tokens,
                    selectedPalette = selection.palette,
                    activeThemeMode = selection.themeMode,
                    isLargeFontScale = isLargeFontScale,
                    onSelectPalette = { deckState = deckState.selectPalette(it) }
                )
            }
        }
    }
}

@Composable
private fun FreshDeckHeader(tokens: FreshPaletteTokenSet) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Icon(
                imageVector = Icons.Default.Palette,
                contentDescription = null,
                tint = tokens.accentInkColor,
                modifier = Modifier.size(20.dp)
            )
            Text(
                text = "Fresh Styles & Surface Materials",
                color = tokens.textPrimaryColor,
                fontSize = 18.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.semantics { heading() }
            )
        }
        Text(
            text = ltrToken("16 WCAG Palettes · 6 Surface Materials · SHA-256 ${FreshStylesMaterialKit.catalogSha256Short}"),
            color = tokens.textSecondaryColor,
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            fontWeight = FontWeight.Medium
        )
    }
}

@Composable
private fun FreshLivePreviewCard(
    deckState: FreshStyleDeckState,
    isLargeFontScale: Boolean,
    onApplyClick: () -> Unit,
    onMatchPairClick: () -> Unit
) {
    val selection = deckState.selection
    val tokens = selection.tokens
    val material = selection.surfaceMaterial
    val ratioLabel = String.format(Locale.US, "CR %.1f:1 · %s", tokens.minimumTextContrastRatio(), tokens.wcagComplianceBadge)
    val ctaCorner = maxOf(6.dp, material.cornerRadiusDp - 2.dp)

    FreshStyleSurfaceCard(
        tokens = tokens,
        material = material,
        isSelected = true,
        contentPadding = 16.dp
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.Top
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = selection.palette.displayName,
                        color = tokens.textPrimaryColor,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.Bold
                    )
                    Text(
                        text = "${material.displayName} · ${selection.themeMode.displayName}",
                        color = tokens.accentInkColor,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = ltrToken(ratioLabel),
                    color = tokens.onAccentColor,
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .background(tokens.accentColor)
                        .padding(horizontal = 8.dp, vertical = 4.dp)
                )
            }

            Text(
                text = selection.palette.tagline,
                color = tokens.textSecondaryColor,
                fontSize = 13.sp
            )

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(maxOf(4.dp, material.cornerRadiusDp - 4.dp)))
                    .background(tokens.panelAltColor)
                    .padding(10.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Icon(
                        imageVector = if (selection.prefersDarkStatusBarIcons) Icons.Default.LightMode else Icons.Default.DarkMode,
                        contentDescription = null,
                        tint = tokens.accentInkColor,
                        modifier = Modifier.size(14.dp)
                    )
                    Text(
                        text = selection.statusBarPolarityLabel,
                        color = tokens.textPrimaryColor,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }
                Text(
                    text = ltrToken(
                        String.format(
                            Locale.US,
                            "%s · Border %.1fdp · Radius %ddp",
                            material.backdropTreatmentSummary,
                            material.borderWidthTenths / 10.0,
                            material.cornerRadiusTenths / 10
                        )
                    ),
                    color = tokens.textSecondaryColor,
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp
                )
            }

            val applyButton: @Composable (Modifier) -> Unit = { btnModifier ->
                Row(
                    modifier = btnModifier
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(ctaCorner))
                        .background(tokens.accentColor)
                        .clickable(role = Role.Button, onClick = onApplyClick)
                        .padding(horizontal = 12.dp, vertical = 10.dp)
                        .testTag("fresh_apply_cta")
                        .semantics {
                            role = Role.Button
                            contentDescription = "Apply ${selection.palette.displayName} with ${material.displayName}"
                        },
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Icon(
                        imageVector = if (deckState.isApplied) Icons.Default.CheckCircle else Icons.Default.AutoAwesome,
                        contentDescription = null,
                        tint = tokens.onAccentColor,
                        modifier = Modifier.size(16.dp)
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = if (deckState.isApplied) "Style Applied" else "Apply Live Style",
                        color = tokens.onAccentColor,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Bold
                    )
                }
            }

            val matchButton: @Composable (Modifier) -> Unit = { btnModifier ->
                Row(
                    modifier = btnModifier
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(ctaCorner))
                        .background(tokens.panelAltColor)
                        .border(BorderStroke(1.dp, tokens.hairlineColor), RoundedCornerShape(ctaCorner))
                        .clickable(role = Role.Button, onClick = onMatchPairClick)
                        .padding(horizontal = 12.dp, vertical = 10.dp)
                        .testTag("fresh_match_recommended_btn")
                        .semantics {
                            role = Role.Button
                            contentDescription = "Match recommended material for ${selection.palette.displayName}"
                        },
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Icon(
                        imageVector = Icons.Default.AutoFixHigh,
                        contentDescription = null,
                        tint = tokens.textPrimaryColor,
                        modifier = Modifier.size(16.dp)
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = "Match Pair",
                        color = tokens.textPrimaryColor,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }

            if (isLargeFontScale) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    applyButton(Modifier.fillMaxWidth())
                    matchButton(Modifier.fillMaxWidth())
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    applyButton(Modifier.weight(1f))
                    matchButton(Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun FreshThemeModePicker(
    tokens: FreshPaletteTokenSet,
    selectedMode: FreshThemeMode,
    isLargeFontScale: Boolean,
    onSelectMode: (FreshThemeMode) -> Unit
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = "Theme Polarity (4 Modes)",
            color = tokens.textPrimaryColor,
            fontSize = 13.sp,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.semantics { heading() }
        )
        val columns = if (isLargeFontScale) 1 else 4
        FreshUniformGrid(items = FreshThemeMode.entries, columns = columns, spacing = 8.dp) { mode, cellMod ->
            val isSelected = mode == selectedMode
            val shape = RoundedCornerShape(10.dp)
            Row(
                modifier = cellMod
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .clip(shape)
                    .background(if (isSelected) tokens.accentColor else tokens.panelColor)
                    .border(
                        BorderStroke(if (isSelected) 2.dp else 1.dp, if (isSelected) tokens.focusRingColor else tokens.hairlineColor),
                        shape
                    )
                    .clickable(role = Role.Button) { onSelectMode(mode) }
                    .padding(horizontal = 8.dp, vertical = 8.dp)
                    .testTag("fresh_theme_${mode.wireId}")
                    .semantics {
                        role = Role.Button
                        selected = isSelected
                        contentDescription = "Theme mode ${mode.displayName}"
                    },
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Icon(
                    imageVector = mode.icon,
                    contentDescription = null,
                    tint = if (isSelected) tokens.onAccentColor else tokens.textPrimaryColor,
                    modifier = Modifier.size(14.dp)
                )
                Spacer(modifier = Modifier.width(4.dp))
                Text(
                    text = mode.shortLabel,
                    color = if (isSelected) tokens.onAccentColor else tokens.textPrimaryColor,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold
                )
            }
        }
    }
}

@Composable
private fun FreshSurfaceMaterialPicker(
    tokens: FreshPaletteTokenSet,
    selectedMaterial: SurfaceMaterial,
    isLargeFontScale: Boolean,
    onSelectMaterial: (SurfaceMaterial) -> Unit
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = "Surface Material (6 Tactile Treatments)",
            color = tokens.textPrimaryColor,
            fontSize = 13.sp,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.semantics { heading() }
        )
        val columns = if (isLargeFontScale) 1 else 2
        FreshUniformGrid(items = SurfaceMaterial.entries, columns = columns, spacing = 10.dp) { item, cellMod ->
            val isSelected = item == selectedMaterial
            FreshStyleSurfaceCard(
                tokens = tokens,
                material = item,
                isSelected = isSelected,
                contentPadding = 10.dp,
                modifier = cellMod
                    .defaultMinSize(minWidth = 48.dp, minHeight = 56.dp)
                    .clickable(role = Role.Button) { onSelectMaterial(item) }
                    .testTag("fresh_material_${item.wireId}")
                    .semantics {
                        role = Role.Button
                        selected = isSelected
                        contentDescription = "Surface material ${item.displayName}: ${item.subtitle}"
                    }
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Icon(
                            imageVector = item.icon,
                            contentDescription = null,
                            tint = tokens.accentInkColor,
                            modifier = Modifier.size(14.dp)
                        )
                        Text(
                            text = item.displayName,
                            color = tokens.textPrimaryColor,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Bold
                        )
                    }
                    Text(
                        text = item.backdropTreatmentSummary,
                        color = tokens.textSecondaryColor,
                        fontSize = 11.sp
                    )
                }
            }
        }
    }
}

@Composable
private fun FreshPaletteCatalogSection(
    activeTokens: FreshPaletteTokenSet,
    selectedPalette: PalettePreset,
    activeThemeMode: FreshThemeMode,
    isLargeFontScale: Boolean,
    onSelectPalette: (PalettePreset) -> Unit
) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        FreshPaletteGroup(
            title = "Fresh v0.9.17 Palettes (6)",
            presets = PalettePreset.freshPresets,
            activeTokens = activeTokens,
            selectedPalette = selectedPalette,
            activeThemeMode = activeThemeMode,
            isLargeFontScale = isLargeFontScale,
            onSelectPalette = onSelectPalette
        )
        FreshPaletteGroup(
            title = "Core Studio Palettes (10)",
            presets = PalettePreset.corePresets,
            activeTokens = activeTokens,
            selectedPalette = selectedPalette,
            activeThemeMode = activeThemeMode,
            isLargeFontScale = isLargeFontScale,
            onSelectPalette = onSelectPalette
        )
    }
}

@Composable
private fun FreshPaletteGroup(
    title: String,
    presets: List<PalettePreset>,
    activeTokens: FreshPaletteTokenSet,
    selectedPalette: PalettePreset,
    activeThemeMode: FreshThemeMode,
    isLargeFontScale: Boolean,
    onSelectPalette: (PalettePreset) -> Unit
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = title,
            color = activeTokens.textPrimaryColor,
            fontSize = 13.sp,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.semantics { heading() }
        )
        val columns = if (isLargeFontScale) 1 else 2
        FreshUniformGrid(items = presets, columns = columns, spacing = 10.dp) { preset, cellMod ->
            val tileTokens = preset.tokens(activeThemeMode)
            val isSelected = preset == selectedPalette
            val shape = RoundedCornerShape(12.dp)
            Column(
                modifier = cellMod
                    .defaultMinSize(minWidth = 48.dp, minHeight = 60.dp)
                    .clip(shape)
                    .background(tileTokens.panelColor)
                    .border(
                        BorderStroke(
                            if (isSelected) 2.5.dp else 1.dp,
                            if (isSelected) activeTokens.focusRingColor else tileTokens.hairlineColor
                        ),
                        shape
                    )
                    .clickable(role = Role.Button) { onSelectPalette(preset) }
                    .padding(10.dp)
                    .testTag("fresh_palette_${preset.wireId}")
                    .semantics {
                        role = Role.Button
                        selected = isSelected
                        contentDescription = "Palette ${preset.displayName}, ${preset.tagline}"
                    },
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        Box(
                            modifier = Modifier
                                .size(12.dp)
                                .clip(CircleShape)
                                .background(tileTokens.canvasColor)
                                .border(1.dp, tileTokens.hairlineColor, CircleShape)
                        )
                        Box(
                            modifier = Modifier
                                .size(12.dp)
                                .clip(CircleShape)
                                .background(tileTokens.accentColor)
                        )
                        Box(
                            modifier = Modifier
                                .size(12.dp)
                                .clip(CircleShape)
                                .background(tileTokens.textPrimaryColor)
                        )
                    }
                    if (preset.requiresAaa) {
                        Text(
                            text = "AAA",
                            color = tileTokens.onAccentColor,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.Bold,
                            modifier = Modifier
                                .clip(RoundedCornerShape(4.dp))
                                .background(tileTokens.accentColor)
                                .padding(horizontal = 5.dp, vertical = 2.dp)
                        )
                    }
                }
                Text(
                    text = preset.displayName,
                    color = tileTokens.textPrimaryColor,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold
                )
                Text(
                    text = preset.tagline,
                    color = tileTokens.textSecondaryColor,
                    fontSize = 11.sp
                )
            }
        }
    }
}

@Composable
private fun <T> FreshUniformGrid(
    items: List<T>,
    columns: Int,
    spacing: Dp,
    itemContent: @Composable (T, Modifier) -> Unit
) {
    val cols = maxOf(1, columns)
    val rows = items.chunked(cols)
    Column(verticalArrangement = Arrangement.spacedBy(spacing)) {
        for (row in rows) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(spacing)
            ) {
                for (item in row) {
                    itemContent(item, Modifier.weight(1f))
                }
                repeat(cols - row.size) {
                    Spacer(modifier = Modifier.weight(1f))
                }
            }
        }
    }
}
