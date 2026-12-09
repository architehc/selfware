package design.selfware.substrate.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import design.selfware.substrate.R

/**
 * Renders the official Selfware fox wax-seal emblem (`selfware.design`) as a crisp circular mark.
 */
@Composable
fun SelfwareBrandMark(
    size: Dp = 28.dp,
    modifier: Modifier = Modifier
) {
    Image(
        painter = painterResource(id = R.drawable.selfware_logo),
        contentDescription = "Selfware fox wax seal logo",
        contentScale = ContentScale.Crop,
        modifier = modifier
            .size(size)
            .clip(CircleShape)
            .border(1.dp, Color(0xFFB88030).copy(alpha = 0.65f), CircleShape)
    )
}
