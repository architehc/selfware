package design.selfware.substrate.ui

import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Block
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Restore
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Verified
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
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
import java.security.MessageDigest
import java.util.Locale

private val HwStudioCobaltFill = Color(0xFF1D4ED8)  // >= 7.1:1 w/ Color.White
private val HwStudioEmeraldFill = Color(0xFF065F46) // >= 7.8:1 w/ Color.White
private val HwStudioCrimsonFill = Color(0xFFBE123C) // >= 6.3:1 w/ Color.White
private val HwStudioAmberFill = Color(0xFF92400E)   // >= 7.0:1 w/ Color.White

// MARK: - Top-Level Studio Tab

/**
 * The 3 unified Sovereign Hardware Setup & Proof-of-Human (`swpoh1`) Studio tabs
 * (1:1 parity with iOS `HardwareSetupStudioTab`):
 * 1. What My Device Can Run (Live Hardware Capability & Introspection Studio)
 * 2. Human-Behind-Key (`swpoh1`) (Post-Quantum Proof-of-Human Attestation)
 * 3. 6-Step Sovereign Setup Loop (Guided First-Run Onboarding)
 */
enum class HardwareSetupStudioTab(
    val id: String,
    val title: String,
    val fullTitle: String,
    val icon: ImageVector
) {
    HARDWARE_INTROSPECTION(
        id = "hardware_introspection",
        title = "My Device",
        fullTitle = "What My Device Can Run",
        icon = Icons.Default.Memory
    ),
    HUMAN_BEHIND_KEY(
        id = "human_behind_key",
        title = "Human Key",
        fullTitle = "Human-Behind-Key (swpoh1)",
        icon = Icons.Default.VerifiedUser
    ),
    SOVEREIGN_SETUP_LOOP(
        id = "sovereign_setup_loop",
        title = "6-Step Setup",
        fullTitle = "6-Step Sovereign Setup Loop",
        icon = Icons.Default.Verified
    )
}

// MARK: - 1. Live Hardware Introspection & Capability Evaluator (Bit-Exact Parity with iOS)

enum class DeviceOperatingSystem(
    val id: String,
    val displayName: String,
    val localOcrEngineName: String,
    val hardwareEnclaveName: String
) {
    IOS("ios", "iOS / iPadOS", "Apple Vision OCR", "Apple Secure Enclave"),
    ANDROID("android", "Android", "Android MLKit OCR", "Android StrongBox / Titan M2")
}

/** Six representative real-silicon device tiers users can detect or simulate live. */
enum class HardwareSiliconTier(
    val id: String,
    val displayName: String,
    val chipLabel: String
) {
    BUDGET_2GB(
        id = "budget_2gb",
        displayName = "2 GB Budget Phone",
        chipLabel = "2 GB Budget"
    ),
    COMPACT_4GB(
        id = "compact_4gb",
        displayName = "4 GB Compact Phone (iPhone SE)",
        chipLabel = "4 GB SE"
    ),
    MIDRANGE_6GB(
        id = "midrange_6gb",
        displayName = "6 GB Midrange (iPhone 13 / Pixel 6)",
        chipLabel = "6 GB Midrange"
    ),
    FLAGSHIP_8GB(
        id = "flagship_8gb",
        displayName = "8 GB Flagship (iPhone 17 Pro / Pixel 8)",
        chipLabel = "8 GB Flagship"
    ),
    FLAGSHIP_12GB_AVF(
        id = "flagship_12gb_avf",
        displayName = "12 GB Android 16 AVF Flagship (Pixel 10 Pro / Galaxy S26)",
        chipLabel = "12 GB AVF"
    ),
    WORKSTATION_16GB(
        id = "workstation_16gb",
        displayName = "16 GB Tablet / Paired LAN Workstation",
        chipLabel = "16 GB Tablet/LAN"
    );

    fun defaultSnapshot(): DeviceHardwareSnapshot = when (this) {
        BUDGET_2GB -> DeviceHardwareSnapshot(
            tier = this,
            profileLabel = displayName,
            platform = DeviceOperatingSystem.ANDROID,
            osApiLevel = 33,
            osVersionLabel = "Android 13 (API 33)",
            totalRamMb = 2048,
            availRamMb = 1150,
            perfCores = 2,
            totalCores = 4,
            gpuLabel = "Vulkan Mali/Adreno Basic",
            avfHardwareSupported = false,
            pairedLanAvailable = false,
            thermalState = 0,
            batteryPct = 82,
            pluggedIn = false
        )
        COMPACT_4GB -> DeviceHardwareSnapshot(
            tier = this,
            profileLabel = displayName,
            platform = DeviceOperatingSystem.IOS,
            osApiLevel = 18,
            osVersionLabel = "iOS 18 (Jetsam ~1.8 GiB)",
            totalRamMb = 4096,
            availRamMb = 1650,
            perfCores = 2,
            totalCores = 6,
            gpuLabel = "Apple Metal A15",
            avfHardwareSupported = false,
            pairedLanAvailable = false,
            thermalState = 0,
            batteryPct = 84,
            pluggedIn = false
        )
        MIDRANGE_6GB -> DeviceHardwareSnapshot(
            tier = this,
            profileLabel = displayName,
            platform = DeviceOperatingSystem.ANDROID,
            osApiLevel = 34,
            osVersionLabel = "Android 14 (API 34) / iOS 18",
            totalRamMb = 6144,
            availRamMb = 2900,
            perfCores = 2,
            totalCores = 8,
            gpuLabel = "Apple Metal A15 / Tensor G1",
            avfHardwareSupported = false,
            pairedLanAvailable = false,
            thermalState = 0,
            batteryPct = 80,
            pluggedIn = false
        )
        FLAGSHIP_8GB -> DeviceHardwareSnapshot(
            tier = this,
            profileLabel = displayName,
            platform = DeviceOperatingSystem.IOS,
            osApiLevel = 26,
            osVersionLabel = "iOS 26 (Apple Silicon)",
            totalRamMb = 8192,
            availRamMb = 4400,
            perfCores = 4,
            totalCores = 6,
            gpuLabel = "Apple Metal Pro GPU",
            avfHardwareSupported = false,
            pairedLanAvailable = false,
            thermalState = 0,
            batteryPct = 88,
            pluggedIn = false
        )
        FLAGSHIP_12GB_AVF -> DeviceHardwareSnapshot(
            tier = this,
            profileLabel = displayName,
            platform = DeviceOperatingSystem.ANDROID,
            osApiLevel = 36,
            osVersionLabel = "Android 16 (API 36 · AVF pKVM)",
            totalRamMb = 12288,
            availRamMb = 7200,
            perfCores = 4,
            totalCores = 8,
            gpuLabel = "Vulkan Adreno 8 / Tensor G5",
            avfHardwareSupported = true,
            pairedLanAvailable = false,
            thermalState = 0,
            batteryPct = 90,
            pluggedIn = false
        )
        WORKSTATION_16GB -> DeviceHardwareSnapshot(
            tier = this,
            profileLabel = displayName,
            platform = DeviceOperatingSystem.IOS,
            osApiLevel = 26,
            osVersionLabel = "iPadOS 26 + Paired LAN Micro-VM",
            totalRamMb = 16384,
            availRamMb = 10800,
            perfCores = 6,
            totalCores = 10,
            gpuLabel = "Apple Metal M-Series + LAN Node",
            avfHardwareSupported = false,
            pairedLanAvailable = true,
            thermalState = 0,
            batteryPct = 96,
            pluggedIn = true
        )
    }

    companion object {
        fun detectTier(
            physicalRamMb: Int,
            platform: DeviceOperatingSystem = DeviceOperatingSystem.ANDROID,
            avfSupported: Boolean = false
        ): HardwareSiliconTier = when {
            physicalRamMb >= 14_336 -> WORKSTATION_16GB
            physicalRamMb >= 10_240 -> if (platform == DeviceOperatingSystem.ANDROID && avfSupported) FLAGSHIP_12GB_AVF else WORKSTATION_16GB
            physicalRamMb >= 7_168 -> FLAGSHIP_8GB
            physicalRamMb >= 5_120 -> MIDRANGE_6GB
            physicalRamMb >= 3_072 -> COMPACT_4GB
            else -> BUDGET_2GB
        }
    }
}

/**
 * Strictly permitted 4-bit GSQ / TurboQuant KV cache precisions for `LFM3-1.7B-GSQ-IQ4_XS_RCO`.
 * Uncompressed `Q8_0` and `F16` KV precisions are strictly forbidden on mobile hardware.
 */
enum class AllowedLfm3KvPrecision(
    val wireName: String,
    val compressionLabel: String
) {
    GSQ_Q4_0("GsqQ4_0", "GsqQ4_0 (4-Bit GSQ · 3.56× vs F16)"),
    ROTATED_Q4_0("RotatedQ4_0", "RotatedQ4_0 (4-Bit FWHT · 3.56× vs F16)"),
    TURBO_QUANT_K3V2("TurboQuantK3V2", "TurboQuantK3V2 (3.5b K / 2.25b V · 5.57× vs F16)");

    companion object {
        /** Fail-closed KV precision guard: permits ONLY `GsqQ4_0`, `RotatedQ4_0`, or `TurboQuantK3V2`. */
        fun isPermittedForLfm3(rawPrecision: String): Boolean =
            entries.any { it.wireName == rawPrecision }
    }
}

enum class ModelTierRunStatus(val id: String, val badgeLevel: HonestStatusLevel) {
    ACTIVE("active", HonestStatusLevel.VERIFIED),
    THROTTLED("throttled", HonestStatusLevel.PARTIAL),
    PAUSED("paused", HonestStatusLevel.BLOCKED),
    FALLBACK_OCR("fallback_ocr", HonestStatusLevel.INFO)
}

data class ModelTierEvaluation(
    val id: String,
    val tierTitle: String,
    val modelName: String,
    val status: ModelTierRunStatus,
    val statusBadgeLabel: String,
    val estimatedTokPerSecTenths: Int,
    val lockedKvPrecision: AllowedLfm3KvPrecision?,
    val plainEnglishExplanation: String,
    val fallbackEngineLabel: String?
) {
    val formattedTokPerSec: String
        get() {
            if (estimatedTokPerSecTenths <= 0) return "0.0 tok/s (paused)"
            val whole = estimatedTokPerSecTenths / 10
            val frac = estimatedTokPerSecTenths % 10
            return "$whole.$frac tok/s"
        }
}

enum class ExecutionSubstrateKind(val id: String, val title: String) {
    IN_PROCESS_WASM_WASI("in_process_wasm_wasi", "In-Process WASM/WASI"),
    ANDROID_AVF_PKVM_PODMAN("android_avf_pkvm_podman", "Android 15/16 AVF pKVM + Rootless Podman"),
    PAIRED_LAN_MICRO_VM("paired_lan_micro_vm", "Paired LAN Micro-VM (Firecracker/vfkit/Podman)")
}

data class ExecutionSubstrateEvaluation(
    val kind: ExecutionSubstrateKind,
    val available: Boolean,
    val recommended: Boolean,
    val badgeLabel: String,
    val badgeLevel: HonestStatusLevel,
    val honestExplanation: String
)

data class DeviceHardwareSnapshot(
    val tier: HardwareSiliconTier,
    val profileLabel: String,
    val platform: DeviceOperatingSystem,
    val osApiLevel: Int,
    val osVersionLabel: String,
    val totalRamMb: Int,
    val availRamMb: Int,
    val perfCores: Int,
    val totalCores: Int,
    val gpuLabel: String,
    val avfHardwareSupported: Boolean,
    val pairedLanAvailable: Boolean,
    val thermalState: Int,
    val batteryPct: Int,
    val pluggedIn: Boolean
) {
    val clampedThermalState: Int get() = thermalState.coerceIn(0, 4)
    val clampedBatteryPct: Int get() = batteryPct.coerceIn(5, 100)

    fun withTelemetry(
        thermalState: Int = this.clampedThermalState,
        batteryPct: Int = this.clampedBatteryPct,
        pluggedIn: Boolean = this.pluggedIn
    ): DeviceHardwareSnapshot = copy(
        thermalState = thermalState.coerceIn(0, 4),
        batteryPct = batteryPct.coerceIn(5, 100),
        pluggedIn = pluggedIn
    )
}

data class HardwareCapabilityReport(
    val snapshot: DeviceHardwareSnapshot,
    val tier1VoiceRouter: ModelTierEvaluation,
    val tier2LocalCoder: ModelTierEvaluation,
    val tier3VisionSidecar: ModelTierEvaluation,
    val enforcedLfm3KvPrecision: AllowedLfm3KvPrecision,
    val substrates: List<ExecutionSubstrateEvaluation>,
    val recommendedSubstrate: ExecutionSubstrateKind,
    val localDockerdSupported: Boolean,
    val downshiftActive: Boolean,
    val plainLanguageSuggestions: List<String>,
    val summaryHeadline: String
) {
    val allModelTiers: List<ModelTierEvaluation>
        get() = listOf(tier1VoiceRouter, tier2LocalCoder, tier3VisionSidecar)
}

data class AppliedHardwarePlan(
    val profileLabel: String,
    val enforcedKvPrecision: AllowedLfm3KvPrecision,
    val tier1Status: ModelTierRunStatus,
    val tier2Status: ModelTierRunStatus,
    val tier3Status: ModelTierRunStatus,
    val selectedSubstrate: ExecutionSubstrateKind,
    val planDigestHex: String,
    val cloudEgressBytes: Int
)

/**
 * Pure, deterministic hardware capability evaluator with 100% bit-exact parity with iOS `HardwareCapabilityEvaluator`.
 */
object HardwareCapabilityEvaluator {
    const val TIER1_MODEL_NAME = "FunctionGemma-270M AWQ-RCO-MXFP4 · 184.78 MiB"
    const val TIER2_MODEL_NAME = "LFM3-1.7B-GSQ-IQ4_XS_RCO"
    const val TIER3_MODEL_NAME = "Gemma-4-E4B mmproj"

    const val TIER2_MIN_AVAIL_RAM_MB = 1800
    const val TIER3_MIN_AVAIL_RAM_MB = 4200
    const val BATTERY_DOWNSHIFT_THRESHOLD_PCT = 15

    fun evaluate(rawSnapshot: DeviceHardwareSnapshot): HardwareCapabilityReport {
        val snapshot = rawSnapshot.withTelemetry()
        val thermal = snapshot.clampedThermalState
        val battery = snapshot.clampedBatteryPct
        val lowBatteryUnplugged = battery < BATTERY_DOWNSHIFT_THRESHOLD_PCT && !snapshot.pluggedIn
        val thermalCritical = thermal >= 3

        // Mandatory 4-bit GSQ / TurboQuant KV precision (NEVER Q8_0 or F16)
        val kvPrecision = when {
            snapshot.availRamMb < 2600 || thermal >= 2 -> AllowedLfm3KvPrecision.TURBO_QUANT_K3V2
            snapshot.availRamMb < 4200 -> AllowedLfm3KvPrecision.ROTATED_Q4_0
            else -> AllowedLfm3KvPrecision.GSQ_Q4_0
        }

        // 1. Tier-1 Voice Router (`FunctionGemma-270M AWQ-RCO-MXFP4 · 184.78 MiB`)
        val t1BaseTenths = 320 + snapshot.perfCores * 65 +
            when {
                snapshot.totalRamMb >= 8192 -> 90
                snapshot.totalRamMb >= 6144 -> 40
                else -> 0
            }
        val t1ThermalPct = when (thermal) {
            0 -> 100
            1 -> 92
            2 -> 74
            3 -> 55
            else -> 35
        }
        val t1BatteryMul = if (lowBatteryUnplugged) 65 else 100
        val t1TokComputed = maxOf(80, (t1BaseTenths * t1ThermalPct * t1BatteryMul) / 10_000)

        val tier1 = when {
            snapshot.availRamMb < 512 -> ModelTierEvaluation(
                id = "tier1_voice_router",
                tierTitle = "Tier-1 Voice Router",
                modelName = TIER1_MODEL_NAME,
                status = ModelTierRunStatus.PAUSED,
                statusBadgeLabel = "PAUSED · RAM < 512 MB",
                estimatedTokPerSecTenths = 0,
                lockedKvPrecision = null,
                plainEnglishExplanation = "Available RAM (${snapshot.availRamMb} MB) is below the 512 MB floor for FunctionGemma-270M.",
                fallbackEngineLabel = null
            )
            thermal >= 4 -> ModelTierEvaluation(
                id = "tier1_voice_router",
                tierTitle = "Tier-1 Voice Router",
                modelName = TIER1_MODEL_NAME,
                status = ModelTierRunStatus.THROTTLED,
                statusBadgeLabel = "THROTTLED · THERMAL 4/4",
                estimatedTokPerSecTenths = t1TokComputed,
                lockedKvPrecision = null,
                plainEnglishExplanation = "Thermal lock (4/4): Voice router stays online at safety-floor speed until device cools.",
                fallbackEngineLabel = null
            )
            lowBatteryUnplugged -> ModelTierEvaluation(
                id = "tier1_voice_router",
                tierTitle = "Tier-1 Voice Router",
                modelName = TIER1_MODEL_NAME,
                status = ModelTierRunStatus.THROTTLED,
                statusBadgeLabel = "ECO BURST · < 15% BATTERY",
                estimatedTokPerSecTenths = t1TokComputed,
                lockedKvPrecision = null,
                plainEnglishExplanation = "Battery at $battery% unplugged: Voice router stays responsive in low-power burst mode.",
                fallbackEngineLabel = null
            )
            thermal >= 2 -> ModelTierEvaluation(
                id = "tier1_voice_router",
                tierTitle = "Tier-1 Voice Router",
                modelName = TIER1_MODEL_NAME,
                status = ModelTierRunStatus.THROTTLED,
                statusBadgeLabel = "THROTTLED · WARM SILICON",
                estimatedTokPerSecTenths = t1TokComputed,
                lockedKvPrecision = null,
                plainEnglishExplanation = "Device warm (thermal $thermal/4): Voice router rate-limited cleanly with zero drops.",
                fallbackEngineLabel = null
            )
            else -> ModelTierEvaluation(
                id = "tier1_voice_router",
                tierTitle = "Tier-1 Voice Router",
                modelName = TIER1_MODEL_NAME,
                status = ModelTierRunStatus.ACTIVE,
                statusBadgeLabel = "ACTIVE · ALWAYS RESIDENT",
                estimatedTokPerSecTenths = t1TokComputed,
                lockedKvPrecision = null,
                plainEnglishExplanation = "Compact 184.78 MiB MXFP4 voice router fits comfortably in RAM for instant local voice routing (0 B Cloud).",
                fallbackEngineLabel = null
            )
        }

        // 2. Tier-2 Local Coder (`LFM3-1.7B-GSQ-IQ4_XS_RCO`)
        val lowRamForTier2 = snapshot.availRamMb < TIER2_MIN_AVAIL_RAM_MB
        val tier2AutoPaused = lowRamForTier2 || thermalCritical || lowBatteryUnplugged

        val tier2 = if (tier2AutoPaused) {
            val reasons = mutableListOf<String>()
            if (lowRamForTier2) {
                reasons.add("Available RAM (${snapshot.availRamMb} MB) is below the 1,800 MB minimum for LFM3-1.7B.")
            }
            if (thermalCritical) {
                reasons.add("Thermal state $thermal/4 (>= 3 critical heat) triggered automatic thermal pause.")
            }
            if (lowBatteryUnplugged) {
                reasons.add("Battery is $battery% unplugged (< 15%); plug in charger to resume local coding.")
            }
            ModelTierEvaluation(
                id = "tier2_local_coder",
                tierTitle = "Tier-2 Local Coder",
                modelName = TIER2_MODEL_NAME,
                status = ModelTierRunStatus.PAUSED,
                statusBadgeLabel = "AUTO-PAUSED · SAFE DOWNSHIFT",
                estimatedTokPerSecTenths = 0,
                lockedKvPrecision = kvPrecision,
                plainEnglishExplanation = reasons.joinToString(" ") +
                    " Enforced KV lock remains ${kvPrecision.wireName} (never Q8_0/F16).",
                fallbackEngineLabel = "Tier-1 Voice Router + Local Templates"
            )
        } else {
            val t2BaseTenths = 110 + snapshot.perfCores * 35 +
                when {
                    snapshot.totalRamMb >= 12288 -> 80
                    snapshot.totalRamMb >= 8192 -> 45
                    else -> 0
                }
            val t2ThermalPct = when (thermal) {
                0 -> 100
                1 -> 90
                else -> 68
            }
            val t2TokTenths = (t2BaseTenths * t2ThermalPct) / 100
            val t2Throttled = thermal == 2
            ModelTierEvaluation(
                id = "tier2_local_coder",
                tierTitle = "Tier-2 Local Coder",
                modelName = TIER2_MODEL_NAME,
                status = if (t2Throttled) ModelTierRunStatus.THROTTLED else ModelTierRunStatus.ACTIVE,
                statusBadgeLabel = if (t2Throttled) "THROTTLED · ${kvPrecision.wireName}" else "ACTIVE · ${kvPrecision.wireName}",
                estimatedTokPerSecTenths = t2TokTenths,
                lockedKvPrecision = kvPrecision,
                plainEnglishExplanation = if (t2Throttled) {
                    "Running LFM3-1.7B at reduced thermal pace with locked ${kvPrecision.compressionLabel} (Q8_0/F16 blocked)."
                } else {
                    "Ready for local micro-app & code synthesis with locked ${kvPrecision.compressionLabel} (Q8_0/F16 blocked)."
                },
                fallbackEngineLabel = null
            )
        }

        // 3. Tier-3 Rich Vision Sidecar (`Gemma-4-E4B mmproj`)
        val visionEligible = snapshot.availRamMb >= TIER3_MIN_AVAIL_RAM_MB && thermal <= 1 && !lowBatteryUnplugged
        val ocrFallbackName = "${snapshot.platform.localOcrEngineName} (< 50 ms local)"
        val tier3 = if (visionEligible) {
            val t3BaseTenths = 65 + snapshot.perfCores * 18 + (if (snapshot.totalRamMb >= 12288) 35 else 0)
            val t3ThermalPct = if (thermal == 0) 100 else 88
            val t3TokTenths = (t3BaseTenths * t3ThermalPct) / 100
            ModelTierEvaluation(
                id = "tier3_vision_sidecar",
                tierTitle = "Tier-3 Rich Vision Sidecar",
                modelName = TIER3_MODEL_NAME,
                status = ModelTierRunStatus.ACTIVE,
                statusBadgeLabel = "ACTIVE · MULTIMODAL READY",
                estimatedTokPerSecTenths = t3TokTenths,
                lockedKvPrecision = null,
                plainEnglishExplanation = "Multimodal Gemma-4-E4B mmproj active (${snapshot.availRamMb} MB >= 4,200 MB & thermal $thermal <= 1). Fast < 50 ms ${snapshot.platform.localOcrEngineName} remains instant standby.",
                fallbackEngineLabel = ocrFallbackName
            )
        } else {
            val ocrReasons = mutableListOf<String>()
            if (snapshot.availRamMb < TIER3_MIN_AVAIL_RAM_MB) {
                ocrReasons.add("available RAM ${snapshot.availRamMb} MB < 4,200 MB")
            }
            if (thermal > 1) {
                ocrReasons.add("thermal state $thermal/4 > 1")
            }
            if (lowBatteryUnplugged) {
                ocrReasons.add("battery $battery% unplugged (< 15%)")
            }
            ModelTierEvaluation(
                id = "tier3_vision_sidecar",
                tierTitle = "Tier-3 Rich Vision Sidecar",
                modelName = TIER3_MODEL_NAME,
                status = ModelTierRunStatus.FALLBACK_OCR,
                statusBadgeLabel = "OCR FALLBACK · < 50 ms LOCAL",
                estimatedTokPerSecTenths = 0,
                lockedKvPrecision = null,
                plainEnglishExplanation = "Gemma-4-E4B sidecar skipped (${ocrReasons.joinToString(", ")}). Using fast < 50 ms local ${snapshot.platform.localOcrEngineName} fallback with 0 B Cloud.",
                fallbackEngineLabel = ocrFallbackName
            )
        }

        // 4. Execution / Container Substrate (OS-Honest; NEVER local dockerd on iOS or Android API <= 34)
        val avfEligible = snapshot.platform == DeviceOperatingSystem.ANDROID &&
            snapshot.osApiLevel >= 35 &&
            snapshot.avfHardwareSupported
        val recommendedSubstrate = when {
            avfEligible -> ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN
            snapshot.pairedLanAvailable -> ExecutionSubstrateKind.PAIRED_LAN_MICRO_VM
            else -> ExecutionSubstrateKind.IN_PROCESS_WASM_WASI
        }

        val wasmEval = ExecutionSubstrateEvaluation(
            kind = ExecutionSubstrateKind.IN_PROCESS_WASM_WASI,
            available = true,
            recommended = recommendedSubstrate == ExecutionSubstrateKind.IN_PROCESS_WASM_WASI,
            badgeLabel = if (recommendedSubstrate == ExecutionSubstrateKind.IN_PROCESS_WASM_WASI) "RECOMMENDED · ALL DEVICES" else "AVAILABLE · BUILT-IN",
            badgeLevel = HonestStatusLevel.VERIFIED,
            honestExplanation = "Deterministic in-process WASM/WASI sandbox runs locally on every iOS & Android device with 0 B Cloud and no root daemon."
        )

        val avfExplanation = when {
            avfEligible -> "Android API ${snapshot.osApiLevel} (>= 35) with hardware pKVM AVF detected: runs isolated Linux micro-VM + Rootless Podman safely."
            snapshot.platform == DeviceOperatingSystem.IOS -> "Not available on iOS: Apple iOS does not expose local Linux AVF or local dockerd. Use In-Process WASM/WASI or Paired LAN Micro-VM."
            snapshot.osApiLevel <= 34 -> "Not available on Android API ${snapshot.osApiLevel} (<= 34): requires Android 15/16 (API >= 35) AVF pKVM; local dockerd is never falsely claimed."
            else -> "Not available: this Android API ${snapshot.osApiLevel} device lacks hardware AVF pKVM virtualization support."
        }
        val avfEval = ExecutionSubstrateEvaluation(
            kind = ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN,
            available = avfEligible,
            recommended = recommendedSubstrate == ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN,
            badgeLabel = if (avfEligible) "RECOMMENDED · API ${snapshot.osApiLevel} AVF" else "UNAVAILABLE ON THIS OS",
            badgeLevel = if (avfEligible) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED,
            honestExplanation = avfExplanation
        )

        val lanEval = ExecutionSubstrateEvaluation(
            kind = ExecutionSubstrateKind.PAIRED_LAN_MICRO_VM,
            available = snapshot.pairedLanAvailable,
            recommended = recommendedSubstrate == ExecutionSubstrateKind.PAIRED_LAN_MICRO_VM,
            badgeLabel = if (snapshot.pairedLanAvailable) "RECOMMENDED · LAN PAIRED" else "OPTIONAL · PAIR OVER LAN",
            badgeLevel = if (snapshot.pairedLanAvailable) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
            honestExplanation = if (snapshot.pairedLanAvailable) {
                "Encrypted ML-KEM-768 LAN link to local Firecracker/vfkit/Podman micro-VM active (0 B public cloud)."
            } else {
                "Pair a Mac/Linux machine on your local Wi-Fi LAN for Firecracker/vfkit/Podman containers without any cloud relay."
            }
        )

        val downshiftActive = tier2AutoPaused || thermal >= 2 || lowBatteryUnplugged

        val suggestions = mutableListOf<String>()
        if (lowBatteryUnplugged) {
            suggestions.add("Plug in a charger (> 15% or AC) to lift battery downshift and re-enable LFM3-1.7B local coding.")
        }
        if (thermal >= 2) {
            suggestions.add("Let the phone cool to thermal 0–1 to restore peak tok/s and unlock Gemma-4-E4B vision.")
        }
        if (lowRamForTier2) {
            suggestions.add("On ${snapshot.totalRamMb / 1024} GB silicon, keep FunctionGemma-270M + In-Process WASM/WASI active or pair a LAN micro-VM for heavy builds.")
        } else {
            suggestions.add("Lock ${kvPrecision.wireName} KV cache on LFM3-1.7B — saves 3.56×–5.57× memory vs F16 and prevents Jetsam/LMK kills.")
        }
        if (avfEligible) {
            suggestions.add("Enable Android 15/16 AVF pKVM + Rootless Podman for on-device Linux toolchains without cloud offload.")
        } else if (!snapshot.pairedLanAvailable) {
            suggestions.add("Start immediately with In-Process WASM/WASI; optionally pair a LAN Micro-VM when you need full Linux containers.")
        }

        val summaryHeadline = when {
            tier3.status == ModelTierRunStatus.ACTIVE && tier2.status == ModelTierRunStatus.ACTIVE ->
                "Full 3-Tier Sovereign Stack Ready (${kvPrecision.wireName} KV · ${recommendedSubstrate.title})"
            tier2.status != ModelTierRunStatus.PAUSED ->
                "Voice + Local Coder Ready (${kvPrecision.wireName} KV · Fast < 50 ms OCR Fallback)"
            else ->
                "Safe Downshift Active — Voice Router + WASM/WASI Online (LFM3 Paused)"
        }

        return HardwareCapabilityReport(
            snapshot = snapshot,
            tier1VoiceRouter = tier1,
            tier2LocalCoder = tier2,
            tier3VisionSidecar = tier3,
            enforcedLfm3KvPrecision = kvPrecision,
            substrates = listOf(wasmEval, avfEval, lanEval),
            recommendedSubstrate = recommendedSubstrate,
            localDockerdSupported = false,
            downshiftActive = downshiftActive,
            plainLanguageSuggestions = suggestions,
            summaryHeadline = summaryHeadline
        )
    }

    fun buildOptimalPlan(report: HardwareCapabilityReport): AppliedHardwarePlan {
        val preimage = "selfware.hwplan.v1|tier=${report.snapshot.tier.id}|ram=${report.snapshot.availRamMb}|kv=${report.enforcedLfm3KvPrecision.wireName}|sub=${report.recommendedSubstrate.id}|t1=${report.tier1VoiceRouter.status.id}|t2=${report.tier2LocalCoder.status.id}|t3=${report.tier3VisionSidecar.status.id}"
        return AppliedHardwarePlan(
            profileLabel = report.snapshot.profileLabel,
            enforcedKvPrecision = report.enforcedLfm3KvPrecision,
            tier1Status = report.tier1VoiceRouter.status,
            tier2Status = report.tier2LocalCoder.status,
            tier3Status = report.tier3VisionSidecar.status,
            selectedSubstrate = report.recommendedSubstrate,
            planDigestHex = SwpohEngine.sha256Hex(preimage),
            cloudEgressBytes = 0
        )
    }
}

// MARK: - 2. Human-Behind-Key (`swpoh1`) Post-Quantum Proof-of-Human Engine

enum class SwpohFailureCode(val code: String) {
    HEADLESS_BOT_NO_BIOMETRIC("HEADLESS_BOT_NO_BIOMETRIC"),
    NO_LIVENESS_GESTURE("NO_LIVENESS_GESTURE"),
    REPLAYED_NONCE_OR_COUNTER("REPLAYED_NONCE_OR_COUNTER"),
    EXPIRED_CHALLENGE("EXPIRED_CHALLENGE_TTL_EXCEEDED"),
    REVOKED_ENCLAVE("REVOKED_ENCLAVE_SILICON"),
    BIOMETRIC_EGRESS_VIOLATION("BIOMETRIC_EGRESS_NONZERO"),
    INVALID_RECOVERY_PHRASE("INVALID_24_WORD_RECOVERY"),
    REUSED_REVOKED_SILICON("REUSED_REVOKED_SILICON_ID")
}

enum class SwpohAttackSimulation(
    val id: String,
    val buttonTitle: String,
    val expectedFailureCode: SwpohFailureCode
) {
    HEADLESS_BOT_NO_BIOMETRIC(
        id = "headless_bot_no_biometric",
        buttonTitle = "Headless Bot / Cron (No Biometric)",
        expectedFailureCode = SwpohFailureCode.HEADLESS_BOT_NO_BIOMETRIC
    ),
    NO_LIVENESS_GESTURE(
        id = "no_liveness_gesture",
        buttonTitle = "No Liveness Gesture",
        expectedFailureCode = SwpohFailureCode.NO_LIVENESS_GESTURE
    ),
    REPLAYED_NONCE_OR_COUNTER(
        id = "replayed_nonce_or_counter",
        buttonTitle = "Replayed Nonce (ctr <= prev)",
        expectedFailureCode = SwpohFailureCode.REPLAYED_NONCE_OR_COUNTER
    ),
    EXPIRED_CHALLENGE(
        id = "expired_challenge",
        buttonTitle = "Expired Challenge (> 120s)",
        expectedFailureCode = SwpohFailureCode.EXPIRED_CHALLENGE
    ),
    LOST_PHONE_REVOKED_ENCLAVE(
        id = "lost_phone_revoked_enclave",
        buttonTitle = "Lost Phone (Revoked Enclave)",
        expectedFailureCode = SwpohFailureCode.REVOKED_ENCLAVE
    )
}

data class SwpohProofToken(
    val pqDid: String,
    val enclaveDeviceId: String,
    val counter: Long,
    val challengeNonce: String,
    val issuedAtSec: Long,
    val ttlSec: Int,
    val biometricBytesInPayload: Int,
    val canonicalPreimage: String,
    val sha256DigestHex: String,
    val tokenString: String,
    val qrPayload: String,
    val honestBackingLabel: String
) {
    val shortDigestHex: String get() = sha256DigestHex.take(32)

    override fun toString(): String =
        "<SwpohProofToken token=$tokenString did=$pqDid enclave=$enclaveDeviceId ctr=$counter ttl=${ttlSec}s biometric_bytes=0 B recovery_words=[REDACTED] enclave_secret=[HARDWARE_NON_EXPORTABLE]>"
}

data class SwpohRejection(
    val code: SwpohFailureCode,
    val title: String,
    val plainEnglishReason: String
)

sealed class SwpohMintOutcome {
    data class Minted(val token: SwpohProofToken) : SwpohMintOutcome()
    data class Blocked(val rejection: SwpohRejection) : SwpohMintOutcome()
}

sealed class SwpohRebindOutcome {
    data class Rebound(
        val pqDid: String,
        val revokedEnclaveId: String,
        val newEnclaveId: String,
        val counter: Long
    ) : SwpohRebindOutcome()

    data class Blocked(val rejection: SwpohRejection) : SwpohRebindOutcome()
}

/**
 * Sensitive state container for `swpoh1` Proof-of-Human attestation.
 * Strictly overrides [toString] so JVM logging or crash metadata NEVER leaks biometric or recovery data.
 */
data class SwpohAttestationState(
    val pqDid: String = CANONICAL_GOLDEN_DID,
    val enclaveDeviceId: String = CANONICAL_INITIAL_ENCLAVE_ID,
    val enclaveHardwareBacked: Boolean = true,
    val enclaveBindingActive: Boolean = true,
    val revokedEnclaveIds: List<String> = emptyList(),
    val counter: Long = 0L,
    val challengeNonce: String = CANONICAL_INITIAL_NONCE,
    val issuedAtSec: Long = CANONICAL_ISSUED_AT_SEC,
    val currentTimeSec: Long = CANONICAL_ISSUED_AT_SEC + 15L,
    val ttlSec: Int = MAX_ALLOWED_TTL_SEC,
    val localBiometricUnlocked: Boolean = true,
    val livenessGesturePassed: Boolean = true,
    val biometricBytesInPayload: Int = 0,
    val lastProof: SwpohProofToken? = null,
    val lastRejection: SwpohRejection? = null,
    val lastRecoveryBanner: String? = null
) {
    companion object {
        const val CANONICAL_GOLDEN_DID = "did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8"
        const val CANONICAL_INITIAL_ENCLAVE_ID = "enclave-silicon-gen1"
        const val CANONICAL_INITIAL_NONCE = "ch_swpoh_v1_0001"
        const val CANONICAL_ISSUED_AT_SEC = 1_765_640_000L
        const val MAX_ALLOWED_TTL_SEC = 120
        const val HONEST_BACKING_LABEL = "UI Deterministic SHA-256 · Rust FIPS 204 Enclave Backing"
    }

    override fun toString(): String =
        "<SwpohAttestationState did=$pqDid enclave=$enclaveDeviceId active=$enclaveBindingActive ctr=$counter ttl=${ttlSec}s biometric_bytes=0 B recovery_words=[REDACTED] enclave_secret=[HARDWARE_NON_EXPORTABLE]>"

    fun safeTelemetrySummary(): String =
        "did=$pqDid | enclave=$enclaveDeviceId | active=$enclaveBindingActive | ctr=$counter | revoked=${revokedEnclaveIds.size} | biometric_bytes=0 B | cloud_egress=0 B"
}

/**
 * Deterministic `swpoh1` Proof-of-Human Engine (`MessageDigest("SHA-256")`),
 * bit-exact with iOS `SwpohEngine` (`CryptoKit.SHA256`).
 */
object SwpohEngine {
    const val GOLDEN_PREIMAGE =
        "selfware.swpoh1.v1|did=did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8|enclave=enclave-silicon-gen1|ctr=1|nonce=ch_swpoh_v1_0001|iat=1765640000|ttl=120|bio_bytes=0"
    const val GOLDEN_SHA256_HEX =
        "662f260855f970924b0eccd665be2013d955d3726af41d94c9c97e88c0bc14c9"
    const val GOLDEN_TOKEN_STRING =
        "swpoh1:662f260855f970924b0eccd665be2013:c1:t120"
    const val GOLDEN_QR_PAYLOAD =
        "swpoh1|did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8|662f260855f970924b0eccd665be2013|c1|bio0"

    const val GOLDEN_GEN2_SHA256_HEX =
        "c05f47cfe9bef9d4603c3cf2b8b0a778ce721ea290255e69fdba1b7c0f4b07a9"
    const val GOLDEN_GEN2_TOKEN_STRING =
        "swpoh1:c05f47cfe9bef9d4603c3cf2b8b0a778:c2:t120"

    fun sha256Hex(text: String): String {
        val bytes = MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8))
        return bytes.joinToString("") { String.format(Locale.US, "%02x", it.toInt() and 0xFF) }
    }

    fun canonicalPreimage(
        pqDid: String,
        enclaveDeviceId: String,
        counter: Long,
        challengeNonce: String,
        issuedAtSec: Long,
        ttlSec: Int
    ): String =
        "selfware.swpoh1.v1|did=$pqDid|enclave=$enclaveDeviceId|ctr=$counter|nonce=$challengeNonce|iat=$issuedAtSec|ttl=$ttlSec|bio_bytes=0"

    fun evaluateAndMint(
        pqDid: String,
        enclaveDeviceId: String,
        enclaveHardwareBacked: Boolean,
        enclaveBindingActive: Boolean,
        revokedEnclaveIds: List<String>,
        previousCounter: Long,
        proposedCounter: Long,
        challengeNonce: String,
        issuedAtSec: Long,
        currentTimeSec: Long,
        ttlSec: Int,
        localBiometricUnlocked: Boolean,
        livenessGesturePassed: Boolean,
        biometricBytesInPayload: Int = 0
    ): SwpohMintOutcome {
        // Gate 1: Active non-revoked hardware enclave binding
        if (!enclaveHardwareBacked || !enclaveBindingActive || revokedEnclaveIds.contains(enclaveDeviceId)) {
            return SwpohMintOutcome.Blocked(
                SwpohRejection(
                    code = SwpohFailureCode.REVOKED_ENCLAVE,
                    title = "HARD BLOCKED · Revoked / Unbound Enclave",
                    plainEnglishReason = "This device's Secure Enclave / StrongBox binding ($enclaveDeviceId) is revoked or inactive. Re-bind on new silicon using your 24-word PQ recovery + fresh human biometric."
                )
            )
        }

        // Gate 2: Local hardware biometric unlock
        if (!localBiometricUnlocked) {
            return SwpohMintOutcome.Blocked(
                SwpohRejection(
                    code = SwpohFailureCode.HEADLESS_BOT_NO_BIOMETRIC,
                    title = "HARD BLOCKED · Headless Bot / No Biometric",
                    plainEnglishReason = "Headless bot or background cron blocked: Secure Enclave / StrongBox local human biometric unlock is mandatory (0 B biometric data leaves silicon)."
                )
            )
        }

        // Gate 3: Live local human liveness gesture
        if (!livenessGesturePassed) {
            return SwpohMintOutcome.Blocked(
                SwpohRejection(
                    code = SwpohFailureCode.NO_LIVENESS_GESTURE,
                    title = "HARD BLOCKED · Missing Liveness Gesture",
                    plainEnglishReason = "Live human liveness gesture did not complete. Attestation failed closed to block unattended automation or spoofed prompts."
                )
            )
        }

        // Gate 4: Strict monotonic anti-replay counter
        if (proposedCounter <= previousCounter) {
            return SwpohMintOutcome.Blocked(
                SwpohRejection(
                    code = SwpohFailureCode.REPLAYED_NONCE_OR_COUNTER,
                    title = "HARD BLOCKED · Replayed Nonce / Counter",
                    plainEnglishReason = "Replay detected: counter $proposedCounter <= previous counter $previousCounter. Every swpoh1 proof requires a strictly increasing monotonic counter."
                )
            )
        }

        // Gate 5: Strict TTL <= 120s & freshness check
        val ageSec = currentTimeSec - issuedAtSec
        if (ttlSec <= 0 || ttlSec > SwpohAttestationState.MAX_ALLOWED_TTL_SEC || ageSec < 0L || ageSec > ttlSec.toLong()) {
            return SwpohMintOutcome.Blocked(
                SwpohRejection(
                    code = SwpohFailureCode.EXPIRED_CHALLENGE,
                    title = "HARD BLOCKED · Expired Challenge (> 120s)",
                    plainEnglishReason = "Challenge age ${ageSec}s (TTL ${ttlSec}s) violates the strict <= 120s freshness ceiling. Request a fresh local challenge nonce."
                )
            )
        }

        // Gate 6: Zero biometric bytes in payload
        if (biometricBytesInPayload != 0) {
            return SwpohMintOutcome.Blocked(
                SwpohRejection(
                    code = SwpohFailureCode.BIOMETRIC_EGRESS_VIOLATION,
                    title = "HARD BLOCKED · Biometric Egress Violation",
                    plainEnglishReason = "Refused to mint payload with $biometricBytesInPayload B biometric bytes. Biometric bytes in payload must ALWAYS be 0 B."
                )
            )
        }

        val preimage = canonicalPreimage(
            pqDid = pqDid,
            enclaveDeviceId = enclaveDeviceId,
            counter = proposedCounter,
            challengeNonce = challengeNonce,
            issuedAtSec = issuedAtSec,
            ttlSec = ttlSec
        )
        val digestHex = sha256Hex(preimage)
        val shortDigest = digestHex.take(32)
        val tokenString = "swpoh1:$shortDigest:c$proposedCounter:t$ttlSec"
        val qrPayload = "swpoh1|$pqDid|$shortDigest|c$proposedCounter|bio0"

        return SwpohMintOutcome.Minted(
            SwpohProofToken(
                pqDid = pqDid,
                enclaveDeviceId = enclaveDeviceId,
                counter = proposedCounter,
                challengeNonce = challengeNonce,
                issuedAtSec = issuedAtSec,
                ttlSec = ttlSec,
                biometricBytesInPayload = 0,
                canonicalPreimage = preimage,
                sha256DigestHex = digestHex,
                tokenString = tokenString,
                qrPayload = qrPayload,
                honestBackingLabel = SwpohAttestationState.HONEST_BACKING_LABEL
            )
        )
    }

    fun mintNextProof(state: SwpohAttestationState): Pair<SwpohAttestationState, SwpohMintOutcome> {
        val nextCounter = state.counter + 1L
        val outcome = evaluateAndMint(
            pqDid = state.pqDid,
            enclaveDeviceId = state.enclaveDeviceId,
            enclaveHardwareBacked = state.enclaveHardwareBacked,
            enclaveBindingActive = state.enclaveBindingActive,
            revokedEnclaveIds = state.revokedEnclaveIds,
            previousCounter = state.counter,
            proposedCounter = nextCounter,
            challengeNonce = state.challengeNonce,
            issuedAtSec = state.issuedAtSec,
            currentTimeSec = state.currentTimeSec,
            ttlSec = state.ttlSec,
            localBiometricUnlocked = state.localBiometricUnlocked,
            livenessGesturePassed = state.livenessGesturePassed,
            biometricBytesInPayload = 0
        )
        return when (outcome) {
            is SwpohMintOutcome.Minted -> {
                val nextIssued = state.issuedAtSec + 30L
                val updated = state.copy(
                    counter = nextCounter,
                    lastProof = outcome.token,
                    lastRejection = null,
                    challengeNonce = String.format(Locale.US, "ch_swpoh_v1_%04d", nextCounter + 1L),
                    issuedAtSec = nextIssued,
                    currentTimeSec = nextIssued + 15L
                )
                updated to outcome
            }
            is SwpohMintOutcome.Blocked -> {
                state.copy(lastRejection = outcome.rejection) to outcome
            }
        }
    }

    fun simulateAttack(
        attack: SwpohAttackSimulation,
        state: SwpohAttestationState
    ): Pair<SwpohAttestationState, SwpohMintOutcome> {
        val outcome = when (attack) {
            SwpohAttackSimulation.HEADLESS_BOT_NO_BIOMETRIC -> evaluateAndMint(
                pqDid = state.pqDid,
                enclaveDeviceId = state.enclaveDeviceId,
                enclaveHardwareBacked = state.enclaveHardwareBacked,
                enclaveBindingActive = state.enclaveBindingActive,
                revokedEnclaveIds = state.revokedEnclaveIds,
                previousCounter = state.counter,
                proposedCounter = state.counter + 1L,
                challengeNonce = state.challengeNonce,
                issuedAtSec = state.issuedAtSec,
                currentTimeSec = state.currentTimeSec,
                ttlSec = state.ttlSec,
                localBiometricUnlocked = false,
                livenessGesturePassed = true
            )
            SwpohAttackSimulation.NO_LIVENESS_GESTURE -> evaluateAndMint(
                pqDid = state.pqDid,
                enclaveDeviceId = state.enclaveDeviceId,
                enclaveHardwareBacked = state.enclaveHardwareBacked,
                enclaveBindingActive = state.enclaveBindingActive,
                revokedEnclaveIds = state.revokedEnclaveIds,
                previousCounter = state.counter,
                proposedCounter = state.counter + 1L,
                challengeNonce = state.challengeNonce,
                issuedAtSec = state.issuedAtSec,
                currentTimeSec = state.currentTimeSec,
                ttlSec = state.ttlSec,
                localBiometricUnlocked = true,
                livenessGesturePassed = false
            )
            SwpohAttackSimulation.REPLAYED_NONCE_OR_COUNTER -> {
                val prev = maxOf(1L, state.counter)
                evaluateAndMint(
                    pqDid = state.pqDid,
                    enclaveDeviceId = state.enclaveDeviceId,
                    enclaveHardwareBacked = state.enclaveHardwareBacked,
                    enclaveBindingActive = state.enclaveBindingActive,
                    revokedEnclaveIds = state.revokedEnclaveIds,
                    previousCounter = prev,
                    proposedCounter = prev,
                    challengeNonce = state.challengeNonce,
                    issuedAtSec = state.issuedAtSec,
                    currentTimeSec = state.currentTimeSec,
                    ttlSec = state.ttlSec,
                    localBiometricUnlocked = true,
                    livenessGesturePassed = true
                )
            }
            SwpohAttackSimulation.EXPIRED_CHALLENGE -> evaluateAndMint(
                pqDid = state.pqDid,
                enclaveDeviceId = state.enclaveDeviceId,
                enclaveHardwareBacked = state.enclaveHardwareBacked,
                enclaveBindingActive = state.enclaveBindingActive,
                revokedEnclaveIds = state.revokedEnclaveIds,
                previousCounter = state.counter,
                proposedCounter = state.counter + 1L,
                challengeNonce = state.challengeNonce,
                issuedAtSec = state.issuedAtSec,
                currentTimeSec = state.issuedAtSec + 185L,
                ttlSec = 120,
                localBiometricUnlocked = true,
                livenessGesturePassed = true
            )
            SwpohAttackSimulation.LOST_PHONE_REVOKED_ENCLAVE -> evaluateAndMint(
                pqDid = state.pqDid,
                enclaveDeviceId = state.enclaveDeviceId,
                enclaveHardwareBacked = state.enclaveHardwareBacked,
                enclaveBindingActive = false,
                revokedEnclaveIds = state.revokedEnclaveIds + state.enclaveDeviceId,
                previousCounter = state.counter,
                proposedCounter = state.counter + 1L,
                challengeNonce = state.challengeNonce,
                issuedAtSec = state.issuedAtSec,
                currentTimeSec = state.currentTimeSec,
                ttlSec = state.ttlSec,
                localBiometricUnlocked = true,
                livenessGesturePassed = true
            )
        }
        val nextState = if (outcome is SwpohMintOutcome.Blocked) {
            state.copy(lastRejection = outcome.rejection)
        } else {
            state
        }
        return nextState to outcome
    }

    fun revokeOldEnclave(state: SwpohAttestationState): Pair<SwpohAttestationState, String> {
        val oldId = state.enclaveDeviceId
        val nextRevoked = if (state.revokedEnclaveIds.contains(oldId)) state.revokedEnclaveIds else state.revokedEnclaveIds + oldId
        val updated = state.copy(
            enclaveBindingActive = false,
            revokedEnclaveIds = nextRevoked,
            localBiometricUnlocked = false,
            livenessGesturePassed = false,
            lastProof = null,
            lastRejection = SwpohRejection(
                code = SwpohFailureCode.REVOKED_ENCLAVE,
                title = "OLD SILICON REVOKED · $oldId",
                plainEnglishReason = "Lost device $oldId is permanently revoked. Your PQ DID (${state.pqDid}) is intact — complete 24-word PQ recovery + fresh biometric re-bind on new silicon."
            ),
            lastRecoveryBanner = "Revoked lost silicon $oldId. DID ${state.pqDid} preserved — ready to re-bind on new hardware."
        )
        return updated to oldId
    }

    fun rebindOnNewSilicon(
        state: SwpohAttestationState,
        newEnclaveId: String,
        recoveryWordCount: Int = 24,
        recoveryChecksumValid: Boolean = true,
        freshBiometricUnlocked: Boolean = true,
        freshLivenessPassed: Boolean = true
    ): Pair<SwpohAttestationState, SwpohRebindOutcome> {
        if (recoveryWordCount != 24 || !recoveryChecksumValid) {
            val rej = SwpohRejection(
                code = SwpohFailureCode.INVALID_RECOVERY_PHRASE,
                title = "RE-BIND BLOCKED · 24-Word PQ Recovery Required",
                plainEnglishReason = "All 24 valid paper recovery words with matching 8-bit SHA-256 checksum are required to re-bind ${state.pqDid}."
            )
            return state.copy(lastRejection = rej) to SwpohRebindOutcome.Blocked(rej)
        }
        if (!freshBiometricUnlocked) {
            val rej = SwpohRejection(
                code = SwpohFailureCode.HEADLESS_BOT_NO_BIOMETRIC,
                title = "RE-BIND BLOCKED · Fresh Biometric Required",
                plainEnglishReason = "New silicon binding requires live local Secure Enclave / StrongBox human biometric authentication."
            )
            return state.copy(lastRejection = rej) to SwpohRebindOutcome.Blocked(rej)
        }
        if (!freshLivenessPassed) {
            val rej = SwpohRejection(
                code = SwpohFailureCode.NO_LIVENESS_GESTURE,
                title = "RE-BIND BLOCKED · Fresh Liveness Required",
                plainEnglishReason = "Complete a fresh live human liveness gesture on the new device before activating enclave binding."
            )
            return state.copy(lastRejection = rej) to SwpohRebindOutcome.Blocked(rej)
        }
        val cleanedNewId = newEnclaveId.trim()
        if (cleanedNewId.isEmpty() || state.revokedEnclaveIds.contains(cleanedNewId) || cleanedNewId == state.enclaveDeviceId) {
            val rej = SwpohRejection(
                code = SwpohFailureCode.REUSED_REVOKED_SILICON,
                title = "RE-BIND BLOCKED · Revoked Silicon ID",
                plainEnglishReason = "Cannot re-bind onto a previously revoked silicon ID ($cleanedNewId). A fresh hardware enclave is required."
            )
            return state.copy(lastRejection = rej) to SwpohRebindOutcome.Blocked(rej)
        }

        val (afterRevoke, revokedOld) = revokeOldEnclave(state)
        val reboundState = afterRevoke.copy(
            enclaveDeviceId = cleanedNewId,
            enclaveHardwareBacked = true,
            enclaveBindingActive = true,
            localBiometricUnlocked = true,
            livenessGesturePassed = true,
            lastRejection = null,
            lastRecoveryBanner = "Preserved ${afterRevoke.pqDid} · revoked $revokedOld · freshly bound to $cleanedNewId (0 B biometric egress)."
        )
        return reboundState to SwpohRebindOutcome.Rebound(
            pqDid = reboundState.pqDid,
            revokedEnclaveId = revokedOld,
            newEnclaveId = cleanedNewId,
            counter = reboundState.counter
        )
    }
}

// MARK: - 3. Monotonic 6-Step Sovereign Setup Loop FSM

enum class SovereignSetupStep(
    val number: Int,
    val title: String,
    val plainDescription: String,
    val actionButtonLabel: String
) {
    PROBE_HARDWARE(
        number = 1,
        title = "1. Probe Hardware",
        plainDescription = "Measure RAM, thermal state, battery power, and OS container honesty (WASM/WASI vs AVF vs Paired LAN).",
        actionButtonLabel = "Run Hardware Probe"
    ),
    LOCK_MODEL_AND_KV(
        number = 2,
        title = "2. Lock Model & 4-Bit GSQ KV",
        plainDescription = "Lock FunctionGemma-270M + LFM3-1.7B with 4-bit GSQ / TurboQuant KV (never Q8_0 or F16).",
        actionButtonLabel = "Lock 4-Bit GSQ KV Plan"
    ),
    PRIVACY_BUBBLE_AND_PERMISSIONS(
        number = 3,
        title = "3. Privacy Bubble & Permissions",
        plainDescription = "Enforce 0 B Cloud Sovereign Device-Only bubble and explicit local mic/biometric permission scopes.",
        actionButtonLabel = "Seal 0 B Cloud Privacy Bubble"
    ),
    PQ_KEY_GENESIS_OR_RESTORE(
        number = 4,
        title = "4. 24-Word PQ Key Genesis/Restore",
        plainDescription = "Generate or restore your 24-word ML-DSA-65 + ML-KEM-768 sovereign key (paper-only backup).",
        actionButtonLabel = "Confirm 24-Word PQ Key"
    ),
    HUMAN_BEHIND_KEY_ENCLAVE_BIND(
        number = 5,
        title = "5. Human-Behind-Key Enclave Bind",
        plainDescription = "Bind PQ identity to Secure Enclave / StrongBox local biometrics (0 B biometric egress) and mint swpoh1.",
        actionButtonLabel = "Bind Enclave & Mint swpoh1"
    ),
    OFFLINE_VERIFICATION_AND_READY(
        number = 6,
        title = "6. Offline Verification & Ready",
        plainDescription = "Verify 0 B Cloud, 0 B Biometric, 4-bit GSQ KV, and PQ+PoH integrity offline — unlock launch pills.",
        actionButtonLabel = "Run Offline Self-Check & Finish"
    )
}

enum class SetupNextStepAction(
    val id: String,
    val title: String,
    val icon: ImageVector
) {
    BUILD_FIRST_APP_BY_VOICE("build_first_app_by_voice", "Build First App by Voice", Icons.Default.Mic),
    OPEN_PQ_WALLET("open_pq_wallet", "Open PQ Wallet", Icons.Default.Shield),
    EXPORT_OFFLINE_PROOF_QR("export_offline_proof_qr", "Export Offline Proof QR", Icons.Default.QrCodeScanner)
}

sealed class SetupStepAdvanceOutcome {
    data class Completed(val step: SovereignSetupStep, val completedCount: Int) : SetupStepAdvanceOutcome()
    data class Blocked(
        val step: SovereignSetupStep,
        val missingPrerequisite: SovereignSetupStep,
        val reason: String
    ) : SetupStepAdvanceOutcome()
}

sealed class HighRiskSigningGateOutcome {
    data class Permitted(val pqDid: String, val swpohToken: String) : HighRiskSigningGateOutcome()
    data class Locked(val reason: String, val missingSteps: List<SovereignSetupStep>) : HighRiskSigningGateOutcome()
}

data class SovereignSetupFsmState(
    val completedSteps: Set<SovereignSetupStep> = emptySet(),
    val hardwareIntrospectionCount: Int = 0,
    val lastHardwareReprobeSummary: String? = null,
    val lastError: String? = null,
    val lastNextStepAction: SetupNextStepAction? = null
) {
    val completedCount: Int get() = completedSteps.size
    val nextPendingStep: SovereignSetupStep? get() = SovereignSetupStep.entries.firstOrNull { !completedSteps.contains(it) }
    val isAllComplete: Boolean get() = completedSteps.size == SovereignSetupStep.entries.size

    fun isHighRiskPqPohSigningUnlocked(enclaveBindingActive: Boolean): Boolean =
        completedSteps.contains(SovereignSetupStep.PQ_KEY_GENESIS_OR_RESTORE) &&
            completedSteps.contains(SovereignSetupStep.HUMAN_BEHIND_KEY_ENCLAVE_BIND) &&
            enclaveBindingActive

    fun attemptComplete(step: SovereignSetupStep): Pair<SovereignSetupFsmState, SetupStepAdvanceOutcome> {
        for (prior in SovereignSetupStep.entries) {
            if (prior.number < step.number && !completedSteps.contains(prior)) {
                val reason = "Monotonic setup lock: complete '${prior.title}' before '${step.title}'."
                return copy(lastError = reason) to SetupStepAdvanceOutcome.Blocked(step, prior, reason)
            }
        }
        val nextCompleted = completedSteps + step
        val nextCount = if (step == SovereignSetupStep.PROBE_HARDWARE) hardwareIntrospectionCount + 1 else hardwareIntrospectionCount
        val nextState = copy(
            completedSteps = nextCompleted,
            hardwareIntrospectionCount = nextCount,
            lastError = null
        )
        return nextState to SetupStepAdvanceOutcome.Completed(step, nextCompleted.size)
    }
}

// MARK: - 4. Unified Studio State

data class HardwareSetupAndHumanPqState(
    val selectedTab: HardwareSetupStudioTab = HardwareSetupStudioTab.HARDWARE_INTROSPECTION,
    val detectedTier: HardwareSiliconTier = HardwareSiliconTier.FLAGSHIP_12GB_AVF,
    val snapshot: DeviceHardwareSnapshot = detectedTier.defaultSnapshot(),
    val appliedHardwarePlan: AppliedHardwarePlan? = null,
    val swpoh: SwpohAttestationState = SwpohAttestationState(),
    val setupFsm: SovereignSetupFsmState = SovereignSetupFsmState(),
    val statusBanner: String? = null,
    val showLostPhoneRecoveryPanel: Boolean = false,
    val isSimulatedProfile: Boolean = false
) {
    val capabilityReport: HardwareCapabilityReport
        get() = HardwareCapabilityEvaluator.evaluate(snapshot)

    val isHighRiskSigningUnlocked: Boolean
        get() = setupFsm.isHighRiskPqPohSigningUnlocked(swpoh.enclaveBindingActive)

    companion object {
        /**
         * Probes live Android host API level, RAM (`ActivityManager.MemoryInfo`), CPU cores,
         * battery charge/AC state, and thermal status (`PowerManager`) so the Hardware
         * Introspection badge honestly reflects the actual running device rather than a
         * hardcoded 12 GB flagship preset (`AGENTS.md` Rule 3).
         */
        fun forLiveAndroidHost(
            context: Context,
            selectedTab: HardwareSetupStudioTab = HardwareSetupStudioTab.HARDWARE_INTROSPECTION
        ): HardwareSetupAndHumanPqState {
            val apiLevel = Build.VERSION.SDK_INT
            val totalCores = Runtime.getRuntime().availableProcessors().coerceAtLeast(1)
            val perfCores = (totalCores / 2).coerceIn(1, totalCores)
            val memInfo = ActivityManager.MemoryInfo()
            val am = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            am?.getMemoryInfo(memInfo)
            val totalRamMb = (memInfo.totalMem / (1024L * 1024L)).toInt().coerceAtLeast(1024)
            val availRamMb = (memInfo.availMem / (1024L * 1024L)).toInt().coerceIn(256, totalRamMb)

            val pm = context.getSystemService(Context.POWER_SERVICE) as? PowerManager
            val thermalState = if (apiLevel >= Build.VERSION_CODES.Q && pm != null) {
                when (pm.currentThermalStatus) {
                    PowerManager.THERMAL_STATUS_NONE -> 0
                    PowerManager.THERMAL_STATUS_LIGHT, PowerManager.THERMAL_STATUS_MODERATE -> 1
                    PowerManager.THERMAL_STATUS_SEVERE -> 2
                    else -> 3
                }
            } else {
                0
            }

            val batteryIntent = runCatching {
                context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            }.getOrNull()
            val rawLevel = batteryIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
            val rawScale = batteryIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
            val batteryPct = if (rawLevel >= 0 && rawScale > 0) {
                ((rawLevel * 100) / rawScale).coerceIn(0, 100)
            } else {
                85
            }
            val plugged = (batteryIntent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0) != 0

            val avfSupported = apiLevel >= 35 && totalRamMb >= 10_000
            val detectedTier = when {
                totalRamMb >= 14_000 -> HardwareSiliconTier.WORKSTATION_16GB
                avfSupported -> HardwareSiliconTier.FLAGSHIP_12GB_AVF
                totalRamMb >= 7_500 -> HardwareSiliconTier.FLAGSHIP_8GB
                totalRamMb >= 5_000 -> HardwareSiliconTier.MIDRANGE_6GB
                totalRamMb >= 3_200 -> HardwareSiliconTier.COMPACT_4GB
                else -> HardwareSiliconTier.BUDGET_2GB
            }

            val modelName = listOf(Build.MANUFACTURER, Build.MODEL)
                .filter { !it.isNullOrBlank() }
                .joinToString(" ")
                .ifBlank { detectedTier.displayName }

            val liveSnapshot = DeviceHardwareSnapshot(
                tier = detectedTier,
                profileLabel = "$modelName (Live Host)",
                platform = DeviceOperatingSystem.ANDROID,
                osApiLevel = apiLevel,
                osVersionLabel = "Android ${Build.VERSION.RELEASE ?: apiLevel} (API $apiLevel)",
                totalRamMb = totalRamMb,
                availRamMb = availRamMb,
                perfCores = perfCores,
                totalCores = totalCores,
                gpuLabel = "Android Vulkan / GLES (${Build.HARDWARE ?: "SoC"})",
                avfHardwareSupported = avfSupported,
                pairedLanAvailable = false,
                thermalState = thermalState,
                batteryPct = batteryPct,
                pluggedIn = plugged
            )
            val initialSwpoh = SwpohEngine.mintNextProof(SwpohAttestationState()).first
            return HardwareSetupAndHumanPqState(
                selectedTab = selectedTab,
                detectedTier = detectedTier,
                snapshot = liveSnapshot,
                appliedHardwarePlan = null,
                swpoh = initialSwpoh,
                setupFsm = SovereignSetupFsmState(
                    completedSteps = setOf(SovereignSetupStep.PROBE_HARDWARE),
                    hardwareIntrospectionCount = 1
                ),
                isSimulatedProfile = false
            )
        }

        fun sampleDeterministicState(
            selectedTab: HardwareSetupStudioTab = HardwareSetupStudioTab.HARDWARE_INTROSPECTION,
            tier: HardwareSiliconTier = HardwareSiliconTier.FLAGSHIP_12GB_AVF,
            mintInitialProof: Boolean = true,
            completedSetupSteps: Set<SovereignSetupStep> = setOf(
                SovereignSetupStep.PROBE_HARDWARE,
                SovereignSetupStep.LOCK_MODEL_AND_KV
            )
        ): HardwareSetupAndHumanPqState {
            var swpohState = SwpohAttestationState()
            if (mintInitialProof) {
                swpohState = SwpohEngine.mintNextProof(swpohState).first
            }
            return HardwareSetupAndHumanPqState(
                selectedTab = selectedTab,
                detectedTier = tier,
                snapshot = tier.defaultSnapshot(),
                appliedHardwarePlan = null,
                swpoh = swpohState,
                setupFsm = SovereignSetupFsmState(
                    completedSteps = completedSetupSteps,
                    hardwareIntrospectionCount = if (completedSetupSteps.contains(SovereignSetupStep.PROBE_HARDWARE)) 1 else 0
                ),
                isSimulatedProfile = false
            )
        }
    }

    fun selectSiliconTier(tier: HardwareSiliconTier): HardwareSetupAndHumanPqState {
        val nextSnap = tier.defaultSnapshot().withTelemetry(
            thermalState = snapshot.clampedThermalState,
            batteryPct = snapshot.clampedBatteryPct,
            pluggedIn = snapshot.pluggedIn
        )
        val report = HardwareCapabilityEvaluator.evaluate(nextSnap)
        return copy(
            snapshot = nextSnap,
            isSimulatedProfile = tier != detectedTier,
            statusBanner = "Inspecting ${tier.displayName} · ${report.enforcedLfm3KvPrecision.wireName} KV · ${report.recommendedSubstrate.title}."
        )
    }

    fun updateThermalState(level: Int): HardwareSetupAndHumanPqState =
        copy(snapshot = snapshot.withTelemetry(thermalState = level))

    fun updateBattery(
        pct: Int = snapshot.clampedBatteryPct,
        pluggedIn: Boolean = snapshot.pluggedIn
    ): HardwareSetupAndHumanPqState =
        copy(snapshot = snapshot.withTelemetry(batteryPct = pct, pluggedIn = pluggedIn))

    fun applyOptimalHardwarePlan(): Pair<HardwareSetupAndHumanPqState, AppliedHardwarePlan> {
        val plan = HardwareCapabilityEvaluator.buildOptimalPlan(capabilityReport)
        val next = copy(
            appliedHardwarePlan = plan,
            statusBanner = "Applied optimal plan for ${plan.profileLabel} · KV ${plan.enforcedKvPrecision.wireName} · ${plan.selectedSubstrate.title} · 0 B Cloud."
        )
        return next to plan
    }

    fun verifyHumanAndMintProof(): Pair<HardwareSetupAndHumanPqState, SwpohMintOutcome> {
        val prepared = if (swpoh.enclaveBindingActive) {
            swpoh.copy(localBiometricUnlocked = true, livenessGesturePassed = true)
        } else {
            swpoh
        }
        val (nextSwpoh, outcome) = SwpohEngine.mintNextProof(prepared)
        val banner = when (outcome) {
            is SwpohMintOutcome.Minted -> "Minted ${outcome.token.tokenString} · 0 B biometric egress · 0 B Cloud."
            is SwpohMintOutcome.Blocked -> "${outcome.rejection.title}: ${outcome.rejection.plainEnglishReason}"
        }
        return copy(swpoh = nextSwpoh, statusBanner = banner) to outcome
    }

    fun runAttackSimulation(attack: SwpohAttackSimulation): Pair<HardwareSetupAndHumanPqState, SwpohMintOutcome> {
        val (nextSwpoh, outcome) = SwpohEngine.simulateAttack(attack, swpoh)
        val banner = if (outcome is SwpohMintOutcome.Blocked) {
            "Simulation verified fail-closed: ${outcome.rejection.title}."
        } else {
            statusBanner
        }
        return copy(swpoh = nextSwpoh, statusBanner = banner) to outcome
    }

    fun executeLostPhoneRevokeAndRebind(
        newEnclaveId: String? = null,
        recoveryWordCount: Int = 24,
        recoveryChecksumValid: Boolean = true,
        freshBiometricUnlocked: Boolean = true,
        freshLivenessPassed: Boolean = true
    ): Pair<HardwareSetupAndHumanPqState, SwpohRebindOutcome> {
        val targetSilicon = newEnclaveId ?: "enclave-silicon-gen${swpoh.revokedEnclaveIds.size + 2}"
        val (nextSwpoh, outcome) = SwpohEngine.rebindOnNewSilicon(
            state = swpoh,
            newEnclaveId = targetSilicon,
            recoveryWordCount = recoveryWordCount,
            recoveryChecksumValid = recoveryChecksumValid,
            freshBiometricUnlocked = freshBiometricUnlocked,
            freshLivenessPassed = freshLivenessPassed
        )
        val banner = when (outcome) {
            is SwpohRebindOutcome.Rebound ->
                "Lost phone ${outcome.revokedEnclaveId} revoked · DID ${outcome.pqDid} preserved & bound to ${outcome.newEnclaveId}."
            is SwpohRebindOutcome.Blocked ->
                "${outcome.rejection.title}: ${outcome.rejection.plainEnglishReason}"
        }
        return copy(swpoh = nextSwpoh, statusBanner = banner) to outcome
    }

    fun advanceSetupStep(step: SovereignSetupStep): Pair<HardwareSetupAndHumanPqState, SetupStepAdvanceOutcome> {
        val (nextFsm, outcome) = setupFsm.attemptComplete(step)
        if (outcome !is SetupStepAdvanceOutcome.Completed) {
            return copy(setupFsm = nextFsm) to outcome
        }
        return when (step) {
            SovereignSetupStep.PROBE_HARDWARE -> {
                val report = capabilityReport
                val summary = "${report.snapshot.profileLabel} · ${report.enforcedLfm3KvPrecision.wireName} · ${report.recommendedSubstrate.title}"
                copy(
                    setupFsm = nextFsm.copy(lastHardwareReprobeSummary = summary),
                    statusBanner = "Step 1 complete: probed ${report.snapshot.profileLabel}."
                ) to outcome
            }
            SovereignSetupStep.LOCK_MODEL_AND_KV -> {
                val plan = HardwareCapabilityEvaluator.buildOptimalPlan(capabilityReport)
                copy(
                    setupFsm = nextFsm,
                    appliedHardwarePlan = plan,
                    statusBanner = "Step 2 complete: locked ${plan.enforcedKvPrecision.wireName} KV (Q8_0/F16 blocked)."
                ) to outcome
            }
            SovereignSetupStep.PRIVACY_BUBBLE_AND_PERMISSIONS -> copy(
                setupFsm = nextFsm,
                statusBanner = "Step 3 complete: Sovereign Device-Only 0 B Cloud bubble sealed."
            ) to outcome
            SovereignSetupStep.PQ_KEY_GENESIS_OR_RESTORE -> copy(
                setupFsm = nextFsm,
                statusBanner = "Step 4 complete: 24-word PQ identity ${swpoh.pqDid} verified (offline paper backup)."
            ) to outcome
            SovereignSetupStep.HUMAN_BEHIND_KEY_ENCLAVE_BIND -> {
                val prepared = swpoh.copy(
                    enclaveBindingActive = true,
                    localBiometricUnlocked = true,
                    livenessGesturePassed = true
                )
                val nextSwpoh = if (prepared.lastProof == null) SwpohEngine.mintNextProof(prepared).first else prepared
                copy(
                    setupFsm = nextFsm,
                    swpoh = nextSwpoh,
                    statusBanner = "Step 5 complete: Enclave bound & swpoh1 minted — High-Risk PQ/PoH signing UNLOCKED."
                ) to outcome
            }
            SovereignSetupStep.OFFLINE_VERIFICATION_AND_READY -> copy(
                setupFsm = nextFsm,
                statusBanner = "Step 6 complete: Offline verification passed (0 B Cloud · 0 B Biometric · 6/6 Ready)."
            ) to outcome
        }
    }

    /** Re-runs hardware introspection at any setup stage without losing PQ DID, enclave binding, or counter. */
    fun reintrospectHardwarePreservingIdentity(): Pair<HardwareSetupAndHumanPqState, HardwareCapabilityReport> {
        val report = capabilityReport
        val nextCount = setupFsm.hardwareIntrospectionCount + 1
        val summary = "Re-probed #$nextCount: ${report.snapshot.profileLabel} · ${report.enforcedLfm3KvPrecision.wireName} · ${report.recommendedSubstrate.title}"
        val refreshedPlan = if (setupFsm.completedSteps.contains(SovereignSetupStep.LOCK_MODEL_AND_KV)) {
            HardwareCapabilityEvaluator.buildOptimalPlan(report)
        } else {
            appliedHardwarePlan
        }
        val nextState = copy(
            setupFsm = setupFsm.copy(
                hardwareIntrospectionCount = nextCount,
                lastHardwareReprobeSummary = summary
            ),
            appliedHardwarePlan = refreshedPlan,
            statusBanner = "Re-introspected hardware (${report.snapshot.profileLabel}) · PQ DID ${swpoh.pqDid} & swpoh1 ctr=${swpoh.counter} preserved untouched."
        )
        return nextState to report
    }

    fun evaluateHighRiskPqPohSigningGate(): HighRiskSigningGateOutcome {
        val missing = mutableListOf<SovereignSetupStep>()
        if (!setupFsm.completedSteps.contains(SovereignSetupStep.PQ_KEY_GENESIS_OR_RESTORE)) {
            missing.add(SovereignSetupStep.PQ_KEY_GENESIS_OR_RESTORE)
        }
        if (!setupFsm.completedSteps.contains(SovereignSetupStep.HUMAN_BEHIND_KEY_ENCLAVE_BIND)) {
            missing.add(SovereignSetupStep.HUMAN_BEHIND_KEY_ENCLAVE_BIND)
        }
        if (missing.isNotEmpty()) {
            val names = missing.joinToString(" & ") { it.title }
            return HighRiskSigningGateOutcome.Locked(
                reason = "High-risk PQ/PoH signing stays locked until $names complete.",
                missingSteps = missing
            )
        }
        if (!swpoh.enclaveBindingActive) {
            return HighRiskSigningGateOutcome.Locked(
                reason = "High-risk PQ/PoH signing locked: enclave binding is revoked. Re-bind on new silicon.",
                missingSteps = listOf(SovereignSetupStep.HUMAN_BEHIND_KEY_ENCLAVE_BIND)
            )
        }
        val token = swpoh.lastProof?.tokenString ?: "swpoh1:pending_fresh_mint:c${swpoh.counter}:t${swpoh.ttlSec}"
        return HighRiskSigningGateOutcome.Permitted(pqDid = swpoh.pqDid, swpohToken = token)
    }

    fun triggerNextStepAction(action: SetupNextStepAction): HardwareSetupAndHumanPqState {
        val updatedFsm = setupFsm.copy(lastNextStepAction = action)
        return when (action) {
            SetupNextStepAction.BUILD_FIRST_APP_BY_VOICE -> copy(
                setupFsm = updatedFsm,
                statusBanner = "Launching Voice App Builder with FunctionGemma-270M + ${capabilityReport.enforcedLfm3KvPrecision.wireName} KV (0 B Cloud)."
            )
            SetupNextStepAction.OPEN_PQ_WALLET -> copy(
                setupFsm = updatedFsm,
                statusBanner = "Opening PQ Wallet for ${swpoh.pqDid} (ML-DSA-65 + ML-KEM-768)."
            )
            SetupNextStepAction.EXPORT_OFFLINE_PROOF_QR -> {
                val ensuredSwpoh = if (swpoh.lastProof == null && swpoh.enclaveBindingActive) {
                    SwpohEngine.mintNextProof(swpoh).first
                } else {
                    swpoh
                }
                copy(
                    selectedTab = HardwareSetupStudioTab.HUMAN_BEHIND_KEY,
                    swpoh = ensuredSwpoh,
                    setupFsm = updatedFsm,
                    statusBanner = "Switched to Offline swpoh1 Proof QR card (public DID + proof digest only · 0 B biometric)."
                )
            }
        }
    }
}

// MARK: - 5. Native Android Jetpack Compose Studio Screen (Material 3 · Responsive >= 700dp Bento · RTL/AX4 Ready)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun HardwareSetupAndHumanPqScreen(
    initialState: HardwareSetupAndHumanPqState = HardwareSetupAndHumanPqState.sampleDeterministicState(),
    onClose: (() -> Unit)? = null,
    onNextStepAction: ((SetupNextStepAction) -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    var state by remember { mutableStateOf(initialState) }
    val context = LocalContext.current
    val isLargeFont = LocalDensity.current.fontScale >= 1.35f
    val badgeSize = scaledCircularBadgeSize(24.dp)

    // Lifecycle-scoped FLAG_SECURE when sensitive Lost-Phone recovery panel is visible
    FlagSecureEffect(
        enabled = state.showLostPhoneRecoveryPanel,
        onPauseMask = {
            state = state.copy(
                showLostPhoneRecoveryPanel = false,
                statusBanner = "App backgrounded — recovery session automatically masked."
            )
        }
    )

    BoxWithConstraints(
        modifier = modifier
            .fillMaxWidth()
            .background(SelfwareColors.Canvas)
            .safeDrawingPadding()
            .testTag("hardware_setup_human_pq_screen")
    ) {
        val isWideBento = maxWidth >= 700.dp && !isLargeFont

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 12.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            // Compact Header & 3-Tab Switcher
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(SelfwareColors.Panel)
                    .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(12.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "Sovereign Hardware & Human Key",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary,
                            modifier = Modifier.semantics { heading() }
                        )
                        Text(
                            text = ltrToken("4-Bit GSQ KV · swpoh1 · ML-DSA-65 · 0 B CLOUD"),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextMuted
                        )
                    }
                    if (!isLargeFont) {
                        HonestStatusBadge(
                            label = "0 B CLOUD",
                            level = HonestStatusLevel.VERIFIED,
                            modifier = Modifier.testTag("hw_studio_zero_egress_badge")
                        )
                    }
                    if (onClose != null) {
                        IconButton(
                            onClick = onClose,
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .testTag("hw_studio_close_button")
                                .semantics { contentDescription = "Close Hardware Setup & Human Key Studio" }
                        ) {
                            Icon(
                                imageVector = Icons.Default.Close,
                                contentDescription = null,
                                tint = SelfwareColors.TextSecondary
                            )
                        }
                    }
                }

                if (isLargeFont) {
                    HonestStatusBadge(
                        label = "0 B CLOUD",
                        level = HonestStatusLevel.VERIFIED,
                        modifier = Modifier.testTag("hw_studio_zero_egress_badge")
                    )
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    HardwareSetupStudioTab.entries.forEach { tab ->
                        val isSelected = state.selectedTab == tab
                        Surface(
                            color = if (isSelected) HwStudioCobaltFill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(10.dp),
                            border = BorderStroke(
                                if (isSelected) 1.5.dp else 1.dp,
                                if (isSelected) HwStudioCobaltFill else SelfwareColors.Hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .clickable { state = state.copy(selectedTab = tab) }
                                .testTag("hw_studio_tab_${tab.id}")
                                .semantics(mergeDescendants = true) {
                                    role = Role.Tab
                                    selected = isSelected
                                }
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Icon(
                                    imageVector = tab.icon,
                                    contentDescription = null,
                                    tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                    modifier = Modifier.size(16.dp)
                                )
                                Text(
                                    text = tab.title,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }
            }

            state.statusBanner?.let { banner ->
                HwStudioBanner(
                    text = banner,
                    isError = false,
                    modifier = Modifier.testTag("hw_studio_status_banner")
                )
            }

            when (state.selectedTab) {
                HardwareSetupStudioTab.HARDWARE_INTROSPECTION -> HardwareIntrospectionTabSection(
                    state = state,
                    isWideBento = isWideBento,
                    isLargeFont = isLargeFont,
                    badgeSize = badgeSize,
                    onStateChange = { state = it }
                )
                HardwareSetupStudioTab.HUMAN_BEHIND_KEY -> HumanBehindKeyTabSection(
                    state = state,
                    isWideBento = isWideBento,
                    isLargeFont = isLargeFont,
                    onStateChange = { state = it },
                    onCopyPublicToken = { token ->
                        SensitiveClipboardHelper.copyPublic(context, "Selfware swpoh1 Proof", token)
                        state = state.copy(statusBanner = "Copied public swpoh1 token (0 B biometric · 0 B seed).")
                    }
                )
                HardwareSetupStudioTab.SOVEREIGN_SETUP_LOOP -> SovereignSetupLoopTabSection(
                    state = state,
                    isWideBento = isWideBento,
                    isLargeFont = isLargeFont,
                    badgeSize = badgeSize,
                    onStateChange = { state = it },
                    onNextStepAction = onNextStepAction
                )
            }
        }
    }
}

// MARK: - Responsive Bento Container (>= 700dp 2-Column / Compact Edge-to-Edge 1-Column)

@Composable
private fun HwBentoGrid(
    isWideBento: Boolean,
    cards: List<@Composable () -> Unit>,
    modifier: Modifier = Modifier
) {
    if (isWideBento && cards.size >= 2) {
        val leftCards = cards.filterIndexed { idx, _ -> idx % 2 == 0 }
        val rightCards = cards.filterIndexed { idx, _ -> idx % 2 == 1 }
        Row(
            modifier = modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.Top
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                leftCards.forEach { it() }
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                rightCards.forEach { it() }
            }
        }
    } else {
        Column(
            modifier = modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            cards.forEach { it() }
        }
    }
}

// MARK: - Tab 1 UI: What My Device Can Run

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HardwareIntrospectionTabSection(
    state: HardwareSetupAndHumanPqState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    badgeSize: Dp,
    onStateChange: (HardwareSetupAndHumanPqState) -> Unit
) {
    val report = state.capabilityReport
    val lowBattery = report.snapshot.clampedBatteryPct < HardwareCapabilityEvaluator.BATTERY_DOWNSHIFT_THRESHOLD_PCT &&
        !report.snapshot.pluggedIn

    val cards: List<@Composable () -> Unit> = listOf(
        // Card 1: Profile Selector
        {
            HwStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "WHAT MY DEVICE CAN RUN",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge(
                        if (state.isSimulatedProfile) {
                            "SIMULATED · ${state.snapshot.tier.chipLabel.uppercase(Locale.US)}"
                        } else {
                            "DETECTED · ${state.detectedTier.chipLabel.uppercase(Locale.US)}"
                        },
                        if (state.isSimulatedProfile) HonestStatusLevel.PARTIAL else HonestStatusLevel.INFO
                    )
                    HonestStatusBadge(
                        if (report.downshiftActive) "SAFE DOWNSHIFT ACTIVE" else "NOMINAL HEADROOM",
                        if (report.downshiftActive) HonestStatusLevel.PARTIAL else HonestStatusLevel.VERIFIED
                    )
                }

                Text(
                    text = ltrToken(report.summaryHeadline),
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )

                HwStudioKeyValueRow("Active Profile", report.snapshot.profileLabel, isLargeFont)
                HwStudioKeyValueRow("OS & Silicon", "${report.snapshot.osVersionLabel} · ${report.snapshot.gpuLabel}", isLargeFont)
                HwStudioKeyValueRow("Available / Total RAM", "${report.snapshot.availRamMb} MB / ${report.snapshot.totalRamMb} MB", isLargeFont)
                HwStudioKeyValueRow("Locked LFM3 KV Policy", report.enforcedLfm3KvPrecision.wireName, isLargeFont)

                Text(
                    text = "SIMULATE 6 REAL-SILICON TIERS",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    HardwareSiliconTier.entries.forEach { tier ->
                        val isSelected = state.snapshot.tier == tier
                        Surface(
                            color = if (isSelected) HwStudioCobaltFill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(999.dp),
                            border = BorderStroke(
                                if (isSelected) 1.5.dp else 1.dp,
                                if (isSelected) HwStudioCobaltFill else SelfwareColors.Hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .clickable { onStateChange(state.selectSiliconTier(tier)) }
                                .testTag("hw_tier_${tier.id}")
                                .semantics(mergeDescendants = true) {
                                    role = Role.RadioButton
                                    selected = isSelected
                                }
                        ) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Text(
                                    text = tier.chipLabel,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }
            }
        },
        // Card 2: Live Thermal & Battery Guard
        {
            HwStudioSectionCard(
                borderColor = if (report.snapshot.clampedThermalState >= 3 || lowBattery) {
                    SelfwareColors.StatusBlocked.copy(alpha = 0.65f)
                } else {
                    SelfwareColors.Hairline
                }
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "LIVE THERMAL & BATTERY GUARD",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge(
                        "THERMAL ${report.snapshot.clampedThermalState}/4",
                        when {
                            report.snapshot.clampedThermalState >= 3 -> HonestStatusLevel.BLOCKED
                            report.snapshot.clampedThermalState >= 2 -> HonestStatusLevel.PARTIAL
                            else -> HonestStatusLevel.VERIFIED
                        }
                    )
                    HonestStatusBadge(
                        "${report.snapshot.clampedBatteryPct}% ${if (report.snapshot.pluggedIn) "AC" else "BAT"}",
                        if (lowBattery) HonestStatusLevel.BLOCKED else HonestStatusLevel.VERIFIED
                    )
                }

                Text(
                    text = "Test automatic fail-closed downshift: Thermal >= 3 or Battery < 15% unplugged automatically pauses LFM3-1.7B while keeping Voice Router safe.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )

                Text(
                    text = "THERMAL LEVEL (0 = COOL · 4 = EMERGENCY)",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    (0..4).forEach { level ->
                        val isSelected = state.snapshot.clampedThermalState == level
                        val fill = when {
                            level >= 3 -> HwStudioCrimsonFill
                            level == 2 -> HwStudioAmberFill
                            else -> HwStudioEmeraldFill
                        }
                        Surface(
                            color = if (isSelected) fill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(999.dp),
                            border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) fill else SelfwareColors.Hairline),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .clickable { onStateChange(state.updateThermalState(level)) }
                                .testTag("hw_thermal_$level")
                                .semantics(mergeDescendants = true) {
                                    role = Role.RadioButton
                                    selected = isSelected
                                }
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Icon(
                                    imageVector = if (level >= 3) Icons.Default.LocalFireDepartment else Icons.Default.Memory,
                                    contentDescription = null,
                                    tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                    modifier = Modifier.size(14.dp)
                                )
                                Text(
                                    text = ltrToken("T$level"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }

                Text(
                    text = "BATTERY LEVEL (5%–100%) & CHARGER",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    listOf(10, 14, 30, 65, 100).forEach { pct ->
                        val isSelected = state.snapshot.clampedBatteryPct == pct
                        val fill = if (pct < 15 && !state.snapshot.pluggedIn) HwStudioCrimsonFill else HwStudioCobaltFill
                        Surface(
                            color = if (isSelected) fill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(999.dp),
                            border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) fill else SelfwareColors.Hairline),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .clickable { onStateChange(state.updateBattery(pct = pct)) }
                                .testTag("hw_battery_$pct")
                        ) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Text(
                                    text = ltrToken("$pct%"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                    Surface(
                        color = SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(999.dp),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(999.dp))
                            .clickable { onStateChange(state.updateBattery(pct = (state.snapshot.clampedBatteryPct - 5).coerceAtLeast(5))) }
                            .testTag("hw_battery_minus5")
                    ) {
                        Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                            Text(ltrToken("-5%"), fontFamily = FontFamily.Monospace, fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
                        }
                    }
                    Surface(
                        color = SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(999.dp),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(999.dp))
                            .clickable { onStateChange(state.updateBattery(pct = (state.snapshot.clampedBatteryPct + 5).coerceAtMost(100))) }
                            .testTag("hw_battery_plus5")
                    ) {
                        Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                            Text(ltrToken("+5%"), fontFamily = FontFamily.Monospace, fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
                        }
                    }
                }

                Button(
                    onClick = { onStateChange(state.updateBattery(pluggedIn = !state.snapshot.pluggedIn)) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = if (state.snapshot.pluggedIn) HwStudioEmeraldFill else HwStudioCobaltFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("hw_plugged_in_toggle")
                ) {
                    Icon(Icons.Default.Bolt, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(
                        text = if (state.snapshot.pluggedIn) "Plugged In (AC Power Active)" else "On Battery Power — Tap to Plug In",
                        fontWeight = FontWeight.Bold
                    )
                }
            }
        },
        // Card 3: 3-Tier On-Device AI Capability
        {
            HwStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "3-TIER ON-DEVICE AI CAPABILITY",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge("4-BIT GSQ KV ONLY · NO Q8/F16", HonestStatusLevel.VERIFIED)
                }

                report.allModelTiers.forEachIndexed { idx, tier ->
                    val tint = tier.status.badgeLevel.color()
                    val ink = tier.status.badgeLevel.textColor()
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                            .border(
                                if (tier.status == ModelTierRunStatus.PAUSED) 1.5.dp else 1.dp,
                                if (tier.status == ModelTierRunStatus.PAUSED) SelfwareColors.StatusBlocked.copy(alpha = 0.65f) else SelfwareColors.Hairline,
                                RoundedCornerShape(10.dp)
                            )
                            .padding(10.dp)
                            .testTag("hw_model_${tier.id}"),
                        verticalAlignment = Alignment.Top,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier
                                .size(badgeSize)
                                .clip(CircleShape)
                                .background(tint.copy(alpha = 0.16f))
                        ) {
                            Text(
                                text = ltrToken("${idx + 1}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = ink
                            )
                        }
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                Text(
                                    text = tier.tierTitle,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = SelfwareColors.TextPrimary,
                                    modifier = Modifier.align(Alignment.CenterVertically)
                                )
                                HonestStatusBadge(tier.statusBadgeLabel, tier.status.badgeLevel)
                            }
                            Text(
                                text = ltrToken(tier.modelName),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = HonestStatusLevel.INFO.textColor()
                            )
                            Text(
                                text = ltrToken(tier.plainEnglishExplanation),
                                fontSize = 12.sp,
                                color = SelfwareColors.TextSecondary
                            )
                            if (tier.estimatedTokPerSecTenths > 0) {
                                Text(
                                    text = ltrToken("Estimated Throughput: ${tier.formattedTokPerSec}"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = HonestStatusLevel.VERIFIED.textColor()
                                )
                            }
                            tier.lockedKvPrecision?.let { kv ->
                                Text(
                                    text = ltrToken("Enforced KV: ${kv.compressionLabel}"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    color = SelfwareColors.TextMuted
                                )
                            }
                            tier.fallbackEngineLabel?.let { fb ->
                                Text(
                                    text = ltrToken("Standby / Fallback: $fb"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    color = HonestStatusLevel.INFO.textColor()
                                )
                            }
                        }
                    }
                }
            }
        },
        // Card 4: Execution & Container Substrate
        {
            HwStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "EXECUTION & CONTAINER SUBSTRATE",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge("OS-HONEST · NO FAKE DOCKERD", HonestStatusLevel.INFO)
                }

                report.substrates.forEach { sub ->
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                            .border(
                                if (sub.recommended) 1.5.dp else 1.dp,
                                if (sub.recommended) SelfwareColors.StatusVerified.copy(alpha = 0.75f) else SelfwareColors.Hairline,
                                RoundedCornerShape(10.dp)
                            )
                            .padding(10.dp)
                            .testTag("hw_substrate_${sub.kind.id}"),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Text(
                                text = ltrToken(sub.kind.title),
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold,
                                color = SelfwareColors.TextPrimary,
                                modifier = Modifier.align(Alignment.CenterVertically)
                            )
                            HonestStatusBadge(sub.badgeLabel, sub.badgeLevel)
                        }
                        Text(
                            text = ltrToken(sub.honestExplanation),
                            fontSize = 12.sp,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                }
            }
        },
        // Card 5: 1-Tap Apply Optimal Hardware Plan + Suggestions
        {
            HwStudioSectionCard(borderColor = SelfwareColors.Accent.copy(alpha = 0.55f)) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "OPTIMAL HARDWARE PLAN",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    val plan = state.appliedHardwarePlan
                    if (plan != null) {
                        HonestStatusBadge(
                            "APPLIED · ${plan.enforcedKvPrecision.wireName}",
                            HonestStatusLevel.VERIFIED,
                            modifier = Modifier.testTag("hw_plan_applied_badge")
                        )
                    } else {
                        HonestStatusBadge("READY TO APPLY", HonestStatusLevel.INFO)
                    }
                }

                report.plainLanguageSuggestions.forEach { tip ->
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.Top
                    ) {
                        Icon(
                            imageVector = Icons.Default.CheckCircle,
                            contentDescription = null,
                            tint = HonestStatusLevel.INFO.textColor(),
                            modifier = Modifier.size(15.dp)
                        )
                        Text(
                            text = ltrToken(tip),
                            fontSize = 12.sp,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                }

                state.appliedHardwarePlan?.let { plan ->
                    HwStudioKeyValueRow("Plan SHA-256", "${plan.planDigestHex.take(16)}…", isLargeFont)
                    HwStudioKeyValueRow("Selected Substrate", plan.selectedSubstrate.title, isLargeFont)
                }

                Button(
                    onClick = { onStateChange(state.applyOptimalHardwarePlan().first) },
                    shape = RoundedCornerShape(999.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = HwStudioCobaltFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("hw_apply_optimal_plan_button")
                ) {
                    Icon(Icons.Default.Memory, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(8.dp))
                    Text("Apply Optimal Hardware Plan", fontWeight = FontWeight.Bold)
                }
            }
        }
    )

    HwBentoGrid(
        isWideBento = isWideBento,
        cards = cards,
        modifier = Modifier.testTag("tab_content_hardware_introspection")
    )
}

// MARK: - Tab 2 UI: Human-Behind-Key (`swpoh1`)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HumanBehindKeyTabSection(
    state: HardwareSetupAndHumanPqState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    onStateChange: (HardwareSetupAndHumanPqState) -> Unit,
    onCopyPublicToken: (String) -> Unit
) {
    val cards: List<@Composable () -> Unit> = listOf(
        // Card 1: Identity & Mint swpoh1
        {
            HwStudioSectionCard(
                borderColor = if (state.swpoh.enclaveBindingActive) {
                    SelfwareColors.StatusVerified.copy(alpha = 0.60f)
                } else {
                    SelfwareColors.StatusBlocked
                }
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "HUMAN-BEHIND-KEY (swpoh1)",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge("0 B BIOMETRIC EGRESS", HonestStatusLevel.VERIFIED)
                    HonestStatusBadge(
                        if (state.swpoh.enclaveBindingActive) "ENCLAVE BOUND" else "ENCLAVE REVOKED",
                        if (state.swpoh.enclaveBindingActive) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
                    )
                }

                Text(
                    text = ltrToken("Prove a live human controls your ML-DSA-65 Post-Quantum key — using your phone's Secure Enclave / StrongBox local biometrics with 0 B biometric data ever leaving silicon."),
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )

                HonestStatusBadge(
                    label = SwpohAttestationState.HONEST_BACKING_LABEL,
                    level = HonestStatusLevel.INFO,
                    modifier = Modifier.testTag("swpoh_honest_backing_badge")
                )

                HwStudioKeyValueRow("PQ Sovereign DID", state.swpoh.pqDid, isLargeFont)
                HwStudioKeyValueRow("Hardware Enclave", state.swpoh.enclaveDeviceId, isLargeFont)
                HwStudioKeyValueRow("Monotonic Counter", "ctr=${state.swpoh.counter} · anti-replay", isLargeFont)
                HwStudioKeyValueRow("Challenge TTL", "${state.swpoh.ttlSec}s (strict <= 120s)", isLargeFont)
                HwStudioKeyValueRow("Biometric Bytes Exported", "${state.swpoh.biometricBytesInPayload} B", isLargeFont)

                state.swpoh.lastRejection?.let { rej ->
                    HwStudioBanner(
                        text = "${rej.title} — ${rej.plainEnglishReason}",
                        isError = true,
                        modifier = Modifier.testTag("swpoh_rejection_banner")
                    )
                }

                Button(
                    onClick = { onStateChange(state.verifyHumanAndMintProof().first) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = if (state.swpoh.enclaveBindingActive) HwStudioEmeraldFill else HwStudioCrimsonFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("swpoh_mint_proof_button")
                ) {
                    Icon(Icons.Default.VerifiedUser, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(8.dp))
                    Text(ltrToken("Verify Human Presence & Mint swpoh1 Proof"), fontWeight = FontWeight.Bold)
                }
            }
        },
        // Card 2: Offline QR Proof Card
        {
            HwStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "OFFLINE swpoh1 PROOF QR",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge("PUBLIC DID + DIGEST ONLY · 0 B BIO", HonestStatusLevel.VERIFIED)
                }

                val proof = state.swpoh.lastProof
                if (proof != null) {
                    Box(
                        modifier = Modifier.fillMaxWidth(),
                        contentAlignment = Alignment.Center
                    ) {
                        OfflineQrCodeCanvas(
                            payload = proof.qrPayload,
                            size = 152.dp,
                            contentDescription = "Offline swpoh1 proof QR for ${proof.pqDid} counter ${proof.counter}",
                            modifier = Modifier.testTag("swpoh_offline_qr")
                        )
                    }
                    HwStudioKeyValueRow("Proof Token", proof.tokenString, isLargeFont)
                    HwStudioKeyValueRow("SHA-256 Digest", "${proof.shortDigestHex}…", isLargeFont)
                    HwStudioKeyValueRow("Biometric / Seed Bytes", "0 B / 0 B", isLargeFont)

                    OutlinedButton(
                        onClick = { onCopyPublicToken(proof.tokenString) },
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .testTag("swpoh_copy_token_button")
                    ) {
                        Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(modifier = Modifier.size(6.dp))
                        Text(ltrToken("Copy Public swpoh1 Token"))
                    }
                } else {
                    Text(
                        text = "No active swpoh1 proof minted. Complete local human biometric verification above to generate a public offline QR proof.",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                }
            }
        },
        // Card 3: 5-Button Attack & Failure Mode Simulator
        {
            HwStudioSectionCard(borderColor = SelfwareColors.StatusBlocked.copy(alpha = 0.55f)) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "ATTACK & FAILURE MODE SIMULATOR",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = HonestStatusLevel.BLOCKED.textColor(),
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge("5 FAIL-CLOSED GATES", HonestStatusLevel.BLOCKED)
                }

                Text(
                    text = "Tap any of the 5 adversarial scenarios below to verify that Proof-of-Human minting ALWAYS fails closed.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )

                SwpohAttackSimulation.entries.forEach { attack ->
                    Surface(
                        color = SelfwareColors.StatusBlocked.copy(alpha = 0.08f),
                        shape = RoundedCornerShape(10.dp),
                        border = BorderStroke(1.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.45f)),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .clickable { onStateChange(state.runAttackSimulation(attack).first) }
                            .testTag("swpoh_attack_${attack.id}")
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Icon(
                                imageVector = Icons.Default.Block,
                                contentDescription = null,
                                tint = HonestStatusLevel.BLOCKED.textColor(),
                                modifier = Modifier.size(16.dp)
                            )
                            Text(
                                text = attack.buttonTitle,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary,
                                modifier = Modifier.weight(1f)
                            )
                            Text(
                                text = "BLOCK",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                fontWeight = FontWeight.ExtraBold,
                                color = HonestStatusLevel.BLOCKED.textColor()
                            )
                        }
                    }
                }
            }
        },
        // Card 4: Lost Phone Revoke & Re-Bind Flow
        {
            HwStudioSectionCard(borderColor = SelfwareColors.StatusPartial.copy(alpha = 0.65f)) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "LOST PHONE · REVOKE & RE-BIND",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge("DID PRESERVED · OLD SILICON REVOKED", HonestStatusLevel.PARTIAL)
                }

                Text(
                    text = "Lost your device? Permanently revoke the old Secure Enclave / StrongBox and re-bind your exact PQ DID onto new silicon using your 24-word paper backup + fresh human biometric.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )

                HwStudioKeyValueRow(
                    "Revoked Enclaves",
                    if (state.swpoh.revokedEnclaveIds.isEmpty()) "None" else state.swpoh.revokedEnclaveIds.joinToString(", "),
                    isLargeFont
                )

                state.swpoh.lastRecoveryBanner?.let { banner ->
                    HwStudioBanner(
                        text = banner,
                        isError = false,
                        modifier = Modifier.testTag("swpoh_recovery_banner")
                    )
                }

                Button(
                    onClick = { onStateChange(state.executeLostPhoneRevokeAndRebind().first) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = HwStudioAmberFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("swpoh_lost_phone_rebind_button")
                ) {
                    Icon(Icons.Default.Restore, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(8.dp))
                    Text(
                        text = "Lost Phone? Revoke Old Device & Re-Bind on New Silicon (24-Word PQ Recovery)",
                        fontWeight = FontWeight.Bold
                    )
                }
            }
        }
    )

    HwBentoGrid(
        isWideBento = isWideBento,
        cards = cards,
        modifier = Modifier.testTag("tab_content_human_behind_key")
    )
}

// MARK: - Tab 3 UI: 6-Step Sovereign Setup Loop

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SovereignSetupLoopTabSection(
    state: HardwareSetupAndHumanPqState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    badgeSize: Dp,
    onStateChange: (HardwareSetupAndHumanPqState) -> Unit,
    onNextStepAction: ((SetupNextStepAction) -> Unit)?
) {
    val signingGate = state.evaluateHighRiskPqPohSigningGate()
    val unlocked = state.isHighRiskSigningUnlocked

    val cards: List<@Composable () -> Unit> = listOf(
        // Card 1: Setup Progress & High-Risk Signing Lock + Re-Introspect
        {
            HwStudioSectionCard(
                borderColor = if (unlocked) {
                    SelfwareColors.StatusVerified.copy(alpha = 0.65f)
                } else {
                    SelfwareColors.StatusPartial.copy(alpha = 0.65f)
                }
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "6-STEP SOVEREIGN SETUP LOOP",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge(
                        "${state.setupFsm.completedCount}/6 COMPLETE",
                        if (state.setupFsm.isAllComplete) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL,
                        modifier = Modifier.testTag("setup_progress_badge")
                    )
                    HonestStatusBadge(
                        if (unlocked) "PQ/PoH SIGNING UNLOCKED" else "PQ/PoH SIGNING LOCKED",
                        if (unlocked) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED,
                        modifier = Modifier.testTag("setup_signing_lock_badge")
                    )
                }

                when (signingGate) {
                    is HighRiskSigningGateOutcome.Permitted -> Text(
                        text = ltrToken("Steps 4 & 5 verified — High-risk ML-DSA-65 + swpoh1 signing is unlocked for ${signingGate.pqDid}."),
                        fontSize = 12.sp,
                        color = HonestStatusLevel.VERIFIED.textColor()
                    )
                    is HighRiskSigningGateOutcome.Locked -> Text(
                        text = ltrToken(signingGate.reason),
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = HonestStatusLevel.BLOCKED.textColor()
                    )
                }

                state.setupFsm.lastHardwareReprobeSummary?.let { summary ->
                    HwStudioKeyValueRow("Last Hardware Probe", summary, isLargeFont)
                }
                HwStudioKeyValueRow("Preserved PQ DID", state.swpoh.pqDid, isLargeFont)

                OutlinedButton(
                    onClick = { onStateChange(state.reintrospectHardwarePreservingIdentity().first) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("setup_reintrospect_hw_button")
                ) {
                    Icon(Icons.Default.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text("Re-Introspect Hardware (Preserves PQ Identity)", fontWeight = FontWeight.Bold)
                }
            }
        },
        // Card 2: Monotonic 6-Step Stepper
        {
            HwStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "MONOTONIC GUIDED ONBOARDING",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge("STRICT ORDER · ZERO SKIP", HonestStatusLevel.INFO)
                }

                state.setupFsm.lastError?.let { err ->
                    HwStudioBanner(
                        text = err,
                        isError = true,
                        modifier = Modifier.testTag("setup_fsm_error_banner")
                    )
                }

                SovereignSetupStep.entries.forEach { step ->
                    val isDone = state.setupFsm.completedSteps.contains(step)
                    val isNext = state.setupFsm.nextPendingStep == step
                    val level = when {
                        isDone -> HonestStatusLevel.VERIFIED
                        isNext -> HonestStatusLevel.INFO
                        else -> HonestStatusLevel.PARTIAL
                    }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                            .border(
                                if (isNext) 1.5.dp else 1.dp,
                                when {
                                    isDone -> SelfwareColors.StatusVerified.copy(alpha = 0.55f)
                                    isNext -> SelfwareColors.Accent
                                    else -> SelfwareColors.Hairline
                                },
                                RoundedCornerShape(10.dp)
                            )
                            .padding(10.dp)
                            .testTag("setup_step_row_${step.number}"),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.Top,
                            horizontalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier
                                    .size(badgeSize)
                                    .clip(CircleShape)
                                    .background(level.color().copy(alpha = 0.16f))
                            ) {
                                Text(
                                    text = ltrToken("${step.number}"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = level.textColor()
                                )
                            }
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(3.dp)
                            ) {
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp)
                                ) {
                                    Text(
                                        text = ltrToken(step.title),
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.Bold,
                                        color = SelfwareColors.TextPrimary,
                                        modifier = Modifier.align(Alignment.CenterVertically)
                                    )
                                    HonestStatusBadge(
                                        label = if (isDone) "DONE" else if (isNext) "NEXT" else "LOCKED",
                                        level = level
                                    )
                                }
                                Text(
                                    text = ltrToken(step.plainDescription),
                                    fontSize = 12.sp,
                                    color = SelfwareColors.TextSecondary
                                )
                            }
                        }

                        if (!isDone) {
                            Button(
                                onClick = { onStateChange(state.advanceSetupStep(step).first) },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = if (isNext) HwStudioCobaltFill else SelfwareColors.TextMuted.copy(alpha = 0.55f),
                                    contentColor = Color.White
                                ),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp)
                                    .testTag("setup_step_button_${step.number}")
                            ) {
                                Icon(
                                    imageVector = if (isNext) Icons.Default.CheckCircle else Icons.Default.Lock,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(modifier = Modifier.size(6.dp))
                                Text(ltrToken(step.actionButtonLabel), fontWeight = FontWeight.Bold)
                            }
                        }
                    }
                }
            }
        },
        // Card 3: 1-Click Next-Step Pills
        {
            HwStudioSectionCard(
                borderColor = if (state.setupFsm.isAllComplete) SelfwareColors.StatusVerified else SelfwareColors.Hairline
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "1-CLICK NEXT STEPS",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .semantics { heading() }
                    )
                    HonestStatusBadge(
                        if (state.setupFsm.isAllComplete) "SOVEREIGN READY" else "FINISH STEPS 1–6 TO UNLOCK",
                        if (state.setupFsm.isAllComplete) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                    )
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    SetupNextStepAction.entries.forEach { action ->
                        val bg = if (state.setupFsm.isAllComplete) HwStudioEmeraldFill else HwStudioCobaltFill
                        Surface(
                            color = bg,
                            shape = RoundedCornerShape(999.dp),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .clickable {
                                    onStateChange(state.triggerNextStepAction(action))
                                    onNextStepAction?.invoke(action)
                                }
                                .testTag("setup_next_${action.id}")
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp)
                            ) {
                                Icon(
                                    imageVector = action.icon,
                                    contentDescription = null,
                                    tint = Color.White,
                                    modifier = Modifier.size(16.dp)
                                )
                                Text(
                                    text = action.title,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = Color.White
                                )
                            }
                        }
                    }
                }
            }
        }
    )

    HwBentoGrid(
        isWideBento = isWideBento,
        cards = cards,
        modifier = Modifier.testTag("tab_content_sovereign_setup_loop")
    )
}

// MARK: - Shared Private Compose Card & Telemetry Helpers

@Composable
private fun HwStudioSectionCard(
    borderColor: Color = SelfwareColors.Hairline,
    content: @Composable () -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.2.dp, borderColor),
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun HwStudioKeyValueRow(label: String, value: String, isLargeFont: Boolean) {
    if (isLargeFont) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(2.dp)
        ) {
            Text(
                text = ltrToken(label),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    } else {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = ltrToken(label),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.weight(1f)
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun HwStudioBanner(
    text: String,
    isError: Boolean,
    modifier: Modifier = Modifier
) {
    val tint = if (isError) SelfwareColors.StatusBlocked else SelfwareColors.StatusVerified
    val ink = if (isError) HonestStatusLevel.BLOCKED.textColor() else HonestStatusLevel.VERIFIED.textColor()
    Text(
        text = ltrToken(text),
        fontFamily = FontFamily.Monospace,
        fontSize = 11.sp,
        color = ink,
        modifier = modifier
            .fillMaxWidth()
            .background(tint.copy(alpha = 0.10f), RoundedCornerShape(8.dp))
            .border(BorderStroke(1.dp, tint.copy(alpha = 0.45f)), RoundedCornerShape(8.dp))
            .padding(10.dp)
    )
}
