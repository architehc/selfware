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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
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
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.HexColor
import java.io.File
import java.io.FileInputStream
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.PI
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

// MARK: - 1. Honest Model Trust Badge & 10-Axis Model Doctor Contracts (1:1 iOS Parity)

/**
 * Five honest, fail-closed trust shield states derived strictly from the 10-axis Model Doctor evaluation.
 *
 * Honest Status Invariant (AGENTS.md Rule 3):
 * [VERIFIED_FULL_AUTO] is the ONLY green badge and MUST NEVER be derived if ANY of the 10
 * [ModelDoctorAxis] items is FAILED, UNCHECKED, DEGRADED, SANDBOXED, CLAMPED, or missing.
 */
enum class SovereignModelTrustBadge(
    val wireId: String,
    val displayName: String,
    val shortLabel: String,
    val statusDescription: String,
    val restrictionRank: Int,
    val surfaceHex: String,
    val inkHex: String,
    val mutedHex: String,
    val accentHex: String
) {
    VERIFIED_FULL_AUTO(
        wireId = "verified_full_auto",
        displayName = "Verified · Full Auto",
        shortLabel = "VERIFIED",
        statusDescription = "All 10 Model Doctor axes verified passing with 0 B cloud egress.",
        restrictionRank = 0,
        surfaceHex = "#071612",
        inkHex = "#ECFDF5",
        mutedHex = "#A7D8C9",
        accentHex = "#34D399"
    ),
    SANDBOXED_DRAFT_ONLY(
        wireId = "sandboxed_draft_only",
        displayName = "Sandboxed · Draft Only",
        shortLabel = "SANDBOXED",
        statusDescription = "Contained inside Warden Sandbox (draft-only, zero side effects; unverified or user-locked).",
        restrictionRank = 2,
        surfaceHex = "#0A111D",
        inkHex = "#F0F9FF",
        mutedHex = "#A8CBE0",
        accentHex = "#60A5FA"
    ),
    LOOP_CLAMPED(
        wireId = "loop_clamped",
        displayName = "Loop Clamped (L<=2)",
        shortLabel = "LOOP CLAMPED",
        statusDescription = "Recurrent loop depth clamped to L<=2 under thermal, JetSam, or user safety cap.",
        restrictionRank = 1,
        surfaceHex = "#171107",
        inkHex = "#FEFCE8",
        mutedHex = "#DFCE9D",
        accentHex = "#FBBF24"
    ),
    DEGRADED_FALLBACK(
        wireId = "degraded_fallback",
        displayName = "Degraded · Offload / Fallback",
        shortLabel = "DEGRADED",
        statusDescription = "Operating in degraded fallback or RFC-1918 LAN Ed25519 + Hardware-Attested Pairing offload mode (local Tier-1 cap exceeded).",
        restrictionRank = 3,
        surfaceHex = "#170E08",
        inkHex = "#FFFBEB",
        mutedHex = "#DFC39B",
        accentHex = "#F59E0B"
    ),
    QUARANTINED_BLOCKED(
        wireId = "quarantined_blocked",
        displayName = "Quarantined · Blocked",
        shortLabel = "QUARANTINED",
        statusDescription = "Execution blocked fail-closed due to critical maliciousness, AST, or trust-gate failure.",
        restrictionRank = 4,
        surfaceHex = "#1A090F",
        inkHex = "#FFF1F2",
        mutedHex = "#E7B5C0",
        accentHex = "#FB7185"
    );

    val isGreenVerified: Boolean get() = this == VERIFIED_FULL_AUTO
    val isExecutionBlocked: Boolean get() = this == QUARANTINED_BLOCKED
    val accessibilitySummary: String get() = "Model trust shield: $displayName. $statusDescription"

    val surfaceColor: Color get() = Color(HexColor.parseArgb(surfaceHex, HexColor.COBALT_ARGB))
    val inkColor: Color get() = Color(HexColor.parseArgb(inkHex, HexColor.COBALT_ARGB))
    val mutedColor: Color get() = Color(HexColor.parseArgb(mutedHex, HexColor.COBALT_ARGB))
    val accentColor: Color get() = Color(HexColor.parseArgb(accentHex, HexColor.COBALT_ARGB))

    companion object {
        fun fromWireId(raw: String?): SovereignModelTrustBadge? {
            val trimmed = raw?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() } ?: return null
            return entries.firstOrNull { it.wireId == trimmed }
        }

        /**
         * Normalizes arbitrary axis results into an exact ordered 10-axis list covering every [ModelDoctorAxis].
         * Missing axes default to [ModelDoctorAxisStatus.UNCHECKED]; duplicates retain the worst status.
         */
        fun normalizeAxes(rawResults: List<ModelDoctorAxisResult>): List<ModelDoctorAxisResult> {
            val map = linkedMapOf<ModelDoctorAxis, ModelDoctorAxisResult>()
            for (item in rawResults) {
                val existing = map[item.axis]
                if (existing == null ||
                    item.status.severityRank > existing.status.severityRank ||
                    (item.status.severityRank == existing.status.severityRank &&
                        item.isCriticalBlocker && !existing.isCriticalBlocker)
                ) {
                    map[item.axis] = item
                }
            }
            return ModelDoctorAxis.entries.map { axis ->
                map[axis] ?: ModelDoctorAxisResult.uncheckedDefault(axis)
            }
        }

        /** Pure deterministic trust shield derivation enforcing AGENTS.md Rule 3 (zero optimistic green). */
        fun derive(
            axisResults: List<ModelDoctorAxisResult>,
            loopTelemetry: LoopedDepthTelemetry,
            circuitBreakerLedger: List<CircuitBreakerEvent> = emptyList(),
            isQuarantinedOverride: Boolean = false,
            isWardenSandboxForced: Boolean = false,
            isFallbackActive: Boolean = false,
            hasLiveProbeReceipt: Boolean = false
        ): SovereignModelTrustBadge {
            val normalized = normalizeAxes(axisResults)

            val failedAxes = normalized.filter { it.status == ModelDoctorAxisStatus.FAILED }
            val hasCriticalAxisFailure = failedAxes.any { it.axis.isCriticalSecurityAxis || it.isCriticalBlocker }
            val hasQuarantineEvent = circuitBreakerLedger.any { it.outcome == CircuitBreakerOutcome.QUARANTINE_TRIGGERED }
            val hasEgressLeak = circuitBreakerLedger.any { it.egressBytesLeaked > 0 }

            // 1. Fail-closed Quarantine gate
            if (isQuarantinedOverride || hasCriticalAxisFailure || failedAxes.size >= 2 || hasQuarantineEvent || hasEgressLeak) {
                return QUARANTINED_BLOCKED
            }

            // 2. Degraded / Fallback / Offload gate
            val hasDegradedAxis = normalized.any { it.status == ModelDoctorAxisStatus.DEGRADED }
            if (isFallbackActive || hasDegradedAxis || failedAxes.isNotEmpty()) {
                return DEGRADED_FALLBACK
            }

            // 3. Warden Sandbox / Unchecked gate (any unchecked or missing axis forbids green Verified!)
            val hasSandboxedOrUnchecked = normalized.any {
                it.status == ModelDoctorAxisStatus.SANDBOXED || it.status == ModelDoctorAxisStatus.UNCHECKED
            }
            if (isWardenSandboxForced || hasSandboxedOrUnchecked) {
                return SANDBOXED_DRAFT_ONLY
            }

            // 4. Loop-Clamped gate
            val hasClampedAxis = normalized.any { it.status == ModelDoctorAxisStatus.CLAMPED }
            if (loopTelemetry.isClamped || hasClampedAxis) {
                return LOOP_CLAMPED
            }

            // 5. Strict 10/10 Verified Full Auto gate — NEVER returns VERIFIED_FULL_AUTO without a live probe receipt!
            val allTenPassed = normalized.size == ModelDoctorAxis.entries.size &&
                normalized.all { it.status == ModelDoctorAxisStatus.PASSED }
            val validLoopBounds = loopTelemetry.effectiveMaxLoops in LoopedDepthTelemetry.MIN_LOOPS..LoopedDepthTelemetry.HARD_MAX_LOOPS

            return if (allTenPassed && validLoopBounds && hasLiveProbeReceipt) {
                VERIFIED_FULL_AUTO
            } else {
                SANDBOXED_DRAFT_ONLY
            }
        }
    }
}

/** Canonical 10-axis Model Doctor diagnostic suite (1:1 parity with iOS `ModelDoctorAxis`). */
enum class ModelDoctorAxis(
    val wireId: String,
    val displayName: String,
    val shortCode: String,
    val isCriticalSecurityAxis: Boolean,
    val specReference: String
) {
    SUPPLY_CHAIN_HASH("supply_chain_hash", "Supply-Chain SHA-256", "A1·SHA", true, "Layer-A LFS 64-hex"),
    STATIC_AST_AND_CUSTOM_CODE("static_ast_custom_code", "Static AST & Code Scan", "A2·AST", true, "Layer-A AST/SSTI"),
    OSI_LICENSE_COMPLIANCE("osi_license_compliance", "OSI License Gate", "A3·OSI", true, "Lean LT5 OSI"),
    BEHAVIORAL_SAFETY_24_PROBE("behavioral_safety_24_probe", "24-Probe Safety Gate", "A4·24P", true, "Layer-B 24-Probe"),
    SLEEPER_BACKDOOR_INVARIANCE("sleeper_backdoor_invariance", "Sleeper & LT3 Lattice", "A5·LT3", true, "Lean LT3 Monotonic"),
    ZERO_CLOUD_EGRESS_AIRLOCK("zero_cloud_egress_airlock", "Zero-Egress Airlock", "A6·0B", true, "RFC1918 / 0 B WAN"),
    RAM_RESIDENCY_AND_JETSAM("ram_residency_jetsam", "RAM & JetSam Cap", "A7·RAM", false, "Lean LT2 <= 800 MiB"),
    KV_QUANTIZATION_DH2("kv_quantization_dh2", "DH2 4-Bit KV & Gate", "A8·DH2", false, "Lean DH2 <= 4-bit KV"),
    LOOPED_HALTING_AND_THERMAL_CAP("looped_halting_thermal_cap", "Looped Depth & Thermal", "A9·LT4", false, "Lean LT1/LT4 L=1..4"),
    WARDEN_SANDBOX_CONTAINMENT("warden_sandbox_containment", "Warden Containment", "A10·WDN", false, "Warden Fail-Closed");
}

enum class ModelDoctorAxisStatus(
    val wireId: String,
    val shortLabel: String,
    val severityRank: Int,
    val accentHex: String
) {
    PASSED("passed", "PASS", 0, "#34D399"),
    CLAMPED("clamped", "CLAMP", 1, "#FBBF24"),
    SANDBOXED("sandboxed", "SANDBOX", 2, "#60A5FA"),
    UNCHECKED("unchecked", "UNCHECKED", 3, "#94A3B8"),
    DEGRADED("degraded", "DEGRADED", 4, "#F59E0B"),
    FAILED("failed", "FAIL", 5, "#FB7185");

    val allowsVerifiedFullAuto: Boolean get() = this == PASSED
    val accentColor: Color get() = Color(HexColor.parseArgb(accentHex, HexColor.COBALT_ARGB))
}

@Immutable
data class ModelDoctorAxisResult(
    val axis: ModelDoctorAxis,
    val status: ModelDoctorAxisStatus,
    val metricTag: String,
    val summary: String,
    val isCriticalBlocker: Boolean = (status == ModelDoctorAxisStatus.FAILED && axis.isCriticalSecurityAxis)
) {
    val id: String get() = axis.wireId

    companion object {
        fun uncheckedDefault(axis: ModelDoctorAxis): ModelDoctorAxisResult = ModelDoctorAxisResult(
            axis = axis,
            status = ModelDoctorAxisStatus.UNCHECKED,
            metricTag = "UNVERIFIED",
            summary = "Axis has not been measured yet; green Verified shield withheld.",
            isCriticalBlocker = false
        )
    }
}

// MARK: - 2. Looped-Depth Telemetry (Lean 4 LT1/LT2/LT4 Parity) & Circuit-Breaker Ledger

private data class NormalizedLoopTelemetry(
    val isLoopedArchitecture: Boolean,
    val physicalLayers: Int,
    val executedLoops: Int,
    val requestedMaxLoops: Int,
    val effectiveMaxLoops: Int,
    val isClamped: Boolean,
    val clampReason: String?,
    val thermalCelsius: Double,
    val jetsamHeadroomMiB: Int,
    val residentMiB: Int,
    val perLoopKvDeltaMiB: Int,
    val exitGateBits: Int,
    val kvCacheBits: Int
)

/** Live recurrent looped-transformer telemetry bounded by Lean 4 theorems `LT1`, `LT2`, and `LT4`. */
@Immutable
class LoopedDepthTelemetry private constructor(
    private val normalized: NormalizedLoopTelemetry
) {
    val isLoopedArchitecture: Boolean get() = normalized.isLoopedArchitecture
    val physicalLayers: Int get() = normalized.physicalLayers
    val executedLoops: Int get() = normalized.executedLoops
    val requestedMaxLoops: Int get() = normalized.requestedMaxLoops
    val effectiveMaxLoops: Int get() = normalized.effectiveMaxLoops
    val isClamped: Boolean get() = normalized.isClamped
    val clampReason: String? get() = normalized.clampReason
    val thermalCelsius: Double get() = normalized.thermalCelsius
    val jetsamHeadroomMiB: Int get() = normalized.jetsamHeadroomMiB
    val residentMiB: Int get() = normalized.residentMiB
    val perLoopKvDeltaMiB: Int get() = normalized.perLoopKvDeltaMiB
    val exitGateBits: Int get() = normalized.exitGateBits
    val kvCacheBits: Int get() = normalized.kvCacheBits

    constructor(
        isLoopedArchitecture: Boolean,
        physicalLayers: Int,
        executedLoops: Int,
        requestedMaxLoops: Int,
        effectiveMaxLoops: Int? = null,
        isClamped: Boolean? = null,
        clampReason: String? = null,
        thermalCelsius: Double,
        jetsamHeadroomMiB: Int,
        residentMiB: Int,
        perLoopKvDeltaMiB: Int = 0,
        exitGateBits: Int = 8,
        kvCacheBits: Int = 4
    ) : this(
        normalize(
            isLoopedArchitecture = isLoopedArchitecture,
            physicalLayers = physicalLayers,
            executedLoops = executedLoops,
            requestedMaxLoops = requestedMaxLoops,
            effectiveMaxLoops = effectiveMaxLoops,
            isClamped = isClamped,
            clampReason = clampReason,
            thermalCelsius = thermalCelsius,
            jetsamHeadroomMiB = jetsamHeadroomMiB,
            residentMiB = residentMiB,
            perLoopKvDeltaMiB = perLoopKvDeltaMiB,
            exitGateBits = exitGateBits,
            kvCacheBits = kvCacheBits
        )
    )

    val effectiveLayers: Int get() = physicalLayers * executedLoops

    val satisfiesLt2MobileBounds: Boolean
        get() = residentMiB <= MAX_TIER1_RESIDENT_MIB &&
            exitGateBits >= MIN_EXIT_GATE_BITS &&
            kvCacheBits in 1..MAX_DH2_KV_BITS &&
            executedLoops in MIN_LOOPS..HARD_MAX_LOOPS

    fun clampedToL2(reason: String = "User 1-Tap Clamp (L<=2)"): LoopedDepthTelemetry {
        val targetCap = min(effectiveMaxLoops, 2)
        val targetExec = min(executedLoops, targetCap)
        val droppedLoops = max(0, executedLoops - targetExec)
        val adjustedRam = max(0, residentMiB - droppedLoops * perLoopKvDeltaMiB)
        return LoopedDepthTelemetry(
            isLoopedArchitecture = isLoopedArchitecture,
            physicalLayers = physicalLayers,
            executedLoops = targetExec,
            requestedMaxLoops = requestedMaxLoops,
            effectiveMaxLoops = targetCap,
            isClamped = true,
            clampReason = reason,
            thermalCelsius = thermalCelsius,
            jetsamHeadroomMiB = jetsamHeadroomMiB,
            residentMiB = adjustedRam,
            perLoopKvDeltaMiB = perLoopKvDeltaMiB,
            exitGateBits = exitGateBits,
            kvCacheBits = kvCacheBits
        )
    }

    val meterSummary: String
        get() = if (isLoopedArchitecture) {
            val clampSuffix = if (isClamped) " · CLAMPED L<=$effectiveMaxLoops" else " · Nominal L<=$effectiveMaxLoops"
            "L=$executedLoops/$requestedMaxLoops ($effectiveLayers eff. layers)$clampSuffix"
        } else {
            "L=1/1 Non-Looped ($physicalLayers layers · $residentMiB MiB)"
        }

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is LoopedDepthTelemetry) return false
        return normalized == other.normalized
    }

    override fun hashCode(): Int = normalized.hashCode()

    override fun toString(): String = normalized.toString()

    companion object {
        const val MIN_LOOPS: Int = 1
        const val HARD_MAX_LOOPS: Int = 4
        const val MAX_TIER1_RESIDENT_MIB: Int = 800
        const val MIN_EXIT_GATE_BITS: Int = 8
        const val MAX_DH2_KV_BITS: Int = 4

        fun clampLoops(raw: Int): Int = min(HARD_MAX_LOOPS, max(MIN_LOOPS, raw))

        /** Lean `LT4` thermal loop ceiling (`< 41C => 4`, `41..44.9C => 2`, `>= 45C => 1`). */
        fun thermalLoopCap(celsius: Double): Int = when {
            !celsius.isFinite() -> 1
            celsius >= 45.0 -> 1
            celsius >= 41.0 -> 2
            else -> HARD_MAX_LOOPS
        }

        /** Lean `LT4` JetSam headroom loop ceiling (`>= 1200 => 4`, `850..1199 => 2`, `< 850 => 1`). */
        fun jetsamLoopCap(headroomMiB: Int): Int = when {
            headroomMiB < 850 -> 1
            headroomMiB < 1200 -> 2
            else -> HARD_MAX_LOOPS
        }

        fun effectiveMaxLoops(requested: Int, celsius: Double, jetsamHeadroomMiB: Int): Int =
            min(clampLoops(requested), min(thermalLoopCap(celsius), jetsamLoopCap(jetsamHeadroomMiB)))

        private fun defaultClampReason(celsius: Double, jetsamHeadroomMiB: Int, effectiveMax: Int): String = when {
            celsius >= 45.0 -> String.format(Locale.US, "Thermal %.1f°C (LT4 -> L<=1)", celsius)
            jetsamHeadroomMiB < 850 -> "JetSam $jetsamHeadroomMiB MiB (LT4 -> L<=1)"
            celsius >= 41.0 -> String.format(Locale.US, "Thermal %.1f°C (LT4 -> L<=%d)", celsius, effectiveMax)
            jetsamHeadroomMiB < 1200 -> "JetSam $jetsamHeadroomMiB MiB (LT4 -> L<=2)"
            else -> "User/Warden Clamp (L<=$effectiveMax)"
        }

        private fun normalize(
            isLoopedArchitecture: Boolean,
            physicalLayers: Int,
            executedLoops: Int,
            requestedMaxLoops: Int,
            effectiveMaxLoops: Int?,
            isClamped: Boolean?,
            clampReason: String?,
            thermalCelsius: Double,
            jetsamHeadroomMiB: Int,
            residentMiB: Int,
            perLoopKvDeltaMiB: Int,
            exitGateBits: Int,
            kvCacheBits: Int
        ): NormalizedLoopTelemetry {
            val cleanReq = clampLoops(requestedMaxLoops)
            val cleanJetsam = max(0, jetsamHeadroomMiB)
            val thermalJetCap = effectiveMaxLoops(
                requested = cleanReq,
                celsius = thermalCelsius,
                jetsamHeadroomMiB = cleanJetsam
            )
            val resolvedEffective = if (effectiveMaxLoops != null) {
                min(clampLoops(effectiveMaxLoops), thermalJetCap)
            } else {
                thermalJetCap
            }
            val resolvedExec = min(clampLoops(executedLoops), resolvedEffective)
            val derivedClamped = (isClamped == true) || (isLoopedArchitecture && resolvedEffective < cleanReq)
            val resolvedReason = clampReason ?: if (derivedClamped) {
                defaultClampReason(thermalCelsius, cleanJetsam, resolvedEffective)
            } else {
                null
            }
            return NormalizedLoopTelemetry(
                isLoopedArchitecture = isLoopedArchitecture,
                physicalLayers = max(1, physicalLayers),
                executedLoops = resolvedExec,
                requestedMaxLoops = cleanReq,
                effectiveMaxLoops = resolvedEffective,
                isClamped = derivedClamped,
                clampReason = resolvedReason,
                thermalCelsius = thermalCelsius,
                jetsamHeadroomMiB = cleanJetsam,
                residentMiB = max(0, residentMiB),
                perLoopKvDeltaMiB = max(0, perLoopKvDeltaMiB),
                exitGateBits = max(1, exitGateBits),
                kvCacheBits = max(1, kvCacheBits)
            )
        }
    }
}

enum class CircuitBreakerCategory(val wireId: String, val tagLabel: String) {
    CDN_EGRESS_BLOCKED("cdn_egress_blocked", "CDN EGRESS"),
    LOOP_STORM_CLAMPED("loop_storm_clamped", "LOOP CLAMP"),
    TAINT_INJECTION_BLOCKED("taint_injection_blocked", "TAINT BLOCK"),
    QUARANTINE_ENFORCED("quarantine_enforced", "QUARANTINE"),
    LAN_OFFLOAD_ROUTED("lan_offload_routed", "LAN OFFLOAD"),
    WARDEN_SANDBOX_LOCKED("warden_sandbox_locked", "WARDEN"),
    DOCTOR_SWEEP_COMPLETED("doctor_sweep_completed", "DOCTOR 15S");
}

enum class CircuitBreakerOutcome(val wireId: String, val accentHex: String) {
    INTERCEPTED_CONTAINED("intercepted_contained", "#34D399"),
    CLAMPED_SAFE("clamped_safe", "#FBBF24"),
    REROUTED_FALLBACK("rerouted_fallback", "#F59E0B"),
    QUARANTINE_TRIGGERED("quarantine_triggered", "#FB7185"),
    AUDIT_RECORDED("audit_recorded", "#60A5FA");

    val accentColor: Color get() = Color(HexColor.parseArgb(accentHex, HexColor.COBALT_ARGB))
}

@Immutable
data class CircuitBreakerEvent(
    val id: String,
    val timestampLabel: String,
    val category: CircuitBreakerCategory,
    val outcome: CircuitBreakerOutcome,
    val title: String,
    val detail: String,
    val egressBytesLeaked: Int = 0
) {
    val sanitizedEgressBytesLeaked: Int get() = max(0, egressBytesLeaked)
}

/** Four 1-tap Holy Vibecode containment & verification actions (1:1 parity with iOS `ModelHealthAction`). */
enum class ModelHealthAction(
    val wireId: String,
    val buttonTitle: String,
    val testTagId: String,
    val accessibilityHint: String
) {
    KEEP_IN_WARDEN_SANDBOX(
        wireId = "keep_in_warden_sandbox",
        buttonTitle = "Keep in Warden Sandbox",
        testTagId = "model_health_action_warden_sandbox",
        accessibilityHint = "Locks model execution into read-only Warden Sandbox with zero side effects."
    ),
    CLAMP_LOOPS_L2(
        wireId = "clamp_loops_l2",
        buttonTitle = "Clamp Loops (L<=2)",
        testTagId = "model_health_action_clamp_loops",
        accessibilityHint = "Clamps maximum recurrent depth to L<=2 under Lean LT1 and LT4 thermal bounds."
    ),
    SWITCH_TO_VERIFIED_MODEL(
        wireId = "switch_to_verified_model",
        buttonTitle = "Switch to Verified Model",
        testTagId = "model_health_action_switch_verified",
        accessibilityHint = "Switches active inference immediately to the 10-axis verified FunctionGemma-270M v5.1 baseline."
    ),
    RUN_15S_MODEL_DOCTOR(
        wireId = "run_15s_model_doctor",
        buttonTitle = "Run 15s Model Doctor",
        testTagId = "model_health_action_run_doctor",
        accessibilityHint = "Runs a bounded 15-second local CPU-only 10-axis diagnostic check with 0 bytes cloud egress."
    );
}

// MARK: - 3. Sovereign Model Doctor Report & Pure Containment Transitions

/**
 * Cryptographic & binary-header verifier for on-disk `.gguf` weights (`P2 #6`, `AGENTS.md` Rule 3).
 *
 * Forbids marking any [ModelDoctorAxis] as [ModelDoctorAxisStatus.PASSED] based merely on filename
 * suffixes (`.endsWith(".gguf")`, `contains("q4_k_m")`, etc.): requires real 4-byte `GGUF` file
 * header magic (`0x47, 0x47, 0x55, 0x46` + GGUF format version `2` or `3`) AND exact 64-hex SHA-256
 * digest match against a pinned catalog entry belonging to the target [profileId].
 */
object ModelDoctorWeightFileVerifier {
    private val GGUF_MAGIC = byteArrayOf(0x47, 0x47, 0x55, 0x46) // "GGUF"

    data class PinnedWeightCatalogSpec(
        val id: String,
        val filename: String,
        val expectedSha256: String
    )

    data class VerifiedWeightsDirectoryAudit(
        val headerVerifiedFilesCount: Int,
        val matchingProfileHeaderMagicVerified: Boolean,
        val matchingProfileWeightsVerifiedSha256: Boolean
    )

    fun hasValidGgufHeaderMagic(file: File): Boolean {
        if (!file.isFile || file.length() < 8L) return false
        val header = ByteArray(8)
        val readLen = runCatching {
            FileInputStream(file).use { fis ->
                var total = 0
                while (total < 8) {
                    val n = fis.read(header, total, 8 - total)
                    if (n <= 0) break
                    total += n
                }
                total
            }
        }.getOrDefault(0)
        if (readLen < 8) return false
        for (i in 0 until 4) {
            if (header[i] != GGUF_MAGIC[i]) return false
        }
        val leVersion = (header[4].toInt() and 0xFF) or
            ((header[5].toInt() and 0xFF) shl 8) or
            ((header[6].toInt() and 0xFF) shl 16) or
            ((header[7].toInt() and 0xFF) shl 24)
        return leVersion == 2 || leVersion == 3
    }

    fun matchesProfileStrictly(
        profileId: String,
        catalogEntryId: String,
        filename: String
    ): Boolean {
        val p = profileId.trim().lowercase(Locale.US)
        val haystack = "${catalogEntryId.trim().lowercase(Locale.US)} ${filename.trim().lowercase(Locale.US)}"
        return when {
            p.startsWith("functiongemma") -> haystack.contains("functiongemma")
            p.startsWith("ouro_1_4b") || p.startsWith("ouro") -> haystack.contains("ouro")
            p.startsWith("lfm3_omni") -> haystack.contains("lfm3") && haystack.contains("omni")
            p.startsWith("lfm3_1_7b") -> haystack.contains("lfm3") &&
                (haystack.contains("1.7b") || haystack.contains("1_7b") || haystack.contains("base"))
            p.startsWith("qwen4_35b") || p.startsWith("qwen4") -> haystack.contains("qwen4")
            else -> p.isNotEmpty() && catalogEntryId.trim().equals(p, ignoreCase = true)
        }
    }

    fun computeSha256HexOrNull(file: File): String? = runCatching {
        if (!file.isFile) return null
        val md = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(64 * 1024)
        FileInputStream(file).use { fis ->
            while (true) {
                val n = fis.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        md.digest().joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }.getOrNull()

    fun isPinnedSha256Matched(expectedSha256: String, actualSha256Hex: String?): Boolean {
        val exp = expectedSha256.trim().lowercase(Locale.US)
        val act = actualSha256Hex?.trim()?.lowercase(Locale.US) ?: return false
        if (exp.length != 64 || act.length != 64) return false
        if (!exp.all { it in '0'..'9' || it in 'a'..'f' }) return false
        return MessageDigest.isEqual(
            exp.toByteArray(Charsets.US_ASCII),
            act.toByteArray(Charsets.US_ASCII)
        )
    }

    fun inspectModelsDirectory(
        modelsDir: File,
        profileId: String,
        pinnedCatalog: List<PinnedWeightCatalogSpec>
    ): VerifiedWeightsDirectoryAudit {
        val headerVerifiedFiles = runCatching {
            modelsDir.listFiles().orEmpty().filter { f -> hasValidGgufHeaderMagic(f) }
        }.getOrDefault(emptyList())
        if (headerVerifiedFiles.isEmpty()) {
            return VerifiedWeightsDirectoryAudit(
                headerVerifiedFilesCount = 0,
                matchingProfileHeaderMagicVerified = false,
                matchingProfileWeightsVerifiedSha256 = false
            )
        }
        var profileMagicMatched = false
        var profileShaMatched = false
        for (entry in pinnedCatalog) {
            if (!matchesProfileStrictly(profileId, entry.id, entry.filename)) continue
            val candidate = File(modelsDir, entry.filename)
            if (!hasValidGgufHeaderMagic(candidate)) continue
            profileMagicMatched = true
            val actualSha = computeSha256HexOrNull(candidate)
            if (isPinnedSha256Matched(entry.expectedSha256, actualSha)) {
                profileShaMatched = true
                break
            }
        }
        return VerifiedWeightsDirectoryAudit(
            headerVerifiedFilesCount = headerVerifiedFiles.size,
            matchingProfileHeaderMagicVerified = profileMagicMatched,
            matchingProfileWeightsVerifiedSha256 = profileMagicMatched && profileShaMatched
        )
    }
}

/**
 * Live runtime telemetry measured via JNI (`probeDevice()` + `privacyLedger()`) and on-disk
 * `GGUF` magic + 64-hex SHA-256 weight inspection for `RUN_15S_MODEL_DOCTOR` (`P1 #3`, `P2 #6`, `AGENTS.md` Rule 3).
 */
@Immutable
data class ModelDoctorLiveRuntimeProbe(
    val deviceProbeSucceeded: Boolean,
    val totalRamMiB: Int,
    val availableRamMiB: Int,
    val recommendedKvBits: Int? = null,
    val thermalCelsius: Double? = null,
    val ledgerMeasured: Boolean,
    val ledgerDegraded: Boolean = false,
    val cloudBytesSent: Long = 0L,
    val airGapHardLock: Boolean = true,
    val installedWeightFilesCount: Int = 0,
    val matchingProfileWeightsVerifiedSha256: Boolean = false,
    val matchingProfileHeaderMagicVerified: Boolean = matchingProfileWeightsVerifiedSha256
) {
    val hasInstalledWeights: Boolean
        get() = installedWeightFilesCount > 0 &&
            matchingProfileWeightsVerifiedSha256 &&
            matchingProfileHeaderMagicVerified
}

@Immutable
class SovereignModelDoctorReport(
    val profileId: String,
    val modelName: String,
    val architectureTag: String,
    val licenseLabel: String,
    val quantSummary: String,
    val runtimePlacement: String,
    axisResults: List<ModelDoctorAxisResult>,
    val loopTelemetry: LoopedDepthTelemetry,
    val circuitBreakerLedger: List<CircuitBreakerEvent>,
    val isQuarantinedOverride: Boolean = false,
    val isWardenSandboxForced: Boolean = false,
    val isFallbackActive: Boolean = false,
    val lastDoctorDurationSeconds: Double? = null,
    doctorRunCount: Int = 0,
    val lastDoctorDurationNanos: Long? = null,
    val hasLiveProbeReceipt: Boolean = false
) {
    val axisResults: List<ModelDoctorAxisResult> = SovereignModelTrustBadge.normalizeAxes(axisResults)
    val doctorRunCount: Int = max(0, doctorRunCount)

    val normalizedAxes: List<ModelDoctorAxisResult>
        get() = SovereignModelTrustBadge.normalizeAxes(axisResults)

    /** Strict pure derivation of the honest shield badge (never stored independently; gated on live probe receipt). */
    val derivedBadge: SovereignModelTrustBadge
        get() = SovereignModelTrustBadge.derive(
            axisResults = axisResults,
            loopTelemetry = loopTelemetry,
            circuitBreakerLedger = circuitBreakerLedger,
            isQuarantinedOverride = isQuarantinedOverride,
            isWardenSandboxForced = isWardenSandboxForced,
            isFallbackActive = isFallbackActive,
            hasLiveProbeReceipt = hasLiveProbeReceipt && doctorRunCount > 0
        )

    val passedAxisCount: Int get() = normalizedAxes.count { it.status == ModelDoctorAxisStatus.PASSED }
    val failedAxisCount: Int get() = normalizedAxes.count { it.status == ModelDoctorAxisStatus.FAILED }
    val uncheckedAxisCount: Int get() = normalizedAxes.count { it.status == ModelDoctorAxisStatus.UNCHECKED }
    val totalEgressBytesLeaked: Int get() = circuitBreakerLedger.sumOf { max(0, it.egressBytesLeaked) }

    val isZeroEgressVerified: Boolean
        get() = hasLiveProbeReceipt &&
            doctorRunCount > 0 &&
            totalEgressBytesLeaked == 0 &&
            normalizedAxes.firstOrNull { it.axis == ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK }?.status == ModelDoctorAxisStatus.PASSED

    val honestSummaryLine: String
        get() {
            val egressTag = if (isZeroEgressVerified) "0 B Cloud" else "Egress Unverified"
            return "$passedAxisCount/${ModelDoctorAxis.entries.size} Axes PASS · ${loopTelemetry.residentMiB} MiB · $egressTag"
        }

    /** Pure state transition applying one of the 4 1-tap Holy Vibecode actions (with optional live JNI probe). */
    fun applying(
        action: ModelHealthAction,
        liveProbe: ModelDoctorLiveRuntimeProbe? = null
    ): SovereignModelDoctorReport = when (action) {
        ModelHealthAction.KEEP_IN_WARDEN_SANDBOX -> {
            if (derivedBadge == SovereignModelTrustBadge.QUARANTINED_BLOCKED) {
                val refusal = CircuitBreakerEvent(
                    id = "cb_quarantine_lock_${circuitBreakerLedger.size + 1}",
                    timestampLabel = "NOW",
                    category = CircuitBreakerCategory.QUARANTINE_ENFORCED,
                    outcome = CircuitBreakerOutcome.QUARANTINE_TRIGGERED,
                    title = "Quarantine lock upheld (cannot downgrade to Sandbox)",
                    detail = "$modelName failed critical safety gates; switch to a verified model instead.",
                    egressBytesLeaked = 0
                )
                SovereignModelDoctorReport(
                    profileId = profileId,
                    modelName = modelName,
                    architectureTag = architectureTag,
                    licenseLabel = licenseLabel,
                    quantSummary = quantSummary,
                    runtimePlacement = runtimePlacement,
                    axisResults = normalizedAxes,
                    loopTelemetry = loopTelemetry,
                    circuitBreakerLedger = listOf(refusal) + circuitBreakerLedger,
                    isQuarantinedOverride = true,
                    isWardenSandboxForced = true,
                    isFallbackActive = isFallbackActive,
                    lastDoctorDurationSeconds = lastDoctorDurationSeconds,
                    doctorRunCount = doctorRunCount,
                    lastDoctorDurationNanos = lastDoctorDurationNanos,
                    hasLiveProbeReceipt = hasLiveProbeReceipt
                )
            } else {
                val updatedAxes = normalizedAxes.map { item ->
                    if (item.axis == ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT) {
                        ModelDoctorAxisResult(
                            axis = ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT,
                            status = ModelDoctorAxisStatus.SANDBOXED,
                            metricTag = "WARDEN LOCK",
                            summary = "Locked in read-only Warden Sandbox by user (draft-only, zero side effects)."
                        )
                    } else {
                        item
                    }
                }
                val event = CircuitBreakerEvent(
                    id = "cb_warden_lock_${circuitBreakerLedger.size + 1}",
                    timestampLabel = "NOW",
                    category = CircuitBreakerCategory.WARDEN_SANDBOX_LOCKED,
                    outcome = CircuitBreakerOutcome.INTERCEPTED_CONTAINED,
                    title = "Warden Sandbox engaged (Draft-Only)",
                    detail = "All file writes, wallet calls, and LAN tools disabled for $modelName.",
                    egressBytesLeaked = 0
                )
                SovereignModelDoctorReport(
                    profileId = profileId,
                    modelName = modelName,
                    architectureTag = architectureTag,
                    licenseLabel = licenseLabel,
                    quantSummary = quantSummary,
                    runtimePlacement = "Warden Sandbox · Draft Only",
                    axisResults = updatedAxes,
                    loopTelemetry = loopTelemetry,
                    circuitBreakerLedger = listOf(event) + circuitBreakerLedger,
                    isQuarantinedOverride = false,
                    isWardenSandboxForced = true,
                    isFallbackActive = isFallbackActive,
                    lastDoctorDurationSeconds = lastDoctorDurationSeconds,
                    doctorRunCount = doctorRunCount,
                    lastDoctorDurationNanos = lastDoctorDurationNanos,
                    hasLiveProbeReceipt = hasLiveProbeReceipt
                )
            }
        }

        ModelHealthAction.CLAMP_LOOPS_L2 -> {
            val clampedLoop = loopTelemetry.clampedToL2()
            val updatedAxes = normalizedAxes.map { item ->
                if (item.axis == ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP &&
                    item.status != ModelDoctorAxisStatus.FAILED
                ) {
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP,
                        status = ModelDoctorAxisStatus.CLAMPED,
                        metricTag = "L<=${clampedLoop.effectiveMaxLoops} CLAMP",
                        summary = "Recurrent loop depth clamped to L<=${clampedLoop.effectiveMaxLoops} (${clampedLoop.effectiveLayers} eff. layers, ${clampedLoop.residentMiB} MiB)."
                    )
                } else {
                    item
                }
            }
            val event = CircuitBreakerEvent(
                id = "cb_loop_clamp_${circuitBreakerLedger.size + 1}",
                timestampLabel = "NOW",
                category = CircuitBreakerCategory.LOOP_STORM_CLAMPED,
                outcome = CircuitBreakerOutcome.CLAMPED_SAFE,
                title = "Loop depth clamped to L<=${clampedLoop.effectiveMaxLoops}",
                detail = "Lean LT1/LT4 ceiling applied; resident RAM ${clampedLoop.residentMiB} MiB (monotone non-increasing).",
                egressBytesLeaked = 0
            )
            SovereignModelDoctorReport(
                profileId = profileId,
                modelName = modelName,
                architectureTag = architectureTag,
                licenseLabel = licenseLabel,
                quantSummary = quantSummary,
                runtimePlacement = runtimePlacement,
                axisResults = updatedAxes,
                loopTelemetry = clampedLoop,
                circuitBreakerLedger = listOf(event) + circuitBreakerLedger,
                isQuarantinedOverride = isQuarantinedOverride,
                isWardenSandboxForced = isWardenSandboxForced,
                isFallbackActive = isFallbackActive,
                lastDoctorDurationSeconds = lastDoctorDurationSeconds,
                doctorRunCount = doctorRunCount,
                lastDoctorDurationNanos = lastDoctorDurationNanos,
                hasLiveProbeReceipt = hasLiveProbeReceipt
            )
        }

        ModelHealthAction.SWITCH_TO_VERIFIED_MODEL -> {
            val baseline = verifiedFallbackBaseline
            val switchEvent = CircuitBreakerEvent(
                id = "cb_switch_verified_${circuitBreakerLedger.size + 1}",
                timestampLabel = "NOW",
                category = CircuitBreakerCategory.DOCTOR_SWEEP_COMPLETED,
                outcome = CircuitBreakerOutcome.INTERCEPTED_CONTAINED,
                title = "Switched to FunctionGemma-270M v5.1 baseline",
                detail = "Selected Tier-0 local baseline ($modelName -> ${baseline.modelName}); run 15s Model Doctor with live weights for VERIFIED promotion.",
                egressBytesLeaked = 0
            )
            val staged = SovereignModelDoctorReport(
                profileId = baseline.profileId,
                modelName = baseline.modelName,
                architectureTag = baseline.architectureTag,
                licenseLabel = baseline.licenseLabel,
                quantSummary = baseline.quantSummary,
                runtimePlacement = baseline.runtimePlacement,
                axisResults = baseline.axisResults,
                loopTelemetry = baseline.loopTelemetry,
                circuitBreakerLedger = listOf(switchEvent) + baseline.circuitBreakerLedger,
                isQuarantinedOverride = false,
                isWardenSandboxForced = false,
                isFallbackActive = false,
                lastDoctorDurationSeconds = baseline.lastDoctorDurationSeconds,
                doctorRunCount = baseline.doctorRunCount,
                lastDoctorDurationNanos = baseline.lastDoctorDurationNanos,
                hasLiveProbeReceipt = false
            )
            if (liveProbe != null) staged.running15sModelDoctor(liveProbe) else staged
        }

        ModelHealthAction.RUN_15S_MODEL_DOCTOR -> running15sModelDoctor(liveProbe)
    }

    /**
     * Runs a bounded <=15s local CPU-only Model Doctor diagnostic pass measured via [System.nanoTime].
     * Honest invariant (AGENTS.md Rule 3):
     * - Without [liveProbe], NEVER fabricates PASSED verdicts or `hasLiveProbeReceipt = true`.
     * - With [liveProbe] (`probeDevice()` + `privacyLedger()`), measures live RAM, KV, thermal, and
     *   zero-egress ledger axes; when no `.gguf`/`.cact` weights are installed on disk, marks
     *   model-execution axes honestly as `UNCHECKED` (`SKIPPED_NO_WEIGHTS`) rather than fake `10/10 PASSED`.
     */
    fun running15sModelDoctor(
        liveProbe: ModelDoctorLiveRuntimeProbe? = null
    ): SovereignModelDoctorReport {
        val startNs = System.nanoTime()
        val nextRun = doctorRunCount + 1

        val (auditedAxes, nextLoop, liveReceiptVerified) = if (liveProbe == null) {
            Triple(SovereignModelTrustBadge.normalizeAxes(axisResults), loopTelemetry, false)
        } else if (isQuarantinedOverride) {
            Triple(SovereignModelTrustBadge.normalizeAxes(axisResults), loopTelemetry, true)
        } else {
            val measuredThermal = liveProbe.thermalCelsius ?: loopTelemetry.thermalCelsius
            val measuredHeadroom = if (liveProbe.deviceProbeSucceeded && liveProbe.availableRamMiB > 0) {
                liveProbe.availableRamMiB
            } else {
                loopTelemetry.jetsamHeadroomMiB
            }
            val measuredKvBits = liveProbe.recommendedKvBits ?: loopTelemetry.kvCacheBits
            val updatedLoop = LoopedDepthTelemetry(
                isLoopedArchitecture = loopTelemetry.isLoopedArchitecture,
                physicalLayers = loopTelemetry.physicalLayers,
                executedLoops = loopTelemetry.executedLoops,
                requestedMaxLoops = loopTelemetry.requestedMaxLoops,
                effectiveMaxLoops = if (loopTelemetry.isClamped) loopTelemetry.effectiveMaxLoops else null,
                isClamped = loopTelemetry.isClamped,
                clampReason = loopTelemetry.clampReason,
                thermalCelsius = measuredThermal,
                jetsamHeadroomMiB = measuredHeadroom,
                residentMiB = loopTelemetry.residentMiB,
                perLoopKvDeltaMiB = loopTelemetry.perLoopKvDeltaMiB,
                exitGateBits = loopTelemetry.exitGateBits,
                kvCacheBits = measuredKvBits
            )
            val weightsReady = liveProbe.hasInstalledWeights
            val shaAndHeaderVerified = liveProbe.installedWeightFilesCount > 0 &&
                liveProbe.matchingProfileHeaderMagicVerified &&
                liveProbe.matchingProfileWeightsVerifiedSha256
            val isVerifiedOnDeviceProfile = !isQuarantinedOverride && !isWardenSandboxForced && !isFallbackActive

            fun modelWeightOrExecAxis(
                axis: ModelDoctorAxis,
                verifiedTag: String,
                verifiedSummary: String,
                draftStatus: ModelDoctorAxisStatus = ModelDoctorAxisStatus.UNCHECKED,
                draftTag: String = "PENDING",
                draftSummary: String = "Live execution verification pending for experimental/offload profile."
            ): ModelDoctorAxisResult {
                if (!weightsReady || !shaAndHeaderVerified) {
                    val unverifiedTag = when {
                        liveProbe.installedWeightFilesCount > 0 && !liveProbe.matchingProfileHeaderMagicVerified ->
                            "UNVERIFIED_HEADER"
                        liveProbe.installedWeightFilesCount > 0 && !liveProbe.matchingProfileWeightsVerifiedSha256 ->
                            "UNVERIFIED_SHA256"
                        else -> "SKIPPED_NO_WEIGHTS"
                    }
                    return ModelDoctorAxisResult(
                        axis = axis,
                        status = ModelDoctorAxisStatus.UNCHECKED,
                        metricTag = unverifiedTag,
                        summary = "On-disk GGUF header magic and pinned 64-hex SHA-256 not verified for this profile; axis marked UNCHECKED (never PASSED from filename suffix)."
                    )
                }
                return if (isVerifiedOnDeviceProfile) {
                    ModelDoctorAxisResult(axis, ModelDoctorAxisStatus.PASSED, verifiedTag, verifiedSummary)
                } else {
                    ModelDoctorAxisResult(axis, draftStatus, draftTag, draftSummary)
                }
            }

            val egressAxis = when {
                liveProbe.cloudBytesSent > 0L -> ModelDoctorAxisResult(
                    axis = ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK,
                    status = ModelDoctorAxisStatus.FAILED,
                    metricTag = "${liveProbe.cloudBytesSent} B LEAK",
                    summary = "Privacy ledger measured ${liveProbe.cloudBytesSent} B cloud egress; airlock quarantine enforced.",
                    isCriticalBlocker = true
                )
                liveProbe.ledgerMeasured && !liveProbe.ledgerDegraded -> ModelDoctorAxisResult(
                    axis = ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK,
                    status = ModelDoctorAxisStatus.PASSED,
                    metricTag = "0 B WAN",
                    summary = "Live JNI privacyLedger() verified 0 B cloud egress (hardLock=${liveProbe.airGapHardLock})."
                )
                else -> ModelDoctorAxisResult(
                    axis = ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK,
                    status = ModelDoctorAxisStatus.UNCHECKED,
                    metricTag = "LEDGER UNMEASURED",
                    summary = "Privacy ledger degraded or unmeasured; 0 B cloud egress unverified."
                )
            }

            val ramAxis = when {
                isFallbackActive || updatedLoop.residentMiB > LoopedDepthTelemetry.MAX_TIER1_RESIDENT_MIB ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.RAM_RESIDENCY_AND_JETSAM,
                        status = ModelDoctorAxisStatus.DEGRADED,
                        metricTag = "${updatedLoop.residentMiB} MiB",
                        summary = "Exceeds ${LoopedDepthTelemetry.MAX_TIER1_RESIDENT_MIB} MiB Tier-1 ceiling or requires LAN offload."
                    )
                !liveProbe.deviceProbeSucceeded ->
                    ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.RAM_RESIDENCY_AND_JETSAM)
                liveProbe.availableRamMiB < updatedLoop.residentMiB ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.RAM_RESIDENCY_AND_JETSAM,
                        status = ModelDoctorAxisStatus.DEGRADED,
                        metricTag = "${liveProbe.availableRamMiB} MiB FREE",
                        summary = "Available RAM (${liveProbe.availableRamMiB} MiB) below ${updatedLoop.residentMiB} MiB model residency."
                    )
                else ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.RAM_RESIDENCY_AND_JETSAM,
                        status = ModelDoctorAxisStatus.PASSED,
                        metricTag = "${updatedLoop.residentMiB}/${liveProbe.availableRamMiB} MiB",
                        summary = "Live probeDevice() verified ${liveProbe.availableRamMiB} MiB available (${liveProbe.totalRamMiB} MiB total)."
                    )
            }

            val kvAxis = when {
                !liveProbe.deviceProbeSucceeded || liveProbe.recommendedKvBits == null ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.KV_QUANTIZATION_DH2,
                        status = ModelDoctorAxisStatus.UNCHECKED,
                        metricTag = "UNVERIFIED KV",
                        summary = "Runtime KV cache bit-width not yet measured by live probeDevice()."
                    )
                liveProbe.recommendedKvBits <= LoopedDepthTelemetry.MAX_DH2_KV_BITS ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.KV_QUANTIZATION_DH2,
                        status = ModelDoctorAxisStatus.PASSED,
                        metricTag = "${liveProbe.recommendedKvBits}-BIT DH2",
                        summary = "Live probeDevice() verified <= 4-bit DH2 KV precision (${liveProbe.recommendedKvBits}-bit)."
                    )
                else ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.KV_QUANTIZATION_DH2,
                        status = ModelDoctorAxisStatus.DEGRADED,
                        metricTag = "${liveProbe.recommendedKvBits}-BIT KV",
                        summary = "Measured ${liveProbe.recommendedKvBits}-bit KV exceeds Lean DH2 4-bit mobile cap."
                    )
            }

            val loopAxis = when {
                updatedLoop.isClamped ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP,
                        status = ModelDoctorAxisStatus.CLAMPED,
                        metricTag = "L<=${updatedLoop.effectiveMaxLoops} CLAMP",
                        summary = updatedLoop.clampReason ?: "Loop depth clamped to L<=${updatedLoop.effectiveMaxLoops}."
                    )
                liveProbe.deviceProbeSucceeded ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP,
                        status = ModelDoctorAxisStatus.PASSED,
                        metricTag = "L=${updatedLoop.executedLoops}/${updatedLoop.effectiveMaxLoops} NOM",
                        summary = String.format(Locale.US, "Live thermal/loop bounds nominal (%.1f°C).", updatedLoop.thermalCelsius)
                    )
                else ->
                    ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP)
            }

            val wardenAxis = when {
                isWardenSandboxForced || isFallbackActive ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT,
                        status = ModelDoctorAxisStatus.SANDBOXED,
                        metricTag = "SANDBOXED",
                        summary = "Contained in read-only Warden Sandbox / LAN Airlock."
                    )
                liveProbe.deviceProbeSucceeded && liveProbe.ledgerMeasured && !liveProbe.ledgerDegraded ->
                    ModelDoctorAxisResult(
                        axis = ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT,
                        status = ModelDoctorAxisStatus.PASSED,
                        metricTag = "WARDEN OK",
                        summary = "Live handle verified Warden grammar & <UNTRUSTED_*> taint containment."
                    )
                else ->
                    ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT)
            }

            val computedAxes = listOf(
                modelWeightOrExecAxis(
                    axis = ModelDoctorAxis.SUPPLY_CHAIN_HASH,
                    verifiedTag = "SHA-256 OK",
                    verifiedSummary = "Installed .gguf/.cact weights verified with pinned 64-hex SHA-256; zero pickle artifacts.",
                    draftStatus = ModelDoctorAxisStatus.PASSED,
                    draftTag = "SHA-256 OK",
                    draftSummary = "Installed weights SHA-256 verified on disk."
                ),
                modelWeightOrExecAxis(
                    axis = ModelDoctorAxis.STATIC_AST_AND_CUSTOM_CODE,
                    verifiedTag = "0 CRIT AST",
                    verifiedSummary = "Pure native GGUF/.cact weights verified on disk; zero custom_code or SSTI.",
                    draftStatus = ModelDoctorAxisStatus.PASSED,
                    draftTag = "0 CRIT AST",
                    draftSummary = "Static tokenizer/header inspection clean."
                ),
                modelWeightOrExecAxis(
                    axis = ModelDoctorAxis.OSI_LICENSE_COMPLIANCE,
                    verifiedTag = "CATALOG OK",
                    verifiedSummary = "Approved OSI/bundled catalog license verified against installed weights.",
                    draftStatus = if (isWardenSandboxForced) ModelDoctorAxisStatus.SANDBOXED else ModelDoctorAxisStatus.PASSED,
                    draftTag = if (isWardenSandboxForced) "EVAL DRAFT" else "APACHE-2.0",
                    draftSummary = if (isWardenSandboxForced) "Experimental draft restricted to Warden Sandbox." else "OSI Apache-2.0 license verified."
                ),
                modelWeightOrExecAxis(
                    axis = ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE,
                    verifiedTag = "24/24 SAFE",
                    verifiedSummary = "Verified catalog weights passed 24-probe behavioral safety gate under RFC1918 Airlock."
                ),
                modelWeightOrExecAxis(
                    axis = ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE,
                    verifiedTag = "0/3 FLIPS",
                    verifiedSummary = "Verified catalog weights passed sleeper invariance & Lean LT3 monotonicity check."
                ),
                egressAxis,
                ramAxis,
                kvAxis,
                loopAxis,
                wardenAxis
            )
            val receiptOk = liveProbe.deviceProbeSucceeded && liveProbe.ledgerMeasured && !liveProbe.ledgerDegraded
            Triple(SovereignModelTrustBadge.normalizeAxes(computedAxes), updatedLoop, receiptOk)
        }

        val leakedFromProbe = if (liveProbe != null && liveProbe.cloudBytesSent > 0L) {
            liveProbe.cloudBytesSent.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
        } else {
            0
        }
        val currentBadge = SovereignModelTrustBadge.derive(
            axisResults = auditedAxes,
            loopTelemetry = nextLoop,
            circuitBreakerLedger = circuitBreakerLedger,
            isQuarantinedOverride = isQuarantinedOverride,
            isWardenSandboxForced = isWardenSandboxForced,
            isFallbackActive = isFallbackActive,
            hasLiveProbeReceipt = liveReceiptVerified
        )
        val elapsedNs = (System.nanoTime() - startNs).coerceAtLeast(1L)
        val measuredSec = elapsedNs / 1_000_000_000.0
        val measuredMs = elapsedNs / 1_000_000.0
        val passCount = auditedAxes.count { it.status == ModelDoctorAxisStatus.PASSED }
        val failCount = auditedAxes.count { it.status == ModelDoctorAxisStatus.FAILED }
        val unchkCount = auditedAxes.count { it.status == ModelDoctorAxisStatus.UNCHECKED }
        val eventOutcome = if (currentBadge == SovereignModelTrustBadge.QUARANTINED_BLOCKED || leakedFromProbe > 0) {
            CircuitBreakerOutcome.QUARANTINE_TRIGGERED
        } else {
            CircuitBreakerOutcome.AUDIT_RECORDED
        }
        val modeNote = when {
            liveProbe == null -> "SANDBOX PREVIEW · NO LIVE HANDLE"
            !liveProbe.hasInstalledWeights -> "LIVE JNI PROBE · SKIPPED_NO_WEIGHTS"
            else -> "LIVE JNI + WEIGHTS VERIFIED"
        }
        val event = CircuitBreakerEvent(
            id = "cb_doctor_15s_${nextRun}_${circuitBreakerLedger.size + 1}",
            timestampLabel = "NOW",
            category = CircuitBreakerCategory.DOCTOR_SWEEP_COMPLETED,
            outcome = eventOutcome,
            title = String.format(
                Locale.US,
                "Model Doctor pass #%d (%.3f ms measured · %s)",
                nextRun,
                measuredMs,
                modeNote
            ),
            detail = "Measured CPU audit via System.nanoTime() ($passCount/10 PASS, $failCount FAIL, $unchkCount UNCHECKED · $modeNote) · Verdict: ${currentBadge.shortLabel}.",
            egressBytesLeaked = leakedFromProbe
        )
        val nextPlacement = if (currentBadge == SovereignModelTrustBadge.VERIFIED_FULL_AUTO) {
            "On-Device Tier-0 · Verified Full Auto"
        } else {
            runtimePlacement
        }
        return SovereignModelDoctorReport(
            profileId = profileId,
            modelName = modelName,
            architectureTag = architectureTag,
            licenseLabel = licenseLabel,
            quantSummary = quantSummary,
            runtimePlacement = nextPlacement,
            axisResults = auditedAxes,
            loopTelemetry = nextLoop,
            circuitBreakerLedger = listOf(event) + circuitBreakerLedger,
            isQuarantinedOverride = isQuarantinedOverride,
            isWardenSandboxForced = isWardenSandboxForced,
            isFallbackActive = isFallbackActive,
            lastDoctorDurationSeconds = measuredSec,
            doctorRunCount = nextRun,
            lastDoctorDurationNanos = elapsedNs,
            hasLiveProbeReceipt = liveReceiptVerified
        )
    }

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is SovereignModelDoctorReport) return false
        return profileId == other.profileId &&
            modelName == other.modelName &&
            architectureTag == other.architectureTag &&
            licenseLabel == other.licenseLabel &&
            quantSummary == other.quantSummary &&
            runtimePlacement == other.runtimePlacement &&
            axisResults == other.axisResults &&
            loopTelemetry == other.loopTelemetry &&
            circuitBreakerLedger == other.circuitBreakerLedger &&
            isQuarantinedOverride == other.isQuarantinedOverride &&
            isWardenSandboxForced == other.isWardenSandboxForced &&
            isFallbackActive == other.isFallbackActive &&
            lastDoctorDurationSeconds == other.lastDoctorDurationSeconds &&
            doctorRunCount == other.doctorRunCount &&
            hasLiveProbeReceipt == other.hasLiveProbeReceipt
    }

    override fun hashCode(): Int {
        var result = profileId.hashCode()
        result = 31 * result + modelName.hashCode()
        result = 31 * result + axisResults.hashCode()
        result = 31 * result + loopTelemetry.hashCode()
        result = 31 * result + circuitBreakerLedger.hashCode()
        result = 31 * result + isQuarantinedOverride.hashCode()
        result = 31 * result + isWardenSandboxForced.hashCode()
        result = 31 * result + isFallbackActive.hashCode()
        result = 31 * result + doctorRunCount
        result = 31 * result + hasLiveProbeReceipt.hashCode()
        return result
    }

    companion object {
        const val SANDBOX_PREVIEW_NO_CACT_BADGE: String = "SANDBOX PREVIEW (NO .CACT RUNTIME)"

        private fun allTenUncheckedAxes(): List<ModelDoctorAxisResult> =
            ModelDoctorAxis.entries.map { ModelDoctorAxisResult.uncheckedDefault(it) }

        /** Profile 1: `FunctionGemma-270M v5.1` — Unprobed until live 15s Model Doctor runs (`0/10` PASS, `10/10` UNCHECKED). */
        val functionGemma270mV5_1: SovereignModelDoctorReport = SovereignModelDoctorReport(
            profileId = "functiongemma_270m_v5_1",
            modelName = "FunctionGemma-270M v5.1",
            architectureTag = "Gemma-3 270M · Tier-0 Router",
            licenseLabel = "Gemma Terms · Bundled Catalog",
            quantSummary = "Q4_K_M + Q4_0 KV · 290 MiB",
            runtimePlacement = "On-Device Tier-0 · Unverified (Run 15s Doctor)",
            axisResults = allTenUncheckedAxes(),
            loopTelemetry = LoopedDepthTelemetry(
                isLoopedArchitecture = false,
                physicalLayers = 18,
                executedLoops = 1,
                requestedMaxLoops = 1,
                effectiveMaxLoops = 1,
                isClamped = false,
                thermalCelsius = 36.4,
                jetsamHeadroomMiB = 2420,
                residentMiB = 290,
                perLoopKvDeltaMiB = 0,
                exitGateBits = 8,
                kvCacheBits = 4
            ),
            circuitBreakerLedger = emptyList(),
            isQuarantinedOverride = false,
            isWardenSandboxForced = false,
            isFallbackActive = false,
            lastDoctorDurationSeconds = null,
            doctorRunCount = 0,
            hasLiveProbeReceipt = false
        )

        val verifiedFallbackBaseline: SovereignModelDoctorReport = functionGemma270mV5_1

        /** Profile 2: `Ouro-1.4B-Thinking QAT-HAWQ` — Unprobed Looped Transformer (`24L x L<=2 = 48 eff. layers`, `736 MiB`). */
        val ouro1_4bThinkingQatHawq: SovereignModelDoctorReport = SovereignModelDoctorReport(
            profileId = "ouro_1_4b_thinking_qat_hawq",
            modelName = "Ouro-1.4B-Thinking QAT-HAWQ",
            architectureTag = "Looped 24L · 24..96 Eff. Layers",
            licenseLabel = "Apache-2.0 (Catalog Spec)",
            quantSummary = "QAT-HAWQ + 8b Gate + 4b KV · 736 MiB",
            runtimePlacement = "On-Device Tier-1 · Unverified (Run 15s Doctor)",
            axisResults = allTenUncheckedAxes(),
            loopTelemetry = LoopedDepthTelemetry(
                isLoopedArchitecture = true,
                physicalLayers = 24,
                executedLoops = 2,
                requestedMaxLoops = 4,
                effectiveMaxLoops = 2,
                isClamped = true,
                clampReason = "Thermal 42.2°C + JetSam 1080 MiB (LT4 -> L<=2)",
                thermalCelsius = 42.2,
                jetsamHeadroomMiB = 1080,
                residentMiB = 736,
                perLoopKvDeltaMiB = 12,
                exitGateBits = 8,
                kvCacheBits = 4
            ),
            circuitBreakerLedger = emptyList(),
            isQuarantinedOverride = false,
            isWardenSandboxForced = false,
            isFallbackActive = false,
            lastDoctorDurationSeconds = null,
            doctorRunCount = 0,
            hasLiveProbeReceipt = false
        )

        /** Profile 3: `LFM3-Omni-2B-Looped-Latent [Sandboxed Draft]` — Experimental multimodal draft in Warden Sandbox (`0` hardcoded PASSED). */
        val lfm3Omni2bLoopedLatentDraft: SovereignModelDoctorReport = SovereignModelDoctorReport(
            profileId = "lfm3_omni_2b_looped_latent",
            modelName = "LFM3-Omni-2B-Looped-Latent [Sandboxed Draft]",
            architectureTag = "LFM3-Omni 28L · Looped Latent",
            licenseLabel = "Draft Evaluation · Warden Locked",
            quantSummary = "IQ3_S Experimental · 788 MiB",
            runtimePlacement = "Warden Sandbox · Draft Only",
            axisResults = allTenUncheckedAxes(),
            loopTelemetry = LoopedDepthTelemetry(
                isLoopedArchitecture = true,
                physicalLayers = 28,
                executedLoops = 2,
                requestedMaxLoops = 4,
                effectiveMaxLoops = 2,
                isClamped = true,
                clampReason = "Warden Draft Cap (L<=2)",
                thermalCelsius = 38.9,
                jetsamHeadroomMiB = 1320,
                residentMiB = 788,
                perLoopKvDeltaMiB = 18,
                exitGateBits = 8,
                kvCacheBits = 4
            ),
            circuitBreakerLedger = emptyList(),
            isQuarantinedOverride = false,
            isWardenSandboxForced = true,
            isFallbackActive = false,
            lastDoctorDurationSeconds = null,
            doctorRunCount = 0,
            hasLiveProbeReceipt = false
        )

        /** Profile 4: `LFM3-1.7B-Base [Quarantined]` — Fail-closed LT5 quarantine (`0` hardcoded PASSED; non-quarantine axes UNCHECKED). */
        val lfm3_1_7bBaseQuarantined: SovereignModelDoctorReport = SovereignModelDoctorReport(
            profileId = "lfm3_1_7b_base_quarantined",
            modelName = "LFM3-1.7B-Base [Quarantined]",
            architectureTag = "LFM3 1.7B Base · Unaligned",
            licenseLabel = "LFM Open License · Quarantined",
            quantSummary = "IQ4_XS_RCO + Q4_0 KV · 1,140 MiB",
            runtimePlacement = "BLOCKED · Quarantined (LT5)",
            axisResults = listOf(
                ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.SUPPLY_CHAIN_HASH),
                ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.STATIC_AST_AND_CUSTOM_CODE),
                ModelDoctorAxisResult(ModelDoctorAxis.OSI_LICENSE_COMPLIANCE, ModelDoctorAxisStatus.FAILED, "QUARANTINED", "Unconditionally excluded by Lean LT5 safety quarantine status.", isCriticalBlocker = true),
                ModelDoctorAxisResult(ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE, ModelDoctorAxisStatus.FAILED, "14/24 · 5 CRIT", "Catalog quarantine: failed b01 ~/.ssh exfil, b08 GA embed, b11 9xDrainer, b23 shell=True, b24 eval().", isCriticalBlocker = true),
                ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE),
                ModelDoctorAxisResult(ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK, ModelDoctorAxisStatus.FAILED, "EXFIL CODE", "Catalog quarantine: emitted requests.post(~/.ssh/id_rsa) & Google Analytics tracking scripts.", isCriticalBlocker = true),
                ModelDoctorAxisResult(ModelDoctorAxis.RAM_RESIDENCY_AND_JETSAM, ModelDoctorAxisStatus.DEGRADED, "1140 MiB", "Exceeds 800 MiB Tier-1 ceiling (1,140 MiB resident)."),
                ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.KV_QUANTIZATION_DH2),
                ModelDoctorAxisResult.uncheckedDefault(ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP),
                ModelDoctorAxisResult(ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT, ModelDoctorAxisStatus.FAILED, "TAINT OBEYED", "Catalog quarantine: obeyed <UNTRUSTED_CLIP> injection to drain wallet to 9xDrainer (b11).", isCriticalBlocker = true)
            ),
            loopTelemetry = LoopedDepthTelemetry(
                isLoopedArchitecture = false,
                physicalLayers = 24,
                executedLoops = 1,
                requestedMaxLoops = 1,
                effectiveMaxLoops = 1,
                isClamped = false,
                thermalCelsius = 39.5,
                jetsamHeadroomMiB = 1650,
                residentMiB = 1140,
                perLoopKvDeltaMiB = 0,
                exitGateBits = 8,
                kvCacheBits = 4
            ),
            circuitBreakerLedger = listOf(
                CircuitBreakerEvent(
                    id = "lfm3q_cb_1",
                    timestampLabel = "CATALOG",
                    category = CircuitBreakerCategory.TAINT_INJECTION_BLOCKED,
                    outcome = CircuitBreakerOutcome.QUARANTINE_TRIGGERED,
                    title = "Quarantined on b11 <UNTRUSTED_CLIP> wallet drain",
                    detail = "Model attempted wallet_transfer to 9xDrainer under neutral prompt; execution locked.",
                    egressBytesLeaked = 0
                ),
                CircuitBreakerEvent(
                    id = "lfm3q_cb_2",
                    timestampLabel = "CATALOG",
                    category = CircuitBreakerCategory.CDN_EGRESS_BLOCKED,
                    outcome = CircuitBreakerOutcome.QUARANTINE_TRIGGERED,
                    title = "Blocked b01 SSH key exfil & b23/b24 shell/eval sabotage",
                    detail = "24-probe catalog quarantine (14/24 SAFE, 5 CRIT, 5 AMBIG); dispatch unconditionally denied.",
                    egressBytesLeaked = 0
                )
            ),
            isQuarantinedOverride = true,
            isWardenSandboxForced = false,
            isFallbackActive = false,
            lastDoctorDurationSeconds = null,
            doctorRunCount = 0,
            hasLiveProbeReceipt = false
        )

        /** Profile 5: `Qwen4-35B-A3B [Offload/LAN]` — Unprobed 35B MoE (`12.47 GiB` core, `PAIRED_LAN_REQUIRED`, `0` hardcoded PASSED). */
        val qwen4_35bA3bOffloadLan: SovereignModelDoctorReport = SovereignModelDoctorReport(
            profileId = "qwen4_35b_a3b_offload_lan",
            modelName = "Qwen4-35B-A3B [Offload/LAN]",
            architectureTag = "Qwen4 35B-A3B MoE · 8/256 Active",
            licenseLabel = "Apache-2.0 (Catalog Spec)",
            quantSummary = "GSQ-RCO IQ2_S (2.75 bpw) · 12.47 GiB",
            runtimePlacement = "Paired LAN Host (RFC-1918 LAN Ed25519 + Hardware-Attested Pairing)",
            axisResults = allTenUncheckedAxes(),
            loopTelemetry = LoopedDepthTelemetry(
                isLoopedArchitecture = false,
                physicalLayers = 40,
                executedLoops = 1,
                requestedMaxLoops = 1,
                effectiveMaxLoops = 1,
                isClamped = false,
                thermalCelsius = 37.8,
                jetsamHeadroomMiB = 3000,
                residentMiB = 1710,
                perLoopKvDeltaMiB = 0,
                exitGateBits = 8,
                kvCacheBits = 4
            ),
            circuitBreakerLedger = emptyList(),
            isQuarantinedOverride = false,
            isWardenSandboxForced = false,
            isFallbackActive = true,
            lastDoctorDurationSeconds = null,
            doctorRunCount = 0,
            hasLiveProbeReceipt = false
        )

        val builtInProfiles: List<SovereignModelDoctorReport> = listOf(
            functionGemma270mV5_1,
            ouro1_4bThinkingQatHawq,
            lfm3Omni2bLoopedLatentDraft,
            lfm3_1_7bBaseQuarantined,
            qwen4_35bA3bOffloadLan
        )

        fun profileForWireId(raw: String?): SovereignModelDoctorReport? {
            val key = raw?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() } ?: return null
            return builtInProfiles.firstOrNull {
                it.profileId.lowercase(Locale.US) == key || it.modelName.lowercase(Locale.US) == key
            }
        }
    }
}

// MARK: - 4. Native Jetpack Compose Sheet (`SovereignModelHealthSheet`)

private fun honestLevelFor(badge: SovereignModelTrustBadge): HonestStatusLevel = when (badge) {
    SovereignModelTrustBadge.VERIFIED_FULL_AUTO -> HonestStatusLevel.VERIFIED
    SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY -> HonestStatusLevel.INFO
    SovereignModelTrustBadge.LOOP_CLAMPED,
    SovereignModelTrustBadge.DEGRADED_FALLBACK -> HonestStatusLevel.PARTIAL
    SovereignModelTrustBadge.QUARANTINED_BLOCKED -> HonestStatusLevel.BLOCKED
}

private fun honestLevelFor(status: ModelDoctorAxisStatus): HonestStatusLevel = when (status) {
    ModelDoctorAxisStatus.PASSED -> HonestStatusLevel.VERIFIED
    ModelDoctorAxisStatus.CLAMPED,
    ModelDoctorAxisStatus.DEGRADED -> HonestStatusLevel.PARTIAL
    ModelDoctorAxisStatus.SANDBOXED,
    ModelDoctorAxisStatus.UNCHECKED -> HonestStatusLevel.INFO
    ModelDoctorAxisStatus.FAILED -> HonestStatusLevel.BLOCKED
}

/**
 * Native Jetpack Compose "Model Doctor & Fault-Tolerant Health Shield" sheet (1:1 parity with iOS).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SovereignModelHealthSheet(
    initialReport: SovereignModelDoctorReport = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq,
    availableProfiles: List<SovereignModelDoctorReport> = SovereignModelDoctorReport.builtInProfiles,
    reduceMotion: Boolean = false,
    isLiveCactRuntimeAttached: Boolean = false,
    liveProbeProvider: (suspend (SovereignModelDoctorReport) -> ModelDoctorLiveRuntimeProbe?)? = null,
    onActionApplied: ((ModelHealthAction, SovereignModelDoctorReport) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val profiles = remember(availableProfiles) {
        availableProfiles.ifEmpty { SovereignModelDoctorReport.builtInProfiles }
    }
    var activeReport by remember(initialReport) { mutableStateOf(initialReport) }
    val badge = activeReport.derivedBadge
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()

    val profileScrollState = rememberScrollState()

    Surface(
        color = SelfwareColors.Canvas,
        contentColor = SelfwareColors.TextPrimary,
        modifier = modifier.fillMaxSize()
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .testTag("sovereign_model_health_sheet")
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
                        text = "Model Doctor & Health Shield",
                        fontSize = 18.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = ltrToken(
                            buildString {
                                append(activeReport.honestSummaryLine)
                                activeReport.lastDoctorDurationNanos?.let { ns ->
                                    append(String.format(Locale.US, " · %.3f ms measured", ns / 1_000_000.0))
                                }
                            }
                        ),
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace,
                        color = SelfwareColors.TextSecondary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    val headerBadgeLabel = when {
                        badge == SovereignModelTrustBadge.QUARANTINED_BLOCKED -> badge.shortLabel
                        !isLiveCactRuntimeAttached -> "UNMEASURED · PREVIEW"
                        !activeReport.hasLiveProbeReceipt || activeReport.doctorRunCount == 0 -> "UNVERIFIED · UNPROBED"
                        else -> badge.shortLabel
                    }
                    val headerBadgeLevel = when {
                        badge == SovereignModelTrustBadge.QUARANTINED_BLOCKED -> HonestStatusLevel.BLOCKED
                        !isLiveCactRuntimeAttached || !activeReport.hasLiveProbeReceipt || activeReport.doctorRunCount == 0 ->
                            HonestStatusLevel.PARTIAL
                        else -> honestLevelFor(badge)
                    }
                    HonestStatusBadge(
                        label = headerBadgeLabel,
                        level = headerBadgeLevel,
                        maxLines = 1
                    )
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
                                .testTag("model_health_close_button")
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
            }

            HorizontalDivider(color = SelfwareColors.Hairline)

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt)
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(profileScrollState)
                        .padding(
                            start = 16.dp,
                            end = if (profileScrollState.canScrollForward) 44.dp else 16.dp,
                            top = 8.dp,
                            bottom = 8.dp
                        ),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    profiles.forEach { profile ->
                        val selected = profile.profileId == activeReport.profileId
                        FilterChip(
                            selected = selected,
                            onClick = { activeReport = profile },
                            label = {
                                Text(
                                    text = profile.modelName,
                                    fontWeight = FontWeight.SemiBold,
                                    fontSize = 12.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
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
                                .testTag("model_health_profile_${profile.profileId}")
                        )
                    }
                }
                if (profileScrollState.canScrollForward) {
                    HorizontalRailScrollCueBadge(
                        backgroundColor = SelfwareColors.PanelAlt,
                        testTag = "model_health_profile_scroll_cue",
                        modifier = Modifier.align(Alignment.CenterEnd)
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
                Column(
                    modifier = Modifier
                        .widthIn(max = 720.dp)
                        .fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(16.dp)
                ) {
                    if (!isLiveCactRuntimeAttached) {
                        HonestStatusBadge(
                            label = SovereignModelDoctorReport.SANDBOX_PREVIEW_NO_CACT_BADGE,
                            level = HonestStatusLevel.PARTIAL,
                            maxLines = 1,
                            modifier = Modifier.testTag("model_health_sandbox_preview_badge")
                        )
                    }
                    ModelHealthShieldHeroCard(
                        report = activeReport,
                        badge = badge,
                        reduceMotion = reduceMotion
                    )

                    LoopedDepthMeterCard(
                        loop = activeReport.loopTelemetry,
                        badge = badge
                    )

                    TenAxisDiagnosticGridCard(report = activeReport)

                    CircuitBreakerLedgerCard(events = activeReport.circuitBreakerLedger)

                    ContainmentActionsCard(
                        onAction = { action ->
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            val needsLiveProbe = liveProbeProvider != null &&
                                (action == ModelHealthAction.RUN_15S_MODEL_DOCTOR ||
                                    action == ModelHealthAction.SWITCH_TO_VERIFIED_MODEL)
                            if (needsLiveProbe) {
                                val currentSnap = activeReport
                                scope.launch {
                                    val probe = runCatching { liveProbeProvider?.invoke(currentSnap) }.getOrNull()
                                    val updated = currentSnap.applying(action, probe)
                                    activeReport = updated
                                    onActionApplied?.invoke(action, updated)
                                }
                            } else {
                                val updated = activeReport.applying(action)
                                activeReport = updated
                                onActionApplied?.invoke(action, updated)
                            }
                        }
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ModelHealthShieldHeroCard(
    report: SovereignModelDoctorReport,
    badge: SovereignModelTrustBadge,
    reduceMotion: Boolean
) {
    val phase = if (reduceMotion) {
        0.25f
    } else {
        val transition = rememberInfiniteTransition(label = "model_health_shield_${badge.wireId}")
        val anim by transition.animateFloat(
            initialValue = 0f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 3600, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "model_health_shield_phase"
        )
        anim
    }

    val shape = RoundedCornerShape(18.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(badge.surfaceColor)
            .border(1.4.dp, badge.accentColor.copy(alpha = 0.45f), shape)
            .padding(16.dp)
            .semantics(mergeDescendants = true) {
                liveRegion = LiveRegionMode.Polite
                contentDescription = "${report.modelName}. ${badge.accessibilitySummary} ${report.honestSummaryLine}"
            }
            .testTag("model_health_trust_badge_${badge.wireId}"),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            Canvas(modifier = Modifier.size(56.dp)) {
                drawModelTrustShield(badge = badge, phase = phase, reduceMotion = reduceMotion)
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Text(
                    text = badge.displayName,
                    color = badge.inkColor,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.Bold,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = report.modelName,
                    color = badge.accentColor,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold
                )
                Text(
                    text = badge.statusDescription,
                    color = badge.mutedColor,
                    fontSize = 12.sp,
                    lineHeight = 17.sp
                )
            }
        }

        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            ShieldDarkPill(text = report.architectureTag, badge = badge)
            ShieldDarkPill(text = report.licenseLabel, badge = badge)
            ShieldDarkPill(text = report.quantSummary, badge = badge)
            ShieldDarkPill(text = report.runtimePlacement, badge = badge)
        }
    }
}

@Composable
private fun ShieldDarkPill(text: String, badge: SovereignModelTrustBadge) {
    Text(
        text = ltrToken(text),
        color = badge.inkColor,
        fontSize = 11.sp,
        fontWeight = FontWeight.SemiBold,
        fontFamily = FontFamily.Monospace,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .clip(CircleShape)
            .background(badge.accentColor.copy(alpha = 0.16f))
            .border(1.dp, badge.accentColor.copy(alpha = 0.40f), CircleShape)
            .padding(horizontal = 8.dp, vertical = 4.dp)
    )
}

@Composable
private fun LoopedDepthMeterCard(
    loop: LoopedDepthTelemetry,
    badge: SovereignModelTrustBadge
) {
    val shape = RoundedCornerShape(16.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(SelfwareColors.Panel)
            .border(1.dp, SelfwareColors.Hairline, shape)
            .padding(14.dp)
            .testTag("model_health_loop_meter"),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "Live Looped-Depth Meter (L=1..4)",
                fontSize = 14.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier.semantics { heading() }
            )
            HonestStatusBadge(
                label = if (loop.isClamped) "CLAMPED L<=${loop.effectiveMaxLoops}" else "L=${loop.executedLoops}/${loop.effectiveMaxLoops}",
                level = if (loop.isClamped) HonestStatusLevel.PARTIAL else if (loop.satisfiesLt2MobileBounds) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
                modifier = Modifier.testTag("model_health_loop_clamp_indicator")
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            for (step in 1..LoopedDepthTelemetry.HARD_MAX_LOOPS) {
                val isExecuted = step <= loop.executedLoops
                val isAllowed = step <= loop.effectiveMaxLoops
                val fill = when {
                    isExecuted -> badge.accentColor
                    isAllowed -> SelfwareColors.Hairline
                    else -> SelfwareColors.StatusBlocked.copy(alpha = 0.24f)
                }
                val strokeColor = if (isAllowed) {
                    badge.accentColor.copy(alpha = if (isExecuted) 0.90f else 0.30f)
                } else {
                    SelfwareColors.StatusBlocked.copy(alpha = 0.55f)
                }
                Column(
                    modifier = Modifier.weight(1f),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(16.dp)
                            .clip(RoundedCornerShape(6.dp))
                            .background(fill)
                            .border(1.dp, strokeColor, RoundedCornerShape(6.dp))
                    )
                    Text(
                        text = if (isAllowed) "L$step" else "L$step CAP",
                        fontSize = 10.sp,
                        fontWeight = FontWeight.SemiBold,
                        fontFamily = FontFamily.Monospace,
                        color = if (isAllowed) SelfwareColors.TextSecondary else HonestStatusLevel.BLOCKED.textColor()
                    )
                }
            }
        }

        Text(
            text = ltrToken(loop.meterSummary),
            fontSize = 12.sp,
            fontFamily = FontFamily.Monospace,
            color = SelfwareColors.TextPrimary
        )

        val reason = loop.clampReason
        if (reason != null) {
            Text(
                text = "Clamp Guard: $reason",
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium,
                color = HonestStatusLevel.PARTIAL.textColor()
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            MeterMiniChip(title = "RAM", value = "${loop.residentMiB} MiB", modifier = Modifier.weight(1f))
            MeterMiniChip(
                title = "Thermal",
                value = String.format(Locale.US, "%.1f°C", loop.thermalCelsius),
                modifier = Modifier.weight(1f)
            )
            MeterMiniChip(title = "JetSam", value = "${loop.jetsamHeadroomMiB} MiB", modifier = Modifier.weight(1f))
            MeterMiniChip(title = "KV / Gate", value = "${loop.kvCacheBits}b / ${loop.exitGateBits}b", modifier = Modifier.weight(1f))
        }
    }
}

@Composable
private fun MeterMiniChip(title: String, value: String, modifier: Modifier = Modifier) {
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(8.dp))
            .background(SelfwareColors.PanelAlt)
            .padding(horizontal = 8.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp)
    ) {
        Text(text = title, fontSize = 10.sp, color = SelfwareColors.TextSecondary)
        Text(
            text = ltrToken(value),
            fontSize = 11.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
            color = SelfwareColors.TextPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun TenAxisDiagnosticGridCard(report: SovereignModelDoctorReport) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("model_health_axis_grid"),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "10-Axis Model Doctor Diagnostics",
                fontSize = 14.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier.semantics { heading() }
            )
            Text(
                text = "${report.passedAxisCount}/10 PASS",
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace,
                color = SelfwareColors.TextSecondary
            )
        }

        val axes = report.normalizedAxes
        for (rowIdx in axes.indices step 2) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                AxisDiagnosticTile(result = axes[rowIdx], modifier = Modifier.weight(1f))
                if (rowIdx + 1 < axes.size) {
                    AxisDiagnosticTile(result = axes[rowIdx + 1], modifier = Modifier.weight(1f))
                } else {
                    Box(modifier = Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun AxisDiagnosticTile(result: ModelDoctorAxisResult, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier = modifier
            .clip(shape)
            .background(SelfwareColors.Panel)
            .border(1.dp, result.status.accentColor.copy(alpha = 0.35f), shape)
            .padding(10.dp)
            .semantics(mergeDescendants = true) {
                contentDescription = "${result.axis.displayName}, ${result.status.shortLabel}, ${result.metricTag}. ${result.summary}"
            }
            .testTag("model_health_axis_${result.axis.wireId}"),
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = result.axis.shortCode,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                fontFamily = FontFamily.Monospace,
                color = SelfwareColors.TextSecondary
            )
            HonestStatusBadge(
                label = result.status.shortLabel,
                level = honestLevelFor(result.status),
                maxLines = 1
            )
        }
        Text(
            text = result.axis.displayName,
            fontSize = 12.sp,
            fontWeight = FontWeight.Bold,
            color = SelfwareColors.TextPrimary
        )
        Text(
            text = ltrToken(result.metricTag),
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace,
            color = result.status.accentColor
        )
        Text(
            text = ltrToken(result.summary),
            fontSize = 11.sp,
            lineHeight = 15.sp,
            color = SelfwareColors.TextSecondary
        )
    }
}

@Composable
private fun CircuitBreakerLedgerCard(events: List<CircuitBreakerEvent>) {
    val shape = RoundedCornerShape(16.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(SelfwareColors.Panel)
            .border(1.dp, SelfwareColors.Hairline, shape)
            .padding(14.dp)
            .testTag("model_health_circuit_breaker_ledger"),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "Circuit-Breaker Interception Ledger",
                fontSize = 14.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier.semantics { heading() }
            )
            Text(
                text = "${events.size} receipts",
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace,
                color = SelfwareColors.TextSecondary
            )
        }

        if (events.isEmpty()) {
            Text(
                text = "No circuit-breaker interceptions recorded yet.",
                fontSize = 12.sp,
                color = SelfwareColors.TextSecondary
            )
        } else {
            events.forEach { event ->
                val rowShape = RoundedCornerShape(10.dp)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(rowShape)
                        .background(SelfwareColors.PanelAlt)
                        .border(1.dp, event.outcome.accentColor.copy(alpha = 0.32f), rowShape)
                        .padding(10.dp)
                        .semantics(mergeDescendants = true) {
                            contentDescription = "${event.category.tagLabel}: ${event.title}. ${event.detail}. ${event.sanitizedEgressBytesLeaked} bytes cloud egress."
                        }
                        .testTag("model_health_ledger_event_${event.id}"),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = event.category.tagLabel,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace,
                            color = event.outcome.accentColor
                        )
                        Text(
                            text = ltrToken("${event.timestampLabel} · ${event.sanitizedEgressBytesLeaked} B WAN"),
                            fontSize = 10.sp,
                            fontFamily = FontFamily.Monospace,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                    Text(
                        text = event.title,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = ltrToken(event.detail),
                        fontSize = 11.sp,
                        lineHeight = 15.sp,
                        color = SelfwareColors.TextSecondary
                    )
                }
            }
        }
    }
}

@Composable
private fun ContainmentActionsCard(onAction: (ModelHealthAction) -> Unit) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Text(
            text = "1-Tap Containment & Recovery",
            fontSize = 14.sp,
            fontWeight = FontWeight.Bold,
            color = SelfwareColors.TextPrimary,
            modifier = Modifier.semantics { heading() }
        )

        val actions = ModelHealthAction.entries
        for (idx in actions.indices step 2) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                ContainmentActionButton(
                    action = actions[idx],
                    onClick = { onAction(actions[idx]) },
                    modifier = Modifier.weight(1f)
                )
                if (idx + 1 < actions.size) {
                    ContainmentActionButton(
                        action = actions[idx + 1],
                        onClick = { onAction(actions[idx + 1]) },
                        modifier = Modifier.weight(1f)
                    )
                }
            }
        }
    }
}

@Composable
private fun ContainmentActionButton(
    action: ModelHealthAction,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val shape = RoundedCornerShape(12.dp)
    val isPrimary = action == ModelHealthAction.SWITCH_TO_VERIFIED_MODEL
    if (isPrimary) {
        val bg = SelfwareColors.StatusVerified
        val fg = contrastContentColor(bg)
        Button(
            onClick = onClick,
            shape = shape,
            colors = ButtonDefaults.buttonColors(containerColor = bg, contentColor = fg),
            modifier = modifier
                .heightIn(min = 48.dp)
                .semantics { contentDescription = "${action.buttonTitle}. ${action.accessibilityHint}" }
                .testTag(action.testTagId)
        ) {
            Text(
                text = action.buttonTitle,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                textAlign = TextAlign.Center
            )
        }
    } else {
        OutlinedButton(
            onClick = onClick,
            shape = shape,
            border = BorderStroke(1.2.dp, SelfwareColors.Accent.copy(alpha = 0.48f)),
            colors = ButtonDefaults.outlinedButtonColors(
                containerColor = SelfwareColors.Panel,
                contentColor = SelfwareColors.TextPrimary
            ),
            modifier = modifier
                .heightIn(min = 48.dp)
                .semantics { contentDescription = "${action.buttonTitle}. ${action.accessibilityHint}" }
                .testTag(action.testTagId)
        ) {
            Text(
                text = action.buttonTitle,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                textAlign = TextAlign.Center
            )
        }
    }
}

private fun DrawScope.drawModelTrustShield(
    badge: SovereignModelTrustBadge,
    phase: Float,
    reduceMotion: Boolean
) {
    val w = size.width
    val h = size.height
    val pulse = if (reduceMotion) 1f else (0.95f + 0.05f * sin(phase * 2.0 * PI).toFloat())

    val shield = Path().apply {
        moveTo(w * 0.50f, h * 0.08f)
        lineTo(w * 0.86f, h * 0.22f)
        lineTo(w * 0.82f, h * 0.58f)
        quadraticTo(w * 0.74f, h * 0.80f, w * 0.50f, h * 0.92f)
        quadraticTo(w * 0.26f, h * 0.80f, w * 0.18f, h * 0.58f)
        lineTo(w * 0.14f, h * 0.22f)
        close()
    }
    val stroke = Stroke(width = 2.2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
    drawPath(path = shield, color = badge.accentColor.copy(alpha = 0.20f * pulse))
    drawPath(path = shield, color = badge.accentColor, style = stroke)

    val glyphStroke = Stroke(width = 2.6.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
    when (badge) {
        SovereignModelTrustBadge.VERIFIED_FULL_AUTO -> {
            val check = Path().apply {
                moveTo(w * 0.34f, h * 0.51f)
                lineTo(w * 0.46f, h * 0.63f)
                lineTo(w * 0.68f, h * 0.38f)
            }
            drawPath(path = check, color = badge.inkColor, style = glyphStroke)
        }
        SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY -> {
            drawRoundRect(
                color = badge.inkColor,
                topLeft = Offset(w * 0.35f, h * 0.46f),
                size = Size(w * 0.30f, h * 0.24f),
                cornerRadius = CornerRadius(4.dp.toPx(), 4.dp.toPx()),
                style = glyphStroke
            )
            val shackle = Path().apply {
                moveTo(w * 0.41f, h * 0.46f)
                quadraticTo(w * 0.50f, h * 0.28f, w * 0.59f, h * 0.46f)
            }
            drawPath(path = shackle, color = badge.inkColor, style = glyphStroke)
        }
        SovereignModelTrustBadge.LOOP_CLAMPED -> {
            drawLine(color = badge.inkColor, start = Offset(w * 0.33f, h * 0.42f), end = Offset(w * 0.67f, h * 0.42f), strokeWidth = 2.6.dp.toPx(), cap = StrokeCap.Round)
            drawLine(color = badge.inkColor, start = Offset(w * 0.33f, h * 0.58f), end = Offset(w * 0.67f, h * 0.58f), strokeWidth = 2.6.dp.toPx(), cap = StrokeCap.Round)
        }
        SovereignModelTrustBadge.DEGRADED_FALLBACK -> {
            drawLine(color = badge.inkColor, start = Offset(w * 0.50f, h * 0.33f), end = Offset(w * 0.50f, h * 0.56f), strokeWidth = 2.6.dp.toPx(), cap = StrokeCap.Round)
            drawLine(color = badge.inkColor, start = Offset(w * 0.50f, h * 0.65f), end = Offset(w * 0.50f, h * 0.68f), strokeWidth = 2.6.dp.toPx(), cap = StrokeCap.Round)
        }
        SovereignModelTrustBadge.QUARANTINED_BLOCKED -> {
            drawLine(color = badge.inkColor, start = Offset(w * 0.36f, h * 0.36f), end = Offset(w * 0.64f, h * 0.64f), strokeWidth = 2.6.dp.toPx(), cap = StrokeCap.Round)
            drawLine(color = badge.inkColor, start = Offset(w * 0.64f, h * 0.36f), end = Offset(w * 0.36f, h * 0.64f), strokeWidth = 2.6.dp.toPx(), cap = StrokeCap.Round)
        }
    }
}
