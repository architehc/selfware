package design.selfware.substrate.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.AmbientCurveBackdropModel
import design.selfware.substrate.bridge.ClarificationOptionModel
import design.selfware.substrate.bridge.ClarificationPromptModel
import design.selfware.substrate.bridge.CurvePolarity

/**
 * Deterministic idle stall-guidance stages for the Hero launch screen:
 * - [ACTIVE]: fresh arrival or user already interacted / listening / morphing.
 * - [GUIDE_PRIMARY_CTA]: user paused >= 4.5s -> gentle concentric halo + animated cue pointing
 *   at the shining primary Speak CTA button.
 * - [GUIDE_FLOATING_ORB]: user paused >= 9.0s -> keeps primary CTA inviting while adding a subtle
 *   secondary cue pointing toward the Floating Phi Orb for Health, Vault & Tools.
 */
enum class HeroStallGuideStage(val wireName: String) {
    ACTIVE("active"),
    GUIDE_PRIMARY_CTA("guide_primary_cta"),
    GUIDE_FLOATING_ORB("guide_floating_orb")
}

/** Pure-Kotlin deterministic timing & threshold solver for Hero idle stall guidance. */
object HeroStallGuideLogic {
    const val PRIMARY_CTA_STALL_MS: Long = 4_500L
    const val FLOATING_ORB_STALL_MS: Long = 9_000L

    fun resolveStage(
        idleMillis: Long,
        hasInteracted: Boolean,
        isListening: Boolean,
        isMorphing: Boolean
    ): HeroStallGuideStage {
        if (hasInteracted || isListening || isMorphing || idleMillis < PRIMARY_CTA_STALL_MS) {
            return HeroStallGuideStage.ACTIVE
        }
        return if (idleMillis >= FLOATING_ORB_STALL_MS) {
            HeroStallGuideStage.GUIDE_FLOATING_ORB
        } else {
            HeroStallGuideStage.GUIDE_PRIMARY_CTA
        }
    }

    /** Default tranquil curve shown softly behind the Hero canvas when no app is active. */
    val defaultHeroCurve: AmbientCurveBackdropModel = AmbientCurveBackdropModel(
        normalizedPoints = listOf(0.32f, 0.38f, 0.35f, 0.48f, 0.44f, 0.58f, 0.64f, 0.72f),
        polarity = CurvePolarity.RISING,
        intensity = 0.08f,
        observedSubject = "Sacred Space",
        windowLabel = "local"
    )
}

/**
 * Full-bleed, unmarked episodic-memory performance curve rendered behind the fullscreen canvas.
 *
 * Zero axis lines, zero ticks, zero text, pointer pass-through, and clamped wash opacity
 * (`0.04..=0.22`) so WCAG AAA foreground contrast (`>= 11:1`) is preserved in Light & Dark modes.
 */
@Composable
fun AmbientCurveBackdrop(
    curve: AmbientCurveBackdropModel?,
    isDark: Boolean,
    modifier: Modifier = Modifier,
    lowOverdraw: Boolean = false
) {
    val active = curve ?: return
    val pts = active.normalizedPoints
    if (pts.size < 2) return

    val strokeColor = when (active.polarity) {
        CurvePolarity.RISING -> if (isDark) Color(0xFF34D399) else Color(0xFF059669)
        CurvePolarity.FLAT -> if (isDark) Color(0xFF94A3B8) else Color(0xFF64748B)
        CurvePolarity.DRAWDOWN -> if (isDark) Color(0xFFF87171) else Color(0xFFB91C1C)
        CurvePolarity.VOLATILE -> if (isDark) Color(0xFF60A5FA) else Color(0xFF2563EB)
    }
    val washAlpha = active.clampedIntensity * (if (isDark) 1.0f else 0.82f)
    val strokeAlpha = (washAlpha * 2.1f).coerceAtMost(0.34f)

    Box(
        modifier = modifier
            .fillMaxSize()
            .testTag("ambient_curve_backdrop")
            .clearAndSetSemantics {}
            .drawWithCache {
                val w = size.width
                val h = size.height
                if (w <= 1f || h <= 1f) {
                    onDrawBehind {}
                } else {
                    // Place the smooth trajectory band gently through the lower-mid field (30%..72% height)
                    val bandTop = h * 0.28f
                    val bandSpan = h * 0.42f
                    val stepX = w / (pts.size - 1).coerceAtLeast(1)
                    val coords = pts.mapIndexed { idx, norm ->
                        val clamped = norm.coerceIn(0f, 1f)
                        Offset(
                            x = idx * stepX,
                            y = bandTop + (1f - clamped) * bandSpan
                        )
                    }

                    val linePath = Path().apply {
                        moveTo(coords.first().x, coords.first().y)
                        for (i in 0 until coords.lastIndex) {
                            val p0 = coords[maxOf(0, i - 1)]
                            val p1 = coords[i]
                            val p2 = coords[i + 1]
                            val p3 = coords[minOf(coords.lastIndex, i + 2)]
                            val c1x = p1.x + (p2.x - p0.x) / 6f
                            val c1y = p1.y + (p2.y - p0.y) / 6f
                            val c2x = p2.x - (p3.x - p1.x) / 6f
                            val c2y = p2.y - (p3.y - p1.y) / 6f
                            cubicTo(c1x, c1y, c2x, c2y, p2.x, p2.y)
                        }
                    }

                    val fillPath = if (lowOverdraw) {
                        null
                    } else {
                        Path().apply {
                            addPath(linePath)
                            lineTo(w, h)
                            lineTo(0f, h)
                            close()
                        }
                    }
                    val fillBrush = if (lowOverdraw) {
                        null
                    } else {
                        Brush.verticalGradient(
                            colors = listOf(
                                strokeColor.copy(alpha = washAlpha),
                                strokeColor.copy(alpha = washAlpha * 0.35f),
                                Color.Transparent
                            ),
                            startY = bandTop,
                            endY = h
                        )
                    }
                    val strokeStyle = Stroke(
                        width = (if (lowOverdraw) 2.0.dp else 2.5.dp).toPx(),
                        cap = StrokeCap.Round,
                        join = StrokeJoin.Round
                    )
                    val lineTint = strokeColor.copy(alpha = strokeAlpha)

                    onDrawBehind {
                        if (fillPath != null && fillBrush != null) {
                            drawPath(path = fillPath, brush = fillBrush)
                        }
                        drawPath(path = linePath, color = lineTint, style = strokeStyle)
                    }
                }
            }
    )
}

/**
 * Prominent primary Voice-Morph CTA button with a sweeping diagonal specular light shine
 * and gentle idle stall-guidance halo.
 *
 * Honors [calmMode] (`reduceMotion` or thermal throttling) by rendering a clean static highlight.
 */
@Composable
fun ShiningPrimarySpeakButton(
    isListening: Boolean,
    isLocalPcmOnly: Boolean,
    stallStage: HeroStallGuideStage,
    calmMode: Boolean,
    accentColor: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = LocalSelfwarePalette.current
    val baseFill = when {
        isListening -> SelfwareColors.StatusVerified
        palette.isDark -> Color(0xFF2563EB)
        else -> Color(0xFF1D4ED8)
    }
    val gradientEnd = when {
        isListening -> Color(0xFF047857)
        palette.isDark -> Color(0xFF3B82F6)
        else -> Color(0xFF2563EB)
    }
    val isGuiding = stallStage != HeroStallGuideStage.ACTIVE && !isListening

    // Gate infinite VSYNC transitions cleanly behind calmMode so budget / reduced-motion devices
    // incur zero idle recomposition overhead on the Hero canvas.
    val shinePhase: Float
    val guidePulse: Float
    val hintBounce: Float
    if (calmMode) {
        shinePhase = 0f
        guidePulse = 0f
        hintBounce = 0f
    } else {
        val infinite = rememberInfiniteTransition(label = "primary_cta_shine_and_guide")
        val rawShinePhase by infinite.animateFloat(
            initialValue = -0.55f,
            targetValue = 1.65f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 2_600, easing = FastOutSlowInEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "cta_shine_sweep"
        )
        val rawGuidePulse by infinite.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 1_500, easing = FastOutSlowInEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "cta_guide_ripple"
        )
        val rawHintBounce by infinite.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 900, easing = LinearEasing),
                repeatMode = RepeatMode.Reverse
            ),
            label = "cta_hint_bounce"
        )
        shinePhase = rawShinePhase
        guidePulse = rawGuidePulse
        hintBounce = rawHintBounce
    }

    val primaryLabel = when {
        isListening && isLocalPcmOnly -> "Mic Live · Tap to Stop"
        isListening -> "Listening · Tap to Morph"
        else -> "Speak to Build an App"
    }
    val subLabel = if (isListening) {
        "On-device audio · 0 B cloud"
    } else {
        "Strictly on-device · 0 B cloud"
    }

    Column(
        modifier = modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Box(
            modifier = Modifier.fillMaxWidth(),
            contentAlignment = Alignment.Center
        ) {
            // Soft outer stall-guidance breathing halo ring
            if (isGuiding && !calmMode) {
                Box(
                    modifier = Modifier
                        .matchParentSize()
                        .graphicsLayer {
                            val s = 1.0f + guidePulse * 0.055f
                            scaleX = s
                            scaleY = s + guidePulse * 0.08f
                            alpha = (1f - guidePulse) * 0.42f
                        }
                        .border(
                            width = 2.dp,
                            color = accentColor,
                            shape = RoundedCornerShape(20.dp)
                        )
                )
            }

            val buttonShape = remember { RoundedCornerShape(18.dp) }
            val buttonFillBrush = remember(calmMode, baseFill, gradientEnd) {
                if (calmMode) null else Brush.horizontalGradient(listOf(baseFill, gradientEnd))
            }
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 58.dp)
                    .then(
                        if (calmMode) {
                            Modifier
                        } else {
                            Modifier.shadow(
                                elevation = if (isGuiding) 8.dp else 4.dp,
                                shape = buttonShape,
                                ambientColor = baseFill,
                                spotColor = baseFill
                            )
                        }
                    )
                    .clip(buttonShape)
                    .then(
                        if (buttonFillBrush != null) {
                            Modifier.background(buttonFillBrush, buttonShape)
                        } else {
                            Modifier.background(baseFill, buttonShape)
                        }
                    )
                    .then(
                        if (calmMode) {
                            Modifier
                        } else {
                            Modifier.drawWithContent {
                                drawContent()
                                val bandW = size.width * 0.38f
                                val cx = shinePhase * size.width
                                drawRect(
                                    brush = Brush.linearGradient(
                                        colors = listOf(
                                            Color.Transparent,
                                            Color.White.copy(alpha = if (isGuiding) 0.34f else 0.24f),
                                            Color.White.copy(alpha = if (isGuiding) 0.44f else 0.30f),
                                            Color.Transparent
                                        ),
                                        start = Offset(cx - bandW, 0f),
                                        end = Offset(cx + bandW * 0.45f, size.height)
                                    )
                                )
                            }
                        }
                    )
                    .border(
                        BorderStroke(
                            width = if (isGuiding) 1.5.dp else 1.dp,
                            color = Color.White.copy(alpha = if (isGuiding) 0.55f else 0.28f)
                        ),
                        buttonShape
                    )
                    .clickable(onClick = onClick)
                    .testTag("hero_primary_speak_cta")
                    .semantics(mergeDescendants = true) {
                        role = Role.Button
                        contentDescription = "$primaryLabel. $subLabel"
                    },
                contentAlignment = Alignment.Center
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 13.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.Center
                ) {
                    Box(
                        modifier = Modifier
                            .size(32.dp)
                            .clip(CircleShape)
                            .background(Color.White.copy(alpha = 0.18f)),
                        contentAlignment = Alignment.Center
                    ) {
                        Icon(
                            imageVector = if (isListening) Icons.Default.Stop else Icons.Default.Mic,
                            contentDescription = null,
                            tint = Color.White,
                            modifier = Modifier.size(18.dp)
                        )
                    }
                    Column(
                        modifier = Modifier.padding(start = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(1.dp)
                    ) {
                        Text(
                            text = primaryLabel,
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.Bold,
                            color = Color.White,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                        Text(
                            text = subLabel,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            color = Color.White.copy(alpha = 0.90f),
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            }
        }

        // Animated idle stall-guidance hint explaining what to do if the user pauses on Hero.
        // Bypass AnimatedVisibility Transition state allocation on Frame 0 when calmMode is true.
        val renderGuideHint: @Composable () -> Unit = {
            val guideText = when (stallStage) {
                HeroStallGuideStage.GUIDE_FLOATING_ORB ->
                    "Tap Speak above, pick a starter below, or tap the Phi Orb for Health & Vault"
                else ->
                    "Tap Speak above and describe any private app — or tap a starter below"
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier
                    .clip(RoundedCornerShape(12.dp))
                    .background(palette.panelAlt.copy(alpha = 0.96f))
                    .border(BorderStroke(1.dp, accentColor.copy(alpha = 0.42f)), RoundedCornerShape(12.dp))
                    .padding(horizontal = 12.dp, vertical = 6.dp)
                    .testTag("hero_stall_guide_hint")
            ) {
                Icon(
                    imageVector = Icons.Default.KeyboardArrowUp,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier
                        .size(16.dp)
                        .then(
                            if (calmMode) {
                                Modifier
                            } else {
                                Modifier.graphicsLayer {
                                    translationY = -3f + hintBounce * 4f
                                }
                            }
                        )
                )
                Text(
                    text = guideText,
                    style = MaterialTheme.typography.labelSmall,
                    color = palette.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
        if (calmMode) {
            if (isGuiding) {
                renderGuideHint()
            }
        } else {
            AnimatedVisibility(
                visible = isGuiding,
                enter = fadeIn(tween(320)),
                exit = fadeOut(tween(220))
            ) {
                renderGuideHint()
            }
        }
    }
}

/**
 * Compact, dismissible Smart Ambiguity Clarification pill (`<= 4` quick-pick chips).
 * Surfaces transiently when a newly morphed app omitted an important currency/unit/window.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SmartClarificationOrbPill(
    prompt: ClarificationPromptModel,
    accentColor: Color,
    onSelectOption: (ClarificationOptionModel) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = LocalSelfwarePalette.current
    Surface(
        color = palette.panel.copy(alpha = 0.97f),
        shape = RoundedCornerShape(16.dp),
        border = BorderStroke(1.2.dp, accentColor.copy(alpha = 0.55f)),
        shadowElevation = 6.dp,
        modifier = modifier
            .fillMaxWidth()
            .testTag("smart_clarification_pill")
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Text(
                    text = prompt.question,
                    style = MaterialTheme.typography.bodySmall,
                    fontWeight = FontWeight.Medium,
                    color = palette.textPrimary,
                    modifier = Modifier.weight(1f)
                )
                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .testTag("smart_clarification_dismiss")
                ) {
                    Icon(
                        imageVector = Icons.Default.Close,
                        contentDescription = "Dismiss clarification",
                        tint = palette.textMuted,
                        modifier = Modifier.size(16.dp)
                    )
                }
            }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                prompt.options.take(4).forEach { opt ->
                    val highlighted = opt.isLocaleDefault
                    Surface(
                        color = if (highlighted) accentColor.copy(alpha = 0.14f) else palette.panelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(
                            1.dp,
                            if (highlighted) accentColor.copy(alpha = 0.72f) else palette.hairline
                        ),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .clickable { onSelectOption(opt) }
                            .testTag("clarification_option_${opt.id}")
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Text(
                                text = opt.label,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = if (highlighted) FontWeight.Bold else FontWeight.Medium,
                                color = if (highlighted) accentColor else palette.textPrimary,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }
            }
        }
    }
}
