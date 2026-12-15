package design.selfware.substrate.ui

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.min
import kotlin.math.sin

// MARK: - 1. Animated Selfware Fox Wax Seal Contracts & Deterministic Geometry

enum class FoxWaxSealState(val wireId: String, val accessibilitySummary: String) {
    IDLE_BREATHING("idle_breathing", "Selfware fox wax seal standing by, 0 bytes cloud egress"),
    STAMPING("stamping", "Sealing post-quantum attestation stamp"),
    SEALED_VERIFIED("sealed_verified", "Verified local seal locked with Lean 4 and ML-DSA-65"),
    REFUSAL_BLOCKED("refusal_blocked", "Fail-closed privacy lock engaged")
}

enum class FoxWaxSealPalette(
    val wireId: String,
    val displayName: String,
    val waxOuterHex: String,
    val waxInnerHex: String,
    val rimHighlightHex: String,
    val foxReliefHex: String,
    val verifiedHaloHex: String
) {
    CRIMSON_CLASSIC("crimson_classic", "Crimson Wax", "#881337", "#BE123C", "#FDA4AF", "#FFF1F2", "#FDE68A"),
    EMERALD_VAULT("emerald_vault", "Emerald Vault", "#064E3B", "#047857", "#6EE7B7", "#ECFDF5", "#34D399"),
    AMBER_STUDIO("amber_studio", "Amber Atelier", "#78350F", "#B45309", "#FCD34D", "#FEF3C7", "#FBBF24"),
    OBSIDIAN_AAA("obsidian_aaa", "Obsidian AAA", "#09090B", "#18181B", "#E4E4E7", "#FFFFFF", "#FFFFFF");

    val waxOuterColor: Color get() = Color(HexColor.parseArgb(waxOuterHex, HexColor.COBALT_ARGB))
    val waxInnerColor: Color get() = Color(HexColor.parseArgb(waxInnerHex, HexColor.COBALT_ARGB))
    val rimHighlightColor: Color get() = Color(HexColor.parseArgb(rimHighlightHex, HexColor.COBALT_ARGB))
    val foxReliefColor: Color get() = Color(HexColor.parseArgb(foxReliefHex, HexColor.COBALT_ARGB))
    val verifiedHaloColor: Color get() = Color(HexColor.parseArgb(verifiedHaloHex, HexColor.COBALT_ARGB))
}

@Immutable
data class NormalizedSealPoint(val x: Double, val y: Double)

/** Bit-exact shared geometry matching iOS `FoxWaxSealGeometry` and Sovereign Web SVG. */
object FoxWaxSealGeometry {
    const val SCALLOP_LOBES: Int = 12
    const val CONTOUR_SAMPLE_COUNT: Int = 96
    const val INNER_BRASS_RING_RADIUS_RATIO: Double = 0.72

    fun waxContourPoints(sampleCount: Int = CONTOUR_SAMPLE_COUNT): List<NormalizedSealPoint> {
        val count = maxOf(24, sampleCount)
        val lobes = SCALLOP_LOBES.toDouble()
        return List(count) { idx ->
            val theta = (idx.toDouble() / count.toDouble()) * (2.0 * PI)
            val harmonic = 0.022 * sin(lobes * theta) + 0.018 * cos(5.0 * theta + 0.8)
            val r = 0.445 + harmonic
            NormalizedSealPoint(
                x = 0.5 + r * cos(theta),
                y = 0.5 + r * sin(theta)
            )
        }
    }

    val foxHeadOutline: List<NormalizedSealPoint> = listOf(
        NormalizedSealPoint(0.50, 0.74),
        NormalizedSealPoint(0.36, 0.58),
        NormalizedSealPoint(0.29, 0.46),
        NormalizedSealPoint(0.31, 0.28),
        NormalizedSealPoint(0.43, 0.38),
        NormalizedSealPoint(0.50, 0.36),
        NormalizedSealPoint(0.57, 0.38),
        NormalizedSealPoint(0.69, 0.28),
        NormalizedSealPoint(0.71, 0.46),
        NormalizedSealPoint(0.64, 0.58)
    )

    val foxLeftCheekFacet: List<NormalizedSealPoint> = listOf(
        NormalizedSealPoint(0.50, 0.70),
        NormalizedSealPoint(0.38, 0.56),
        NormalizedSealPoint(0.44, 0.49)
    )

    val foxRightCheekFacet: List<NormalizedSealPoint> = listOf(
        NormalizedSealPoint(0.50, 0.70),
        NormalizedSealPoint(0.62, 0.56),
        NormalizedSealPoint(0.56, 0.49)
    )

    val foxLeftEye = NormalizedSealPoint(0.42, 0.50)
    val foxRightEye = NormalizedSealPoint(0.58, 0.50)
    val foxNoseTip = NormalizedSealPoint(0.50, 0.71)
}

// MARK: - 2. Per-Device Custom Android Silicon Motion Signatures

enum class AndroidDeviceMotionSignature(
    val wireId: String,
    val displayName: String,
    val frameRateCapHz: Int,
    val cycleDurationMs: Int,
    val prefersLowPowerBudget: Boolean
) {
    DUAL_PANE_HINGE_UNFOLD("dual_pane_hinge_unfold", "Dual-Pane Hinge · 120 Hz", 120, 3200, false),
    VULKAN_16KB_LATTICE("vulkan_16kb_lattice", "Vulkan + 16 KB Lattice", 120, 2800, false),
    TENSOR_TPU_WAVE("tensor_tpu_wave", "Tensor 4-Dot Wave", 90, 3000, false),
    AIRGAP_RADAR_PING("airgap_radar_ping", "Air-Gap Radar · Saver", 30, 4200, true);

    companion object {
        fun forHardwareProfile(profile: AndroidDeviceHardwareProfile): AndroidDeviceMotionSignature {
            val lower = profile.label.lowercase()
            return when {
                profile.isEmulator -> AIRGAP_RADAR_PING
                profile.isFoldableDualPaneCapable -> DUAL_PANE_HINGE_UNFOLD
                (lower.contains("pixel") && profile.sdkInt >= 31) || lower.contains("tensor") -> TENSOR_TPU_WAVE
                profile.sdkInt >= 35 && profile.ramGb >= 8 && profile.hasStrongBoxKeystore -> VULKAN_16KB_LATTICE
                else -> AIRGAP_RADAR_PING
            }
        }
    }
}

// MARK: - 3. Animated Selfware Fox Wax Seal Stamp (`FoxWaxSealStamp`)

@Composable
fun FoxWaxSealStamp(
    state: FoxWaxSealState = FoxWaxSealState.IDLE_BREATHING,
    palette: FoxWaxSealPalette = FoxWaxSealPalette.CRIMSON_CLASSIC,
    size: Dp = 56.dp,
    reduceMotion: Boolean = false,
    onStamp: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val haptic = LocalHapticFeedback.current
    var pressedTick by remember { mutableStateOf(false) }

    val phase = if (reduceMotion) {
        0f
    } else {
        val transition = rememberInfiniteTransition(label = "fox_wax_seal_breath")
        val anim by transition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 3600, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "fox_wax_seal_phase"
        )
        anim
    }

    val targetScale = when {
        reduceMotion -> 1f
        pressedTick -> 0.91f
        state == FoxWaxSealState.STAMPING -> 1.07f
        else -> 1f
    }
    val scale by animateFloatAsState(
        targetValue = targetScale,
        animationSpec = spring(dampingRatio = 0.58f, stiffness = Spring.StiffnessMedium),
        label = "fox_wax_seal_scale"
    )

    val clickMod = if (onStamp != null) {
        Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(CircleShape)
            .clickable {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                pressedTick = !pressedTick
                onStamp()
            }
            .testTag("selfware_fox_wax_seal_btn")
            .semantics {
                role = Role.Button
                contentDescription = state.accessibilitySummary
            }
    } else {
        Modifier
            .testTag("selfware_fox_wax_seal_${state.wireId}")
            .semantics {
                contentDescription = state.accessibilitySummary
            }
    }

    val contour = remember { FoxWaxSealGeometry.waxContourPoints() }

    Canvas(
        modifier = modifier
            .size(maxOf(48.dp, size))
            .scale(scale)
            .then(clickMod)
    ) {
        val w = this.size.width
        val h = this.size.height
        val minDim = min(w, h)
        val center = Offset(w * 0.5f, h * 0.5f)
        val earPerk = if (reduceMotion) {
            0.0
        } else if (state == FoxWaxSealState.SEALED_VERIFIED) {
            0.024
        } else {
            0.008 * sin(phase * 2.0 * PI)
        }

        fun pt(p: NormalizedSealPoint, applyEar: Boolean = false): Offset {
            val yAdj = if (applyEar && p.y < 0.30) (p.y - earPerk) else p.y
            return Offset((p.x * w).toFloat(), (yAdj * h).toFloat())
        }

        // 1. Verified / stamping outer halo ring
        if (state == FoxWaxSealState.SEALED_VERIFIED || state == FoxWaxSealState.STAMPING) {
            val pulse = if (reduceMotion) 1f else (0.94f + 0.06f * sin(phase * 4.0 * PI).toFloat())
            drawCircle(
                color = palette.verifiedHaloColor.copy(alpha = 0.68f),
                radius = minDim * 0.48f * pulse,
                center = center,
                style = Stroke(width = 2.dp.toPx())
            )
        }

        // 2. Scalloped molten wax disc with radial depth shading
        val waxPath = Path().apply {
            val first = pt(contour.first())
            moveTo(first.x, first.y)
            for (i in 1 until contour.size) {
                val p = pt(contour[i])
                lineTo(p.x, p.y)
            }
            close()
        }
        drawPath(
            path = waxPath,
            brush = Brush.radialGradient(
                colors = listOf(palette.waxInnerColor, palette.waxOuterColor),
                center = Offset(w * 0.40f, h * 0.36f),
                radius = minDim * 0.50f
            )
        )

        // 3. Concentric debossed brass ring + orbiting specular sheen
        val ringR = (minDim * 0.5f * FoxWaxSealGeometry.INNER_BRASS_RING_RADIUS_RATIO).toFloat()
        drawCircle(
            color = palette.rimHighlightColor.copy(alpha = 0.55f),
            radius = ringR,
            center = center,
            style = Stroke(width = maxOf(1.2f, w * 0.028f))
        )
        if (!reduceMotion) {
            val gleamAngle = phase * 2.0 * PI
            val gleamPos = Offset(
                center.x + (cos(gleamAngle) * ringR).toFloat(),
                center.y + (sin(gleamAngle) * ringR).toFloat()
            )
            drawCircle(
                color = palette.rimHighlightColor.copy(alpha = 0.85f),
                radius = maxOf(1.8f, w * 0.042f),
                center = gleamPos
            )
        }

        // 4. Stamped geometric Selfware Fox relief head
        val foxPath = Path().apply {
            val f0 = pt(FoxWaxSealGeometry.foxHeadOutline.first(), applyEar = true)
            moveTo(f0.x, f0.y)
            for (i in 1 until FoxWaxSealGeometry.foxHeadOutline.size) {
                val p = pt(FoxWaxSealGeometry.foxHeadOutline[i], applyEar = true)
                lineTo(p.x, p.y)
            }
            close()
        }
        drawPath(path = foxPath, color = palette.foxReliefColor)

        // Cheek relief facets
        listOf(FoxWaxSealGeometry.foxLeftCheekFacet, FoxWaxSealGeometry.foxRightCheekFacet).forEach { facet ->
            val fp = Path().apply {
                val p0 = pt(facet.first())
                moveTo(p0.x, p0.y)
                for (i in 1 until facet.size) {
                    val p = pt(facet[i])
                    lineTo(p.x, p.y)
                }
                close()
            }
            drawPath(path = fp, color = palette.waxOuterColor.copy(alpha = 0.24f))
        }

        // Eyes & nose cutouts
        val eyeR = maxOf(1.4f, w * 0.028f)
        drawCircle(color = palette.waxOuterColor, radius = eyeR, center = pt(FoxWaxSealGeometry.foxLeftEye))
        drawCircle(color = palette.waxOuterColor, radius = eyeR, center = pt(FoxWaxSealGeometry.foxRightEye))
        drawCircle(color = palette.waxOuterColor, radius = maxOf(1.6f, w * 0.032f), center = pt(FoxWaxSealGeometry.foxNoseTip))
    }
}

// MARK: - 4. Per-Device Custom Silicon Motion Badge (`DeviceSiliconMotionBadge`)

@Composable
fun DeviceSiliconMotionBadge(
    hardwareProfile: AndroidDeviceHardwareProfile,
    accentColor: Color,
    panelColor: Color,
    textColor: Color,
    reduceMotion: Boolean = false,
    modifier: Modifier = Modifier
) {
    val signature = remember(hardwareProfile) {
        AndroidDeviceMotionSignature.forHardwareProfile(hardwareProfile)
    }
    val phase = if (reduceMotion) {
        0.25f
    } else {
        val transition = rememberInfiniteTransition(label = "android_device_motion")
        val anim by transition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = signature.cycleDurationMs, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "android_device_phase"
        )
        anim
    }

    Row(
        modifier = modifier
            .clip(RoundedCornerShape(999.dp))
            .background(panelColor)
            .padding(horizontal = 10.dp, vertical = 6.dp)
            .testTag("device_silicon_motion_${signature.wireId}")
            .semantics(mergeDescendants = true) {
                contentDescription = "${hardwareProfile.label}, ${signature.displayName}"
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Canvas(modifier = Modifier.size(22.dp)) {
            val c = Offset(size.width * 0.5f, size.height * 0.5f)
            val r = min(size.width, size.height) * 0.40f
            when (signature) {
                AndroidDeviceMotionSignature.DUAL_PANE_HINGE_UNFOLD -> {
                    val split = 0.42f + 0.14f * sin(phase * 2.0 * PI).toFloat()
                    val w1 = size.width * split - 2f
                    drawRoundRect(
                        color = accentColor.copy(alpha = 0.85f),
                        topLeft = Offset(2f, 4f),
                        size = Size(w1, size.height - 8f),
                        cornerRadius = CornerRadius(3f, 3f)
                    )
                    drawRoundRect(
                        color = accentColor.copy(alpha = 0.45f),
                        topLeft = Offset(w1 + 4f, 4f),
                        size = Size(size.width - w1 - 6f, size.height - 8f),
                        cornerRadius = CornerRadius(3f, 3f)
                    )
                }
                AndroidDeviceMotionSignature.VULKAN_16KB_LATTICE -> {
                    val hex = Path().apply {
                        for (k in 0 until 6) {
                            val a = (k * 60.0 + phase * 60.0) * PI / 180.0
                            val px = c.x + (cos(a) * r).toFloat()
                            val py = c.y + (sin(a) * r).toFloat()
                            if (k == 0) moveTo(px, py) else lineTo(px, py)
                        }
                        close()
                    }
                    drawPath(path = hex, color = accentColor, style = Stroke(width = 1.6f))
                    drawCircle(color = accentColor, radius = 2.6f, center = c)
                }
                AndroidDeviceMotionSignature.TENSOR_TPU_WAVE -> {
                    for (k in 0 until 4) {
                        val x = size.width * (0.20f + k * 0.20f)
                        val dy = 3.5f * sin((phase * 2.0 * PI) + k * 0.9).toFloat()
                        drawCircle(color = accentColor, radius = 2.2f, center = Offset(x, c.y + dy))
                    }
                }
                AndroidDeviceMotionSignature.AIRGAP_RADAR_PING -> {
                    val pulse = 0.65f + 0.35f * sin(phase * 2.0 * PI).toFloat()
                    drawCircle(
                        color = accentColor.copy(alpha = 0.55f),
                        radius = r * pulse,
                        center = c,
                        style = Stroke(width = 1.4f, pathEffect = PathEffect.dashPathEffect(floatArrayOf(4f, 3f)))
                    )
                    drawCircle(color = accentColor, radius = 2.2f, center = c)
                }
            }
        }
        Column {
            Text(
                text = hardwareProfile.label,
                color = textColor,
                fontWeight = FontWeight.Bold,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Text(
                text = signature.displayName,
                color = textColor.copy(alpha = 0.78f),
                fontFamily = FontFamily.Monospace,
                fontSize = 10.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}
