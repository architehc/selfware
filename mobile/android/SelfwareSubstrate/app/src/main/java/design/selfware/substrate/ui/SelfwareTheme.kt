package design.selfware.substrate.ui

import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

/** Safe `#RRGGBB` Compose Color parser falling back to Selfware Amber (`#E8832A`). */
fun parseHexColorOrAmber(hex: String?): Color = Color(HexColor.parseArgb(hex))

/**
 * Semantic OLED-friendly dark surface & WCAG AA (>= 4.5:1) color palette matching Selfware's design constitution.
 * Uses elevated obsidian grays (#0D1117 -> #161B22 -> #1C232D) rather than pure #000000 to preserve depth cues.
 */
object SelfwareColors {
    // Elevated dark surface ladder
    val Canvas = Color(0xFF0D1117)
    val Panel = Color(0xFF161B22)
    val PanelAlt = Color(0xFF1C232D)
    val Hairline = Color(0xFF2D3642)

    // High-contrast text ladder (all >= 4.5:1 WCAG AA on Canvas, Panel, and PanelAlt)
    val TextPrimary = Color(0xFFF0F6FC)
    val TextSecondary = Color(0xFFA6B5C6)
    val TextMuted = Color(0xFF8B98A8)

    // Brand accents
    val PhiAmber = Color(0xFFE8832A)
    val PhiGold = Color(0xFFF5B027)

    // Honest semantic tool & control-plane state tokens
    val StatusVerified = Color(0xFF3FB950) // Verified / Bloom
    val StatusPartial = Color(0xFFE5A93B)  // Needs Approval / Partial
    val StatusBlocked = Color(0xFFF85149)  // Guardrail Trip / Error
    val StatusInfo = Color(0xFF58A6FF)     // Running / Info

    // Control-plane semantic aliases
    val StateRunning = StatusInfo
    val StateApproval = StatusPartial
    val StateVerified = StatusVerified
    val StateGuardrail = StatusBlocked

    /** Computes WCAG 2.1 contrast ratio between two sRGB colors for automated accessibility tests. */
    fun contrastRatio(fg: Color, bg: Color): Double {
        fun linear(c: Float): Double {
            val d = c.toDouble()
            return if (d <= 0.03928) d / 12.92 else ((d + 0.055) / 1.055).pow(2.4)
        }
        fun luminance(color: Color): Double =
            0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)

        val l1 = max(luminance(fg), luminance(bg))
        val l2 = min(luminance(fg), luminance(bg))
        return (l1 + 0.05) / (l2 + 0.05)
    }
}

/** Ergonomic Material 3 spacing, 48x48dp touch targets, and 150–300ms motion bounds. */
object SelfwareMetrics {
    val MinTouchTarget = 48.dp
    val ScreenPadding = 16.dp
    val CardPadding = 16.dp
    val SectionSpacing = 16.dp
    val ElementSpacing = 10.dp
    val CardRadius = 14.dp
    val ChipRadius = 10.dp

    const val FastTransitionMs = 180
    const val StandardTransitionMs = 240

    const val MinBodySp = 16f
    const val MinMonoSp = 13f
}

/** Dual-font Material 3 typography: clean sans (>= 16sp body) + crisp monospace (>= 13sp, ligatures disabled). */
object SelfwareTypography {
    val MonoCode = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontSize = 13.sp,
        lineHeight = 18.sp,
        fontFeatureSettings = "liga 0, calt 0, tnum"
    )

    val MonoBadge = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.SemiBold,
        fontSize = 13.sp,
        lineHeight = 16.sp,
        fontFeatureSettings = "liga 0, calt 0, tnum"
    )

    val SectionLabel = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.SemiBold,
        fontSize = 13.sp,
        lineHeight = 16.sp,
        letterSpacing = 0.6.sp,
        fontFeatureSettings = "liga 0, calt 0"
    )

    val MonoMetric = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Bold,
        fontSize = 22.sp,
        lineHeight = 28.sp,
        fontFeatureSettings = "liga 0, calt 0, tnum"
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
            fontFeatureSettings = "liga 0, calt 0"
        )
    )
}

/** Immediate `< 100 ms` Android tactile feedback and attention-only milestone haptics. */
object SelfwareHaptics {
    fun tap(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
    }

    fun selection(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
    }

    fun milestoneVerified(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
    }

    fun milestoneApproval(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
    }

    fun milestoneGuardrail(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.REJECT)
    }
}

/** Guarantees Material 3 minimum `48x48 dp` touch target. */
fun Modifier.m3TouchTarget(): Modifier =
    defaultMinSize(minWidth = SelfwareMetrics.MinTouchTarget, minHeight = SelfwareMetrics.MinTouchTarget)

enum class HonestStatusLevel(val color: Color) {
    VERIFIED(SelfwareColors.StatusVerified),
    PARTIAL(SelfwareColors.StatusPartial),
    BLOCKED(SelfwareColors.StatusBlocked),
    INFO(SelfwareColors.StatusInfo)
}

@Composable
fun HonestStatusBadge(
    label: String,
    level: HonestStatusLevel,
    modifier: Modifier = Modifier
) {
    Text(
        text = label,
        color = level.color,
        style = SelfwareTypography.MonoBadge.copy(fontSize = 12.sp, lineHeight = 15.sp),
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier
            .background(level.color.copy(alpha = 0.14f), RoundedCornerShape(8.dp))
            .border(BorderStroke(1.dp, level.color.copy(alpha = 0.45f)), RoundedCornerShape(8.dp))
            .padding(horizontal = 8.dp, vertical = 4.dp)
    )
}

private val SelfwareDarkScheme = darkColorScheme(
    primary = SelfwareColors.PhiAmber,
    onPrimary = Color(0xFF0D1117),
    secondary = SelfwareColors.PhiGold,
    onSecondary = Color(0xFF0D1117),
    background = SelfwareColors.Canvas,
    onBackground = SelfwareColors.TextPrimary,
    surface = SelfwareColors.Panel,
    onSurface = SelfwareColors.TextPrimary,
    surfaceVariant = SelfwareColors.PanelAlt,
    onSurfaceVariant = SelfwareColors.TextSecondary,
    outline = SelfwareColors.Hairline,
    error = SelfwareColors.StatusBlocked,
    onError = Color(0xFF0D1117)
)

@Composable
fun SelfwareSubstrateTheme(
    accentHex: String? = null,
    content: @Composable () -> Unit
) {
    val accentColor = parseHexColorOrAmber(accentHex)
    val dynamicScheme = SelfwareDarkScheme.copy(
        primary = accentColor,
        secondary = accentColor.copy(alpha = 0.85f)
    )
    MaterialTheme(
        colorScheme = dynamicScheme,
        typography = SelfwareTypography.Material3Typography,
        content = content
    )
}
