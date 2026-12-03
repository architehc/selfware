package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor

/** Safe `#RRGGBB` Compose Color parser falling back to Selfware Amber (`#E07A24`). */
fun parseHexColorOrAmber(hex: String?): Color = Color(HexColor.parseArgb(hex))

/** Workshop Obsidian + Amber Signal + Honest Status palette matching Selfware's design constitution. */
object SelfwareColors {
    val Canvas = Color(0xFF0A0C0E)
    val Panel = Color(0xFF101418)
    val PanelAlt = Color(0xFF151A1F)
    val Hairline = Color(0xFF212830)

    val TextPrimary = Color(0xFFF0F4F8)
    val TextSecondary = Color(0xFF9FB0C0)
    val TextMuted = Color(0xFF6E7F91)

    val PhiAmber = Color(0xFFE07A24)
    val PhiGold = Color(0xFFF59E0B)

    val StatusVerified = Color(0xFF3FB950)
    val StatusPartial = Color(0xFFD29922)
    val StatusBlocked = Color(0xFFF85149)
    val StatusInfo = Color(0xFF58A6FF)
}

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
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.SemiBold,
        fontSize = 11.sp,
        modifier = modifier
            .background(level.color.copy(alpha = 0.14f), RoundedCornerShape(6.dp))
            .border(BorderStroke(1.dp, level.color.copy(alpha = 0.45f)), RoundedCornerShape(6.dp))
            .padding(horizontal = 8.dp, vertical = 4.dp)
    )
}

private val SelfwareDarkScheme = darkColorScheme(
    primary = SelfwareColors.PhiAmber,
    onPrimary = Color.Black,
    secondary = SelfwareColors.PhiGold,
    background = SelfwareColors.Canvas,
    onBackground = SelfwareColors.TextPrimary,
    surface = SelfwareColors.Panel,
    onSurface = SelfwareColors.TextPrimary,
    surfaceVariant = SelfwareColors.PanelAlt,
    onSurfaceVariant = SelfwareColors.TextSecondary,
    outline = SelfwareColors.Hairline,
    error = SelfwareColors.StatusBlocked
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
        content = content
    )
}
