package design.selfware.substrate.ui

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import java.util.Locale
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

// MARK: - 1. Cross-Platform Artistic Waiting Canvas Contracts (Bit-Exact with iOS & Web)

enum class SovereignLoadingCanvasStyle(
    val wireId: String,
    val displayName: String,
    val defaultPhaseTitle: String,
    val defaultSubtitle: String,
    val telemetryTag: String,
    val cycleDurationMs: Int,
    val surfaceHex: String,
    val inkHex: String,
    val mutedHex: String,
    val primaryAccentHex: String,
    val secondaryAccentHex: String,
    val tertiaryAccentHex: String
) {
    AURORA_SILK_RIBBON(
        wireId = "model_cold_load_hawq",
        displayName = "Aurora Silk Ribbon",
        defaultPhaseTitle = "Hydrating QAT-HAWQ Tensors",
        defaultSubtitle = "Streaming quantized weights into active RAM (<= 800 MiB budget).",
        telemetryTag = "RAM <= 800 MiB · QAT-HAWQ",
        cycleDurationMs = 6400,
        surfaceHex = "#071318",
        inkHex = "#F0FDFA",
        mutedHex = "#99D5CE",
        primaryAccentHex = "#2DD4BF",
        secondaryAccentHex = "#818CF8",
        tertiaryAccentHex = "#F472B6"
    ),
    INK_SUMI_BLOOM(
        wireId = "voice_thinking_morph",
        displayName = "Sumi-e Ink Bloom",
        defaultPhaseTitle = "Sculpting Micro-App from Voice",
        defaultSubtitle = "FunctionGemma composing calm local UI nodes from speech.",
        telemetryTag = "FunctionGemma · Local Voice",
        cycleDurationMs = 5800,
        surfaceHex = "#0D0E16",
        inkHex = "#F8FAFC",
        mutedHex = "#B8C1D9",
        primaryAccentHex = "#A78BFA",
        secondaryAccentHex = "#E2E8F0",
        tertiaryAccentHex = "#38BDF8"
    ),
    MOLTEN_WAX_POUR(
        wireId = "pq_signing_attestation",
        displayName = "Molten Wax Pour",
        defaultPhaseTitle = "Sealing ML-DSA-65 Enclave",
        defaultSubtitle = "Swirling molten wax into the brass ring before stamping the Fox seal.",
        telemetryTag = "ML-DSA-65 · Local Enclave",
        cycleDurationMs = 4800,
        surfaceHex = "#16090F",
        inkHex = "#FFF1F2",
        mutedHex = "#E4B2BE",
        primaryAccentHex = "#FB7185",
        secondaryAccentHex = "#34D399",
        tertiaryAccentHex = "#FCD34D"
    ),
    CELESTIAL_ORRERY(
        wireId = "lean4_formal_verification",
        displayName = "Celestial Orrery",
        defaultPhaseTitle = "Verifying Lean 4 UI Oracle",
        defaultSubtitle = "Aligning golden-ratio harmonic proofs across Rust and Lean 4.",
        telemetryTag = "Lean 4 + Rust Oracle",
        cycleDurationMs = 7200,
        surfaceHex = "#0A0F1C",
        inkHex = "#FEFCE8",
        mutedHex = "#C7C9D9",
        primaryAccentHex = "#FBBF24",
        secondaryAccentHex = "#60A5FA",
        tertiaryAccentHex = "#FEF3C7"
    ),
    PRISM_CAUSTIC_WAVE(
        wireId = "vision_ocr_sensor_dsp",
        displayName = "Prism Caustic Wave",
        defaultPhaseTitle = "Running Local Vision & DSP",
        defaultSubtitle = "Sweeping refractive light caustics across OCR, audio, and RTL-SDR buffers.",
        telemetryTag = "Vision OCR / Sensor DSP",
        cycleDurationMs = 5200,
        surfaceHex = "#07111B",
        inkHex = "#F0F9FF",
        mutedHex = "#A8CBE0",
        primaryAccentHex = "#38BDF8",
        secondaryAccentHex = "#C084FC",
        tertiaryAccentHex = "#6EE7B7"
    ),
    KINETIC_PAPER_FOLD(
        wireId = "app_builder_migration",
        displayName = "Kinetic Paper Fold",
        defaultPhaseTitle = "Unfolding Sovereign Workspace",
        defaultSubtitle = "Unfolding translucent vellum planes into balanced Bento cards.",
        telemetryTag = "Vault Migration · Local FS",
        cycleDurationMs = 4600,
        surfaceHex = "#111214",
        inkHex = "#FAFAF9",
        mutedHex = "#C2C4C8",
        primaryAccentHex = "#F59E0B",
        secondaryAccentHex = "#94A3B8",
        tertiaryAccentHex = "#34D399"
    );

    val surfaceColor: Color get() = Color(HexColor.parseArgb(surfaceHex, HexColor.COBALT_ARGB))
    val inkColor: Color get() = Color(HexColor.parseArgb(inkHex, HexColor.COBALT_ARGB))
    val mutedColor: Color get() = Color(HexColor.parseArgb(mutedHex, HexColor.COBALT_ARGB))
    val primaryAccentColor: Color get() = Color(HexColor.parseArgb(primaryAccentHex, HexColor.COBALT_ARGB))
    val secondaryAccentColor: Color get() = Color(HexColor.parseArgb(secondaryAccentHex, HexColor.COBALT_ARGB))
    val tertiaryAccentColor: Color get() = Color(HexColor.parseArgb(tertiaryAccentHex, HexColor.COBALT_ARGB))

    companion object {
        /** Case-insensitive resolver accepting canonical wire IDs or enum display aliases. */
        fun fromWireId(raw: String?): SovereignLoadingCanvasStyle? {
            val trimmed = raw?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() } ?: return null
            entries.firstOrNull { it.wireId == trimmed }?.let { return it }
            return when (trimmed) {
                "aurora_silk_ribbon", "aurorasilkribbon", "aurora" -> AURORA_SILK_RIBBON
                "ink_sumi_bloom", "inksumibloom", "sumi" -> INK_SUMI_BLOOM
                "molten_wax_pour", "moltenwaxpour", "wax" -> MOLTEN_WAX_POUR
                "celestial_orrery", "celestialorrery", "orrery" -> CELESTIAL_ORRERY
                "prism_caustic_wave", "prismcausticwave", "prism" -> PRISM_CAUSTIC_WAVE
                "kinetic_paper_fold", "kineticpaperfold", "origami" -> KINETIC_PAPER_FOLD
                else -> null
            }
        }
    }
}

/** Honest waiting state contract: real measured bytes or explicit indeterminate status (zero fake timers). */
@Immutable
class SovereignWaitingContext(
    val style: SovereignLoadingCanvasStyle,
    phaseTitle: String? = null,
    subtitle: String? = null,
    val loadedMiB: Double? = null,
    val totalMiB: Double? = null,
    val elapsedSeconds: Double? = null,
    zeroEgressVerified: Boolean = false,
    osSocketPosture: String? = null,
    txAccountingBasis: String? = null,
    val ledgerDegraded: Boolean = false,
    val isNativeLedgerBacked: Boolean = false,
    val isCancellable: Boolean = false
) {
    val phaseTitle: String = phaseTitle?.takeIf { it.isNotBlank() } ?: style.defaultPhaseTitle
    val subtitle: String = subtitle?.takeIf { it.isNotBlank() } ?: style.defaultSubtitle
    val osSocketPosture: String = (osSocketPosture ?: "unmeasured").trim().lowercase(Locale.US).ifEmpty { "unmeasured" }
    val txAccountingBasis: String = (txAccountingBasis ?: "unmeasured").trim().lowercase(Locale.US).ifEmpty { "unmeasured" }

    /**
     * 1:1 iOS 5-condition witness gate (`P2 #1`):
     * `"Measured 0 B · Local"` is earned strictly when ALL 5 conditions hold:
     * `zeroEgressVerified && osSocketPosture == "measured_zero" && txAccountingBasis == "measured" && !ledgerDegraded && isNativeLedgerBacked`.
     */
    val zeroEgressVerified: Boolean = zeroEgressVerified &&
        this.osSocketPosture == "measured_zero" &&
        this.txAccountingBasis == "measured" &&
        !ledgerDegraded &&
        isNativeLedgerBacked

    val isStrictlyMeasuredZeroEgress: Boolean
        get() = zeroEgressVerified &&
            osSocketPosture == "measured_zero" &&
            txAccountingBasis == "measured" &&
            !ledgerDegraded &&
            isNativeLedgerBacked

    val hasMeasuredByteProgress: Boolean
        get() = loadedMiB != null && totalMiB != null &&
            loadedMiB.isFinite() && totalMiB.isFinite() &&
            loadedMiB >= 0.0 && totalMiB > 0.0

    val clampedProgressFraction: Double?
        get() = if (!hasMeasuredByteProgress) {
            null
        } else {
            min(1.0, max(0.0, loadedMiB!! / totalMiB!!))
        }

    val honestProgressSummary: String
        get() {
            val fraction = clampedProgressFraction
            if (fraction != null && loadedMiB != null && totalMiB != null) {
                val pct = (fraction * 100.0).roundToInt()
                return String.format(Locale.US, "%.0f / %.0f MiB (%d%%)", min(loadedMiB, totalMiB), totalMiB, pct)
            }
            if (elapsedSeconds != null && elapsedSeconds.isFinite() && elapsedSeconds >= 0.0) {
                return String.format(Locale.US, "In progress · %.1fs elapsed (indeterminate)", elapsedSeconds)
            }
            return "In progress · indeterminate"
        }

    val egressBadgeText: String
        get() = if (isStrictlyMeasuredZeroEgress) "Measured 0 B · Local" else "Unmeasured · Unverified"

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is SovereignWaitingContext) return false
        return style == other.style &&
            phaseTitle == other.phaseTitle &&
            subtitle == other.subtitle &&
            loadedMiB == other.loadedMiB &&
            totalMiB == other.totalMiB &&
            elapsedSeconds == other.elapsedSeconds &&
            zeroEgressVerified == other.zeroEgressVerified &&
            osSocketPosture == other.osSocketPosture &&
            txAccountingBasis == other.txAccountingBasis &&
            ledgerDegraded == other.ledgerDegraded &&
            isNativeLedgerBacked == other.isNativeLedgerBacked &&
            isCancellable == other.isCancellable
    }

    override fun hashCode(): Int {
        var result = style.hashCode()
        result = 31 * result + phaseTitle.hashCode()
        result = 31 * result + subtitle.hashCode()
        result = 31 * result + (loadedMiB?.hashCode() ?: 0)
        result = 31 * result + (totalMiB?.hashCode() ?: 0)
        result = 31 * result + (elapsedSeconds?.hashCode() ?: 0)
        result = 31 * result + zeroEgressVerified.hashCode()
        result = 31 * result + osSocketPosture.hashCode()
        result = 31 * result + txAccountingBasis.hashCode()
        result = 31 * result + ledgerDegraded.hashCode()
        result = 31 * result + isNativeLedgerBacked.hashCode()
        result = 31 * result + isCancellable.hashCode()
        return result
    }

    companion object {
        fun preset(
            style: SovereignLoadingCanvasStyle,
            loadedMiB: Double? = null,
            totalMiB: Double? = null,
            elapsedSeconds: Double? = null,
            zeroEgressVerified: Boolean = false,
            osSocketPosture: String? = null,
            txAccountingBasis: String? = null,
            ledgerDegraded: Boolean = false,
            isNativeLedgerBacked: Boolean = false,
            isCancellable: Boolean = false
        ): SovereignWaitingContext = SovereignWaitingContext(
            style = style,
            loadedMiB = loadedMiB,
            totalMiB = totalMiB,
            elapsedSeconds = elapsedSeconds,
            zeroEgressVerified = zeroEgressVerified,
            osSocketPosture = osSocketPosture,
            txAccountingBasis = txAccountingBasis,
            ledgerDegraded = ledgerDegraded,
            isNativeLedgerBacked = isNativeLedgerBacked,
            isCancellable = isCancellable
        )
    }
}

// MARK: - 1b. Pure Runtime Router (`SovereignRuntimeWaitingPhase` & `SovereignLoadingRouter`)

/** Canonical live waiting/processing phases across Selfware mobile runtimes (parity with iOS). */
enum class SovereignRuntimeWaitingPhase(val wireId: String) {
    MODEL_COLD_LOAD_HAWQ("model_cold_load_hawq"),
    VOICE_THINKING_MORPH("voice_thinking_morph"),
    PQ_SIGNING_ATTESTATION("pq_signing_attestation"),
    LEAN4_PRIVACY_AIRLOCK("lean4_privacy_airlock"),
    VISION_OCR_SENSOR_CAPTURE("vision_ocr_sensor_capture"),
    APP_BUILDER_MIGRATION("app_builder_migration");
}

/**
 * Pure deterministic router mapping live runtime waiting states & intents to exact
 * [SovereignLoadingCanvasStyle] + honest [SovereignWaitingContext] payloads.
 */
object SovereignLoadingRouter {
    fun styleFor(phase: SovereignRuntimeWaitingPhase): SovereignLoadingCanvasStyle = when (phase) {
        SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ -> SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON
        SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH -> SovereignLoadingCanvasStyle.INK_SUMI_BLOOM
        SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION -> SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR
        SovereignRuntimeWaitingPhase.LEAN4_PRIVACY_AIRLOCK -> SovereignLoadingCanvasStyle.CELESTIAL_ORRERY
        SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE -> SovereignLoadingCanvasStyle.PRISM_CAUSTIC_WAVE
        SovereignRuntimeWaitingPhase.APP_BUILDER_MIGRATION -> SovereignLoadingCanvasStyle.KINETIC_PAPER_FOLD
    }

    fun phaseFor(style: SovereignLoadingCanvasStyle): SovereignRuntimeWaitingPhase = when (style) {
        SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON -> SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ
        SovereignLoadingCanvasStyle.INK_SUMI_BLOOM -> SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH
        SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR -> SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION
        SovereignLoadingCanvasStyle.CELESTIAL_ORRERY -> SovereignRuntimeWaitingPhase.LEAN4_PRIVACY_AIRLOCK
        SovereignLoadingCanvasStyle.PRISM_CAUSTIC_WAVE -> SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE
        SovereignLoadingCanvasStyle.KINETIC_PAPER_FOLD -> SovereignRuntimeWaitingPhase.APP_BUILDER_MIGRATION
    }

    /**
     * Builds an honest [SovereignWaitingContext] for [phase].
     * Forwards `loadedMiB`/`totalMiB` strictly when both are finite and valid; otherwise normalizes both to `null`.
     */
    fun contextFor(
        phase: SovereignRuntimeWaitingPhase,
        phaseTitle: String? = null,
        subtitle: String? = null,
        loadedMiB: Double? = null,
        totalMiB: Double? = null,
        elapsedSeconds: Double? = null,
        zeroEgressVerified: Boolean = false,
        osSocketPosture: String? = null,
        txAccountingBasis: String? = null,
        ledgerDegraded: Boolean = false,
        isNativeLedgerBacked: Boolean = false,
        isCancellable: Boolean = false
    ): SovereignWaitingContext {
        val style = styleFor(phase)
        val cleanTitle = phaseTitle?.trim()?.takeIf { it.isNotEmpty() } ?: style.defaultPhaseTitle
        val cleanSubtitle = subtitle?.trim()?.takeIf { it.isNotEmpty() } ?: style.defaultSubtitle
        val validBytes = loadedMiB != null && totalMiB != null &&
            loadedMiB.isFinite() && totalMiB.isFinite() &&
            loadedMiB >= 0.0 && totalMiB > 0.0
        val cleanElapsed = elapsedSeconds?.takeIf { it.isFinite() && it >= 0.0 }
        return SovereignWaitingContext(
            style = style,
            phaseTitle = cleanTitle,
            subtitle = cleanSubtitle,
            loadedMiB = if (validBytes) loadedMiB else null,
            totalMiB = if (validBytes) totalMiB else null,
            elapsedSeconds = cleanElapsed,
            zeroEgressVerified = zeroEgressVerified,
            osSocketPosture = osSocketPosture,
            txAccountingBasis = txAccountingBasis,
            ledgerDegraded = ledgerDegraded,
            isNativeLedgerBacked = isNativeLedgerBacked,
            isCancellable = isCancellable
        )
    }

    /** Pure intent/action classifier mapping voice prompts or tool names onto one of the 6 phases. */
    fun classifyPhase(intent: String): SovereignRuntimeWaitingPhase {
        val lower = intent.trim().lowercase(Locale.US)
        if (lower.isEmpty()) return SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH

        val pqMarkers = listOf(
            "ml-dsa", "mldsa", "pq_", "pq ", "post-quantum", "wax seal", "shamir",
            "recovery key", "export vault", "vault export", "sign", "seal", "enclave",
            "attestation", "shred", "biometric", "swbio_"
        )
        if (pqMarkers.any { lower.contains(it) }) {
            return SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION
        }

        val formalAirlockMarkers = listOf(
            "lean4", "lean 4", "formal", "oracle", "airlock", "air-gap", "airgap",
            "privacy ledger", "peripheral audit", "kill-switch", "kill switch",
            "firewall", "verify proof", "privacy_mode", "privacy mode"
        )
        if (formalAirlockMarkers.any { lower.contains(it) }) {
            return SovereignRuntimeWaitingPhase.LEAN4_PRIVACY_AIRLOCK
        }

        val visionSensorMarkers = listOf(
            "vision", "ocr", "camera", "scan", "sensor", "rtl-sdr", "rtlsdr",
            "imu", "dsp", "spectrum", "capture", "receipt", "fast_ocr"
        )
        if (visionSensorMarkers.any { lower.contains(it) }) {
            return SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE
        }

        val modelHydrationMarkers = listOf(
            "hawq", "qat", "gguf", "hydrate", "hydration", "cold-load", "cold load",
            "load model", "load_models", "weights", "tensor", "onnx", "quantiz"
        )
        if (modelHydrationMarkers.any { lower.contains(it) }) {
            return SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ
        }

        val migrationBuilderMarkers = listOf(
            "migrat", "rollback", "snapshot", "workspace", "unfold", "scaffold",
            "customize", "app builder", "import vault", "switch app", "clarification"
        )
        if (migrationBuilderMarkers.any { lower.contains(it) }) {
            return SovereignRuntimeWaitingPhase.APP_BUILDER_MIGRATION
        }

        return SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH
    }

    /** Maps live runtime waiting booleans + optional measured telemetry to active context, or `null` when idle. */
    fun resolveActiveContext(
        isHydratingModels: Boolean = false,
        isVoiceCommandRunning: Boolean = false,
        isPqSigningOrExporting: Boolean = false,
        isVerifyingFormalAirlock: Boolean = false,
        isVisionOrSensorCapturing: Boolean = false,
        isAppBuildingOrMigrating: Boolean = false,
        activePrompt: String? = null,
        detailSubtitle: String? = null,
        loadedMiB: Double? = null,
        totalMiB: Double? = null,
        elapsedSeconds: Double? = null,
        zeroEgressVerified: Boolean = false,
        osSocketPosture: String? = null,
        txAccountingBasis: String? = null,
        ledgerDegraded: Boolean = false,
        isNativeLedgerBacked: Boolean = false,
        isCancellable: Boolean = false
    ): SovereignWaitingContext? {
        val explicitDetail = detailSubtitle?.trim()?.takeIf { it.isNotEmpty() }
        return when {
            isPqSigningOrExporting -> contextFor(
                phase = SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION,
                subtitle = explicitDetail,
                elapsedSeconds = elapsedSeconds,
                zeroEgressVerified = zeroEgressVerified,
                osSocketPosture = osSocketPosture,
                txAccountingBasis = txAccountingBasis,
                ledgerDegraded = ledgerDegraded,
                isNativeLedgerBacked = isNativeLedgerBacked,
                isCancellable = isCancellable
            )
            isVerifyingFormalAirlock -> contextFor(
                phase = SovereignRuntimeWaitingPhase.LEAN4_PRIVACY_AIRLOCK,
                subtitle = explicitDetail,
                elapsedSeconds = elapsedSeconds,
                zeroEgressVerified = zeroEgressVerified,
                osSocketPosture = osSocketPosture,
                txAccountingBasis = txAccountingBasis,
                ledgerDegraded = ledgerDegraded,
                isNativeLedgerBacked = isNativeLedgerBacked,
                isCancellable = isCancellable
            )
            isVisionOrSensorCapturing -> contextFor(
                phase = SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE,
                subtitle = explicitDetail,
                elapsedSeconds = elapsedSeconds,
                zeroEgressVerified = zeroEgressVerified,
                osSocketPosture = osSocketPosture,
                txAccountingBasis = txAccountingBasis,
                ledgerDegraded = ledgerDegraded,
                isNativeLedgerBacked = isNativeLedgerBacked,
                isCancellable = isCancellable
            )
            isAppBuildingOrMigrating -> contextFor(
                phase = SovereignRuntimeWaitingPhase.APP_BUILDER_MIGRATION,
                subtitle = explicitDetail,
                elapsedSeconds = elapsedSeconds,
                zeroEgressVerified = zeroEgressVerified,
                osSocketPosture = osSocketPosture,
                txAccountingBasis = txAccountingBasis,
                ledgerDegraded = ledgerDegraded,
                isNativeLedgerBacked = isNativeLedgerBacked,
                isCancellable = isCancellable
            )
            isVoiceCommandRunning -> {
                val trimmedPrompt = activePrompt?.trim()?.takeIf { it.isNotEmpty() }
                val voiceSubtitle = explicitDetail
                    ?: trimmedPrompt?.let { "Morphing \"$it\" strictly on-device (FunctionGemma + LFM3)." }
                contextFor(
                    phase = SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH,
                    subtitle = voiceSubtitle,
                    elapsedSeconds = elapsedSeconds,
                    zeroEgressVerified = zeroEgressVerified,
                    osSocketPosture = osSocketPosture,
                    txAccountingBasis = txAccountingBasis,
                    ledgerDegraded = ledgerDegraded,
                    isNativeLedgerBacked = isNativeLedgerBacked,
                    isCancellable = isCancellable
                )
            }
            isHydratingModels -> contextFor(
                phase = SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ,
                subtitle = explicitDetail,
                loadedMiB = loadedMiB,
                totalMiB = totalMiB,
                elapsedSeconds = elapsedSeconds,
                zeroEgressVerified = zeroEgressVerified,
                osSocketPosture = osSocketPosture,
                txAccountingBasis = txAccountingBasis,
                ledgerDegraded = ledgerDegraded,
                isNativeLedgerBacked = isNativeLedgerBacked,
                isCancellable = isCancellable
            )
            else -> null
        }
    }

    /** Produces all 6 honest gallery preview contexts (measured MiB forwarded only when actually provided). */
    fun galleryContexts(
        measuredLoadedMiB: Double? = null,
        measuredTotalMiB: Double? = null,
        zeroEgressVerified: Boolean = false,
        osSocketPosture: String? = null,
        txAccountingBasis: String? = null,
        ledgerDegraded: Boolean = false,
        isNativeLedgerBacked: Boolean = false
    ): List<SovereignWaitingContext> = SovereignRuntimeWaitingPhase.entries.map { phase ->
        contextFor(
            phase = phase,
            loadedMiB = if (phase == SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ) measuredLoadedMiB else null,
            totalMiB = if (phase == SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ) measuredTotalMiB else null,
            zeroEgressVerified = zeroEgressVerified,
            osSocketPosture = osSocketPosture,
            txAccountingBasis = txAccountingBasis,
            ledgerDegraded = ledgerDegraded,
            isNativeLedgerBacked = isNativeLedgerBacked,
            isCancellable = false
        )
    }
}

// MARK: - 2. Deterministic Cross-Platform Mathematical Evaluators

@Immutable
data class SovereignFlowyPoint(val x: Double, val y: Double)

@Immutable
data class SovereignFlowyQuad(
    val p0: SovereignFlowyPoint,
    val p1: SovereignFlowyPoint,
    val p2: SovereignFlowyPoint,
    val p3: SovereignFlowyPoint
) {
    val vertices: List<SovereignFlowyPoint> get() = listOf(p0, p1, p2, p3)
}

/** Bit-exact shared math matching iOS `SovereignFlowyMath` and Sovereign Web SVG/PNG renderer. */
object SovereignFlowyMath {
    const val REDUCED_MOTION_FROZEN_PHASE: Double = 0.25
    const val GOLDEN_RATIO: Double = 1.6180339887498949

    private fun clampUnit(value: Double, minVal: Double = 0.04, maxVal: Double = 0.96): Double =
        min(maxVal, max(minVal, value))

    fun effectivePhase(rawPhase: Double, reduceMotion: Boolean): Double {
        if (reduceMotion || !rawPhase.isFinite()) return REDUCED_MOTION_FROZEN_PHASE
        val wrapped = rawPhase - floor(rawPhase)
        return if (wrapped >= 1.0) 0.0 else max(0.0, wrapped)
    }

    fun auroraSilkRibbonPoints(
        layerIndex: Int,
        phase: Double,
        reduceMotion: Boolean = false,
        sampleCount: Int = 48
    ): List<SovereignFlowyPoint> {
        val p = effectivePhase(phase, reduceMotion)
        val count = max(8, sampleCount)
        val layer = max(0, layerIndex).toDouble()
        val tau = 2.0 * PI * p
        val baseY = 0.32 + layer * 0.17
        return List(count) { idx ->
            val t = idx.toDouble() / (count - 1).toDouble()
            val x = 0.04 + 0.92 * t
            val wave1 = 0.13 * sin(t * 2.0 * PI * (1.15 + 0.15 * layer) + tau + layer * 1.1)
            val wave2 = 0.055 * cos(t * 3.0 * PI - tau + layer * 2.0)
            SovereignFlowyPoint(x, clampUnit(baseY + wave1 + wave2, minVal = 0.06, maxVal = 0.94))
        }
    }

    fun sumiInkPetalContour(
        petalIndex: Int,
        petalCount: Int = 6,
        phase: Double,
        reduceMotion: Boolean = false,
        sampleCount: Int = 40
    ): List<SovereignFlowyPoint> {
        val p = effectivePhase(phase, reduceMotion)
        val total = max(3, petalCount)
        val count = max(12, sampleCount)
        val idxD = petalIndex.toDouble()
        val tau = 2.0 * PI * p
        val baseAngle = (idxD / total.toDouble()) * 2.0 * PI + 0.35 * sin(tau)
        val bloom = 0.80 + 0.14 * sin(tau + idxD * (PI / 3.0))
        val offsetDist = 0.165 * bloom
        val cx = 0.5 + offsetDist * cos(baseAngle)
        val cy = 0.5 + offsetDist * sin(baseAngle)
        val cosA = cos(baseAngle)
        val sinA = sin(baseAngle)
        return List(count) { i ->
            val theta = (i.toDouble() / count.toDouble()) * 2.0 * PI
            val rLocal = (0.145 * bloom) * (1.0 + 0.42 * cos(theta) + 0.12 * sin(2.0 * theta + idxD))
            val lx = rLocal * cos(theta) * 1.18
            val ly = rLocal * sin(theta) * 0.72
            val rx = cx + lx * cosA - ly * sinA
            val ry = cy + lx * sinA + ly * cosA
            SovereignFlowyPoint(clampUnit(rx), clampUnit(ry))
        }
    }

    fun moltenWaxSpiralPoints(
        strandIndex: Int,
        phase: Double,
        reduceMotion: Boolean = false,
        sampleCount: Int = 64
    ): List<SovereignFlowyPoint> {
        val p = effectivePhase(phase, reduceMotion)
        val count = max(16, sampleCount)
        val strand = max(0, strandIndex).toDouble()
        val tau = 2.0 * PI * p
        val turns = 2.1
        return List(count) { i ->
            val t = i.toDouble() / (count - 1).toDouble()
            val theta = strand * (2.0 * PI / 3.0) + t * turns * 2.0 * PI - tau
            val radius = 0.42 * (1.0 - 0.74 * t) + 0.018 * sin(6.0 * t * PI + tau + strand)
            SovereignFlowyPoint(
                clampUnit(0.5 + radius * cos(theta)),
                clampUnit(0.5 + radius * sin(theta))
            )
        }
    }

    fun celestialOrreryLissajousPoints(
        orbitIndex: Int,
        phase: Double,
        reduceMotion: Boolean = false,
        sampleCount: Int = 72
    ): List<SovereignFlowyPoint> {
        val p = effectivePhase(phase, reduceMotion)
        val count = max(24, sampleCount)
        val ratios = listOf(2.0 to 3.0, 3.0 to 5.0, 5.0 to 8.0)
        val idx = abs(orbitIndex) % ratios.size
        val (freqA, freqB) = ratios[idx]
        val amp = 0.38 - idx.toDouble() * 0.065
        val dir = if (idx % 2 == 0) 1.0 else -1.0
        val delta = (PI / 4.0) + PI * p * dir
        return List(count) { i ->
            val u = (i.toDouble() / count.toDouble()) * 2.0 * PI
            SovereignFlowyPoint(
                clampUnit(0.5 + amp * sin(freqA * u + delta)),
                clampUnit(0.5 + amp * sin(freqB * u))
            )
        }
    }

    fun celestialOrreryNode(
        orbitIndex: Int,
        phase: Double,
        reduceMotion: Boolean = false
    ): SovereignFlowyPoint {
        val p = effectivePhase(phase, reduceMotion)
        val ratios = listOf(2.0 to 3.0, 3.0 to 5.0, 5.0 to 8.0)
        val idx = abs(orbitIndex) % ratios.size
        val (freqA, freqB) = ratios[idx]
        val amp = 0.38 - idx.toDouble() * 0.065
        val dir = if (idx % 2 == 0) 1.0 else -1.0
        val delta = (PI / 4.0) + PI * p * dir
        val u = 2.0 * PI * p + idx.toDouble() * (2.0 * PI / 3.0)
        return SovereignFlowyPoint(
            clampUnit(0.5 + amp * sin(freqA * u + delta)),
            clampUnit(0.5 + amp * sin(freqB * u))
        )
    }

    fun prismCausticWavePoints(
        bandIndex: Int,
        phase: Double,
        reduceMotion: Boolean = false,
        sampleCount: Int = 56
    ): List<SovereignFlowyPoint> {
        val p = effectivePhase(phase, reduceMotion)
        val count = max(12, sampleCount)
        val band = max(0, bandIndex).toDouble()
        val tau = 2.0 * PI * p
        val centerY = 0.24 + band * 0.17
        return List(count) { i ->
            val t = i.toDouble() / (count - 1).toDouble()
            val x = 0.06 + 0.88 * t
            val caustic = 0.095 * sin(t * 3.0 * PI + tau + band * 0.85) * cos(t * 1.5 * PI - tau)
            val shimmer = 0.045 * sin(t * 5.0 * PI - tau + band * 1.4)
            SovereignFlowyPoint(x, clampUnit(centerY + caustic + shimmer, minVal = 0.06, maxVal = 0.94))
        }
    }

    fun kineticPaperFoldQuads(
        phase: Double,
        reduceMotion: Boolean = false
    ): List<SovereignFlowyQuad> {
        val p = effectivePhase(phase, reduceMotion)
        val unfold = 0.5 - 0.5 * cos(2.0 * PI * p)
        val shear = (1.0 - unfold) * 0.055
        val targets = listOf(
            doubleArrayOf(0.13, 0.15, 0.47, 0.46, -1.0),
            doubleArrayOf(0.53, 0.15, 0.87, 0.46, 1.0),
            doubleArrayOf(0.13, 0.54, 0.47, 0.85, -1.0),
            doubleArrayOf(0.53, 0.54, 0.87, 0.85, 1.0)
        )
        return targets.mapIndexed { idx, rect ->
            val tx0 = rect[0]
            val ty0 = rect[1]
            val tx1 = rect[2]
            val ty1 = rect[3]
            val side = rect[4]
            val foldBiasX = if (idx % 2 == 0) -0.11 else 0.11
            val foldBiasY = if (idx < 2) -0.10 else 0.10
            val fx0 = 0.5 + foldBiasX - 0.12
            val fx1 = 0.5 + foldBiasX + 0.12
            val fy0 = 0.5 + foldBiasY - 0.11
            val fy1 = 0.5 + foldBiasY + 0.11

            val x0 = fx0 + (tx0 - fx0) * unfold
            val x1 = fx1 + (tx1 - fx1) * unfold
            val y0 = fy0 + (ty0 - fy0) * unfold
            val y1 = fy1 + (ty1 - fy1) * unfold
            val s = shear * side
            SovereignFlowyQuad(
                p0 = SovereignFlowyPoint(clampUnit(x0 + s, 0.06, 0.94), clampUnit(y0 - abs(s) * 0.6, 0.06, 0.94)),
                p1 = SovereignFlowyPoint(clampUnit(x1 + s * 0.4, 0.06, 0.94), clampUnit(y0 + abs(s) * 0.4, 0.06, 0.94)),
                p2 = SovereignFlowyPoint(clampUnit(x1 - s, 0.06, 0.94), clampUnit(y1 + abs(s) * 0.6, 0.06, 0.94)),
                p3 = SovereignFlowyPoint(clampUnit(x0 - s * 0.4, 0.06, 0.94), clampUnit(y1 - abs(s) * 0.4, 0.06, 0.94))
            )
        }
    }

    fun samplePrimaryPath(
        style: SovereignLoadingCanvasStyle,
        phase: Double,
        reduceMotion: Boolean = false
    ): List<SovereignFlowyPoint> = when (style) {
        SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON ->
            auroraSilkRibbonPoints(layerIndex = 0, phase = phase, reduceMotion = reduceMotion)
        SovereignLoadingCanvasStyle.INK_SUMI_BLOOM ->
            sumiInkPetalContour(petalIndex = 0, phase = phase, reduceMotion = reduceMotion)
        SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR ->
            moltenWaxSpiralPoints(strandIndex = 0, phase = phase, reduceMotion = reduceMotion)
        SovereignLoadingCanvasStyle.CELESTIAL_ORRERY ->
            celestialOrreryLissajousPoints(orbitIndex = 0, phase = phase, reduceMotion = reduceMotion)
        SovereignLoadingCanvasStyle.PRISM_CAUSTIC_WAVE ->
            prismCausticWavePoints(bandIndex = 0, phase = phase, reduceMotion = reduceMotion)
        SovereignLoadingCanvasStyle.KINETIC_PAPER_FOLD ->
            kineticPaperFoldQuads(phase = phase, reduceMotion = reduceMotion).flatMap { it.vertices }
    }
}

// MARK: - 3. Jetpack Compose Artistic Flowy Waiting Screen (`SovereignFlowyLoadingScreen`)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SovereignFlowyLoadingScreen(
    context: SovereignWaitingContext,
    reduceMotion: Boolean = false,
    compact: Boolean = false,
    scrollable: Boolean = !compact,
    onCancel: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val style = context.style
    val surface = style.surfaceColor
    val ink = style.inkColor
    val muted = style.mutedColor
    val primary = style.primaryAccentColor
    val secondary = style.secondaryAccentColor
    val tertiary = style.tertiaryAccentColor

    val phase: Double = if (reduceMotion) {
        SovereignFlowyMath.REDUCED_MOTION_FROZEN_PHASE
    } else {
        val transition = rememberInfiniteTransition(label = "sovereign_flowy_${style.wireId}")
        val anim by transition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = style.cycleDurationMs, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "sovereign_flowy_phase"
        )
        SovereignFlowyMath.effectivePhase(anim.toDouble(), reduceMotion = false)
    }

    val shape = RoundedCornerShape(if (compact) 18.dp else 24.dp)
    Box(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(surface)
            .border(1.2.dp, primary.copy(alpha = 0.28f), shape)
            .testTag("sovereign_flowy_loading_${style.wireId}"),
        contentAlignment = Alignment.Center
    ) {
        val contentModifier = Modifier
            .widthIn(max = 560.dp)
            .fillMaxWidth()
            .let { if (scrollable) it.verticalScroll(rememberScrollState()) else it }
            .padding(if (compact) 14.dp else 22.dp)
        Column(
            modifier = contentModifier,
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(if (compact) 10.dp else 16.dp)
        ) {
            val canvasDesc = buildString {
                append("${style.displayName} waiting artwork. ")
                append(if (reduceMotion) "Static calm mode (Reduce Motion)." else "Animated generative artwork.")
            }
            Canvas(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(if (compact) 136.dp else 228.dp)
                    .clip(RoundedCornerShape(16.dp))
                    .background(surface)
                    .border(1.dp, ink.copy(alpha = 0.14f), RoundedCornerShape(16.dp))
                    .semantics { contentDescription = canvasDesc }
                    .testTag("sovereign_flowy_canvas_${style.wireId}")
            ) {
                drawSovereignFlowyArtwork(
                    style = style,
                    phase = phase,
                    reduceMotion = reduceMotion,
                    ink = ink,
                    primary = primary,
                    secondary = secondary,
                    tertiary = tertiary
                )
            }

            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = context.phaseTitle,
                    color = ink,
                    fontSize = if (compact) 17.sp else 20.sp,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = context.subtitle,
                    color = muted,
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                    textAlign = TextAlign.Center
                )
            }

            // Honest progress bar ONLY when real measured bytes are available
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .semantics { liveRegion = LiveRegionMode.Polite },
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                val frac = context.clampedProgressFraction
                if (frac != null) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(8.dp)
                            .clip(CircleShape)
                            .background(ink.copy(alpha = 0.14f))
                    ) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth(frac.toFloat().coerceIn(0.03f, 1f))
                                .height(8.dp)
                                .clip(CircleShape)
                                .background(primary)
                        )
                    }
                }
                Text(
                    text = context.honestProgressSummary,
                    color = muted,
                    fontSize = 12.sp,
                    fontFamily = FontFamily.Monospace,
                    textAlign = TextAlign.Center
                )
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                FlowyTelemetryPill(text = style.telemetryTag, ink = ink, accent = primary)
                FlowyTelemetryPill(
                    text = context.egressBadgeText,
                    ink = ink,
                    accent = if (context.zeroEgressVerified) secondary else tertiary
                )
                if (reduceMotion) {
                    FlowyTelemetryPill(text = "Reduce Motion · Static Calm", ink = ink, accent = tertiary)
                }
            }

            if (context.isCancellable || onCancel != null) {
                OutlinedButton(
                    onClick = { onCancel?.invoke() },
                    border = BorderStroke(1.2.dp, ink.copy(alpha = 0.34f)),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = ink.copy(alpha = 0.10f),
                        contentColor = ink
                    ),
                    shape = CircleShape,
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .testTag("sovereign_flowy_cancel_${style.wireId}")
                ) {
                    Text(text = "Cancel", fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
                }
            }
        }
    }
}

@Composable
private fun FlowyTelemetryPill(text: String, ink: Color, accent: Color) {
    Text(
        text = text,
        color = ink,
        fontSize = 11.sp,
        fontWeight = FontWeight.SemiBold,
        fontFamily = FontFamily.Monospace,
        modifier = Modifier
            .clip(CircleShape)
            .background(accent.copy(alpha = 0.18f))
            .border(1.dp, accent.copy(alpha = 0.45f), CircleShape)
            .padding(horizontal = 10.dp, vertical = 5.dp)
    )
}

private fun DrawScope.toPx(pt: SovereignFlowyPoint): Offset =
    Offset((pt.x * size.width).toFloat(), (pt.y * size.height).toFloat())

private fun DrawScope.toRadialPx(pt: SovereignFlowyPoint): Offset {
    val side = min(size.width, size.height)
    val ox = (size.width - side) * 0.5f
    val oy = (size.height - side) * 0.5f
    return Offset(ox + (pt.x * side).toFloat(), oy + (pt.y * side).toFloat())
}

private fun DrawScope.drawSovereignFlowyArtwork(
    style: SovereignLoadingCanvasStyle,
    phase: Double,
    reduceMotion: Boolean,
    ink: Color,
    primary: Color,
    secondary: Color,
    tertiary: Color
) {
    when (style) {
        SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON ->
            drawAuroraSilkRibbon(phase, reduceMotion, primary, secondary, tertiary)
        SovereignLoadingCanvasStyle.INK_SUMI_BLOOM ->
            drawInkSumiBloom(phase, reduceMotion, primary, secondary, tertiary)
        SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR ->
            drawMoltenWaxPour(phase, reduceMotion, ink, primary, secondary, tertiary)
        SovereignLoadingCanvasStyle.CELESTIAL_ORRERY ->
            drawCelestialOrrery(phase, reduceMotion, primary, secondary, tertiary)
        SovereignLoadingCanvasStyle.PRISM_CAUSTIC_WAVE ->
            drawPrismCausticWave(phase, reduceMotion, ink, primary, secondary, tertiary)
        SovereignLoadingCanvasStyle.KINETIC_PAPER_FOLD ->
            drawKineticPaperFold(phase, reduceMotion, ink, primary, secondary, tertiary)
    }
}

private fun DrawScope.drawAuroraSilkRibbon(
    phase: Double,
    reduceMotion: Boolean,
    primary: Color,
    secondary: Color,
    tertiary: Color
) {
    val colors = listOf(primary, secondary, tertiary)
    for (layer in 0 until 3) {
        val pts = SovereignFlowyMath.auroraSilkRibbonPoints(layer, phase, reduceMotion)
        if (pts.isEmpty()) continue
        val halfH = size.height * (0.075f - layer * 0.012f)
        val band = Path().apply {
            moveTo((pts.first().x * size.width).toFloat(), (pts.first().y * size.height).toFloat() - halfH)
            for (i in 1 until pts.size) {
                lineTo((pts[i].x * size.width).toFloat(), (pts[i].y * size.height).toFloat() - halfH)
            }
            for (i in pts.indices.reversed()) {
                lineTo((pts[i].x * size.width).toFloat(), (pts[i].y * size.height).toFloat() + halfH)
            }
            close()
        }
        drawPath(
            path = band,
            brush = Brush.linearGradient(
                colors = listOf(
                    colors[layer].copy(alpha = 0.08f),
                    colors[layer].copy(alpha = 0.42f),
                    colors[(layer + 1) % 3].copy(alpha = 0.14f)
                ),
                start = Offset(0f, size.height * 0.2f),
                end = Offset(size.width, size.height * 0.8f)
            )
        )
        val spine = Path().apply {
            val first = toPx(pts.first())
            moveTo(first.x, first.y)
            for (i in 1 until pts.size) {
                val p = toPx(pts[i])
                lineTo(p.x, p.y)
            }
        }
        drawPath(
            path = spine,
            color = colors[layer].copy(alpha = 0.88f),
            style = Stroke(width = 2.2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
        )
    }
}

private fun DrawScope.drawInkSumiBloom(
    phase: Double,
    reduceMotion: Boolean,
    primary: Color,
    secondary: Color,
    tertiary: Color
) {
    val colors = listOf(primary, secondary, tertiary)
    for (petalIdx in 0 until 6) {
        val contour = SovereignFlowyMath.sumiInkPetalContour(petalIdx, phase = phase, reduceMotion = reduceMotion)
        if (contour.isEmpty()) continue
        val path = Path().apply {
            val f = toRadialPx(contour.first())
            moveTo(f.x, f.y)
            for (i in 1 until contour.size) {
                val p = toRadialPx(contour[i])
                lineTo(p.x, p.y)
            }
            close()
        }
        val c = colors[petalIdx % colors.size]
        drawPath(path = path, color = c.copy(alpha = if (petalIdx % 2 == 0) 0.24f else 0.16f))
        drawPath(path = path, color = c.copy(alpha = 0.76f), style = Stroke(width = 1.4.dp.toPx()))
    }
    val center = Offset(size.width * 0.5f, size.height * 0.5f)
    val coreR = min(size.width, size.height) * 0.09f
    drawCircle(
        brush = Brush.radialGradient(
            colors = listOf(secondary.copy(alpha = 0.85f), primary.copy(alpha = 0.18f)),
            center = center,
            radius = coreR
        ),
        radius = coreR,
        center = center
    )
}

private fun DrawScope.drawMoltenWaxPour(
    phase: Double,
    reduceMotion: Boolean,
    ink: Color,
    primary: Color,
    secondary: Color,
    tertiary: Color
) {
    val center = Offset(size.width * 0.5f, size.height * 0.5f)
    val ringR = min(size.width, size.height) * 0.36f
    val colors = listOf(primary, secondary, tertiary)
    for (strand in 0 until 3) {
        val pts = SovereignFlowyMath.moltenWaxSpiralPoints(strand, phase, reduceMotion)
        if (pts.isEmpty()) continue
        val spiral = Path().apply {
            val f = toRadialPx(pts.first())
            moveTo(f.x, f.y)
            for (i in 1 until pts.size) {
                val p = toRadialPx(pts[i])
                lineTo(p.x, p.y)
            }
        }
        drawPath(
            path = spiral,
            color = colors[strand].copy(alpha = if (strand == 0) 0.90f else 0.72f),
            style = Stroke(
                width = (if (strand == 0) 5.5f else 3.5f).dp.toPx(),
                cap = StrokeCap.Round,
                join = StrokeJoin.Round
            )
        )
    }
    drawCircle(
        color = tertiary.copy(alpha = 0.75f),
        radius = ringR,
        center = center,
        style = Stroke(width = 2.2.dp.toPx())
    )
    val foxBox = min(size.width, size.height) * 0.44f
    val fx0 = center.x - foxBox * 0.5f
    val fy0 = center.y - foxBox * 0.5f
    val foxOutline = FoxWaxSealGeometry.foxHeadOutline
    if (foxOutline.isNotEmpty()) {
        val foxPath = Path().apply {
            moveTo(fx0 + (foxOutline.first().x * foxBox).toFloat(), fy0 + (foxOutline.first().y * foxBox).toFloat())
            for (i in 1 until foxOutline.size) {
                lineTo(fx0 + (foxOutline[i].x * foxBox).toFloat(), fy0 + (foxOutline[i].y * foxBox).toFloat())
            }
            close()
        }
        drawPath(path = foxPath, color = ink.copy(alpha = 0.22f))
        drawPath(path = foxPath, color = tertiary.copy(alpha = 0.85f), style = Stroke(width = 1.4.dp.toPx()))
    }
}

private fun DrawScope.drawCelestialOrrery(
    phase: Double,
    reduceMotion: Boolean,
    primary: Color,
    secondary: Color,
    tertiary: Color
) {
    val center = Offset(size.width * 0.5f, size.height * 0.5f)
    val outerR = min(size.width, size.height) * 0.44f
    drawCircle(
        color = primary.copy(alpha = 0.32f),
        radius = outerR,
        center = center,
        style = Stroke(
            width = 1.2.dp.toPx(),
            pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 4.dp.toPx()), 0f)
        )
    )
    drawCircle(
        color = tertiary.copy(alpha = 0.35f),
        radius = (outerR / SovereignFlowyMath.GOLDEN_RATIO).toFloat(),
        center = center,
        style = Stroke(width = 1.dp.toPx())
    )
    val colors = listOf(primary, secondary, tertiary)
    for (orbit in 0 until 3) {
        val pts = SovereignFlowyMath.celestialOrreryLissajousPoints(orbit, phase, reduceMotion)
        if (pts.isEmpty()) continue
        val loop = Path().apply {
            val f = toRadialPx(pts.first())
            moveTo(f.x, f.y)
            for (i in 1 until pts.size) {
                val p = toRadialPx(pts[i])
                lineTo(p.x, p.y)
            }
            close()
        }
        drawPath(
            path = loop,
            color = colors[orbit].copy(alpha = 0.74f),
            style = Stroke(width = (if (orbit == 0) 1.8f else 1.25f).dp.toPx())
        )
        val node = toRadialPx(SovereignFlowyMath.celestialOrreryNode(orbit, phase, reduceMotion))
        drawCircle(
            color = colors[orbit],
            radius = (if (orbit == 0) 4.8f else 3.6f).dp.toPx(),
            center = node
        )
    }
    drawCircle(color = primary, radius = 4.dp.toPx(), center = center)
}

private fun DrawScope.drawPrismCausticWave(
    phase: Double,
    reduceMotion: Boolean,
    ink: Color,
    primary: Color,
    secondary: Color,
    tertiary: Color
) {
    val colors = listOf(primary, secondary, tertiary, ink)
    val topLeft = Offset(size.width * 0.08f, size.height * 0.14f)
    val rectSize = Size(size.width * 0.84f, size.height * 0.72f)
    val corner = CornerRadius(14.dp.toPx(), 14.dp.toPx())
    drawRoundRect(
        brush = Brush.linearGradient(
            colors = listOf(primary.copy(alpha = 0.10f), secondary.copy(alpha = 0.08f), tertiary.copy(alpha = 0.10f)),
            start = topLeft,
            end = Offset(topLeft.x + rectSize.width, topLeft.y + rectSize.height)
        ),
        topLeft = topLeft,
        size = rectSize,
        cornerRadius = corner
    )
    drawRoundRect(
        color = ink.copy(alpha = 0.18f),
        topLeft = topLeft,
        size = rectSize,
        cornerRadius = corner,
        style = Stroke(width = 1.dp.toPx())
    )
    for (band in 0 until 4) {
        val pts = SovereignFlowyMath.prismCausticWavePoints(band, phase, reduceMotion)
        if (pts.isEmpty()) continue
        val wave = Path().apply {
            val f = toPx(pts.first())
            moveTo(f.x, f.y)
            for (i in 1 until pts.size) {
                val p = toPx(pts[i])
                lineTo(p.x, p.y)
            }
        }
        val c = colors[band % colors.size]
        drawPath(wave, color = c.copy(alpha = 0.24f), style = Stroke(width = 9.dp.toPx(), cap = StrokeCap.Round))
        drawPath(wave, color = c.copy(alpha = 0.90f), style = Stroke(width = 2.dp.toPx(), cap = StrokeCap.Round))
    }
}

private fun DrawScope.drawKineticPaperFold(
    phase: Double,
    reduceMotion: Boolean,
    ink: Color,
    primary: Color,
    secondary: Color,
    tertiary: Color
) {
    val quads = SovereignFlowyMath.kineticPaperFoldQuads(phase, reduceMotion)
    val tints = listOf(primary, secondary, tertiary, primary)
    val dash = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 3.dp.toPx()), 0f)
    quads.forEachIndexed { idx, q ->
        val p0 = toPx(q.p0)
        val p1 = toPx(q.p1)
        val p2 = toPx(q.p2)
        val p3 = toPx(q.p3)
        val poly = Path().apply {
            moveTo(p0.x, p0.y)
            lineTo(p1.x, p1.y)
            lineTo(p2.x, p2.y)
            lineTo(p3.x, p3.y)
            close()
        }
        val tint = tints[idx % tints.size]
        drawPath(poly, color = tint.copy(alpha = if (idx == 0) 0.28f else 0.19f))
        drawPath(poly, color = ink.copy(alpha = 0.62f), style = Stroke(width = 1.4.dp.toPx()))
        drawLine(
            color = tint.copy(alpha = 0.55f),
            start = p0,
            end = p2,
            strokeWidth = 1.dp.toPx(),
            pathEffect = dash
        )
    }
}

// MARK: - 4. All-6 Live Native Canvas Preview Gallery (`EXTRA_OPEN_LOADING_GALLERY`)

/**
 * Interactive preview gallery rendering all 6 native [SovereignFlowyLoadingScreen] canvases
 * for physical-device BrowserStack QA capture (0 B cloud egress, M3 >= 48dp targets, Reduce Motion safe).
 */
@Composable
fun SovereignFlowyLoadingGalleryScreen(
    initialSelectedStyle: SovereignLoadingCanvasStyle? = null,
    reduceMotion: Boolean = false,
    zeroEgressVerified: Boolean = false,
    osSocketPosture: String? = null,
    txAccountingBasis: String? = null,
    ledgerDegraded: Boolean = false,
    isNativeLedgerBacked: Boolean = false,
    measuredLoadedMiB: Double? = null,
    measuredTotalMiB: Double? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    var selectedStyle by remember(initialSelectedStyle) { mutableStateOf(initialSelectedStyle) }
    val strictlyVerifiedZero = zeroEgressVerified &&
        (osSocketPosture ?: "").trim().equals("measured_zero", ignoreCase = true) &&
        (txAccountingBasis ?: "").trim().equals("measured", ignoreCase = true) &&
        !ledgerDegraded &&
        isNativeLedgerBacked

    Surface(
        color = SelfwareColors.Canvas,
        contentColor = SelfwareColors.TextPrimary,
        modifier = modifier
            .fillMaxSize()
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .testTag("sovereign_flowy_loading_gallery")
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.Panel)
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp)
                ) {
                    Text(
                        text = "Sovereign Flowy Canvases",
                        fontSize = 18.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = if (strictlyVerifiedZero) {
                            "6 Live Native Waiting States · Measured 0\u00A0B Cloud"
                        } else {
                            "6 Live Native Waiting States · Egress Unmeasured"
                        },
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace,
                        color = SelfwareColors.TextSecondary
                    )
                }
                if (onClose != null) {
                    val doneInk = accessibleAccentInk(
                        accent = SelfwareColors.Accent,
                        background = SelfwareColors.Panel,
                        isDark = SelfwareColors.IsDark
                    )
                    TextButton(
                        onClick = onClose,
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("loading_gallery_close_button")
                    ) {
                        Text(
                            text = "Done",
                            fontSize = 15.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = doneInk
                        )
                    }
                }
            }

            HorizontalDivider(color = SelfwareColors.Hairline)

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt)
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                FilterChip(
                    selected = selectedStyle == null,
                    onClick = { selectedStyle = null },
                    label = {
                        Text(
                            text = "All 6",
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 12.sp
                        )
                    },
                    colors = FilterChipDefaults.filterChipColors(
                        containerColor = SelfwareColors.Panel,
                        labelColor = SelfwareColors.TextPrimary,
                        selectedContainerColor = SelfwareColors.Accent,
                        selectedLabelColor = contrastContentColor(SelfwareColors.Accent)
                    ),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .testTag("loading_gallery_tab_all")
                )
                SovereignLoadingCanvasStyle.entries.forEach { style ->
                    FilterChip(
                        selected = selectedStyle == style,
                        onClick = { selectedStyle = style },
                        label = {
                            Text(
                                text = style.displayName,
                                fontWeight = FontWeight.SemiBold,
                                fontSize = 12.sp
                            )
                        },
                        colors = FilterChipDefaults.filterChipColors(
                            containerColor = SelfwareColors.Panel,
                            labelColor = SelfwareColors.TextPrimary,
                            selectedContainerColor = SelfwareColors.Accent,
                            selectedLabelColor = contrastContentColor(SelfwareColors.Accent)
                        ),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("loading_gallery_tab_${style.wireId}")
                    )
                }
            }

            HorizontalDivider(color = SelfwareColors.Hairline)

            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(16.dp)
            ) {
                val focused = selectedStyle
                if (focused != null) {
                    val phase = SovereignLoadingRouter.phaseFor(focused)
                    val ctx = SovereignLoadingRouter.contextFor(
                        phase = phase,
                        loadedMiB = if (phase == SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ) measuredLoadedMiB else null,
                        totalMiB = if (phase == SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ) measuredTotalMiB else null,
                        zeroEgressVerified = strictlyVerifiedZero,
                        osSocketPosture = osSocketPosture,
                        txAccountingBasis = txAccountingBasis,
                        ledgerDegraded = ledgerDegraded,
                        isNativeLedgerBacked = isNativeLedgerBacked,
                        isCancellable = false
                    )
                    SovereignFlowyLoadingScreen(
                        context = ctx,
                        reduceMotion = reduceMotion,
                        compact = false,
                        scrollable = false
                    )
                } else {
                    SovereignLoadingRouter.galleryContexts(
                        measuredLoadedMiB = measuredLoadedMiB,
                        measuredTotalMiB = measuredTotalMiB,
                        zeroEgressVerified = strictlyVerifiedZero,
                        osSocketPosture = osSocketPosture,
                        txAccountingBasis = txAccountingBasis,
                        ledgerDegraded = ledgerDegraded,
                        isNativeLedgerBacked = isNativeLedgerBacked
                    ).forEach { ctx ->
                        SovereignFlowyLoadingScreen(
                            context = ctx,
                            reduceMotion = reduceMotion,
                            compact = false,
                            scrollable = false
                        )
                    }
                }
            }
        }
    }
}
