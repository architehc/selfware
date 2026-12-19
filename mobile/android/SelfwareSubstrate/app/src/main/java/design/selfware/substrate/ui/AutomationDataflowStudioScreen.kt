package design.selfware.substrate.ui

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
import androidx.compose.foundation.layout.fillMaxSize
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
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.BatteryAlert
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.DocumentScanner
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.GppBad
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.MonitorHeart
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.PanTool
import androidx.compose.material.icons.filled.PauseCircle
import androidx.compose.material.icons.filled.PlayCircle
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Smartphone
import androidx.compose.material.icons.filled.Tablet
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.security.MessageDigest
import java.util.Locale

// High-contrast AA fill colors (>= 6.3:1 against pure white)
private val SadgCobaltFill = Color(0xFF1D4ED8)
private val SadgEmeraldFill = Color(0xFF065F46)
private val SadgCrimsonFill = Color(0xFFBE123C)
private val SadgAmberFill = Color(0xFF92400E)

// MARK: - 0. SADG v1 Constants & Zero-Byte NBSP Tokens (1:1 iOS Parity)

object AutomationDataflowTokens {
    const val SCHEMA_VERSION: Int = 1
    const val MAX_GRAPH_DEPTH: Int = 8
    const val MIN_COOLDOWN_SECONDS: Int = 60
    const val MAX_CONTEXT_TOKENS: Int = 600
    const val DUAL_PANE_THRESHOLD_DP: Int = 700
    const val LOW_BATTERY_UNPLUGGED_THRESHOLD_PCT: Int = 15
    const val SEVERE_THERMAL_THRESHOLD: Int = 2

    const val ZERO_BYTES_NBSP: String = "0\u00A0B"
    const val ZERO_BYTES_CLOUD_NBSP: String = "0\u00A0B Cloud"
    const val ZERO_BYTES_BIOMETRIC_NBSP: String = "0\u00A0B Biometric"
    const val ZERO_BYTES_SEED_NBSP: String = "0\u00A0B Seed"
    const val LOCAL_MEMORY_ONLY_GUARANTEE: String = "LocalMemoryOnly (0\u00A0B Cloud)"
}

// MARK: - 1. Typed 4-Class Node, Edge, Taint, KV & Permission Models (1:1 iOS Parity)

enum class AutomationNodeClass(
    val wireName: String,
    val displayTitle: String,
    val icon: ImageVector,
    val badgeLevel: HonestStatusLevel
) {
    TRIGGER("Trigger", "Trigger", Icons.Default.Bolt, HonestStatusLevel.INFO),
    GUARD("Guard", "Guard", Icons.Default.Shield, HonestStatusLevel.VERIFIED),
    PROCESSOR("Processor", "Processor", Icons.Default.Memory, HonestStatusLevel.PARTIAL),
    SINK("Sink", "Sink", Icons.Default.Inbox, HonestStatusLevel.VERIFIED)
}

enum class AutomationNodeVariant(
    val wireName: String,
    val nodeClass: AutomationNodeClass,
    val plainLabel: String
) {
    // 1. Trigger variants
    TIME_CRON("TimeCron", AutomationNodeClass.TRIGGER, "Time Schedule"),
    SENSOR_EVENT("SensorEvent", AutomationNodeClass.TRIGGER, "Hardware Sensor Event"),
    DATA_CHANGE("DataChange", AutomationNodeClass.TRIGGER, "Local Data Change"),
    HEARTBEAT_PULSE("HeartbeatPulse", AutomationNodeClass.TRIGGER, "Heartbeat Pulse"),

    // 2. Guard variants
    TAINT_SANITIZER_FENCE("TaintSanitizerFence", AutomationNodeClass.GUARD, "Taint Quarantine Guard"),
    RESOURCE_THERMAL_BATTERY_GATE("ResourceThermalBatteryGate", AutomationNodeClass.GUARD, "Battery & Thermal Gate"),
    HUMAN_BIOMETRIC_APPROVAL("HumanBiometricApproval", AutomationNodeClass.GUARD, "Biometric Human Gate"),
    PERCOLATOR_SAFETY_GUARD("PercolatorSafetyGuard", AutomationNodeClass.GUARD, "Percolator Safety Guard"),
    ZERO_EGRESS_AIRLOCK("ZeroEgressAirlock", AutomationNodeClass.GUARD, "Zero-Egress Airlock"),

    // 3. Processor variants
    TIER1_VOICE_ROUTER("Tier1VoiceRouter", AutomationNodeClass.PROCESSOR, "FunctionGemma-270M"),
    TIER2_LOCAL_CODER_THINKER("Tier2LocalCoderThinker", AutomationNodeClass.PROCESSOR, "LFM3-1.7B-GSQ"),
    TIER3_LOCAL_VISION("Tier3LocalVision", AutomationNodeClass.PROCESSOR, "MedGemma-2-E4B Vision"),
    DETERMINISTIC_ETL("DeterministicEtl", AutomationNodeClass.PROCESSOR, "Deterministic Rust ETL"),

    // 4. Sink variants
    ENCRYPTED_VAULT_WRITE("EncryptedVaultWrite", AutomationNodeClass.SINK, "Encrypted Vault Write"),
    CANONICAL_MARKDOWN_SYNC("CanonicalMarkdownSync", AutomationNodeClass.SINK, "Canonical Markdown Sync"),
    MICRO_APP_UI_SURFACE("MicroAppUiSurface", AutomationNodeClass.SINK, "Micro-App UI Surface"),
    LOCAL_NOTIFICATION_OR_LIVE_ACTIVITY("LocalNotificationOrLiveActivity", AutomationNodeClass.SINK, "Offline Alert & Activity"),
    BURNABLE_RAM_SCRATCHPAD("BurnableRamScratchpad", AutomationNodeClass.SINK, "Burnable RAM Scratchpad"),
    AIRLOCK_EXPORT_PREVIEW("AirlockExportPreview", AutomationNodeClass.SINK, "Human-Confirmed Airlock")
}

enum class DataFlowTaintClass(
    val wireName: String,
    val shortTag: String,
    val badgeLevel: HonestStatusLevel
) {
    TRUSTED_LOCAL_VAULT("TrustedLocalVault", "Trusted Vault", HonestStatusLevel.VERIFIED),
    SANITIZED_HUMAN_REVIEWED("SanitizedHumanReviewed", "Sanitized", HonestStatusLevel.INFO),
    UNTRUSTED_SENSOR_OR_OCR("UntrustedSensorOrOcr", "Untrusted -> Quarantine", HonestStatusLevel.BLOCKED);

    val isUntrusted: Boolean get() = this == UNTRUSTED_SENSOR_OR_OCR
}

enum class KvCachePrecision(
    val wireName: String,
    val isAllowed4BitLocked: Boolean,
    val displayLabel: String
) {
    NONE_DETERMINISTIC("none_deterministic", true, "Deterministic (0 MB KV)"),
    GSQ_Q4_0("gsq_q4_0", true, "4-bit GSQ (Q4_0 Locked)"),
    TURBOQUANT_K3V2("turboquant_k3v2", true, "TurboQuant K3V2 (4-bit Locked)"),
    Q8_0("Q8_0", false, "Q8_0 (Forbidden by ADG2)"),
    F16("F16", false, "F16 (Forbidden by ADG2)"),
    F32("F32", false, "F32 (Forbidden by ADG2)")
}

enum class AutomationPermission(
    val wireName: String,
    val plainLabel: String,
    val sortRank: Int
) {
    CAMERA_AND_LOCAL_OCR("cameraAndLocalOcr", "Camera & On-Device OCR", 0),
    LOCAL_BAROMETER_SENSOR("localBarometerSensor", "Local Barometer Sensor", 1),
    ENCRYPTED_VAULT_STORAGE("encryptedVaultStorage", "Encrypted Vault Storage", 2),
    LOCAL_NOTIFICATIONS("localNotifications", "Offline Alerts & Live Activity", 3),
    FACE_ID_BIOMETRIC_CONFIRMATION("faceIdBiometricConfirmation", "Face ID / Biometric Confirmation", 4),
    BACKGROUND_LOCAL_SCHEDULE("backgroundLocalSchedule", "Local Background Schedule", 5),
    PAIRED_LOCAL_LAN_NODE("pairedLocalLanNode", "Paired Local LAN Node (RFC-1918)", 6)
}

enum class PermissionGrantStatus(
    val displayLabel: String,
    val badgeLevel: HonestStatusLevel
) {
    GRANTED("Granted", HonestStatusLevel.VERIFIED),
    NEEDS_APPROVAL("Needs 1-Tap Approval", HonestStatusLevel.PARTIAL),
    HARDWARE_UNAVAILABLE("Hardware Unavailable", HonestStatusLevel.BLOCKED)
}

@Immutable
data class PermissionRequirementEntry(
    val permission: AutomationPermission,
    val status: PermissionGrantStatus
) {
    val plainLabel: String get() = permission.plainLabel
}

enum class RequiredHardwareSensor(val wireName: String, val plainLabel: String) {
    NONE("none", "None"),
    BAROMETER("barometer", "Local Barometer Sensor"),
    NFC("nfc", "NFC Reader"),
    CAMERA("camera", "Local Camera"),
    BIOMETRIC_ENCLAVE("biometricEnclave", "Hardware Biometric Enclave")
}

enum class AutomationAutonomyTier(
    val wireName: String,
    val displayLabel: String,
    val badgeLevel: HonestStatusLevel
) {
    L0_OBSERVE("L0", "L0 Observe", HonestStatusLevel.INFO),
    L1_DRAFT("L1", "L1 Draft", HonestStatusLevel.INFO),
    L2_LOCAL_SAFE_ACT("L2", "L2 Local Safe Act", HonestStatusLevel.VERIFIED),
    L3_BIOMETRIC_GATED_SIGN("L3", "L3 Biometric-Gated Sign", HonestStatusLevel.PARTIAL)
}

@Immutable
data class LocalModelArtifact(
    val id: String,
    val displayName: String,
    val ramMb: Int,
    val kvPrecision: KvCachePrecision,
    val sha256Prefix: String,
    val presenceStatus: String
)

@Immutable
data class AutomationNode(
    val id: String,
    val title: String,
    val subtitle: String,
    val nodeClass: AutomationNodeClass,
    val variant: AutomationNodeVariant,
    val enabled: Boolean = true,
    val cooldownSeconds: Int = 60,
    val maxRunsPerDay: Int = 24,
    val scheduleExpression: String? = null,
    val quietHoursWindow: String? = null,
    val emittedTaint: DataFlowTaintClass = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
    val peakRamMb: Int = 0,
    val kvPrecision: KvCachePrecision = KvCachePrecision.NONE_DETERMINISTIC,
    val maxContextTokens: Int = 0,
    val hasDeterministicFallback: Boolean = true,
    val fallbackDescription: String? = null,
    val fallbackRamMb: Int = 0,
    val requiredPermissions: List<AutomationPermission> = emptyList(),
    val requiredSensor: RequiredHardwareSensor = RequiredHardwareSensor.NONE,
    val privilegedSink: Boolean = false,
    val requiresBiometricSign: Boolean = false,
    val reversibleUndo: Boolean = true,
    val cloudEgressBytes: Int = 0,
    val biometricEgressBytes: Int = 0,
    val seedEgressBytes: Int = 0,
    val modelArtifactId: String? = null,
    val modelSha256Prefix: String? = null
) {
    /** Redacted toString(): never leaks private payloads, keys, or biometric material. */
    override fun toString(): String =
        "AutomationNode(id=$id, class=${nodeClass.wireName}, enabled=$enabled, ramMb=$peakRamMb, egress=${cloudEgressBytes}B, [REDACTED_SECRETS])"
}

@Immutable
data class DataFlowEdge(
    val id: String,
    val sourceNodeId: String,
    val targetNodeId: String,
    val dataSchema: String,
    val taintClass: DataFlowTaintClass,
    val egressGuarantee: String = AutomationDataflowTokens.LOCAL_MEMORY_ONLY_GUARANTEE
) {
    val wireBadgeText: String get() = "$dataSchema · ${taintClass.shortTag}"
}

enum class AutomationBlueprintId(
    val wireName: String,
    val shortTitle: String,
    val fullTitle: String,
    val icon: ImageVector
) {
    RECEIPT_OCR_EXPENSE_VAULT(
        wireName = "receipt_ocr_expense_vault",
        shortTitle = "Receipt OCR",
        fullTitle = "Receipt OCR -> Verified Expense Vault",
        icon = Icons.Default.DocumentScanner
    ),
    MIGRAINE_BAROMETER_ALERT(
        wireName = "migraine_barometer_alert",
        shortTitle = "Barometer Alert",
        fullTitle = "Migraine Barometer Drop -> Offline Alert & Log",
        icon = Icons.Default.MonitorHeart
    ),
    MORNING_SOVEREIGN_BRIEFING(
        wireName = "morning_sovereign_briefing",
        shortTitle = "Morning 07:30",
        fullTitle = "Morning Sovereign Briefing (07:30 HEARTBEAT.md L1)",
        icon = Icons.Default.Schedule
    ),
    PERCOLATOR_TREASURY_WATCH(
        wireName = "percolator_treasury_watch",
        shortTitle = "Treasury L3",
        fullTitle = "Percolator Guarded Treasury Watch (L3 Biometric)",
        icon = Icons.Default.VerifiedUser
    )
}

@Immutable
data class AutomationDataflowGraph(
    val id: String,
    val blueprintId: AutomationBlueprintId,
    val name: String,
    val summary: String,
    val revision: Int = 1,
    val schemaVersion: Int = AutomationDataflowTokens.SCHEMA_VERSION,
    val autonomyTier: AutomationAutonomyTier,
    val isPaused: Boolean = false,
    val isSensitiveWalletFlow: Boolean = false,
    val nodes: List<AutomationNode>,
    val edges: List<DataFlowEdge>,
    val digestSha256Hex: String = AutomationDataflowEngine.computeGraphDigestHex(
        id = id,
        blueprintId = blueprintId,
        name = name,
        revision = revision,
        autonomyTier = autonomyTier,
        isPaused = isPaused,
        isSensitiveWalletFlow = isSensitiveWalletFlow,
        nodes = nodes,
        edges = edges
    )
) {
    val shortDigestPrefix: String get() = digestSha256Hex.take(12)

    override fun toString(): String =
        "AutomationDataflowGraph(id=$id, rev=v$revision, nodes=${nodes.size}, edges=${edges.size}, paused=$isPaused, sha256=$shortDigestPrefix, [REDACTED_VAULT_DATA])"
}

// MARK: - 2. Device Presets, Readiness Verdicts & Dry-Run Trace Models

enum class AutomationDevicePreset(
    val wireName: String,
    val displayName: String,
    val totalRamMb: Int,
    val usableAiRamMb: Int,
    val hasBarometer: Boolean,
    val hasNfc: Boolean,
    val icon: ImageVector
) {
    IPHONE_X_3GB("iphone_x_3gb", "iPhone X 3 GB", 3072, 900, true, true, Icons.Default.Smartphone),
    COMPACT_4GB_SE("compact_4gb_se", "Compact 4 GB SE", 4096, 1300, true, true, Icons.Default.Smartphone),
    TABLET_4GB_NO_BARO("tablet_4gb_no_baro", "4 GB Tablet (No Baro)", 4096, 1300, false, false, Icons.Default.Tablet),
    MIDRANGE_6GB("midrange_6gb", "Midrange 6 GB", 6144, 2200, true, true, Icons.Default.Smartphone),
    FLAGSHIP_8GB("flagship_8gb", "Flagship 8 GB", 8192, 3200, true, true, Icons.Default.Smartphone),
    ANDROID_16_AVF_12GB("android_16_avf_12gb", "12 GB Android 16 AVF", 12288, 5400, true, true, Icons.Default.Smartphone);

    val hasCamera: Boolean get() = true
    val hasBiometricEnclave: Boolean get() = true
}

enum class DeviceReadinessVerdict(
    val wireName: String,
    val displayBadge: String,
    val badgeLevel: HonestStatusLevel
) {
    READY_NATIVE("READY_NATIVE", "READY NATIVE", HonestStatusLevel.VERIFIED),
    READY_WITH_FALLBACK("READY_WITH_FALLBACK", "READY WITH FALLBACK", HonestStatusLevel.PARTIAL),
    REQUIRES_PAIRED_LAN("REQUIRES_PAIRED_LAN", "REQUIRES PAIRED LAN", HonestStatusLevel.INFO),
    BLOCKED_MISSING_REQUIREMENT("BLOCKED_MISSING_REQUIREMENT", "BLOCKED MISSING REQ", HonestStatusLevel.BLOCKED)
}

sealed class AutomationGraphViolation {
    abstract val plainMessage: String

    data object EmptyGraph : AutomationGraphViolation() {
        override val plainMessage: String = "ADG1: Automation graph contains zero nodes."
    }

    data class UnknownEdgeEndpoint(val edgeId: String, val nodeId: String) : AutomationGraphViolation() {
        override val plainMessage: String = "ADG1: Wire '$edgeId' references missing node '$nodeId'."
    }

    data class CycleDetected(val nodeIds: List<String>) : AutomationGraphViolation() {
        override val plainMessage: String =
            "ADG1: Cycle detected involving nodes [${nodeIds.joinToString(", ")}]. Infinite trigger loops are forbidden."
    }

    data class DepthLimitExceeded(val actual: Int, val maxAllowed: Int) : AutomationGraphViolation() {
        override val plainMessage: String = "ADG1: Graph depth $actual exceeds maximum $maxAllowed hops."
    }

    data class CooldownBelowFloor(val nodeId: String, val actualSeconds: Int, val floorSeconds: Int) : AutomationGraphViolation() {
        override val plainMessage: String = "ADG1: Trigger '$nodeId' cooldown ${actualSeconds}s is below the ${floorSeconds}s safety floor."
    }

    data class ForbiddenKvPrecision(val nodeId: String, val precision: KvCachePrecision) : AutomationGraphViolation() {
        override val plainMessage: String =
            "ADG2: Processor '$nodeId' uses forbidden KV precision ${precision.wireName}. Only 4-bit GSQ / TurboQuant KV is permitted."
    }

    data class ContextBudgetExceeded(val nodeId: String, val actualTokens: Int, val maxTokens: Int) : AutomationGraphViolation() {
        override val plainMessage: String = "ADG2: Processor '$nodeId' context $actualTokens tokens exceeds $maxTokens cap."
    }

    data class NonZeroEgressViolation(
        val nodeId: String,
        val cloudBytes: Int,
        val biometricBytes: Int,
        val seedBytes: Int
    ) : AutomationGraphViolation() {
        override val plainMessage: String =
            "ADG3: Node '$nodeId' violates zero-egress lock (cloud=$cloudBytes B, bio=$biometricBytes B, seed=$seedBytes B)."
    }

    data class TaintFenceBypass(val sinkNodeId: String) : AutomationGraphViolation() {
        override val plainMessage: String =
            "ADG3: Untrusted trigger reaches privileged sink '$sinkNodeId' without an enabled Taint Quarantine or Biometric Guard."
    }

    data class MissingBiometricGateForL3(val sinkNodeId: String) : AutomationGraphViolation() {
        override val plainMessage: String =
            "ADG5: L3 biometric sink '$sinkNodeId' lacks an enabled swpoh1 Human Biometric Approval gate on every incoming path."
    }
}

@Immutable
data class AutomationGraphValidationReport(
    val topologicalOrder: List<String>,
    val maxDepth: Int,
    val violations: List<AutomationGraphViolation>
) {
    val isValid: Boolean get() = violations.isEmpty()
    val hasCycle: Boolean get() = violations.any { it is AutomationGraphViolation.CycleDetected }
    val hasTaintFenceViolation: Boolean get() = violations.any { it is AutomationGraphViolation.TaintFenceBypass }
    val hasForbiddenKvViolation: Boolean get() = violations.any { it is AutomationGraphViolation.ForbiddenKvPrecision }
}

@Immutable
data class AutomationRequirementsManifest(
    val graphId: String,
    val graphRevision: Int,
    val graphDigestSha256Hex: String,
    val peakRamMb: Int,
    val fallbackPeakRamMb: Int,
    val deviceUsableAiRamMb: Int,
    val requiredModels: List<LocalModelArtifact>,
    val kvPrecisionLockSummary: String,
    val allKvPrecisionsValid: Boolean,
    val permissions: List<PermissionRequirementEntry>,
    val cooldownFloorSeconds: Int,
    val maxRunsPerDay: Int,
    val quietHoursLabel: String,
    val autoDownshiftPolicySummary: String,
    val cloudEgressBytes: Int,
    val biometricEgressBytes: Int,
    val seedEgressBytes: Int,
    val autonomyTier: AutomationAutonomyTier,
    val reversibleUndoGuaranteed: Boolean,
    val downshiftedNodeIds: List<String>,
    val missingRequirements: List<String>,
    val verdict: DeviceReadinessVerdict,
    val verdictHeadline: String,
    val verdictExplanation: String
)

enum class DryRunStepStatus(
    val wireName: String,
    val displayBadge: String,
    val badgeLevel: HonestStatusLevel,
    val icon: ImageVector
) {
    PASS("PASS", "PASS", HonestStatusLevel.VERIFIED, Icons.Default.CheckCircle),
    FALLBACK_DOWNSHIFT("FALLBACK_DOWNSHIFT", "FALLBACK DOWNSHIFT", HonestStatusLevel.PARTIAL, Icons.Default.Warning),
    BLOCKED_FAIL_CLOSED("BLOCKED_FAIL_CLOSED", "BLOCKED FAIL-CLOSED", HonestStatusLevel.BLOCKED, Icons.Default.GppBad)
}

@Immutable
data class DryRunSimulationConfig(
    val devicePreset: AutomationDevicePreset = AutomationDevicePreset.FLAGSHIP_8GB,
    val lowBattery12PctUnplugged: Boolean = false,
    val thermalT2Severe: Boolean = false,
    val injectUntrustedPromptAttack: Boolean = false,
    val biometricApproved: Boolean = false,
    val deniedPermissions: Set<AutomationPermission> = emptySet()
) {
    val effectiveBatteryPct: Int get() = if (lowBattery12PctUnplugged) 12 else 82
    val effectivePluggedIn: Boolean get() = false
    val effectiveThermalState: Int get() = if (thermalT2Severe) 2 else 0
}

@Immutable
data class DryRunNodeTrace(
    val nodeId: String,
    val status: DryRunStepStatus,
    val reason: String,
    val effectiveRamMb: Int,
    val effectiveTaint: DataFlowTaintClass
)

@Immutable
data class DryRunEdgeTrace(
    val edgeId: String,
    val status: DryRunStepStatus,
    val packetLabel: String
)

@Immutable
data class DryRunTraceReport(
    val overallStatus: DryRunStepStatus,
    val readinessVerdict: DeviceReadinessVerdict,
    val nodeTraces: List<DryRunNodeTrace>,
    val edgeTraces: List<DryRunEdgeTrace>,
    val ambientCloudEgressBytes: Int,
    val biometricEgressBytes: Int,
    val seedEgressBytes: Int,
    val mutationsPerformed: Int,
    val headline: String,
    val summary: String
) {
    fun traceForNode(nodeId: String): DryRunNodeTrace? = nodeTraces.firstOrNull { it.nodeId == nodeId }
    fun traceForEdge(edgeId: String): DryRunEdgeTrace? = edgeTraces.firstOrNull { it.edgeId == edgeId }
}

// MARK: - 3. Deterministic Graph, Requirements & Dry-Run Engine (1:1 Bit-Exact iOS Parity)

object AutomationDataflowEngine {

    fun sha256Hex(input: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return digest.joinToString(separator = "") { b ->
            String.format(Locale.US, "%02x", b.toInt() and 0xFF)
        }
    }

    fun computeGraphDigestHex(
        id: String,
        blueprintId: AutomationBlueprintId,
        name: String,
        revision: Int,
        autonomyTier: AutomationAutonomyTier,
        isPaused: Boolean,
        isSensitiveWalletFlow: Boolean,
        nodes: List<AutomationNode>,
        edges: List<DataFlowEdge>
    ): String {
        val nodesSerialized = nodes.joinToString(separator = ";") { n ->
            "${n.id}:${n.nodeClass.wireName}:${n.variant.wireName}:en=${if (n.enabled) 1 else 0}:cd=${n.cooldownSeconds}:mr=${n.maxRunsPerDay}:taint=${n.emittedTaint.wireName}:ram=${n.peakRamMb}:kv=${n.kvPrecision.wireName}:ctx=${n.maxContextTokens}:fb=${if (n.hasDeterministicFallback) 1 else 0}:fbram=${n.fallbackRamMb}:priv=${if (n.privilegedSink) 1 else 0}:bio=${if (n.requiresBiometricSign) 1 else 0}:ce=${n.cloudEgressBytes}:be=${n.biometricEgressBytes}:se=${n.seedEgressBytes}"
        }
        val edgesSerialized = edges.joinToString(separator = ";") { e ->
            "${e.id}:${e.sourceNodeId}->${e.targetNodeId}:${e.dataSchema}:${e.taintClass.wireName}"
        }
        val payload = "sadg_v1|$id|${blueprintId.wireName}|$name|rev=$revision|autonomy=${autonomyTier.wireName}|paused=${if (isPaused) 1 else 0}|sensitive=${if (isSensitiveWalletFlow) 1 else 0}|nodes=[$nodesSerialized]|edges=[$edgesSerialized]"
        return sha256Hex(payload)
    }

    fun recomputeDigest(graph: AutomationDataflowGraph): AutomationDataflowGraph =
        graph.copy(
            digestSha256Hex = computeGraphDigestHex(
                id = graph.id,
                blueprintId = graph.blueprintId,
                name = graph.name,
                revision = graph.revision,
                autonomyTier = graph.autonomyTier,
                isPaused = graph.isPaused,
                isSensitiveWalletFlow = graph.isSensitiveWalletFlow,
                nodes = graph.nodes,
                edges = graph.edges
            )
        )

    fun builtInBlueprints(): List<AutomationDataflowGraph> = listOf(
        makeReceiptOcrBlueprint(),
        makeMigraineBarometerBlueprint(),
        makeMorningBriefingBlueprint(),
        makePercolatorTreasuryBlueprint()
    )

    fun blueprint(id: AutomationBlueprintId): AutomationDataflowGraph = when (id) {
        AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT -> makeReceiptOcrBlueprint()
        AutomationBlueprintId.MIGRAINE_BAROMETER_ALERT -> makeMigraineBarometerBlueprint()
        AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING -> makeMorningBriefingBlueprint()
        AutomationBlueprintId.PERCOLATOR_TREASURY_WATCH -> makePercolatorTreasuryBlueprint()
    }

    private fun makeReceiptOcrBlueprint(): AutomationDataflowGraph {
        val nodes = listOf(
            AutomationNode(
                id = "t_receipt_ocr",
                title = "Receipt OCR Captured",
                subtitle = "Fires when local camera or scanner saves a receipt image.",
                nodeClass = AutomationNodeClass.TRIGGER,
                variant = AutomationNodeVariant.DATA_CHANGE,
                cooldownSeconds = 60,
                maxRunsPerDay = 60,
                scheduleExpression = "on-ocr-capture",
                quietHoursWindow = "Always Active (User-Initiated)",
                emittedTaint = DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR,
                requiredPermissions = listOf(AutomationPermission.CAMERA_AND_LOCAL_OCR),
                requiredSensor = RequiredHardwareSensor.CAMERA
            ),
            AutomationNode(
                id = "g_taint_quarantine",
                title = "Taint Quarantine & Review Fence",
                subtitle = "Strips <UNTRUSTED_VISION_OCR> prompt injections before ETL or vault writes.",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.TAINT_SANITIZER_FENCE,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED
            ),
            AutomationNode(
                id = "g_resource_gate",
                title = "RAM, Battery & Thermal Gate",
                subtitle = "HWI1 guard: downshifts heavy vision model if < 3,600 MB RAM, < 15% battery, or Thermal T2.",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.RESOURCE_THERMAL_BATTERY_GATE,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED
            ),
            AutomationNode(
                id = "p_vision_ocr",
                title = "MedGemma-2-E4B Local Vision",
                subtitle = "Extracts receipt line items offline under TurboQuant 4-bit KV lock.",
                nodeClass = AutomationNodeClass.PROCESSOR,
                variant = AutomationNodeVariant.TIER3_LOCAL_VISION,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED,
                peakRamMb = 3600,
                kvPrecision = KvCachePrecision.TURBOQUANT_K3V2,
                maxContextTokens = 512,
                hasDeterministicFallback = true,
                fallbackDescription = "Auto-downshifts to <50 ms Apple Vision / ML Kit OCR (0 MB LLM overhead).",
                fallbackRamMb = 0,
                modelArtifactId = "medgemma-2-e4b-tq-k3v2",
                modelSha256Prefix = "8b3c14d9e20a"
            ),
            AutomationNode(
                id = "p_si_etl",
                title = "Deterministic SI / ISO-4217 ETL",
                subtitle = "Pure-Rust integer-cent conservation verifier & SHA-256 deduplication (0 MB).",
                nodeClass = AutomationNodeClass.PROCESSOR,
                variant = AutomationNodeVariant.DETERMINISTIC_ETL,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                peakRamMb = 0,
                kvPrecision = KvCachePrecision.NONE_DETERMINISTIC,
                maxContextTokens = 0,
                hasDeterministicFallback = true,
                fallbackDescription = "Deterministic Rust ETL runs natively at 0 MB overhead.",
                fallbackRamMb = 0
            ),
            AutomationNode(
                id = "p_fg270m",
                title = "FunctionGemma-270M Categorizer",
                subtitle = "GBNF-constrained merchant category tagger under 4-bit GSQ KV lock (320 MB).",
                nodeClass = AutomationNodeClass.PROCESSOR,
                variant = AutomationNodeVariant.TIER1_VOICE_ROUTER,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                peakRamMb = 320,
                kvPrecision = KvCachePrecision.GSQ_Q4_0,
                maxContextTokens = 384,
                hasDeterministicFallback = true,
                fallbackDescription = "Auto-downshifts to deterministic local merchant rule table (0 MB).",
                fallbackRamMb = 0,
                modelArtifactId = "functiongemma-270m-gsq-q4",
                modelSha256Prefix = "4f21a90c71b8"
            ),
            AutomationNode(
                id = "s_expense_vault",
                title = "Encrypted Expense Vault & CANONICAL.md",
                subtitle = "AES-256-GCM atomic write with instant 1-tap Undo vN -> vN-1.",
                nodeClass = AutomationNodeClass.SINK,
                variant = AutomationNodeVariant.ENCRYPTED_VAULT_WRITE,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(AutomationPermission.ENCRYPTED_VAULT_STORAGE),
                privilegedSink = true,
                reversibleUndo = true
            ),
            AutomationNode(
                id = "s_expense_ui",
                title = "Expense Vault Micro-App KPI",
                subtitle = "Refreshes local monthly spend totals inside the full-pixel canvas.",
                nodeClass = AutomationNodeClass.SINK,
                variant = AutomationNodeVariant.MICRO_APP_UI_SURFACE,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                privilegedSink = false,
                reversibleUndo = true
            )
        )
        val edges = listOf(
            DataFlowEdge("e_rcpt_1", "t_receipt_ocr", "g_taint_quarantine", "ReceiptRawText", DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR),
            DataFlowEdge("e_rcpt_2", "g_taint_quarantine", "g_resource_gate", "ReceiptVerified", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_rcpt_3", "g_resource_gate", "p_vision_ocr", "GuardedScanFrame", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_rcpt_4", "p_vision_ocr", "p_si_etl", "ReceiptLineItemsJson", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_rcpt_5", "p_si_etl", "p_fg270m", "NormalizedExpenseRow", DataFlowTaintClass.TRUSTED_LOCAL_VAULT),
            DataFlowEdge("e_rcpt_6", "p_fg270m", "s_expense_vault", "CategorizedPatch", DataFlowTaintClass.TRUSTED_LOCAL_VAULT),
            DataFlowEdge("e_rcpt_7", "p_fg270m", "s_expense_ui", "UiPatchV5", DataFlowTaintClass.TRUSTED_LOCAL_VAULT)
        )
        return AutomationDataflowGraph(
            id = "graph_receipt_ocr_vault",
            blueprintId = AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT,
            name = AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT.fullTitle,
            summary = "Quarantines untrusted OCR text, checks integer-cent math offline, and commits to Encrypted Expense Vault with 0\u00A0B cloud egress.",
            revision = 1,
            autonomyTier = AutomationAutonomyTier.L2_LOCAL_SAFE_ACT,
            isPaused = false,
            isSensitiveWalletFlow = false,
            nodes = nodes,
            edges = edges
        )
    }

    private fun makeMigraineBarometerBlueprint(): AutomationDataflowGraph {
        val nodes = listOf(
            AutomationNode(
                id = "t_baro_drop",
                title = "Barometer Drop (>= 5 hPa / 3h)",
                subtitle = "Hardware pressure sensor trigger with 900s cooldown floor.",
                nodeClass = AutomationNodeClass.TRIGGER,
                variant = AutomationNodeVariant.SENSOR_EVENT,
                cooldownSeconds = 900,
                maxRunsPerDay = 12,
                scheduleExpression = "sensor:barometric_delta",
                quietHoursWindow = "Always Active (Health Alert)",
                emittedTaint = DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR,
                requiredPermissions = listOf(AutomationPermission.LOCAL_BAROMETER_SENSOR),
                requiredSensor = RequiredHardwareSensor.BAROMETER
            ),
            AutomationNode(
                id = "g_baro_fence",
                title = "Sensor Range & Taint Fence",
                subtitle = "Bounds pressure deltas to 870..1085 hPa and sanitizes sensor packets.",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.TAINT_SANITIZER_FENCE,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED
            ),
            AutomationNode(
                id = "g_baro_airlock",
                title = "Zero-Egress Health Airlock",
                subtitle = "Enforces 0\u00A0B cloud transmission for local symptom & pressure telemetry.",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.ZERO_EGRESS_AIRLOCK,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED
            ),
            AutomationNode(
                id = "p_baro_etl",
                title = "Deterministic Pressure Slope ETL",
                subtitle = "Computes 3-hour barometric drop severity with 0 MB AI overhead.",
                nodeClass = AutomationNodeClass.PROCESSOR,
                variant = AutomationNodeVariant.DETERMINISTIC_ETL,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                peakRamMb = 0,
                kvPrecision = KvCachePrecision.NONE_DETERMINISTIC,
                maxContextTokens = 0,
                hasDeterministicFallback = true,
                fallbackDescription = "Pure deterministic sensor math (0 MB RAM).",
                fallbackRamMb = 0
            ),
            AutomationNode(
                id = "s_migraine_log",
                title = "Encrypted Migraine Vault Log",
                subtitle = "Appends timestamped pressure drop row with 1-tap Undo.",
                nodeClass = AutomationNodeClass.SINK,
                variant = AutomationNodeVariant.ENCRYPTED_VAULT_WRITE,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(AutomationPermission.ENCRYPTED_VAULT_STORAGE),
                privilegedSink = true,
                reversibleUndo = true
            ),
            AutomationNode(
                id = "s_migraine_alert",
                title = "Offline Migraine Alert & Activity",
                subtitle = "Surfaces local hydration & preventive care alert with 0\u00A0B cloud push.",
                nodeClass = AutomationNodeClass.SINK,
                variant = AutomationNodeVariant.LOCAL_NOTIFICATION_OR_LIVE_ACTIVITY,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(AutomationPermission.LOCAL_NOTIFICATIONS),
                privilegedSink = false,
                reversibleUndo = true
            )
        )
        val edges = listOf(
            DataFlowEdge("e_baro_1", "t_baro_drop", "g_baro_fence", "BarometerReadingHpa", DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR),
            DataFlowEdge("e_baro_2", "g_baro_fence", "g_baro_airlock", "ValidatedPressureDelta", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_baro_3", "g_baro_airlock", "p_baro_etl", "AirlockedSensorBatch", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_baro_4", "p_baro_etl", "s_migraine_log", "MigraineEventRow", DataFlowTaintClass.TRUSTED_LOCAL_VAULT),
            DataFlowEdge("e_baro_5", "p_baro_etl", "s_migraine_alert", "OfflineAlertCard", DataFlowTaintClass.TRUSTED_LOCAL_VAULT)
        )
        return AutomationDataflowGraph(
            id = "graph_migraine_barometer",
            blueprintId = AutomationBlueprintId.MIGRAINE_BAROMETER_ALERT,
            name = AutomationBlueprintId.MIGRAINE_BAROMETER_ALERT.fullTitle,
            summary = "Detects sudden barometric drops offline with 0 MB LLM overhead and honestly blocks on hardware lacking a barometer.",
            revision = 1,
            autonomyTier = AutomationAutonomyTier.L1_DRAFT,
            isPaused = false,
            isSensitiveWalletFlow = false,
            nodes = nodes,
            edges = edges
        )
    }

    private fun makeMorningBriefingBlueprint(): AutomationDataflowGraph {
        val nodes = listOf(
            AutomationNode(
                id = "t_cron_0730",
                title = "Daily 07:30 Cron (HEARTBEAT.md)",
                subtitle = "Scheduled local morning pulse obeying quiet hours 22:00-06:30.",
                nodeClass = AutomationNodeClass.TRIGGER,
                variant = AutomationNodeVariant.TIME_CRON,
                cooldownSeconds = 3600,
                maxRunsPerDay = 1,
                scheduleExpression = "30 7 * * *",
                quietHoursWindow = "22:00-06:30",
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(AutomationPermission.BACKGROUND_LOCAL_SCHEDULE),
                requiredSensor = RequiredHardwareSensor.NONE
            ),
            AutomationNode(
                id = "g_morning_resource",
                title = "Battery >= 15% & Thermal < T2 Gate",
                subtitle = "Auto-downshifts LFM3-1.7B when unplugged < 15% battery or Thermal T2 Severe.",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.RESOURCE_THERMAL_BATTERY_GATE,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT
            ),
            AutomationNode(
                id = "p_vault_rollup",
                title = "Zero-Token Vault Delta Prefilter",
                subtitle = "Skips LLM execution at 0 mW when zero vault records changed overnight.",
                nodeClass = AutomationNodeClass.PROCESSOR,
                variant = AutomationNodeVariant.DETERMINISTIC_ETL,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                peakRamMb = 0,
                kvPrecision = KvCachePrecision.NONE_DETERMINISTIC,
                maxContextTokens = 0,
                hasDeterministicFallback = true,
                fallbackDescription = "Deterministic prefilter (0 MB RAM).",
                fallbackRamMb = 0
            ),
            AutomationNode(
                id = "p_lfm3_briefing",
                title = "LFM3-1.7B-GSQ Briefing Synthesizer",
                subtitle = "Drafts concise offline morning briefing under TurboQuant 4-bit KV lock (1,450 MB).",
                nodeClass = AutomationNodeClass.PROCESSOR,
                variant = AutomationNodeVariant.TIER2_LOCAL_CODER_THINKER,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                peakRamMb = 1450,
                kvPrecision = KvCachePrecision.TURBOQUANT_K3V2,
                maxContextTokens = 600,
                hasDeterministicFallback = true,
                fallbackDescription = "Auto-downshifts to FunctionGemma-270M + Markdown digest template (320 MB).",
                fallbackRamMb = 320,
                modelArtifactId = "lfm3-1.7b-gsq-tq-k3v2",
                modelSha256Prefix = "7e92c401ab55"
            ),
            AutomationNode(
                id = "s_morning_md",
                title = "Sync MORNING_BRIEFING.md",
                subtitle = "Writes reversible local Markdown summary inside encrypted workspace.",
                nodeClass = AutomationNodeClass.SINK,
                variant = AutomationNodeVariant.CANONICAL_MARKDOWN_SYNC,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(AutomationPermission.ENCRYPTED_VAULT_STORAGE),
                privilegedSink = false,
                reversibleUndo = true
            ),
            AutomationNode(
                id = "s_morning_notify",
                title = "Quiet Morning Pulse Card",
                subtitle = "Displays local L1 draft card on Home canvas with 0\u00A0B cloud egress.",
                nodeClass = AutomationNodeClass.SINK,
                variant = AutomationNodeVariant.LOCAL_NOTIFICATION_OR_LIVE_ACTIVITY,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(AutomationPermission.LOCAL_NOTIFICATIONS),
                privilegedSink = false,
                reversibleUndo = true
            )
        )
        val edges = listOf(
            DataFlowEdge("e_morn_1", "t_cron_0730", "g_morning_resource", "HeartbeatTickL1", DataFlowTaintClass.TRUSTED_LOCAL_VAULT),
            DataFlowEdge("e_morn_2", "g_morning_resource", "p_vault_rollup", "ResourceClearance", DataFlowTaintClass.TRUSTED_LOCAL_VAULT),
            DataFlowEdge("e_morn_3", "p_vault_rollup", "p_lfm3_briefing", "VaultDeltaDigest", DataFlowTaintClass.TRUSTED_LOCAL_VAULT),
            DataFlowEdge("e_morn_4", "p_lfm3_briefing", "s_morning_md", "BriefingDraftMd", DataFlowTaintClass.TRUSTED_LOCAL_VAULT),
            DataFlowEdge("e_morn_5", "p_lfm3_briefing", "s_morning_notify", "PulseCardSummary", DataFlowTaintClass.TRUSTED_LOCAL_VAULT)
        )
        return AutomationDataflowGraph(
            id = "graph_morning_briefing",
            blueprintId = AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING,
            name = AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING.fullTitle,
            summary = "Compiles overnight encrypted vault deltas at 07:30 with LFM3-1.7B 4-bit KV and auto-downshifts on 3–4 GB phones or < 15% battery.",
            revision = 1,
            autonomyTier = AutomationAutonomyTier.L1_DRAFT,
            isPaused = false,
            isSensitiveWalletFlow = false,
            nodes = nodes,
            edges = edges
        )
    }

    private fun makePercolatorTreasuryBlueprint(): AutomationDataflowGraph {
        val nodes = listOf(
            AutomationNode(
                id = "t_treasury_pulse",
                title = "Treasury Watch Pulse (15m)",
                subtitle = "Periodic local balance & quote drift check with 900s cooldown floor.",
                nodeClass = AutomationNodeClass.TRIGGER,
                variant = AutomationNodeVariant.HEARTBEAT_PULSE,
                cooldownSeconds = 900,
                maxRunsPerDay = 96,
                scheduleExpression = "*/15 * * * *",
                quietHoursWindow = "23:00-07:00",
                emittedTaint = DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR,
                requiredPermissions = listOf(AutomationPermission.BACKGROUND_LOCAL_SCHEDULE),
                requiredSensor = RequiredHardwareSensor.BIOMETRIC_ENCLAVE
            ),
            AutomationNode(
                id = "g_percolator_taint",
                title = "Oracle Feed Taint Quarantine",
                subtitle = "Isolates external quote strings against prompt or address injection.",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.TAINT_SANITIZER_FENCE,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED
            ),
            AutomationNode(
                id = "g_percolator_safety",
                title = "Percolator Conservation & Recipient Guard",
                subtitle = "Verifies exact conservation, allowlisted recipient, and oracle freshness.",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.PERCOLATOR_SAFETY_GUARD,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED
            ),
            AutomationNode(
                id = "p_treasury_etl",
                title = "Deterministic Risk & Limit Calculator",
                subtitle = "Exact integer arithmetic position audit with 0 MB LLM overhead.",
                nodeClass = AutomationNodeClass.PROCESSOR,
                variant = AutomationNodeVariant.DETERMINISTIC_ETL,
                emittedTaint = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED,
                peakRamMb = 0,
                kvPrecision = KvCachePrecision.NONE_DETERMINISTIC,
                maxContextTokens = 0,
                hasDeterministicFallback = true,
                fallbackDescription = "Deterministic integer-math Percolator engine (0 MB RAM).",
                fallbackRamMb = 0
            ),
            AutomationNode(
                id = "g_biometric_swpoh1",
                title = "Mandatory swpoh1 Biometric Approval",
                subtitle = "ADG5: blocks ALL headless L3 execution. Requires fresh Face ID / StrongBox tap (0\u00A0B biometric egress).",
                nodeClass = AutomationNodeClass.GUARD,
                variant = AutomationNodeVariant.HUMAN_BIOMETRIC_APPROVAL,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(AutomationPermission.FACE_ID_BIOMETRIC_CONFIRMATION),
                requiredSensor = RequiredHardwareSensor.BIOMETRIC_ENCLAVE,
                requiresBiometricSign = true
            ),
            AutomationNode(
                id = "s_treasury_airlock",
                title = "Human-Signed PQ Treasury Proposal",
                subtitle = "ML-DSA-65 signed proposal preview; 0\u00A0B seed egress and 0\u00A0B biometric egress.",
                nodeClass = AutomationNodeClass.SINK,
                variant = AutomationNodeVariant.AIRLOCK_EXPORT_PREVIEW,
                emittedTaint = DataFlowTaintClass.TRUSTED_LOCAL_VAULT,
                requiredPermissions = listOf(
                    AutomationPermission.FACE_ID_BIOMETRIC_CONFIRMATION,
                    AutomationPermission.ENCRYPTED_VAULT_STORAGE
                ),
                requiredSensor = RequiredHardwareSensor.BIOMETRIC_ENCLAVE,
                privilegedSink = true,
                requiresBiometricSign = true,
                reversibleUndo = true
            )
        )
        val edges = listOf(
            DataFlowEdge("e_perc_1", "t_treasury_pulse", "g_percolator_taint", "OracleQuoteSnapshot", DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR),
            DataFlowEdge("e_perc_2", "g_percolator_taint", "g_percolator_safety", "SanitizedOracleQuote", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_perc_3", "g_percolator_safety", "p_treasury_etl", "ConservationCheckedQuote", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_perc_4", "p_treasury_etl", "g_biometric_swpoh1", "TreasuryActionProposal", DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED),
            DataFlowEdge("e_perc_5", "g_biometric_swpoh1", "s_treasury_airlock", "SignedPqSummary", DataFlowTaintClass.TRUSTED_LOCAL_VAULT)
        )
        return AutomationDataflowGraph(
            id = "graph_percolator_treasury_l3",
            blueprintId = AutomationBlueprintId.PERCOLATOR_TREASURY_WATCH,
            name = AutomationBlueprintId.PERCOLATOR_TREASURY_WATCH.fullTitle,
            summary = "Watches treasury thresholds deterministically and hard-blocks headless L3 signing until live swpoh1 biometric confirmation.",
            revision = 1,
            autonomyTier = AutomationAutonomyTier.L3_BIOMETRIC_GATED_SIGN,
            isPaused = false,
            isSensitiveWalletFlow = true,
            nodes = nodes,
            edges = edges
        )
    }

    // MARK: - Kahn Cycle Detector, Depth <= 8, Cooldown >= 60s, 4-bit KV Lock & Taint-Fence Verifier

    fun validateGraph(graph: AutomationDataflowGraph): AutomationGraphValidationReport {
        val violations = mutableListOf<AutomationGraphViolation>()
        if (graph.nodes.isEmpty()) {
            return AutomationGraphValidationReport(emptyList(), 0, listOf(AutomationGraphViolation.EmptyGraph))
        }

        val nodeById = graph.nodes.associateBy { it.id }
        val inDegree = graph.nodes.associate { it.id to 0 }.toMutableMap()
        val adjacency = graph.nodes.associate { it.id to mutableListOf<DataFlowEdge>() }.toMutableMap()

        for (edge in graph.edges) {
            if (!nodeById.containsKey(edge.sourceNodeId)) {
                violations.add(AutomationGraphViolation.UnknownEdgeEndpoint(edge.id, edge.sourceNodeId))
                continue
            }
            if (!nodeById.containsKey(edge.targetNodeId)) {
                violations.add(AutomationGraphViolation.UnknownEdgeEndpoint(edge.id, edge.targetNodeId))
                continue
            }
            adjacency.getValue(edge.sourceNodeId).add(edge)
            inDegree[edge.targetNodeId] = (inDegree[edge.targetNodeId] ?: 0) + 1
        }

        val readyQueue = inDegree.filter { it.value == 0 }.keys.sorted().toMutableList()
        val topoOrder = mutableListOf<String>()
        val remainingInDegree = inDegree.toMutableMap()

        while (readyQueue.isNotEmpty()) {
            val current = readyQueue.removeAt(0)
            topoOrder.add(current)
            val outgoing = adjacency[current].orEmpty().sortedBy { it.targetNodeId }
            for (edge in outgoing) {
                val next = edge.targetNodeId
                val updated = (remainingInDegree[next] ?: 1) - 1
                remainingInDegree[next] = updated
                if (updated == 0) {
                    readyQueue.add(next)
                    readyQueue.sort()
                }
            }
        }

        if (topoOrder.size < graph.nodes.size) {
            val cycleNodes = graph.nodes.map { it.id }.filter { it !in topoOrder }.sorted()
            violations.add(AutomationGraphViolation.CycleDetected(cycleNodes))
        }

        val depthByNode = graph.nodes.associate { it.id to 0 }.toMutableMap()
        for (nodeId in topoOrder) {
            val baseDepth = depthByNode[nodeId] ?: 0
            for (edge in adjacency[nodeId].orEmpty()) {
                val candidate = baseDepth + 1
                if (candidate > (depthByNode[edge.targetNodeId] ?: 0)) {
                    depthByNode[edge.targetNodeId] = candidate
                }
            }
        }
        val maxDepth = depthByNode.values.maxOrNull() ?: 0
        if (maxDepth > AutomationDataflowTokens.MAX_GRAPH_DEPTH) {
            violations.add(AutomationGraphViolation.DepthLimitExceeded(maxDepth, AutomationDataflowTokens.MAX_GRAPH_DEPTH))
        }

        for (node in graph.nodes) {
            if (node.nodeClass == AutomationNodeClass.TRIGGER && node.cooldownSeconds < AutomationDataflowTokens.MIN_COOLDOWN_SECONDS) {
                violations.add(
                    AutomationGraphViolation.CooldownBelowFloor(
                        node.id,
                        node.cooldownSeconds,
                        AutomationDataflowTokens.MIN_COOLDOWN_SECONDS
                    )
                )
            }
            if (!node.kvPrecision.isAllowed4BitLocked) {
                violations.add(AutomationGraphViolation.ForbiddenKvPrecision(node.id, node.kvPrecision))
            }
            if (node.maxContextTokens > AutomationDataflowTokens.MAX_CONTEXT_TOKENS) {
                violations.add(
                    AutomationGraphViolation.ContextBudgetExceeded(
                        node.id,
                        node.maxContextTokens,
                        AutomationDataflowTokens.MAX_CONTEXT_TOKENS
                    )
                )
            }
            if (node.cloudEgressBytes != 0 || node.biometricEgressBytes != 0 || node.seedEgressBytes != 0) {
                violations.add(
                    AutomationGraphViolation.NonZeroEgressViolation(
                        node.id,
                        node.cloudEgressBytes,
                        node.biometricEgressBytes,
                        node.seedEgressBytes
                    )
                )
            }
        }

        // ADG3: Taint-fence closure over DAG paths
        val reachableWithUntrustedTaint = graph.nodes.associate { it.id to false }.toMutableMap()
        for (node in graph.nodes) {
            if (node.nodeClass == AutomationNodeClass.TRIGGER && node.enabled && node.emittedTaint.isUntrusted) {
                reachableWithUntrustedTaint[node.id] = true
            }
        }
        for (nodeId in topoOrder) {
            val node = nodeById[nodeId] ?: continue
            var carriesTaint = reachableWithUntrustedTaint[nodeId] == true
            if (node.enabled && (node.variant == AutomationNodeVariant.TAINT_SANITIZER_FENCE || node.variant == AutomationNodeVariant.HUMAN_BIOMETRIC_APPROVAL)) {
                carriesTaint = false
            }
            for (edge in adjacency[nodeId].orEmpty()) {
                val edgeIntroducesTaint = (node.nodeClass == AutomationNodeClass.TRIGGER && edge.taintClass.isUntrusted)
                if (carriesTaint || edgeIntroducesTaint) {
                    reachableWithUntrustedTaint[edge.targetNodeId] = true
                }
            }
        }
        for (node in graph.nodes) {
            if (node.nodeClass == AutomationNodeClass.SINK && node.privilegedSink && node.enabled && reachableWithUntrustedTaint[node.id] == true) {
                violations.add(AutomationGraphViolation.TaintFenceBypass(node.id))
            }
        }

        // ADG5: L3 biometric gate presence on every trigger -> L3 sink path
        val reachableWithoutBiometric = graph.nodes.associate { it.id to false }.toMutableMap()
        for (node in graph.nodes) {
            if (node.nodeClass == AutomationNodeClass.TRIGGER && node.enabled) {
                reachableWithoutBiometric[node.id] = true
            }
        }
        for (nodeId in topoOrder) {
            val node = nodeById[nodeId] ?: continue
            var unapprovedPath = reachableWithoutBiometric[nodeId] == true
            if (node.enabled && node.variant == AutomationNodeVariant.HUMAN_BIOMETRIC_APPROVAL) {
                unapprovedPath = false
            }
            if (unapprovedPath) {
                for (edge in adjacency[nodeId].orEmpty()) {
                    reachableWithoutBiometric[edge.targetNodeId] = true
                }
            }
        }
        for (node in graph.nodes) {
            if (node.nodeClass == AutomationNodeClass.SINK && node.enabled && (node.requiresBiometricSign || graph.autonomyTier == AutomationAutonomyTier.L3_BIOMETRIC_GATED_SIGN)) {
                if (reachableWithoutBiometric[node.id] == true) {
                    violations.add(AutomationGraphViolation.MissingBiometricGateForL3(node.id))
                }
            }
        }

        return AutomationGraphValidationReport(topoOrder, maxDepth, violations)
    }

    // MARK: - Deterministic Requirements Rollup (`REQUIREMENTS.json`, ADG2)

    fun computeRequirements(
        graph: AutomationDataflowGraph,
        config: DryRunSimulationConfig
    ): AutomationRequirementsManifest {
        val device = config.devicePreset
        val validation = validateGraph(graph)
        val enabledNodes = graph.nodes.filter { it.enabled }

        val peakRamMb = enabledNodes.maxOfOrNull { it.peakRamMb } ?: 0
        val fallbackPeakRamMb = enabledNodes.maxOfOrNull { n ->
            if (n.hasDeterministicFallback) n.fallbackRamMb else n.peakRamMb
        } ?: 0

        val seenModelIds = mutableSetOf<String>()
        val requiredModels = mutableListOf<LocalModelArtifact>()
        for (node in enabledNodes) {
            if (node.peakRamMb > 0) {
                val modelId = node.modelArtifactId ?: node.variant.wireName
                if (seenModelIds.add(modelId)) {
                    val installed = (node.variant == AutomationNodeVariant.TIER1_VOICE_ROUTER) ||
                        (device.usableAiRamMb >= node.peakRamMb && device.totalRamMb >= 8192)
                    requiredModels.add(
                        LocalModelArtifact(
                            id = modelId,
                            displayName = node.variant.plainLabel,
                            ramMb = node.peakRamMb,
                            kvPrecision = node.kvPrecision,
                            sha256Prefix = node.modelSha256Prefix ?: sha256Hex(modelId).take(12),
                            presenceStatus = if (installed) "INSTALLED" else "OPT-IN WI-FI FETCH"
                        )
                    )
                }
            }
        }

        val permSet = mutableSetOf<AutomationPermission>()
        for (node in enabledNodes) {
            permSet.addAll(node.requiredPermissions)
        }
        val sortedPerms = permSet.sortedBy { it.sortRank }
        val permissionEntries = mutableListOf<PermissionRequirementEntry>()
        val missingRequirements = mutableListOf<String>()

        for (perm in sortedPerms) {
            val status = when {
                perm == AutomationPermission.LOCAL_BAROMETER_SENSOR && !device.hasBarometer -> {
                    missingRequirements.add("Hardware Unavailable: ${perm.plainLabel} on ${device.displayName}")
                    PermissionGrantStatus.HARDWARE_UNAVAILABLE
                }
                perm == AutomationPermission.CAMERA_AND_LOCAL_OCR && !device.hasCamera -> {
                    missingRequirements.add("Hardware Unavailable: ${perm.plainLabel} on ${device.displayName}")
                    PermissionGrantStatus.HARDWARE_UNAVAILABLE
                }
                perm == AutomationPermission.FACE_ID_BIOMETRIC_CONFIRMATION && !device.hasBiometricEnclave -> {
                    missingRequirements.add("Hardware Unavailable: ${perm.plainLabel} on ${device.displayName}")
                    PermissionGrantStatus.HARDWARE_UNAVAILABLE
                }
                perm in config.deniedPermissions -> {
                    missingRequirements.add("Needs 1-Tap Approval: ${perm.plainLabel}")
                    PermissionGrantStatus.NEEDS_APPROVAL
                }
                else -> PermissionGrantStatus.GRANTED
            }
            permissionEntries.add(PermissionRequirementEntry(perm, status))
        }

        for (node in enabledNodes) {
            when {
                node.requiredSensor == RequiredHardwareSensor.BAROMETER && !device.hasBarometer -> {
                    val msg = "Hardware Unavailable: Local Barometer Sensor on ${device.displayName}"
                    if (msg !in missingRequirements) missingRequirements.add(msg)
                }
                node.requiredSensor == RequiredHardwareSensor.NFC && !device.hasNfc -> {
                    val msg = "Hardware Unavailable: NFC Reader on ${device.displayName}"
                    if (msg !in missingRequirements) missingRequirements.add(msg)
                }
                node.requiredSensor == RequiredHardwareSensor.CAMERA && !device.hasCamera -> {
                    val msg = "Hardware Unavailable: Local Camera on ${device.displayName}"
                    if (msg !in missingRequirements) missingRequirements.add(msg)
                }
                node.requiredSensor == RequiredHardwareSensor.BIOMETRIC_ENCLAVE && !device.hasBiometricEnclave -> {
                    val msg = "Hardware Unavailable: Hardware Biometric Enclave on ${device.displayName}"
                    if (msg !in missingRequirements) missingRequirements.add(msg)
                }
            }
        }

        for (violation in validation.violations) {
            missingRequirements.add(violation.plainMessage)
        }

        val triggerNodes = graph.nodes.filter { it.nodeClass == AutomationNodeClass.TRIGGER }
        val cooldownFloor = triggerNodes.minOfOrNull { it.cooldownSeconds } ?: AutomationDataflowTokens.MIN_COOLDOWN_SECONDS
        val maxRuns = triggerNodes.maxOfOrNull { it.maxRunsPerDay } ?: 1
        val quietHours = triggerNodes.firstNotNullOfOrNull { it.quietHoursWindow } ?: "22:00-06:30"

        val allKvValid = graph.nodes.all { it.kvPrecision.isAllowed4BitLocked }
        val kvSummary = if (allKvValid) {
            "4-bit GSQ / TurboQuant KV Locked (Q8_0/F16/F32 Rejected)"
        } else {
            "KV Lock Violation: Uncompressed/8-bit KV Rejected by ADG2"
        }

        val totalCloud = graph.nodes.sumOf { it.cloudEgressBytes }
        val totalBio = graph.nodes.sumOf { it.biometricEgressBytes }
        val totalSeed = graph.nodes.sumOf { it.seedEgressBytes }
        val allReversible = graph.nodes.filter { it.nodeClass == AutomationNodeClass.SINK }.all { it.reversibleUndo }

        val isBatteryConstrained = !config.effectivePluggedIn &&
            config.effectiveBatteryPct < AutomationDataflowTokens.LOW_BATTERY_UNPLUGGED_THRESHOLD_PCT
        val isThermalConstrained = config.effectiveThermalState >= AutomationDataflowTokens.SEVERE_THERMAL_THRESHOLD
        val downshiftedNodeIds = mutableListOf<String>()
        val downshiftDetails = mutableListOf<String>()
        var requiresPairedLan = false
        val lanReasons = mutableListOf<String>()

        for (node in enabledNodes) {
            if (node.peakRamMb > 0) {
                val overDeviceRam = node.peakRamMb > device.usableAiRamMb
                val stressConstrained = isBatteryConstrained || isThermalConstrained
                if (overDeviceRam || stressConstrained) {
                    if (node.hasDeterministicFallback && node.fallbackRamMb <= device.usableAiRamMb) {
                        downshiftedNodeIds.add(node.id)
                        val cause = when {
                            overDeviceRam -> "${node.peakRamMb} MB > ${device.usableAiRamMb} MB budget"
                            isBatteryConstrained && isThermalConstrained -> "Battery 12% Unplugged & Thermal T2 Severe"
                            isBatteryConstrained -> "Battery 12% Unplugged (< 15%)"
                            else -> "Thermal T2 Severe"
                        }
                        downshiftDetails.add(
                            "${node.title} ($cause) -> ${node.fallbackDescription ?: "Local deterministic fallback (${node.fallbackRamMb} MB)"}"
                        )
                    } else {
                        requiresPairedLan = true
                        lanReasons.add(
                            "${node.title} requires ${node.peakRamMb} MB RAM with fallback disabled (device usable ceiling: ${device.usableAiRamMb} MB)."
                        )
                    }
                }
            }
        }

        val verdict: DeviceReadinessVerdict
        val headline: String
        val explanation: String

        when {
            missingRequirements.isNotEmpty() -> {
                verdict = DeviceReadinessVerdict.BLOCKED_MISSING_REQUIREMENT
                headline = "Blocked: Missing Required Safety or Hardware Gate"
                explanation = missingRequirements.joinToString(" ")
            }
            requiresPairedLan -> {
                verdict = DeviceReadinessVerdict.REQUIRES_PAIRED_LAN
                headline = "Requires Paired Local LAN Node (RFC-1918 Only)"
                explanation = lanReasons.joinToString(" ") + " Tap LAN handoff or re-enable deterministic fallback."
            }
            downshiftedNodeIds.isNotEmpty() -> {
                verdict = DeviceReadinessVerdict.READY_WITH_FALLBACK
                headline = "Ready via Automatic Local Fallback ($fallbackPeakRamMb MB Peak)"
                explanation = downshiftDetails.joinToString(" ")
            }
            else -> {
                verdict = DeviceReadinessVerdict.READY_NATIVE
                headline = if (peakRamMb == 0) {
                    "Ready Natively (0 MB LLM Overhead · Pure Deterministic)"
                } else {
                    "Ready Natively on ${device.displayName} ($peakRamMb MB / ${device.usableAiRamMb} MB Budget)"
                }
                explanation = "All sensors, permissions, 4-bit KV locks, and thermal/battery budgets satisfied locally with ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}."
            }
        }

        return AutomationRequirementsManifest(
            graphId = graph.id,
            graphRevision = graph.revision,
            graphDigestSha256Hex = graph.digestSha256Hex,
            peakRamMb = peakRamMb,
            fallbackPeakRamMb = fallbackPeakRamMb,
            deviceUsableAiRamMb = device.usableAiRamMb,
            requiredModels = requiredModels,
            kvPrecisionLockSummary = kvSummary,
            allKvPrecisionsValid = allKvValid,
            permissions = permissionEntries,
            cooldownFloorSeconds = cooldownFloor,
            maxRunsPerDay = maxRuns,
            quietHoursLabel = quietHours,
            autoDownshiftPolicySummary = "Auto-downshift heavy models when unplugged < 15% battery or Thermal >= T2 Severe (0\u00A0B cloud fallback).",
            cloudEgressBytes = totalCloud,
            biometricEgressBytes = totalBio,
            seedEgressBytes = totalSeed,
            autonomyTier = graph.autonomyTier,
            reversibleUndoGuaranteed = allReversible,
            downshiftedNodeIds = downshiftedNodeIds,
            missingRequirements = missingRequirements,
            verdict = verdict,
            verdictHeadline = headline,
            verdictExplanation = explanation
        )
    }

    // MARK: - Interactive Dry-Run Packet Tracer (`simulateDryRun`)

    fun simulateDryRun(
        graph: AutomationDataflowGraph,
        config: DryRunSimulationConfig,
        globalKillSwitchActive: Boolean
    ): DryRunTraceReport {
        val validation = validateGraph(graph)
        val manifest = computeRequirements(graph, config)
        val nodeById = graph.nodes.associateBy { it.id }
        val orderedNodeIds = if (validation.topologicalOrder.size == graph.nodes.size) {
            validation.topologicalOrder
        } else {
            graph.nodes.map { it.id }
        }

        if (globalKillSwitchActive) {
            val nTraces = orderedNodeIds.mapNotNull { id ->
                val n = nodeById[id] ?: return@mapNotNull null
                DryRunNodeTrace(
                    nodeId = id,
                    status = DryRunStepStatus.BLOCKED_FAIL_CLOSED,
                    reason = "Global Kill-Switch ON — all crons & triggers unconditionally paused (ADG5).",
                    effectiveRamMb = 0,
                    effectiveTaint = n.emittedTaint
                )
            }
            val eTraces = graph.edges.map { e ->
                DryRunEdgeTrace(e.id, DryRunStepStatus.BLOCKED_FAIL_CLOSED, "HALTED (Kill-Switch)")
            }
            return DryRunTraceReport(
                overallStatus = DryRunStepStatus.BLOCKED_FAIL_CLOSED,
                readinessVerdict = manifest.verdict,
                nodeTraces = nTraces,
                edgeTraces = eTraces,
                ambientCloudEgressBytes = 0,
                biometricEgressBytes = 0,
                seedEgressBytes = 0,
                mutationsPerformed = 0,
                headline = "Global Kill-Switch Active — 0 Runs Dispatched",
                summary = "ADG5 enforced: every cronjob and trigger is halted unconditionally with 0 local mutations and ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}."
            )
        }

        if (graph.isPaused) {
            val nTraces = orderedNodeIds.mapNotNull { id ->
                val n = nodeById[id] ?: return@mapNotNull null
                DryRunNodeTrace(
                    nodeId = id,
                    status = DryRunStepStatus.BLOCKED_FAIL_CLOSED,
                    reason = "Automation paused by user — resume flow to dispatch.",
                    effectiveRamMb = 0,
                    effectiveTaint = n.emittedTaint
                )
            }
            val eTraces = graph.edges.map { e ->
                DryRunEdgeTrace(e.id, DryRunStepStatus.BLOCKED_FAIL_CLOSED, "PAUSED")
            }
            return DryRunTraceReport(
                overallStatus = DryRunStepStatus.BLOCKED_FAIL_CLOSED,
                readinessVerdict = manifest.verdict,
                nodeTraces = nTraces,
                edgeTraces = eTraces,
                ambientCloudEgressBytes = 0,
                biometricEgressBytes = 0,
                seedEgressBytes = 0,
                mutationsPerformed = 0,
                headline = "Flow Paused — Dry-Run Halted",
                summary = "This automation is paused locally. Resume to enable scheduled or sensor dispatch."
            )
        }

        if (!validation.isValid) {
            val firstViolation = validation.violations.firstOrNull()?.plainMessage ?: "Formal graph invariant failed."
            val nTraces = orderedNodeIds.mapNotNull { id ->
                val n = nodeById[id] ?: return@mapNotNull null
                DryRunNodeTrace(
                    nodeId = id,
                    status = DryRunStepStatus.BLOCKED_FAIL_CLOSED,
                    reason = firstViolation,
                    effectiveRamMb = 0,
                    effectiveTaint = n.emittedTaint
                )
            }
            val eTraces = graph.edges.map { e ->
                DryRunEdgeTrace(e.id, DryRunStepStatus.BLOCKED_FAIL_CLOSED, "BLOCKED (Graph Invalid)")
            }
            return DryRunTraceReport(
                overallStatus = DryRunStepStatus.BLOCKED_FAIL_CLOSED,
                readinessVerdict = DeviceReadinessVerdict.BLOCKED_MISSING_REQUIREMENT,
                nodeTraces = nTraces,
                edgeTraces = eTraces,
                ambientCloudEgressBytes = 0,
                biometricEgressBytes = 0,
                seedEgressBytes = 0,
                mutationsPerformed = 0,
                headline = "Fail-Closed: Formal Graph Check Blocked",
                summary = firstViolation
            )
        }

        val device = config.devicePreset
        val isBatteryConstrained = !config.effectivePluggedIn &&
            config.effectiveBatteryPct < AutomationDataflowTokens.LOW_BATTERY_UNPLUGGED_THRESHOLD_PCT
        val isThermalConstrained = config.effectiveThermalState >= AutomationDataflowTokens.SEVERE_THERMAL_THRESHOLD
        val incomingByNode = graph.edges.groupBy { it.targetNodeId }
        val hasEnabledTaintFence = graph.nodes.any { it.enabled && it.variant == AutomationNodeVariant.TAINT_SANITIZER_FENCE }

        val statusByNode = mutableMapOf<String, DryRunStepStatus>()
        val reasonByNode = mutableMapOf<String, String>()
        val ramByNode = mutableMapOf<String, Int>()
        val taintByNode = mutableMapOf<String, DataFlowTaintClass>()
        var attackBlockedUpstream = false
        var mutationsCount = 0

        for (nodeId in orderedNodeIds) {
            val node = nodeById[nodeId] ?: continue
            val parents = incomingByNode[nodeId].orEmpty()
            val parentBlocked = parents.any { statusByNode[it.sourceNodeId] == DryRunStepStatus.BLOCKED_FAIL_CLOSED }
            val parentDownshifted = parents.any { statusByNode[it.sourceNodeId] == DryRunStepStatus.FALLBACK_DOWNSHIFT }

            if (!node.enabled) {
                statusByNode[nodeId] = DryRunStepStatus.FALLBACK_DOWNSHIFT
                reasonByNode[nodeId] = "Node bypassed (disabled by user)."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }

            if (parentBlocked) {
                statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                reasonByNode[nodeId] = if (attackBlockedUpstream) {
                    "Halted upstream by Taint Quarantine Fence — 0 local mutations."
                } else {
                    "Halted because an upstream node failed closed."
                }
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }

            if (node.requiredSensor == RequiredHardwareSensor.BAROMETER && !device.hasBarometer) {
                statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                reasonByNode[nodeId] = "Hardware Unavailable: Local Barometer Sensor missing on ${device.displayName}."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }
            if (node.requiredSensor == RequiredHardwareSensor.NFC && !device.hasNfc) {
                statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                reasonByNode[nodeId] = "Hardware Unavailable: NFC Reader missing on ${device.displayName}."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }
            val deniedPerm = node.requiredPermissions.firstOrNull { it in config.deniedPermissions }
            if (deniedPerm != null) {
                statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                reasonByNode[nodeId] = "Missing Permission: ${deniedPerm.plainLabel} requires 1-tap approval."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }

            when (node.nodeClass) {
                AutomationNodeClass.TRIGGER -> {
                    statusByNode[nodeId] = DryRunStepStatus.PASS
                    if (config.injectUntrustedPromptAttack) {
                        reasonByNode[nodeId] = "Simulated untrusted injection payload captured at trigger (cooldown ${node.cooldownSeconds}s >= 60s)."
                        taintByNode[nodeId] = DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR
                    } else {
                        reasonByNode[nodeId] = "Trigger fired within ${node.cooldownSeconds}s cooldown & ${node.maxRunsPerDay}/day cap."
                        taintByNode[nodeId] = node.emittedTaint
                    }
                    ramByNode[nodeId] = 0
                }

                AutomationNodeClass.GUARD -> when {
                    config.injectUntrustedPromptAttack && node.variant == AutomationNodeVariant.TAINT_SANITIZER_FENCE -> {
                        attackBlockedUpstream = true
                        statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                        reasonByNode[nodeId] = "ADG3 Quarantine: Prompt injection payload intercepted & dropped before ETL/Vault/Wallet."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR
                    }
                    config.injectUntrustedPromptAttack && !hasEnabledTaintFence -> {
                        attackBlockedUpstream = true
                        statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                        reasonByNode[nodeId] = "ADG3 Fail-Closed: Untrusted prompt injection blocked because no Taint Sanitizer Fence cleared payload."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR
                    }
                    node.variant == AutomationNodeVariant.RESOURCE_THERMAL_BATTERY_GATE -> {
                        if (manifest.downshiftedNodeIds.isNotEmpty() || isBatteryConstrained || isThermalConstrained || manifest.peakRamMb > device.usableAiRamMb) {
                            val reasons = listOfNotNull(
                                if (manifest.peakRamMb > device.usableAiRamMb) "RAM ${manifest.peakRamMb} MB > ${device.usableAiRamMb} MB" else null,
                                if (isBatteryConstrained) "Battery 12% Unplugged" else null,
                                if (isThermalConstrained) "Thermal T2 Severe" else null
                            )
                            statusByNode[nodeId] = DryRunStepStatus.FALLBACK_DOWNSHIFT
                            reasonByNode[nodeId] = "HWI1 Auto-Downshift active (${reasons.joinToString(", ")}) -> routing to lightweight local fallback."
                        } else {
                            statusByNode[nodeId] = DryRunStepStatus.PASS
                            reasonByNode[nodeId] = "HWI1 Cleared: ${device.usableAiRamMb} MB budget, Battery ${config.effectiveBatteryPct}%, Thermal T${config.effectiveThermalState}."
                        }
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = node.emittedTaint
                    }
                    node.variant == AutomationNodeVariant.HUMAN_BIOMETRIC_APPROVAL -> {
                        if (!config.biometricApproved) {
                            statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                            reasonByNode[nodeId] = "ADG5 Fail-Closed: Headless L3 forbidden — tap Face ID / StrongBox swpoh1 approval (${AutomationDataflowTokens.ZERO_BYTES_BIOMETRIC_NBSP})."
                            taintByNode[nodeId] = DataFlowTaintClass.SANITIZED_HUMAN_REVIEWED
                        } else {
                            statusByNode[nodeId] = DryRunStepStatus.PASS
                            reasonByNode[nodeId] = "Fresh swpoh1 + ML-DSA-65 biometric confirmation verified (${AutomationDataflowTokens.ZERO_BYTES_BIOMETRIC_NBSP})."
                            taintByNode[nodeId] = DataFlowTaintClass.TRUSTED_LOCAL_VAULT
                        }
                        ramByNode[nodeId] = 0
                    }
                    else -> {
                        statusByNode[nodeId] = DryRunStepStatus.PASS
                        reasonByNode[nodeId] = "${node.variant.plainLabel} verified locally (${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = node.emittedTaint
                    }
                }

                AutomationNodeClass.PROCESSOR -> when {
                    config.injectUntrustedPromptAttack && !hasEnabledTaintFence -> {
                        attackBlockedUpstream = true
                        statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                        reasonByNode[nodeId] = "ADG3 Fail-Closed: Processor refused unsanitized prompt injection payload."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = DataFlowTaintClass.UNTRUSTED_SENSOR_OR_OCR
                    }
                    node.peakRamMb > 0 && (node.peakRamMb > device.usableAiRamMb || isBatteryConstrained || isThermalConstrained) -> {
                        if (node.hasDeterministicFallback && node.fallbackRamMb <= device.usableAiRamMb) {
                            statusByNode[nodeId] = DryRunStepStatus.FALLBACK_DOWNSHIFT
                            reasonByNode[nodeId] = node.fallbackDescription ?: "Auto-downshifted to ${node.fallbackRamMb} MB deterministic fallback."
                            ramByNode[nodeId] = node.fallbackRamMb
                            taintByNode[nodeId] = node.emittedTaint
                        } else {
                            statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                            reasonByNode[nodeId] = "Requires Paired LAN: ${node.peakRamMb} MB exceeds ${device.usableAiRamMb} MB local ceiling with fallback disabled."
                            ramByNode[nodeId] = 0
                            taintByNode[nodeId] = node.emittedTaint
                        }
                    }
                    else -> {
                        statusByNode[nodeId] = DryRunStepStatus.PASS
                        val kvTag = if (node.peakRamMb > 0) " · ${node.kvPrecision.displayLabel}" else ""
                        reasonByNode[nodeId] = "Executed locally in ${node.peakRamMb} MB$kvTag."
                        ramByNode[nodeId] = node.peakRamMb
                        taintByNode[nodeId] = node.emittedTaint
                    }
                }

                AutomationNodeClass.SINK -> {
                    if (node.requiresBiometricSign && !config.biometricApproved) {
                        statusByNode[nodeId] = DryRunStepStatus.BLOCKED_FAIL_CLOSED
                        reasonByNode[nodeId] = "ADG5 Fail-Closed: Biometric L3 approval missing."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = node.emittedTaint
                    } else {
                        mutationsCount += 1
                        statusByNode[nodeId] = if (parentDownshifted) DryRunStepStatus.FALLBACK_DOWNSHIFT else DryRunStepStatus.PASS
                        reasonByNode[nodeId] = if (parentDownshifted) {
                            "Committed via safe fallback output (reversible Undo vN -> vN-1, ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})."
                        } else {
                            "Committed natively with reversible Undo vN -> vN-1 (${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})."
                        }
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = DataFlowTaintClass.TRUSTED_LOCAL_VAULT
                    }
                }
            }
        }

        val nodeTraces = orderedNodeIds.mapNotNull { id ->
            val st = statusByNode[id] ?: return@mapNotNull null
            val rs = reasonByNode[id] ?: return@mapNotNull null
            DryRunNodeTrace(
                nodeId = id,
                status = st,
                reason = rs,
                effectiveRamMb = ramByNode[id] ?: 0,
                effectiveTaint = taintByNode[id] ?: DataFlowTaintClass.TRUSTED_LOCAL_VAULT
            )
        }

        val edgeTraces = graph.edges.map { edge ->
            val srcStatus = statusByNode[edge.sourceNodeId] ?: DryRunStepStatus.BLOCKED_FAIL_CLOSED
            val dstStatus = statusByNode[edge.targetNodeId] ?: DryRunStepStatus.BLOCKED_FAIL_CLOSED
            val edgeStatus = when {
                srcStatus == DryRunStepStatus.BLOCKED_FAIL_CLOSED || dstStatus == DryRunStepStatus.BLOCKED_FAIL_CLOSED ->
                    DryRunStepStatus.BLOCKED_FAIL_CLOSED
                srcStatus == DryRunStepStatus.FALLBACK_DOWNSHIFT || dstStatus == DryRunStepStatus.FALLBACK_DOWNSHIFT ->
                    DryRunStepStatus.FALLBACK_DOWNSHIFT
                else -> DryRunStepStatus.PASS
            }
            val packetLabel = when (edgeStatus) {
                DryRunStepStatus.PASS -> "${edge.dataSchema} · PASS"
                DryRunStepStatus.FALLBACK_DOWNSHIFT -> "${edge.dataSchema} · DOWNSHIFT"
                DryRunStepStatus.BLOCKED_FAIL_CLOSED -> "${edge.dataSchema} · BLOCKED"
            }
            DryRunEdgeTrace(edge.id, edgeStatus, packetLabel)
        }

        val overall = when {
            nodeTraces.any { it.status == DryRunStepStatus.BLOCKED_FAIL_CLOSED } -> DryRunStepStatus.BLOCKED_FAIL_CLOSED
            nodeTraces.any { it.status == DryRunStepStatus.FALLBACK_DOWNSHIFT } -> DryRunStepStatus.FALLBACK_DOWNSHIFT
            else -> DryRunStepStatus.PASS
        }

        val (headline, summary) = when (overall) {
            DryRunStepStatus.PASS ->
                "Dry-Run PASS on ${device.displayName} (${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})" to
                    "All ${nodeTraces.size} nodes and ${edgeTraces.size} typed wires passed natively with $mutationsCount reversible local sink commit(s)."
            DryRunStepStatus.FALLBACK_DOWNSHIFT -> {
                val downCount = nodeTraces.count { it.status == DryRunStepStatus.FALLBACK_DOWNSHIFT }
                "Dry-Run FALLBACK DOWNSHIFT ($downCount node(s) downshifted)" to
                    "Heavy model nodes auto-downshifted safely for ${device.displayName} (${manifest.fallbackPeakRamMb} MB peak, ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})."
            }
            DryRunStepStatus.BLOCKED_FAIL_CLOSED -> {
                val firstBlocked = nodeTraces.firstOrNull { it.status == DryRunStepStatus.BLOCKED_FAIL_CLOSED }
                "Dry-Run BLOCKED FAIL-CLOSED (0 Mutations)" to
                    (firstBlocked?.reason ?: "Automation failed closed to protect device safety & vault integrity.")
            }
        }

        return DryRunTraceReport(
            overallStatus = overall,
            readinessVerdict = manifest.verdict,
            nodeTraces = nodeTraces,
            edgeTraces = edgeTraces,
            ambientCloudEgressBytes = 0,
            biometricEgressBytes = 0,
            seedEgressBytes = 0,
            mutationsPerformed = mutationsCount,
            headline = headline,
            summary = summary
        )
    }

    // MARK: - Bijective `HEARTBEAT.md` Live Compiler (`ADG4`)

    fun renderBijectiveHeartbeatMarkdown(
        graph: AutomationDataflowGraph,
        manifest: AutomationRequirementsManifest,
        globalKillSwitchActive: Boolean
    ): String {
        val validation = validateGraph(graph)
        val orderedIds = if (validation.topologicalOrder.size == graph.nodes.size) {
            validation.topologicalOrder
        } else {
            graph.nodes.map { it.id }
        }
        val nodeById = graph.nodes.associateBy { it.id }

        val lines = mutableListOf(
            "# HEARTBEAT.md — Bijective SADG v1 Contract",
            "graph_id: ${graph.id}",
            "revision: v${graph.revision} · sha256: ${graph.shortDigestPrefix}",
            "autonomy: ${graph.autonomyTier.displayLabel}",
            "global_kill_switch: ${if (globalKillSwitchActive) "ON (ALL PAUSED)" else "OFF"}",
            "flow_state: ${if (graph.isPaused) "PAUSED" else "ACTIVE"}",
            "privacy_lock: ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP} · ${AutomationDataflowTokens.ZERO_BYTES_BIOMETRIC_NBSP} · ${AutomationDataflowTokens.ZERO_BYTES_SEED_NBSP}",
            "",
            "## Schedule & Requirements",
            "- Verdict: ${manifest.verdict.wireName}",
            "- Peak RAM: ${manifest.peakRamMb} MB (Fallback: ${manifest.fallbackPeakRamMb} MB)",
            "- KV Policy: ${manifest.kvPrecisionLockSummary}",
            "- Cooldown Floor: ${manifest.cooldownFloorSeconds}s · Max Runs/Day: ${manifest.maxRunsPerDay} · Quiet: ${manifest.quietHoursLabel}",
            "- Permissions: ${manifest.permissions.joinToString(", ") { "${it.plainLabel} [${it.status.displayLabel}]" }}",
            "",
            "## Ordered Pipeline Hops (Depth ${validation.maxDepth} / ${AutomationDataflowTokens.MAX_GRAPH_DEPTH})"
        )

        orderedIds.forEachIndexed { index, id ->
            val node = nodeById[id]
            if (node != null) {
                val stateTag = if (node.enabled) "ON" else "BYPASSED"
                lines.add("${index + 1}. [${node.nodeClass.displayTitle.uppercase(Locale.US)}/$stateTag] ${node.title} (${node.peakRamMb} MB)")
            }
        }

        lines.add("")
        lines.add("## Typed Wires")
        for (edge in graph.edges) {
            lines.add("- ${edge.sourceNodeId} -> ${edge.targetNodeId} : ${edge.dataSchema} [${edge.taintClass.wireName}]")
        }

        return lines.joinToString("\n")
    }
}

// MARK: - 4. Immutable Studio State with 1-Tap Cooldown/Toggle Editing, Clone & Undo (vN -> vN-1)

@Immutable
data class AutomationDataflowStudioState(
    val graphs: List<AutomationDataflowGraph>,
    val selectedGraphId: String,
    val selectedNodeId: String,
    val globalKillSwitchActive: Boolean = false,
    val simulationConfig: DryRunSimulationConfig = DryRunSimulationConfig(),
    val undoStackByGraphId: Map<String, List<AutomationDataflowGraph>> = emptyMap(),
    val showHeartbeatMarkdown: Boolean = false,
    val isCompactDrawerExpanded: Boolean = true,
    val isChromeCollapsed: Boolean = false,
    val isPreviewSandbox: Boolean = false,
    val osJobSchedulerBound: Boolean = false,
    val osEnqueuedWorkCount: Int = 0,
    val encryptedVaultPersisted: Boolean = false,
    val statusBanner: String = "SADG v1 · OS JobScheduler Unscheduled · Vault Unpersisted · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}"
) {
    val runtimePersistenceBadgeLabel: String
        get() = when {
            isPreviewSandbox -> "PREVIEW SANDBOX · UNPERSISTED DEMO"
            osJobSchedulerBound && encryptedVaultPersisted ->
                "JOBSCHEDULER ACTIVE ($osEnqueuedWorkCount) · VAULT PERSISTED"
            osJobSchedulerBound ->
                "JOBSCHEDULER ACTIVE ($osEnqueuedWorkCount) · VAULT UNPERSISTED"
            encryptedVaultPersisted ->
                "JOBSCHEDULER UNSCHEDULED · VAULT PERSISTED"
            else ->
                "JOBSCHEDULER UNSCHEDULED · VAULT UNPERSISTED"
        }

    val runtimePersistenceBadgeLevel: HonestStatusLevel
        get() = when {
            isPreviewSandbox -> HonestStatusLevel.INFO
            osJobSchedulerBound && encryptedVaultPersisted -> HonestStatusLevel.VERIFIED
            osJobSchedulerBound || encryptedVaultPersisted -> HonestStatusLevel.PARTIAL
            else -> HonestStatusLevel.PARTIAL
        }

    companion object {
        fun productionLiveState(
            blueprint: AutomationBlueprintId = AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT,
            devicePreset: AutomationDevicePreset = AutomationDevicePreset.FLAGSHIP_8GB,
            osJobSchedulerBound: Boolean,
            osEnqueuedWorkCount: Int,
            encryptedVaultPersisted: Boolean
        ): AutomationDataflowStudioState {
            val builtins = AutomationDataflowEngine.builtInBlueprints()
            val selected = builtins.firstOrNull { it.blueprintId == blueprint } ?: builtins.first()
            val schedSummary = if (osJobSchedulerBound) {
                "OS JobScheduler bound ($osEnqueuedWorkCount periodic job(s))"
            } else {
                "OS JobScheduler unscheduled"
            }
            val vaultSummary = if (encryptedVaultPersisted) {
                "EncryptedVault persisted"
            } else {
                "EncryptedVault unpersisted"
            }
            return AutomationDataflowStudioState(
                graphs = builtins,
                selectedGraphId = selected.id,
                selectedNodeId = selected.nodes.firstOrNull()?.id.orEmpty(),
                globalKillSwitchActive = false,
                simulationConfig = DryRunSimulationConfig(devicePreset = devicePreset),
                isPreviewSandbox = false,
                osJobSchedulerBound = osJobSchedulerBound,
                osEnqueuedWorkCount = osEnqueuedWorkCount,
                encryptedVaultPersisted = encryptedVaultPersisted,
                statusBanner = "SADG v1 · $schedSummary · $vaultSummary · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}"
            )
        }

        fun sampleDeterministicState(
            blueprint: AutomationBlueprintId = AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT,
            devicePreset: AutomationDevicePreset = AutomationDevicePreset.FLAGSHIP_8GB,
            showHeartbeatMarkdown: Boolean = false,
            isCompactDrawerExpanded: Boolean = true,
            isPreviewSandbox: Boolean = true
        ): AutomationDataflowStudioState {
            val builtins = AutomationDataflowEngine.builtInBlueprints()
            val selected = builtins.firstOrNull { it.blueprintId == blueprint } ?: builtins.first()
            return AutomationDataflowStudioState(
                graphs = builtins,
                selectedGraphId = selected.id,
                selectedNodeId = selected.nodes.firstOrNull()?.id.orEmpty(),
                globalKillSwitchActive = false,
                simulationConfig = DryRunSimulationConfig(devicePreset = devicePreset),
                showHeartbeatMarkdown = showHeartbeatMarkdown,
                isCompactDrawerExpanded = isCompactDrawerExpanded,
                isPreviewSandbox = isPreviewSandbox,
                osJobSchedulerBound = false,
                osEnqueuedWorkCount = 0,
                encryptedVaultPersisted = false,
                statusBanner = if (isPreviewSandbox) {
                    "PREVIEW SANDBOX · Unpersisted Demo Blueprints · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}"
                } else {
                    "SADG v1 · OS JobScheduler Unscheduled · Vault Unpersisted · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}"
                }
            )
        }
    }

    val activeGraphIndex: Int
        get() = graphs.indexOfFirst { it.id == selectedGraphId }.takeIf { it >= 0 } ?: 0

    val activeGraph: AutomationDataflowGraph
        get() = graphs[activeGraphIndex]

    val activeNode: AutomationNode?
        get() = activeGraph.nodes.firstOrNull { it.id == selectedNodeId } ?: activeGraph.nodes.firstOrNull()

    val activeValidation: AutomationGraphValidationReport
        get() = AutomationDataflowEngine.validateGraph(activeGraph)

    val activeRequirements: AutomationRequirementsManifest
        get() = AutomationDataflowEngine.computeRequirements(activeGraph, simulationConfig)

    val activeDryRun: DryRunTraceReport
        get() = AutomationDataflowEngine.simulateDryRun(activeGraph, simulationConfig, globalKillSwitchActive)

    val activeHeartbeatMarkdown: String
        get() = AutomationDataflowEngine.renderBijectiveHeartbeatMarkdown(
            activeGraph,
            activeRequirements,
            globalKillSwitchActive
        )

    val canUndoActiveGraph: Boolean
        get() = undoStackByGraphId[activeGraph.id].orEmpty().isNotEmpty()

    val undoButtonLabel: String
        get() {
            val rev = activeGraph.revision
            return if (canUndoActiveGraph && rev > 1) "Undo v$rev -> v${rev - 1}" else "Undo (v$rev)"
        }

    override fun toString(): String =
        "AutomationDataflowStudioState(active=${activeGraph.id}, rev=v${activeGraph.revision}, killSwitch=$globalKillSwitchActive, device=${simulationConfig.devicePreset.wireName}, [REDACTED_VAULT_DATA])"

    fun selectGraph(id: String): AutomationDataflowStudioState {
        val target = graphs.firstOrNull { it.id == id } ?: return this
        return copy(
            selectedGraphId = target.id,
            selectedNodeId = target.nodes.firstOrNull()?.id.orEmpty(),
            statusBanner = "Loaded '${target.name}' (v${target.revision} · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})."
        )
    }

    fun selectBlueprint(blueprintId: AutomationBlueprintId): AutomationDataflowStudioState {
        val existing = graphs.firstOrNull { it.blueprintId == blueprintId } ?: return this
        return selectGraph(existing.id)
    }

    fun toggleGlobalKillSwitch(): AutomationDataflowStudioState {
        val next = !globalKillSwitchActive
        return copy(
            globalKillSwitchActive = next,
            statusBanner = if (next) {
                "Global Kill-Switch ARMED — all crons & triggers paused unconditionally (ADG5)."
            } else {
                "Global Kill-Switch released — active flows armed locally (${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})."
            }
        )
    }

    fun toggleActiveGraphPaused(): AutomationDataflowStudioState {
        val idx = activeGraphIndex
        val prev = graphs[idx]
        val nextGraph = AutomationDataflowEngine.recomputeDigest(
            prev.copy(isPaused = !prev.isPaused, revision = prev.revision + 1)
        )
        val updatedGraphs = graphs.toMutableList().also { it[idx] = nextGraph }
        val updatedUndo = undoStackByGraphId.toMutableMap().also { map ->
            map[prev.id] = map[prev.id].orEmpty() + prev
        }
        return copy(
            graphs = updatedGraphs,
            undoStackByGraphId = updatedUndo,
            statusBanner = if (nextGraph.isPaused) {
                "Paused '${nextGraph.name}' (v${prev.revision} -> v${nextGraph.revision})."
            } else {
                "Resumed '${nextGraph.name}' (v${prev.revision} -> v${nextGraph.revision})."
            }
        )
    }

    fun adjustTriggerCooldown(nodeId: String, deltaSeconds: Int): AutomationDataflowStudioState {
        val idx = activeGraphIndex
        val prev = graphs[idx]
        val nodeIdx = prev.nodes.indexOfFirst { it.id == nodeId && it.nodeClass == AutomationNodeClass.TRIGGER }
        if (nodeIdx < 0) return this
        val clamped = maxOf(AutomationDataflowTokens.MIN_COOLDOWN_SECONDS, prev.nodes[nodeIdx].cooldownSeconds + deltaSeconds)
        if (clamped == prev.nodes[nodeIdx].cooldownSeconds) {
            return copy(statusBanner = "ADG1 Floor: Trigger cooldown cannot drop below ${AutomationDataflowTokens.MIN_COOLDOWN_SECONDS}s.")
        }
        val updatedNodes = prev.nodes.toMutableList().also {
            it[nodeIdx] = it[nodeIdx].copy(cooldownSeconds = clamped)
        }
        val nextGraph = AutomationDataflowEngine.recomputeDigest(
            prev.copy(nodes = updatedNodes, revision = prev.revision + 1)
        )
        val updatedGraphs = graphs.toMutableList().also { it[idx] = nextGraph }
        val updatedUndo = undoStackByGraphId.toMutableMap().also { map ->
            map[prev.id] = map[prev.id].orEmpty() + prev
        }
        val persistenceNote = if (encryptedVaultPersisted) {
            "HEARTBEAT.md synced"
        } else {
            "Staged in memory (unsaved)"
        }
        return copy(
            graphs = updatedGraphs,
            undoStackByGraphId = updatedUndo,
            statusBanner = "Updated cooldown to ${clamped}s (v${prev.revision} -> v${nextGraph.revision} · $persistenceNote)."
        )
    }

    fun toggleNodeEnabled(nodeId: String): AutomationDataflowStudioState {
        val idx = activeGraphIndex
        val prev = graphs[idx]
        val nodeIdx = prev.nodes.indexOfFirst { it.id == nodeId }
        if (nodeIdx < 0) return this
        val updatedNode = prev.nodes[nodeIdx].copy(enabled = !prev.nodes[nodeIdx].enabled)
        val updatedNodes = prev.nodes.toMutableList().also { it[nodeIdx] = updatedNode }
        val nextGraph = AutomationDataflowEngine.recomputeDigest(
            prev.copy(nodes = updatedNodes, revision = prev.revision + 1)
        )
        val updatedGraphs = graphs.toMutableList().also { it[idx] = nextGraph }
        val updatedUndo = undoStackByGraphId.toMutableMap().also { map ->
            map[prev.id] = map[prev.id].orEmpty() + prev
        }
        val label = if (updatedNode.enabled) "Enabled" else "Disabled"
        return copy(
            graphs = updatedGraphs,
            undoStackByGraphId = updatedUndo,
            statusBanner = "$label '${updatedNode.title}' (v${prev.revision} -> v${nextGraph.revision})."
        )
    }

    fun toggleProcessorFallback(nodeId: String): AutomationDataflowStudioState {
        val idx = activeGraphIndex
        val prev = graphs[idx]
        val nodeIdx = prev.nodes.indexOfFirst { it.id == nodeId && it.peakRamMb > 0 }
        if (nodeIdx < 0) return this
        val updatedNode = prev.nodes[nodeIdx].copy(hasDeterministicFallback = !prev.nodes[nodeIdx].hasDeterministicFallback)
        val updatedNodes = prev.nodes.toMutableList().also { it[nodeIdx] = updatedNode }
        val nextGraph = AutomationDataflowEngine.recomputeDigest(
            prev.copy(nodes = updatedNodes, revision = prev.revision + 1)
        )
        val updatedGraphs = graphs.toMutableList().also { it[idx] = nextGraph }
        val updatedUndo = undoStackByGraphId.toMutableMap().also { map ->
            map[prev.id] = map[prev.id].orEmpty() + prev
        }
        val mode = if (updatedNode.hasDeterministicFallback) "enabled" else "disabled"
        return copy(
            graphs = updatedGraphs,
            undoStackByGraphId = updatedUndo,
            statusBanner = "Local fallback $mode for '${updatedNode.title}' (v${prev.revision} -> v${nextGraph.revision})."
        )
    }

    fun cloneActiveGraph(): AutomationDataflowStudioState {
        val source = activeGraph
        val cloneNumber = graphs.size + 1
        val cloneId = "${source.id}_clone_$cloneNumber"
        val cloned = AutomationDataflowGraph(
            id = cloneId,
            blueprintId = source.blueprintId,
            name = "Copy ${cloneNumber - 4}: ${source.blueprintId.shortTitle}",
            summary = source.summary,
            revision = 1,
            autonomyTier = source.autonomyTier,
            isPaused = false,
            isSensitiveWalletFlow = source.isSensitiveWalletFlow,
            nodes = source.nodes,
            edges = source.edges
        )
        return copy(
            graphs = graphs + cloned,
            selectedGraphId = cloned.id,
            selectedNodeId = cloned.nodes.firstOrNull()?.id.orEmpty(),
            statusBanner = "Cloned '${source.blueprintId.shortTitle}' -> '${cloned.name}' (v1 · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP})."
        )
    }

    fun undoLastEdit(): AutomationDataflowStudioState {
        val idx = activeGraphIndex
        val current = graphs[idx]
        val stack = undoStackByGraphId[current.id].orEmpty()
        if (stack.isEmpty()) return this
        val restored = stack.last()
        val updatedGraphs = graphs.toMutableList().also { it[idx] = restored }
        val updatedUndo = undoStackByGraphId.toMutableMap().also { map ->
            map[current.id] = stack.dropLast(1)
        }
        val nextSelectedNode = if (restored.nodes.any { it.id == selectedNodeId }) {
            selectedNodeId
        } else {
            restored.nodes.firstOrNull()?.id.orEmpty()
        }
        return copy(
            graphs = updatedGraphs,
            selectedNodeId = nextSelectedNode,
            undoStackByGraphId = updatedUndo,
            statusBanner = "Rolled back v${current.revision} -> v${restored.revision} (SHA-256 ${restored.shortDigestPrefix} restored)."
        )
    }
}

// MARK: - 5. Native Android Material 3 Compose Screen (48.dp Targets, BiDi, fontScale >= 1.5f, FlagSecureEffect)

@Composable
fun AutomationDataflowStudioScreen(
    initialState: AutomationDataflowStudioState = AutomationDataflowStudioState.sampleDeterministicState(),
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    var state by remember { mutableStateOf(initialState) }
    val isLargeFont = LocalDensity.current.fontScale >= 1.5f
    val activeGraph = state.activeGraph
    val manifest = state.activeRequirements
    val trace = state.activeDryRun

    // Lifecycle-scoped FLAG_SECURE whenever sensitive L3 wallet/treasury flow is open
    FlagSecureEffect(enabled = activeGraph.isSensitiveWalletFlow)

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(SelfwareColors.Canvas)
            .safeDrawingPadding()
            .testTag("automation_dataflow_studio_screen")
    ) {
        val isWideBento = maxWidth >= AutomationDataflowTokens.DUAL_PANE_THRESHOLD_DP.dp && !isLargeFont

        Column(modifier = Modifier.fillMaxSize()) {
            if (!state.isChromeCollapsed) {
                SadgHeaderSection(
                    state = state,
                    isLargeFont = isLargeFont,
                    onClose = onClose,
                    onToggleKillSwitch = { state = state.toggleGlobalKillSwitch() },
                    onSelectGraph = { id -> state = state.selectGraph(id) }
                )
                HorizontalDivider(color = SelfwareColors.Hairline)
            }

            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                if (activeGraph.isSensitiveWalletFlow) {
                    SadgSensitiveWalletBanner()
                }

                Text(
                    text = ltrToken(state.statusBanner),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextSecondary,
                    modifier = Modifier.fillMaxWidth()
                )

                if (isWideBento) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.Top
                    ) {
                        Column(
                            modifier = Modifier.weight(0.54f),
                            verticalArrangement = Arrangement.spacedBy(12.dp)
                        ) {
                            SadgGraphCanvasCard(
                                state = state,
                                trace = trace,
                                isLargeFont = isLargeFont,
                                onSelectNode = { id -> state = state.copy(selectedNodeId = id) },
                                onTogglePause = { state = state.toggleActiveGraphPaused() },
                                onClone = { state = state.cloneActiveGraph() },
                                onUndo = { state = state.undoLastEdit() },
                                onToggleHeartbeatMd = {
                                    val next = !state.showHeartbeatMarkdown
                                    state = state.copy(
                                        showHeartbeatMarkdown = next,
                                        isCompactDrawerExpanded = if (next) true else state.isCompactDrawerExpanded
                                    )
                                }
                            )
                        }
                        Column(
                            modifier = Modifier.weight(0.46f),
                            verticalArrangement = Arrangement.spacedBy(12.dp)
                        ) {
                            SadgRightInspectorColumn(
                                state = state,
                                manifest = manifest,
                                trace = trace,
                                isLargeFont = isLargeFont,
                                onStateChange = { state = it }
                            )
                        }
                    }
                } else {
                    SadgGraphCanvasCard(
                        state = state,
                        trace = trace,
                        isLargeFont = isLargeFont,
                        onSelectNode = { id -> state = state.copy(selectedNodeId = id) },
                        onTogglePause = { state = state.toggleActiveGraphPaused() },
                        onClone = { state = state.cloneActiveGraph() },
                        onUndo = { state = state.undoLastEdit() },
                        onToggleHeartbeatMd = {
                            val next = !state.showHeartbeatMarkdown
                            state = state.copy(
                                showHeartbeatMarkdown = next,
                                isCompactDrawerExpanded = if (next) true else state.isCompactDrawerExpanded
                            )
                        }
                    )
                    SadgRightInspectorColumn(
                        state = state,
                        manifest = manifest,
                        trace = trace,
                        isLargeFont = isLargeFont,
                        onStateChange = { state = it }
                    )
                }
            }

            SadgBottomCapsuleBar(
                state = state,
                trace = trace,
                isLargeFont = isLargeFont,
                onToggleChrome = { state = state.copy(isChromeCollapsed = !state.isChromeCollapsed) },
                onClose = onClose
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SadgHeaderSection(
    state: AutomationDataflowStudioState,
    isLargeFont: Boolean,
    onClose: (() -> Unit)?,
    onToggleKillSwitch: () -> Unit,
    onSelectGraph: (String) -> Unit
) {
    val activeGraph = state.activeGraph
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.Panel)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (isLargeFont) {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "Automation & Data-Flow Studio",
                        fontSize = 17.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.weight(1f).semantics { heading() }
                    )
                    if (onClose != null) {
                        IconButton(
                            onClick = onClose,
                            modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        ) {
                            Icon(Icons.Default.Close, contentDescription = "Close Studio", tint = SelfwareColors.TextSecondary)
                        }
                    }
                }
                Text(
                    text = ltrToken("SADG v1 · Typed DAG · 4-bit KV Locked · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
                HonestStatusBadge(AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP, HonestStatusLevel.VERIFIED)
                HonestStatusBadge(state.runtimePersistenceBadgeLabel, state.runtimePersistenceBadgeLevel)
            }
        } else {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "Automation & Data-Flow Studio",
                        fontSize = 17.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = ltrToken("SADG v1 · Typed DAG · 4-bit KV Locked · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                }
                HonestStatusBadge(state.runtimePersistenceBadgeLabel, state.runtimePersistenceBadgeLevel)
                HonestStatusBadge(AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP, HonestStatusLevel.VERIFIED)
                if (onClose != null) {
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    ) {
                        Icon(Icons.Default.Close, contentDescription = "Close Studio", tint = SelfwareColors.TextSecondary)
                    }
                }
            }
        }

        // Global Kill-Switch Button ("Pause All Cron & Triggers")
        Surface(
            color = if (state.globalKillSwitchActive) SadgCrimsonFill else SadgEmeraldFill,
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clip(RoundedCornerShape(12.dp))
                .clickable(onClick = onToggleKillSwitch)
                .testTag("sadg_global_kill_switch_btn")
                .semantics(mergeDescendants = true) {
                    role = Role.Button
                    selected = state.globalKillSwitchActive
                }
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = if (state.globalKillSwitchActive) Icons.Default.PanTool else Icons.Default.PauseCircle,
                    contentDescription = null,
                    tint = Color.White,
                    modifier = Modifier.size(18.dp)
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = if (state.globalKillSwitchActive) {
                            "Global Kill-Switch ON (All Paused)"
                        } else {
                            "Pause All Cron & Triggers"
                        },
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Bold,
                        color = Color.White
                    )
                    Text(
                        text = if (state.globalKillSwitchActive) {
                            "ADG5 active: 0 triggers or crons can dispatch. Tap to resume."
                        } else {
                            "ADG5 Master Switch: 1-tap unconditional local pause."
                        },
                        fontSize = 11.sp,
                        color = Color.White.copy(alpha = 0.92f)
                    )
                }
            }
        }

        // 4 Permanent Blueprints (+ clones) using RoundedCornerShape(12.dp) wrapping chips
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            state.graphs.forEach { item ->
                val isSelected = item.id == activeGraph.id
                Surface(
                    color = if (isSelected) SadgCobaltFill else SelfwareColors.PanelAlt,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(
                        width = if (isSelected) 1.5.dp else 1.dp,
                        color = if (isSelected) SadgCobaltFill else SelfwareColors.Hairline
                    ),
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .clickable { onSelectGraph(item.id) }
                        .testTag("sadg_blueprint_${item.id}")
                        .semantics(mergeDescendants = true) {
                            role = Role.Button
                            selected = isSelected
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Icon(
                            imageVector = item.blueprintId.icon,
                            contentDescription = null,
                            tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                            modifier = Modifier.size(16.dp)
                        )
                        Text(
                            text = if (item.id.contains("_clone_")) item.name else item.blueprintId.shortTitle,
                            fontSize = 12.sp,
                            fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                            color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SadgSensitiveWalletBanner() {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.StatusPartial.copy(alpha = 0.12f), RoundedCornerShape(12.dp))
            .border(1.dp, SelfwareColors.StatusPartial.copy(alpha = 0.45f), RoundedCornerShape(12.dp))
            .padding(10.dp)
            .testTag("sadg_sensitive_l3_banner"),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Icon(
            imageVector = Icons.Default.Fingerprint,
            contentDescription = null,
            tint = HonestStatusLevel.PARTIAL.textColor(),
            modifier = Modifier.size(18.dp)
        )
        Text(
            text = ltrToken(
                "Sensitive L3 Biometric Wallet Flow (FLAG_SECURE Active): swpoh1 live confirmation required · ${AutomationDataflowTokens.ZERO_BYTES_BIOMETRIC_NBSP} · ${AutomationDataflowTokens.ZERO_BYTES_SEED_NBSP}."
            ),
            fontSize = 12.sp,
            fontWeight = FontWeight.SemiBold,
            color = SelfwareColors.TextPrimary
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SadgGraphCanvasCard(
    state: AutomationDataflowStudioState,
    trace: DryRunTraceReport,
    isLargeFont: Boolean,
    onSelectNode: (String) -> Unit,
    onTogglePause: () -> Unit,
    onClone: () -> Unit,
    onUndo: () -> Unit,
    onToggleHeartbeatMd: () -> Unit
) {
    val graph = state.activeGraph
    val validation = state.activeValidation
    val orderedIds = if (validation.topologicalOrder.size == graph.nodes.size) {
        validation.topologicalOrder
    } else {
        graph.nodes.map { it.id }
    }
    val nodeById = graph.nodes.associateBy { it.id }
    val outgoingEdgesBySource = graph.edges.groupBy { it.sourceNodeId }

    SadgSectionCard(borderColor = sadgStatusColor(trace.overallStatus)) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Text(
                text = ltrToken("DATA-FLOW CANVAS · v${graph.revision}"),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextMuted,
                modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
            )
            HonestStatusBadge(trace.overallStatus.displayBadge, trace.overallStatus.badgeLevel)
            HonestStatusBadge(graph.autonomyTier.displayLabel, graph.autonomyTier.badgeLevel)
            HonestStatusBadge(
                "Depth ${validation.maxDepth}/${AutomationDataflowTokens.MAX_GRAPH_DEPTH}",
                if (validation.maxDepth <= AutomationDataflowTokens.MAX_GRAPH_DEPTH) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
            )
        }

        Text(
            text = graph.name,
            fontSize = 15.sp,
            fontWeight = FontWeight.Bold,
            color = SelfwareColors.TextPrimary
        )

        Text(
            text = ltrToken(graph.summary),
            fontSize = 12.sp,
            color = SelfwareColors.TextSecondary
        )

        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            SadgActionChip(
                tag = "sadg_pause_flow_btn",
                title = if (graph.isPaused) "Resume Flow" else "Pause Flow",
                icon = if (graph.isPaused) Icons.Default.PlayCircle else Icons.Default.PauseCircle,
                fill = if (graph.isPaused) SadgEmeraldFill else SadgAmberFill,
                onClick = onTogglePause
            )
            SadgActionChip(
                tag = "sadg_clone_flow_btn",
                title = "Clone",
                icon = Icons.Default.ContentCopy,
                fill = SadgCobaltFill,
                onClick = onClone
            )
            SadgActionChip(
                tag = "sadg_undo_btn",
                title = ltrToken(state.undoButtonLabel),
                icon = Icons.AutoMirrored.Filled.Undo,
                fill = if (state.canUndoActiveGraph) SadgCobaltFill else SelfwareColors.PanelAlt,
                enabledFillStyle = state.canUndoActiveGraph,
                onClick = onUndo
            )
            SadgActionChip(
                tag = "sadg_heartbeat_md_btn",
                title = if (state.showHeartbeatMarkdown) "Hide HEARTBEAT.md" else "HEARTBEAT.md",
                icon = Icons.Default.Description,
                fill = if (state.showHeartbeatMarkdown) SadgEmeraldFill else SelfwareColors.PanelAlt,
                enabledFillStyle = state.showHeartbeatMarkdown,
                onClick = onToggleHeartbeatMd
            )
        }

        HorizontalDivider(color = SelfwareColors.Hairline)

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            orderedIds.forEachIndexed { idx, nodeId ->
                val node = nodeById[nodeId] ?: return@forEachIndexed
                val nodeTrace = trace.traceForNode(nodeId)
                val isSelected = state.selectedNodeId == nodeId
                SadgNodeRow(
                    node = node,
                    index = idx + 1,
                    nodeTrace = nodeTrace,
                    isSelected = isSelected,
                    isLargeFont = isLargeFont,
                    onClick = { onSelectNode(nodeId) }
                )

                val outgoing = outgoingEdgesBySource[nodeId].orEmpty()
                if (outgoing.isNotEmpty()) {
                    Column(
                        modifier = Modifier.padding(start = 14.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        outgoing.forEach { edge ->
                            SadgWireBadge(edge = edge, edgeTrace = trace.traceForEdge(edge.id))
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SadgNodeRow(
    node: AutomationNode,
    index: Int,
    nodeTrace: DryRunNodeTrace?,
    isSelected: Boolean,
    isLargeFont: Boolean,
    onClick: () -> Unit
) {
    val status = nodeTrace?.status ?: DryRunStepStatus.PASS
    val accent = sadgStatusColor(status)

    Surface(
        color = if (isSelected) SelfwareColors.Accent.copy(alpha = 0.10f) else SelfwareColors.PanelAlt,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(
            width = if (isSelected) 2.dp else 1.dp,
            color = if (isSelected) SelfwareColors.Accent else accent.copy(alpha = 0.55f)
        ),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag("sadg_node_${node.id}")
            .semantics(mergeDescendants = true) {
                role = Role.Button
                selected = isSelected
            }
    ) {
        Column(
            modifier = Modifier.padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            if (isLargeFont) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Icon(node.nodeClass.icon, contentDescription = null, tint = accent, modifier = Modifier.size(18.dp))
                        Icon(status.icon, contentDescription = null, tint = accent, modifier = Modifier.size(18.dp))
                    }
                    Text(
                        text = "$index. ${node.title}",
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = ltrToken(node.subtitle),
                        fontSize = 12.sp,
                        color = SelfwareColors.TextSecondary
                    )
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(node.nodeClass.icon, contentDescription = null, tint = accent, modifier = Modifier.size(18.dp))
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            text = "$index. ${node.title}",
                            fontSize = 13.sp,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary
                        )
                        Text(
                            text = ltrToken(node.subtitle),
                            fontSize = 11.sp,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                    Icon(status.icon, contentDescription = null, tint = accent, modifier = Modifier.size(18.dp))
                }
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                HonestStatusBadge(node.nodeClass.displayTitle.uppercase(Locale.US), node.nodeClass.badgeLevel)
                HonestStatusBadge(status.displayBadge, status.badgeLevel)
                if (!node.enabled) {
                    HonestStatusBadge("DISABLED", HonestStatusLevel.BLOCKED)
                }
                if (node.peakRamMb > 0) {
                    val effRam = nodeTrace?.effectiveRamMb ?: node.peakRamMb
                    HonestStatusBadge(
                        "$effRam MB · ${node.kvPrecision.wireName}",
                        if (node.kvPrecision.isAllowed4BitLocked) HonestStatusLevel.INFO else HonestStatusLevel.BLOCKED
                    )
                }
                if (node.nodeClass == AutomationNodeClass.TRIGGER) {
                    HonestStatusBadge(
                        "Cooldown ${node.cooldownSeconds}s",
                        if (node.cooldownSeconds >= AutomationDataflowTokens.MIN_COOLDOWN_SECONDS) {
                            HonestStatusLevel.INFO
                        } else {
                            HonestStatusLevel.BLOCKED
                        }
                    )
                }
            }

            if (nodeTrace != null) {
                Text(
                    text = ltrToken(nodeTrace.reason),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = if (status == DryRunStepStatus.BLOCKED_FAIL_CLOSED) {
                        HonestStatusLevel.BLOCKED.textColor()
                    } else {
                        SelfwareColors.TextMuted
                    }
                )
            }
        }
    }
}

@Composable
private fun SadgWireBadge(edge: DataFlowEdge, edgeTrace: DryRunEdgeTrace?) {
    val status = edgeTrace?.status ?: DryRunStepStatus.PASS
    val wireColor = sadgStatusColor(status)
    val inkLevel = when {
        status == DryRunStepStatus.BLOCKED_FAIL_CLOSED -> HonestStatusLevel.BLOCKED
        status == DryRunStepStatus.FALLBACK_DOWNSHIFT -> HonestStatusLevel.PARTIAL
        else -> edge.taintClass.badgeLevel
    }
    Row(
        modifier = Modifier
            .background(wireColor.copy(alpha = 0.10f), RoundedCornerShape(8.dp))
            .border(1.dp, wireColor.copy(alpha = 0.40f), RoundedCornerShape(8.dp))
            .padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Icon(Icons.Default.ArrowDownward, contentDescription = null, tint = wireColor, modifier = Modifier.size(14.dp))
        Text(
            text = ltrToken("${edge.wireBadgeText} · ${AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP}"),
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            color = inkLevel.textColor()
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SadgRightInspectorColumn(
    state: AutomationDataflowStudioState,
    manifest: AutomationRequirementsManifest,
    trace: DryRunTraceReport,
    isLargeFont: Boolean,
    onStateChange: (AutomationDataflowStudioState) -> Unit
) {
    val graph = state.activeGraph
    val node = state.activeNode ?: graph.nodes.first()
    val nodeTrace = trace.traceForNode(node.id)

    // 1. Live Node Inspector
    SadgSectionCard(borderColor = SelfwareColors.Accent.copy(alpha = 0.55f)) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Text(
                text = "LIVE NODE INSPECTOR",
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextMuted,
                modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
            )
            HonestStatusBadge(node.nodeClass.displayTitle, node.nodeClass.badgeLevel)
            HonestStatusBadge(node.emittedTaint.shortTag, node.emittedTaint.badgeLevel)
        }

        Text(text = node.title, fontSize = 14.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
        Text(
            text = ltrToken("${node.variant.plainLabel} · RAM ${node.peakRamMb} MB · KV ${node.kvPrecision.displayLabel}"),
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            color = SelfwareColors.TextSecondary
        )
        if (nodeTrace != null) {
            Text(text = ltrToken("Trace: ${nodeTrace.reason}"), fontSize = 12.sp, color = SelfwareColors.TextPrimary)
        }

        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            SadgActionChip(
                tag = "sadg_inspect_toggle_node_btn",
                title = if (node.enabled) "Disable Node" else "Enable Node",
                icon = if (node.enabled) Icons.Default.PauseCircle else Icons.Default.PlayCircle,
                fill = if (node.enabled) SadgAmberFill else SadgEmeraldFill,
                onClick = { onStateChange(state.toggleNodeEnabled(node.id)) }
            )
            if (node.nodeClass == AutomationNodeClass.TRIGGER) {
                SadgActionChip(
                    tag = "sadg_cooldown_minus_btn",
                    title = "-60s Cooldown",
                    icon = Icons.Default.Remove,
                    fill = SadgCobaltFill,
                    onClick = { onStateChange(state.adjustTriggerCooldown(node.id, -60)) }
                )
                SadgActionChip(
                    tag = "sadg_cooldown_plus_btn",
                    title = "+60s Cooldown",
                    icon = Icons.Default.Add,
                    fill = SadgCobaltFill,
                    onClick = { onStateChange(state.adjustTriggerCooldown(node.id, 60)) }
                )
            }
            if (node.peakRamMb > 0) {
                SadgActionChip(
                    tag = "sadg_toggle_fallback_btn",
                    title = if (node.hasDeterministicFallback) "Fallback: ON" else "Fallback: OFF",
                    icon = Icons.Default.Memory,
                    fill = if (node.hasDeterministicFallback) SadgEmeraldFill else SadgCrimsonFill,
                    onClick = { onStateChange(state.toggleProcessorFallback(node.id)) }
                )
            }
        }
    }

    // 2. Collapsible Requirements & Dry-Run Drawer Toggle
    Surface(
        color = SelfwareColors.Panel,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable { onStateChange(state.copy(isCompactDrawerExpanded = !state.isCompactDrawerExpanded)) }
            .testTag("sadg_drawer_toggle_btn")
            .semantics(mergeDescendants = true) { role = Role.Button }
    ) {
        if (isLargeFont) {
            Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Icon(
                        imageVector = if (state.isCompactDrawerExpanded) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                        contentDescription = null,
                        tint = SelfwareColors.TextPrimary,
                        modifier = Modifier.size(18.dp)
                    )
                    Text(
                        text = "Requirements Rollup & Dry-Run Tracer",
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                }
                HonestStatusBadge(manifest.verdict.displayBadge, manifest.verdict.badgeLevel)
            }
        } else {
            Row(
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = if (state.isCompactDrawerExpanded) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                    contentDescription = null,
                    tint = SelfwareColors.TextPrimary,
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = "Requirements Rollup & Dry-Run Tracer",
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier.weight(1f)
                )
                Text(
                    text = ltrToken(manifest.verdict.displayBadge),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = manifest.verdict.badgeLevel.textColor()
                )
            }
        }
    }

    if (state.isCompactDrawerExpanded) {
        // 3. Deterministic Requirements Rollup (`REQUIREMENTS.json`)
        SadgSectionCard(borderColor = manifest.verdict.badgeLevel.color().copy(alpha = 0.70f)) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "REQUIREMENTS.JSON · ADG2",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                )
                HonestStatusBadge(manifest.verdict.displayBadge, manifest.verdict.badgeLevel)
                HonestStatusBadge(
                    "Peak ${manifest.peakRamMb} MB",
                    if (manifest.peakRamMb <= manifest.deviceUsableAiRamMb) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
            }

            Text(text = manifest.verdictHeadline, fontSize = 13.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
            Text(text = ltrToken(manifest.verdictExplanation), fontSize = 12.sp, color = SelfwareColors.TextSecondary)

            Text(text = "Memory & 4-Bit KV Lock", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
            Text(
                text = ltrToken(manifest.kvPrecisionLockSummary),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = if (manifest.allKvPrecisionsValid) HonestStatusLevel.VERIFIED.textColor() else HonestStatusLevel.BLOCKED.textColor()
            )
            if (manifest.requiredModels.isEmpty()) {
                Text(
                    text = "0 MB AI Model Overhead — Pure Deterministic Rust ETL",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextSecondary
                )
            } else {
                manifest.requiredModels.forEach { model ->
                    Text(
                        text = ltrToken("• ${model.displayName} · ${model.ramMb} MB · ${model.kvPrecision.displayLabel} · ${model.presenceStatus}"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextSecondary
                    )
                }
            }

            Text(text = "Plain-Language Permissions", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                manifest.permissions.forEach { entry ->
                    HonestStatusBadge("${entry.plainLabel} · ${entry.status.displayLabel}", entry.status.badgeLevel)
                }
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                HonestStatusBadge(AutomationDataflowTokens.ZERO_BYTES_CLOUD_NBSP, HonestStatusLevel.VERIFIED)
                HonestStatusBadge(AutomationDataflowTokens.ZERO_BYTES_BIOMETRIC_NBSP, HonestStatusLevel.VERIFIED)
                HonestStatusBadge(AutomationDataflowTokens.ZERO_BYTES_SEED_NBSP, HonestStatusLevel.VERIFIED)
                HonestStatusBadge("Cooldown >= ${manifest.cooldownFloorSeconds}s", HonestStatusLevel.INFO)
                if (manifest.reversibleUndoGuaranteed) {
                    HonestStatusBadge("Reversible Undo", HonestStatusLevel.VERIFIED)
                }
            }

            Text(
                text = ltrToken(manifest.autoDownshiftPolicySummary),
                fontSize = 11.sp,
                color = SelfwareColors.TextMuted
            )
        }

        // 4. Interactive Dry-Run Packet Tracer (6 Device Presets + Stress Toggles)
        SadgSectionCard(borderColor = sadgStatusColor(trace.overallStatus)) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "DRY-RUN PACKET TRACER",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                )
                HonestStatusBadge(trace.overallStatus.displayBadge, trace.overallStatus.badgeLevel)
                HonestStatusBadge("Mutations: ${trace.mutationsPerformed}", if (trace.mutationsPerformed == 0) HonestStatusLevel.INFO else HonestStatusLevel.VERIFIED)
            }

            Text(text = trace.headline, fontSize = 13.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
            Text(text = ltrToken(trace.summary), fontSize = 12.sp, color = SelfwareColors.TextSecondary)

            Text(text = "Real-Device Tier Presets (6)", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                AutomationDevicePreset.entries.forEach { preset ->
                    val isSelected = state.simulationConfig.devicePreset == preset
                    SadgToggleChip(
                        tag = "sadg_device_${preset.wireName}",
                        title = preset.displayName,
                        icon = preset.icon,
                        isActive = isSelected,
                        activeFill = SadgCobaltFill,
                        onClick = {
                            onStateChange(
                                state.copy(
                                    simulationConfig = state.simulationConfig.copy(devicePreset = preset),
                                    statusBanner = "Dry-run target set to ${preset.displayName} (${preset.usableAiRamMb} MB usable AI budget)."
                                )
                            )
                        }
                    )
                }
            }

            Text(text = "Stress & Security Fault Injection", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                SadgToggleChip(
                    tag = "sadg_toggle_battery_12",
                    title = "Battery 12% Unplugged",
                    icon = Icons.Default.BatteryAlert,
                    isActive = state.simulationConfig.lowBattery12PctUnplugged,
                    activeFill = SadgAmberFill,
                    onClick = {
                        onStateChange(
                            state.copy(
                                simulationConfig = state.simulationConfig.copy(
                                    lowBattery12PctUnplugged = !state.simulationConfig.lowBattery12PctUnplugged
                                )
                            )
                        )
                    }
                )
                SadgToggleChip(
                    tag = "sadg_toggle_thermal_t2",
                    title = "Thermal T2 Severe",
                    icon = Icons.Default.LocalFireDepartment,
                    isActive = state.simulationConfig.thermalT2Severe,
                    activeFill = SadgAmberFill,
                    onClick = {
                        onStateChange(
                            state.copy(
                                simulationConfig = state.simulationConfig.copy(
                                    thermalT2Severe = !state.simulationConfig.thermalT2Severe
                                )
                            )
                        )
                    }
                )
                SadgToggleChip(
                    tag = "sadg_toggle_prompt_attack",
                    title = "Inject Untrusted Prompt Attack",
                    icon = Icons.Default.Warning,
                    isActive = state.simulationConfig.injectUntrustedPromptAttack,
                    activeFill = SadgCrimsonFill,
                    onClick = {
                        onStateChange(
                            state.copy(
                                simulationConfig = state.simulationConfig.copy(
                                    injectUntrustedPromptAttack = !state.simulationConfig.injectUntrustedPromptAttack
                                )
                            )
                        )
                    }
                )
                if (graph.isSensitiveWalletFlow || graph.autonomyTier == AutomationAutonomyTier.L3_BIOMETRIC_GATED_SIGN) {
                    SadgToggleChip(
                        tag = "sadg_toggle_biometric_swpoh1",
                        title = if (state.simulationConfig.biometricApproved) {
                            "swpoh1 Biometric: Confirmed"
                        } else {
                            "Tap swpoh1 Biometric Confirm"
                        },
                        icon = Icons.Default.Fingerprint,
                        isActive = state.simulationConfig.biometricApproved,
                        activeFill = SadgEmeraldFill,
                        onClick = {
                            onStateChange(
                                state.copy(
                                    simulationConfig = state.simulationConfig.copy(
                                        biometricApproved = !state.simulationConfig.biometricApproved
                                    )
                                )
                            )
                        }
                    )
                }
            }
        }

        // 5. Bijective `HEARTBEAT.md` Live Viewer (`ADG4`)
        if (state.showHeartbeatMarkdown) {
            SadgSectionCard(borderColor = SelfwareColors.StatusVerified.copy(alpha = 0.55f)) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Text(
                        text = "BIJECTIVE HEARTBEAT.MD · ADG4",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(
                        if (state.encryptedVaultPersisted) {
                            "v${graph.revision} · ${graph.shortDigestPrefix} · SAVED"
                        } else {
                            "v${graph.revision} · Staged in memory (unsaved)"
                        },
                        if (state.encryptedVaultPersisted) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                    )
                }
                Text(
                    text = ltrToken(state.activeHeartbeatMarkdown),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                        .padding(10.dp)
                )
            }
        }
    }
}

@Composable
private fun SadgBottomCapsuleBar(
    state: AutomationDataflowStudioState,
    trace: DryRunTraceReport,
    isLargeFont: Boolean,
    onToggleChrome: () -> Unit,
    onClose: (() -> Unit)?
) {
    val dotColor = sadgStatusColor(trace.overallStatus)
    Surface(
        color = SelfwareColors.Panel,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(
            width = 1.2.dp,
            color = if (state.isChromeCollapsed) SelfwareColors.Accent else SelfwareColors.Hairline
        ),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 6.dp)
            .heightIn(min = 48.dp)
    ) {
        if (isLargeFont) {
            Column(
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Box(modifier = Modifier.size(8.dp).clip(CircleShape).background(dotColor))
                    Text(
                        text = ltrToken("${state.activeGraph.blueprintId.shortTitle} · ${AutomationDataflowTokens.ZERO_BYTES_NBSP}"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                }
                SadgActionChip(
                    tag = "sadg_chrome_toggle_btn",
                    title = if (state.isChromeCollapsed) "Show Header" else "Full Pixel",
                    icon = if (state.isChromeCollapsed) Icons.Default.Tune else Icons.Default.OpenInFull,
                    fill = SadgCobaltFill,
                    onClick = onToggleChrome
                )
            }
        } else {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Box(modifier = Modifier.size(8.dp).clip(CircleShape).background(dotColor))
                Text(
                    text = ltrToken("${state.activeGraph.blueprintId.shortTitle} · ${AutomationDataflowTokens.ZERO_BYTES_NBSP}"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier.weight(1f)
                )
                SadgActionChip(
                    tag = "sadg_chrome_toggle_btn",
                    title = if (state.isChromeCollapsed) "Show Header" else "Full Pixel",
                    icon = if (state.isChromeCollapsed) Icons.Default.Tune else Icons.Default.OpenInFull,
                    fill = SadgCobaltFill,
                    onClick = onToggleChrome
                )
                if (state.isChromeCollapsed && onClose != null) {
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    ) {
                        Icon(Icons.Default.Close, contentDescription = "Close Studio", tint = SelfwareColors.TextSecondary)
                    }
                }
            }
        }
    }
}

@Composable
private fun SadgSectionCard(
    borderColor: Color,
    content: @Composable () -> Unit
) {
    Surface(
        color = SelfwareColors.Panel,
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(1.2.dp, borderColor),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun SadgActionChip(
    tag: String,
    title: String,
    icon: ImageVector,
    fill: Color,
    enabledFillStyle: Boolean = true,
    onClick: () -> Unit
) {
    Surface(
        color = fill,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, if (enabledFillStyle) fill else SelfwareColors.Hairline),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag(tag)
            .semantics(mergeDescendants = true) { role = Role.Button }
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (enabledFillStyle) Color.White else SelfwareColors.TextSecondary,
                modifier = Modifier.size(16.dp)
            )
            Text(
                text = title,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = if (enabledFillStyle) Color.White else SelfwareColors.TextSecondary
            )
        }
    }
}

@Composable
private fun SadgToggleChip(
    tag: String,
    title: String,
    icon: ImageVector,
    isActive: Boolean,
    activeFill: Color,
    onClick: () -> Unit
) {
    Surface(
        color = if (isActive) activeFill else SelfwareColors.PanelAlt,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, if (isActive) activeFill else SelfwareColors.Hairline),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag(tag)
            .semantics(mergeDescendants = true) {
                role = Role.Button
                selected = isActive
            }
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (isActive) Color.White else SelfwareColors.TextPrimary,
                modifier = Modifier.size(16.dp)
            )
            Text(
                text = title,
                fontSize = 12.sp,
                fontWeight = if (isActive) FontWeight.Bold else FontWeight.SemiBold,
                color = if (isActive) Color.White else SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun sadgStatusColor(status: DryRunStepStatus): Color = when (status) {
    DryRunStepStatus.PASS -> SelfwareColors.StatusVerified
    DryRunStepStatus.FALLBACK_DOWNSHIFT -> SelfwareColors.StatusPartial
    DryRunStepStatus.BLOCKED_FAIL_CLOSED -> SelfwareColors.StatusBlocked
}
