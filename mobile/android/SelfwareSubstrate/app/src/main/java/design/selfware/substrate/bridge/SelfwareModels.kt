package design.selfware.substrate.bridge

import org.json.JSONArray
import org.json.JSONObject
import java.nio.charset.StandardCharsets
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Locale

/** Safe `#RRGGBB` hex parser falling back deterministically to Selfware Amber (`#E07A24`). */
object HexColor {
    const val AMBER_HEX: String = "#E07A24"
    const val AMBER_ARGB: Long = 0xFFE07A24L

    /** Parses `#RRGGBB` (or 6-digit `RRGGBB`) into an opaque 32-bit ARGB color value (`0xFFRRGGBB`). */
    fun parseArgb(raw: String?): Long {
        val cleaned = raw?.trim()?.removePrefix("#") ?: return AMBER_ARGB
        if (cleaned.length != 6) return AMBER_ARGB
        val rgb = cleaned.toLongOrNull(16) ?: return AMBER_ARGB
        return 0xFF000000L or (rgb and 0x00FFFFFFL)
    }

    /** Returns canonical `#RRGGBB` uppercase hex or `#E07A24` on invalid input. */
    fun normalize(raw: String?): String {
        val cleaned = raw?.trim()?.removePrefix("#") ?: return AMBER_HEX
        if (cleaned.length != 6 || cleaned.toLongOrNull(16) == null) return AMBER_HEX
        return "#${cleaned.uppercase()}"
    }
}

/** Honest inference path identifier reported by `sw_mobile_voice_command`. */
enum class InferenceMode(val wireValue: String, val displayLabel: String) {
    NEURAL_LIVE("neural_live", "Neural Live (FunctionGemma + LFM3)"),
    OFFLINE_DETERMINISTIC("offline_deterministic", "Offline Deterministic");

    companion object {
        fun fromWire(raw: String?): InferenceMode = when (raw?.trim()?.lowercase(Locale.US)) {
            "neural_live", "neurallive", "live" -> NEURAL_LIVE
            else -> OFFLINE_DETERMINISTIC
        }

        /**
         * Formats an honest status badge label reflecting both the verified inference mode and
         * the active compute backend (e.g. `NEURAL LIVE (CPU-SIMD)`, `NEURAL LIVE (VULKAN)`,
         * `NEURAL LIVE`, or `OFFLINE DETERMINISTIC`).
         */
        fun formatComputeBadge(mode: InferenceMode, backend: String? = null): String {
            if (mode != NEURAL_LIVE) return "OFFLINE DETERMINISTIC"
            val cleaned = backend?.trim().orEmpty()
            if (cleaned.isEmpty() || cleaned.equals("null", ignoreCase = true)) {
                return "NEURAL LIVE"
            }
            if (cleaned.contains("metal", ignoreCase = true)) {
                return "NEURAL LIVE (METAL)"
            }
            return "NEURAL LIVE (${cleaned.uppercase(Locale.US)})"
        }
    }
}

/** Matches `SelfwareMobileConfig.privacy_mode` in `selfware_mobile.h`. */
enum class PrivacyMode(val wireValue: Byte, val label: String) {
    SOVEREIGN_DEVICE_ONLY(0, "Sovereign Device Only (Air-Gap)"),
    ALLOW_PRIVATE_LAN_PAIRING(1, "Private LAN Pairing (Local mTLS)");

    companion object {
        fun fromWire(value: Int): PrivacyMode =
            entries.firstOrNull { it.wireValue.toInt() == value } ?: SOVEREIGN_DEVICE_ONLY
    }
}

/** Matches `SelfwareMobileConfig.kv_precision` in `selfware_mobile.h`. */
enum class KvPrecision(val wireValue: Byte, val label: String) {
    AUTO(0, "Auto (RotatedQ4_0 Preferred)"),
    ROTATED_Q4_0(1, "RotatedQ4_0 (4-bit FWHT)"),
    Q8_0(2, "Q8_0 (8-bit)"),
    F16(3, "F16 (16-bit)"),
    Q4_0(4, "4-BIT Q4_0"),
    GSQ_Q4_0(5, "4-BIT GSQ Q4_0"),
    ROTATED_Q4K2V(6, "RotatedQ4K2V (K4/V2 TurboQuant)");

    companion object {
        val RotatedQ4K2V: KvPrecision
            get() = ROTATED_Q4K2V

        fun fromWire(value: Int): KvPrecision =
            fromWireOrNull(value) ?: ROTATED_Q4_0

        fun fromWireOrNull(value: Int): KvPrecision? =
            entries.firstOrNull { it.wireValue.toInt() == value }

        fun fromJsonAnyOrNull(raw: Any?): KvPrecision? = when (raw) {
            null, JSONObject.NULL -> null
            is Boolean, is JSONObject, is JSONArray -> null
            is Int -> fromWireOrNull(raw)
            is Long -> if (raw in Int.MIN_VALUE.toLong()..Int.MAX_VALUE.toLong()) fromWireOrNull(raw.toInt()) else null
            is Double -> if (raw.isFinite() && raw % 1.0 == 0.0 && raw >= Int.MIN_VALUE.toDouble() && raw <= Int.MAX_VALUE.toDouble()) {
                fromWireOrNull(raw.toInt())
            } else {
                null
            }
            is Float -> if (raw.isFinite() && raw % 1.0f == 0.0f && raw >= Int.MIN_VALUE.toFloat() && raw <= Int.MAX_VALUE.toFloat()) {
                fromWireOrNull(raw.toInt())
            } else {
                null
            }
            is Number -> {
                val d = raw.toDouble()
                if (d.isFinite() && d % 1.0 == 0.0 && d >= Int.MIN_VALUE.toDouble() && d <= Int.MAX_VALUE.toDouble()) {
                    fromWireOrNull(d.toInt())
                } else {
                    null
                }
            }
            is String -> when (raw.trim().lowercase(Locale.US)) {
                "auto" -> AUTO
                "rotatedq4_0", "rotated_q4_0" -> ROTATED_Q4_0
                "rotated_q4k2v", "rotatedq4k2v" -> ROTATED_Q4K2V
                "q4_0" -> Q4_0
                "gsq_q4_0", "gsqq4_0" -> GSQ_Q4_0
                "q8_0", "q8" -> Q8_0
                "f16", "fp16" -> F16
                else -> null
            }
            else -> null
        }

        fun fromJsonAny(raw: Any?): KvPrecision? = fromJsonAnyOrNull(raw)
    }
}

/** Matches `SW_MOBILE_EVENT_*` in `sw_mobile_on_lifecycle_event(SwMobileHandle* handle, uint32_t event_code)`. */
enum class MobileLifecycleEvent(val wireValue: Byte) {
    FOREGROUND(0),
    BACKGROUND(1),
    MEMORY_WARNING(2),
    THERMAL_CHANGE(3)
}

/** Host thermal severity mapped from Android `PowerManager.getCurrentThermalStatus()`. */
enum class MobileThermalLevel(val wireValue: Byte, val label: String) {
    NOMINAL(0, "Nominal"),
    FAIR(1, "Fair"),
    SERIOUS(2, "Serious"),
    CRITICAL(3, "Critical"),
    UNMEASURED(-1, "Unmeasured")
}

/** All 27 native Jetpack Compose declarative widget primitives (15 original + 9 Phase 4 interactive + 3 M2.2 adaptive). */
enum class UiNodeKind(val wireName: String) {
    // Original 15
    VStack("VStack"),
    HStack("HStack"),
    Card("Card"),
    Text("Text"),
    Markdown("Markdown"),
    Metric("Metric"),
    LineChart("LineChart"),
    List("List"),
    Table("Table"),
    Form("Form"),
    TextInput("TextInput"),
    Toggle("Toggle"),
    Button("Button"),
    Timer("Timer"),
    VoicePromptButton("VoicePromptButton"),
    // Phase 4 Interactive 9
    TabGroup("TabGroup"),
    Slider("Slider"),
    ProgressBar("ProgressBar"),
    BarChart("BarChart"),
    Checklist("Checklist"),
    NumberInput("NumberInput"),
    SegmentedControl("SegmentedControl"),
    DatePicker("DatePicker"),
    SearchBar("SearchBar"),
    // M2.2 Adaptive 3
    SuggestionChips("SuggestionChips"),
    KanbanBoard("KanbanBoard"),
    FlashcardDeck("FlashcardDeck");

    companion object {
        fun fromWire(name: String): UiNodeKind =
            entries.firstOrNull { it.wireName.equals(name, ignoreCase = true) }
                ?: throw IllegalArgumentException("Unsupported UiNodeKind: $name")
    }
}

data class TabItem(
    val id: String,
    val title: String,
    val icon: String? = null,
    val content: UiNode
)

data class UiChartPoint(
    val id: String,
    val label: String,
    val value: Double
)

data class UiListItem(
    val id: String,
    val title: String,
    val subtitle: String? = null,
    val badge: String? = null
)

data class UiNode(
    val id: String,
    val kind: UiNodeKind,
    val title: String? = null,
    val text: String? = null,
    val value: String? = null,
    val valueKey: String? = null,
    val unit: String? = null,
    val delta: String? = null,
    val placeholder: String? = null,
    val stateKey: String? = null,
    val collection: String? = null,
    val action: String? = null,
    val prompt: String? = null,
    val durationSeconds: Int? = null,
    val spacing: Float? = null,
    val columns: List<String> = emptyList(),
    val columnKeys: List<String> = emptyList(),
    val rows: List<List<String>> = emptyList(),
    val items: List<UiListItem> = emptyList(),
    val points: List<UiChartPoint> = emptyList(),
    val children: List<UiNode> = emptyList(),
    // Phase 4 interactive widget properties
    val tabs: List<TabItem> = emptyList(),
    val activeTabId: String? = null,
    val minValue: Double? = null,
    val maxValue: Double? = null,
    val stepValue: Double? = null,
    val goal: Double? = null,
    val accentHex: String? = null,
    val xField: String? = null,
    val yField: String? = null,
    val maxBars: Int? = null,
    val labelField: String? = null,
    val checkedField: String? = null,
    val toggleActionId: String? = null,
    val addActionId: String? = null,
    val options: List<String> = emptyList(),
    val selected: String? = null,
    val includeTime: Boolean? = null,
    val filterFields: List<String> = emptyList(),
    // M2.2 SuggestionChips / KanbanBoard / FlashcardDeck properties
    val sourceKey: String? = null,
    val maxChips: Int? = null,
    val titleField: String? = null,
    val statusField: String? = null,
    val moveActionId: String? = null,
    val frontField: String? = null,
    val backField: String? = null,
    val stabilityField: String? = null,
    val difficultyField: String? = null,
    val dueField: String? = null,
    val reviewActionId: String? = null
) {
    fun distinctKinds(maxDepth: Int = 32): Set<UiNodeKind> {
        val acc = mutableSetOf(kind)
        if (maxDepth > 0) {
            children.forEach { acc.addAll(it.distinctKinds(maxDepth - 1)) }
            tabs.forEach { acc.addAll(it.content.distinctKinds(maxDepth - 1)) }
        }
        return acc
    }

    fun totalNodeCount(maxDepth: Int = 32): Int {
        if (maxDepth <= 0) return 1
        return 1 +
            children.sumOf { it.totalNodeCount(maxDepth - 1) } +
            tabs.sumOf { it.content.totalNodeCount(maxDepth - 1) }
    }
}

/** Live materialized state returned by `sw_mobile_dispatch_action`, `sw_mobile_voice_command`, and vault queries. */
data class RenderedAppState(
    val appId: String,
    val version: Int = 1,
    val accentHex: String? = null,
    val activeTabId: String? = null,
    val metrics: Map<String, String> = emptyMap(),
    val progress: Map<String, Double> = emptyMap(),
    val collections: Map<String, List<Map<String, Any?>>> = emptyMap(),
    val stateValues: Map<String, Any?> = emptyMap(),
    val recordCounts: Map<String, Int> = emptyMap()
) {
    val stringStateValues: Map<String, String>
        get() = stateValues.mapValues { (_, v) -> formatScalarValue(v) }
}

data class MicroAppBundle(
    val appId: String,
    val name: String,
    val version: Int,
    val summary: String,
    val ui: UiNode,
    val state: Map<String, String> = emptyMap(),
    val previousVersions: List<Int> = emptyList(),
    val updatedAt: String? = null,
    val accentHex: String? = null,
    val renderedState: RenderedAppState? = null
) {
    val canRollback: Boolean
        get() = previousVersions.isNotEmpty() || version > 1

    val effectiveAccentHex: String
        get() = HexColor.normalize(renderedState?.accentHex ?: accentHex)
}

data class VerifiedModelEntry(
    val id: String,
    val name: String,
    val filename: String,
    val role: String,
    val quantization: String,
    val sizeBytes: Long,
    val sha256: String,
    val sha256Verified: Boolean,
    val loaded: Boolean
)

enum class LedgerSecurityStatus(val wireValue: String, val displayBadge: String) {
    MEASURED("measured", "MEASURED"),
    UNKNOWN_BLOCKED("unknown_blocked", "UNKNOWN / BLOCKED")
}

data class PrivacyLedger(
    val privacyMode: PrivacyMode,
    val airGapLocked: Boolean,
    val cloudBytesSent: Long,
    val lanBytesSent: Long,
    val kvPrecision: KvPrecision? = null,
    val kvCacheBytes: Long? = null,
    val kvCompressionRatio: Double? = null,
    val vaultEncrypted: Boolean? = null,
    val activeModels: List<VerifiedModelEntry>,
    val lastAuditTimestamp: String? = null,
    val cloudBytesMeasured: Boolean = true,
    val lanBytesMeasured: Boolean = true,
    val egressBlocks: Long = 0L,
    val consentBlocks: Long = 0L,
    val securityStatus: LedgerSecurityStatus = LedgerSecurityStatus.MEASURED
) {
    val isFailClosedBlocked: Boolean
        get() = securityStatus == LedgerSecurityStatus.UNKNOWN_BLOCKED ||
            !cloudBytesMeasured ||
            !lanBytesMeasured

    val cloudBytesDisplay: String
        get() = if (!cloudBytesMeasured || isFailClosedBlocked || cloudBytesSent < 0L) {
            "UNKNOWN / BLOCKED"
        } else {
            "$cloudBytesSent B"
        }

    val lanBytesDisplay: String
        get() = if (!lanBytesMeasured || isFailClosedBlocked || lanBytesSent < 0L) {
            "UNKNOWN / BLOCKED"
        } else {
            "$lanBytesSent B"
        }
}

data class VoiceIntentResult(
    val intent: String,
    val targetAppId: String?,
    val spokenReply: String,
    val confidence: Double,
    val routedByModel: String
)

data class DeviceProbeReport(
    val totalRamBytes: Long,
    val availableRamBytes: Long,
    val deviceTier: String,
    val recommendedKvPrecision: KvPrecision? = null,
    val recommendedMaxContext: Int,
    val gpuBackend: String
)

/** Response from `sw_mobile_load_models`. */
data class LoadedModelsReport(
    val ok: Boolean,
    val modelsDir: String,
    val routerReady: Boolean,
    val builderReady: Boolean,
    val backend: String,
    val kvPrecision: KvPrecision? = null,
    val verifiedModels: List<VerifiedModelEntry> = emptyList(),
    val memoryMode: String = "offline",
    val error: String? = null,
    val routerVerified: Boolean? = null
) {
    private val hasExplicitUnverifiedRouterEntry: Boolean
        get() = verifiedModels.any { entry ->
            val key = "${entry.id} ${entry.filename} ${entry.role}".lowercase(Locale.US)
            val isRouterModel = key.contains("functiongemma") || key.contains("router")
            isRouterModel && entry.role != "unverified-local-model" && !entry.sha256Verified
        }

    val hasVerifiedRouter: Boolean
        get() = routerVerified == true || verifiedModels.any { entry ->
            val key = "${entry.id} ${entry.filename} ${entry.role}".lowercase(Locale.US)
            (key.contains("functiongemma") || key.contains("router")) && entry.sha256Verified
        }

    val hasVerifiedBuilder: Boolean
        get() = verifiedModels.any { entry ->
            val key = "${entry.id} ${entry.filename} ${entry.role}".lowercase(Locale.US)
            (key.contains("lfm") || key.contains("builder")) && entry.sha256Verified
        }

    val isNeuralLiveReady: Boolean
        get() {
            if (routerVerified == false || hasExplicitUnverifiedRouterEntry) return false
            return (routerReady && builderReady) ||
                (ok && builderReady &&
                    memoryMode.equals("single_resident_swap", ignoreCase = true) &&
                    verifiedModels.any { it.sha256Verified })
        }

    /**
     * Strict production Neural Live gate (`P1 #7`): requires BOTH a SHA-256 verified router
     * AND a SHA-256 verified builder before claiming `NEURAL LIVE`.
     */
    val isVerifiedNeuralLiveReady: Boolean
        get() = ok &&
            routerVerified != false &&
            !hasExplicitUnverifiedRouterEntry &&
            builderReady &&
            (routerReady || memoryMode.equals("single_resident_swap", ignoreCase = true)) &&
            hasVerifiedRouter &&
            hasVerifiedBuilder

    /** Alias for `memoryMode` reflecting Rust's `residency_policy` (`dual_resident`, `single_resident_swap`, etc.). */
    val residency: String
        get() = memoryMode

    fun computeBackendBadge(
        mode: InferenceMode = if (isNeuralLiveReady) InferenceMode.NEURAL_LIVE else InferenceMode.OFFLINE_DETERMINISTIC
    ): String = InferenceMode.formatComputeBadge(mode = mode, backend = backend)
}

/** Response from `sw_mobile_voice_command`. */
data class VoiceCommandResult(
    val ok: Boolean,
    val inferenceMode: InferenceMode,
    val toolName: String,
    val spokenReply: String,
    val activeAppId: String? = null,
    val bundle: MicroAppBundle? = null,
    val renderedState: RenderedAppState? = null,
    val privacyLedger: PrivacyLedger? = null,
    val timingsMs: Map<String, Double> = emptyMap(),
    val reusedPrefixTokens: Int = 0,
    val generatedTokens: Int = 0,
    val error: String? = null
)

/** Completion fence token preventing stale async/widget completions from clobbering newer app/version state (`P1 #7`). */
data class WidgetOperationFence(
    val opGeneration: Long,
    val appId: String,
    val expectedVersion: Int
) {
    fun acceptsCompletion(
        currentGeneration: Long,
        activeAppId: String?,
        currentVersion: Int?
    ): Boolean {
        if (opGeneration <= 0L || expectedVersion < 1) return false
        if (opGeneration != currentGeneration) return false
        if (activeAppId == null || activeAppId != appId) return false
        if (currentVersion == null || currentVersion != expectedVersion) return false
        return true
    }
}

/** Response from `sw_mobile_dispatch_action`. */
data class ActionDispatchResult(
    val ok: Boolean,
    val appId: String,
    val actionId: String,
    val renderedState: RenderedAppState,
    val spokenReply: String? = null,
    val exportPath: String? = null,
    val error: String? = null,
    val expectedVersion: Int? = null,
    val opGeneration: Long? = null
)

/** Prosody-planned spoken clause emitted by the encoder-only JEPA voice planner. */
data class JepaSpokenClause(
    val text: String,
    val pitchMultiplier: Double = 1.0,
    val rateMultiplier: Double = 1.0,
    val pauseAfterMs: Int = 0,
    val visemeHint: String = "rest"
)

/** Low-latency conversational voice acknowledgment plan returned by `sw_mobile_jepa_suggest_next_steps`. */
data class JepaNaturalVoicePlan(
    val fullText: String,
    val clauses: List<JepaSpokenClause> = emptyList(),
    val estimatedTotalMs: Int = 0,
    val planningLatencyUs: Long = 0L
)

/** Single next-step Micro-App chip predicted by `sw_mobile_jepa_suggest_next_steps`. */
data class JepaNextStepSuggestion(
    val id: String,
    val chipLabel: String,
    val voicePrompt: String,
    val rationale: String,
    val confidence: Double,
    val energyScore: Double
)

/** Complete honest telemetry and next-step output returned by `sw_mobile_jepa_suggest_next_steps`. */
data class JepaPredictionReport(
    val suggestions: List<JepaNextStepSuggestion> = emptyList(),
    val speculativeVoiceAck: JepaNaturalVoicePlan = JepaNaturalVoicePlan(fullText = ""),
    val encoderLatencyUs: Long = 0L,
    val generatedTokens: Int = 0,
    val modelFootprintBytes: Int = 0,
    val neuralFusionUsed: Boolean = false,
    val latentDim: Int = 128
)

/** Tactile haptic pattern emitted by Airlock or Seeker preflight blocks (`warning_double`). */
data class HapticTriggerSpec(
    val pattern: String,
    val intensity: Double = 0.9,
    val durationMs: Int = 120
)

/** Finding emitted by `sw_mobile_airlock_sanitize_outbound_share`. */
data class AirlockFinding(
    val code: String,
    val count: Int,
    val summary: String
)

/** Verdict and sanitized output returned by `sw_mobile_airlock_sanitize_outbound_share`. */
data class AirlockShareReport(
    val sanitizedText: String,
    val blocked: Boolean,
    val modified: Boolean,
    val secretsRedacted: Int = 0,
    val piiRedacted: Int = 0,
    val urlTrackersStripped: Int = 0,
    val exifTagsStripped: Int = 0,
    val gpsTagsRemaining: Int = 0,
    val findings: List<AirlockFinding> = emptyList(),
    val sanitizedAttachmentBase64: String? = null,
    val hapticTrigger: HapticTriggerSpec? = null
)

/** Finding emitted by `sw_mobile_seeker_tx_preflight`. */
data class PreflightFinding(
    val code: String,
    val severity: String,
    val summary: String,
    val instructionIndex: Int? = null,
    val programId: String? = null,
    val detail: String? = null
)

enum class PreflightSecurityVerdict(val wireValue: String, val displayBadge: String) {
    SAFE("safe", "SAFE"),
    WARN("warn", "WARNING"),
    BLOCK("block", "BLOCKED"),
    UNKNOWN_BLOCKED("unknown_blocked", "UNKNOWN / BLOCKED");

    companion object {
        fun fromStrictWire(raw: String?): PreflightSecurityVerdict? =
            when (raw?.trim()?.lowercase(Locale.US)) {
                "safe" -> SAFE
                "warn", "warning" -> WARN
                "block", "blocked" -> BLOCK
                else -> null
            }
    }
}

/** Offline Solana MWA 2.0 preflight report returned by `sw_mobile_seeker_tx_preflight`. */
data class SeekerTxPreflightReport(
    val riskLevel: String,
    val verdict: String,
    val requiresExplicitBlock: Boolean,
    val findings: List<PreflightFinding> = emptyList(),
    val explanation: String = "",
    val hapticTrigger: HapticTriggerSpec? = null,
    val decodedInstructionCount: Int = 0,
    val securityVerdict: PreflightSecurityVerdict =
        PreflightSecurityVerdict.fromStrictWire(verdict) ?: PreflightSecurityVerdict.UNKNOWN_BLOCKED
) {
    val isFailClosedBlocked: Boolean
        get() = requiresExplicitBlock ||
            securityVerdict == PreflightSecurityVerdict.BLOCK ||
            securityVerdict == PreflightSecurityVerdict.UNKNOWN_BLOCKED
}

/** Validated `selfware://mesh/pair?...` metadata returned by `sw_mobile_mesh_parse_pairing_uri`. */
data class MeshParsedPairingUri(
    val version: Int,
    val endpoint: String,
    val desktopPublicKeyHex: String,
    val fingerprint: String,
    val fingerprintVerified: Boolean,
    val privacyTier: String,
    val totpCode: String,
    val timestampMs: Long
)

/** Signed pairing handshake returned by `sw_mobile_pair_lan_node`. */
data class MeshPairHandshakeBundle(
    val endpoint: String,
    val pairUrl: String,
    val desktopPublicKeyHex: String,
    val desktopFingerprintHex: String,
    val deviceId: String,
    val devicePublicKeyHex: String,
    val deviceFingerprintHex: String,
    val totpCode: String,
    val timestampMs: Long,
    val requestBodyJson: String,
    val cloudBytesSent: Long = 0L
)

/** Signed remote tool approval decision returned by `sw_mobile_decide_remote_approval`. */
data class MeshApprovalDecisionBundle(
    val approvalId: String,
    val decision: String,
    val biometricModality: String,
    val deviceId: String,
    val devicePublicKeyHex: String,
    val timestampMs: Long,
    val requestBodyJson: String,
    val cloudBytesSent: Long = 0L,
    val biometricChallengeNonce: String = "",
    val biometricPubkeyHex: String = "",
    val biometricAssertionSigHex: String = ""
)

/** Hex & slug validation helpers matching `src/evolve/server/device_mesh.rs`. */
object MeshWireValidator {
    private val ED25519_SPKI_PREFIX = byteArrayOf(
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00
    )

    fun isValidHex(raw: String, expectedBytes: Int? = null): Boolean {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed.length % 2 != 0) return false
        if (expectedBytes != null && trimmed.length != expectedBytes * 2) return false
        return trimmed.all { ch ->
            ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F'
        }
    }

    fun decodeHexOrNull(raw: String, expectedBytes: Int? = null): ByteArray? {
        val trimmed = raw.trim()
        if (!isValidHex(trimmed, expectedBytes)) return null
        return ByteArray(trimmed.length / 2) { idx ->
            val hi = Character.digit(trimmed[idx * 2], 16)
            val lo = Character.digit(trimmed[idx * 2 + 1], 16)
            if (hi < 0 || lo < 0) return null
            ((hi shl 4) or lo).toByte()
        }
    }

    fun encodeHex(bytes: ByteArray): String =
        bytes.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xff) }

    fun sha256Hex(bytes: ByteArray): String =
        encodeHex(MessageDigest.getInstance("SHA-256").digest(bytes))

    fun isValidMeshSlug(raw: String, minLen: Int = 2, maxLen: Int = 64): Boolean {
        val trimmed = raw.trim()
        if (trimmed.length < minLen || trimmed.length > maxLen) return false
        if (trimmed.contains("..") || trimmed.contains(':')) return false
        val first = trimmed[0]
        if (!first.isLetterOrDigit() || first.code >= 128) return false
        return trimmed.all { ch ->
            (ch in '0'..'9') || (ch in 'a'..'z') || (ch in 'A'..'Z') || ch == '-' || ch == '_' || ch == '.'
        }
    }

    fun buildPairedAckTranscript(
        deviceId: String,
        devicePublicKeyHex: String,
        timestampMs: Long
    ): String =
        "selfware-mesh-paired-ack:v1:${deviceId.trim()}:${devicePublicKeyHex.trim().lowercase(Locale.US)}:$timestampMs"

    fun buildPollApprovalsTranscript(
        deviceId: String,
        timestampMs: Long
    ): String =
        "selfware-mesh-poll-approvals:v1:${deviceId.trim()}:$timestampMs"

    fun buildBiometricAssertionTranscript(
        deviceId: String,
        approvalId: String,
        biometricChallengeNonce: String,
        payloadSha256: String,
        decision: String,
        timestampMs: Long,
        biometricModality: String
    ): String {
        val dev = deviceId.trim()
        val appr = approvalId.trim()
        val nonce = biometricChallengeNonce.trim().lowercase(Locale.US)
        val sha = payloadSha256.trim().lowercase(Locale.US)
        val dec = decision.trim().lowercase(Locale.US)
        val mod = biometricModality.trim().lowercase(Locale.US)
        return "selfware-mesh-biometric-assertion:v1:$dev:$appr:$nonce:$sha:$dec:$timestampMs:$mod"
    }

    /**
     * Verifies a 64-byte RFC 8032 Ed25519 signature over `messageUtf8` using JCA `Ed25519` (JDK 15+ / Android API 33+).
     * Returns `null` only if the host JCA runtime lacks an `Ed25519` provider (in which case JNI Rust verification must confirm).
     */
    fun verifyEd25519SignatureOrNull(
        publicKey32: ByteArray,
        messageUtf8: ByteArray,
        signature64: ByteArray
    ): Boolean? {
        if (publicKey32.size != 32 || signature64.size != 64) return false
        return try {
            val spki = ByteArray(ED25519_SPKI_PREFIX.size + 32)
            System.arraycopy(ED25519_SPKI_PREFIX, 0, spki, 0, ED25519_SPKI_PREFIX.size)
            System.arraycopy(publicKey32, 0, spki, ED25519_SPKI_PREFIX.size, 32)
            val keyFactory = KeyFactory.getInstance("Ed25519")
            val pubKey = keyFactory.generatePublic(X509EncodedKeySpec(spki))
            val verifier = Signature.getInstance("Ed25519")
            verifier.initVerify(pubKey)
            verifier.update(messageUtf8)
            verifier.verify(signature64)
        } catch (_: java.security.NoSuchAlgorithmException) {
            null
        } catch (_: Exception) {
            false
        }
    }
}

/** Authenticated headers attached to `GET /api/mesh/approvals`. */
data class MeshSignedPollHeaders(
    val deviceId: String,
    val timestampMs: Long,
    val signatureHex: String
) {
    init {
        require(MeshWireValidator.isValidMeshSlug(deviceId, 2, 64)) {
            "Invalid mesh poll header device_id '$deviceId'"
        }
        require(timestampMs > 0L) {
            "Invalid mesh poll header timestamp_ms ($timestampMs)"
        }
        require(MeshWireValidator.isValidHex(signatureHex, 64)) {
            "Mesh poll header signature_hex must be 128 hex characters (64 bytes)"
        }
    }

    val httpHeaders: Map<String, String>
        get() = mapOf(
            HEADER_DEVICE to deviceId,
            HEADER_TIMESTAMP to timestampMs.toString(),
            HEADER_SIGNATURE to signatureHex.lowercase(Locale.US)
        )

    companion object {
        const val HEADER_DEVICE: String = "x-selfware-mesh-device"
        const val HEADER_TIMESTAMP: String = "x-selfware-mesh-ts"
        const val HEADER_SIGNATURE: String = "x-selfware-mesh-sig"
    }
}

/** Remote pending approval card returned in `GET /api/mesh/approvals` matching `PendingApprovalCard` in `device_mesh.rs`. */
data class MeshRemoteApprovalCard(
    val approvalId: String,
    val toolName: String,
    val riskLabel: String,
    val summary: String,
    val diffOrPreview: String,
    val payloadSha256: String,
    val biometricChallengeNonce: String,
    val createdAtMs: Long = 0L,
    val expiresAtMs: Long = 0L
) {
    val hasValidWireFields: Boolean
        get() = MeshWireValidator.isValidMeshSlug(approvalId, 4, 64) &&
            toolName.isNotBlank() &&
            MeshWireValidator.isValidHex(payloadSha256, 32) &&
            MeshWireValidator.isValidMeshSlug(biometricChallengeNonce, 8, 128)
}

/** Decoded `{ approvals: [...], count: Int, cloud_bytes_sent: 0 }` envelope from `GET /api/mesh/approvals`. */
data class MeshPollApprovalsEnvelope(
    val approvals: List<MeshRemoteApprovalCard>,
    val count: Int,
    val cloudBytesSent: Long = 0L
)

/** Verified desktop response from `POST /api/mesh/pair`. */
data class MeshPairServerAck(
    val status: String,
    val hubId: String,
    val deviceId: String,
    val deviceFingerprintHex: String,
    val desktopPublicKeyHex: String,
    val desktopFingerprintHex: String,
    val desktopSignatureHex: String,
    val upstreamPrivacyTier: String,
    val stateVersion: Long,
    val cloudBytesSent: Long,
    val biometricHardwareAttested: Boolean = false
)

/** Verified desktop response from `POST /api/mesh/approvals/{id}/decide`. */
data class MeshDecisionServerAck(
    val status: String,
    val approvalId: String,
    val decision: String,
    val permissionAnswer: String,
    val payloadSha256: String,
    val toctouVerified: Boolean,
    val biometricKeySignatureValid: Boolean,
    val hardwareAttestationVerified: Boolean,
    val biometricVerified: Boolean,
    val cloudBytesSent: Long
)

/** Measured socket outcome recorded via `sw_mobile_record_network_outcome`. */
data class NetworkSocketOutcome(
    val purpose: String,
    val url: String,
    val resolvedIp: String? = null,
    val method: String = "GET",
    val statusCode: Int? = null,
    val txBytes: Long = 0L,
    val rxBytes: Long = 0L,
    val blocked: Boolean = false,
    val blockReason: String? = null,
    val hardLocked: Boolean = false,
    val deviceId: String? = null,
    val devicePublicKeyHex: String? = null,
    val timestampMs: Long? = null,
    val desktopPublicKeyHex: String? = null,
    val desktopFingerprintHex: String? = null,
    val desktopSignatureHex: String? = null
) {
    fun toJsonString(): String = JSONObject().apply {
        put("purpose", purpose)
        put("endpoint", url)
        put("url", url)
        put("method", method)
        put("tx_bytes", txBytes.coerceAtLeast(0L))
        put("rx_bytes", rxBytes.coerceAtLeast(0L))
        put("lan_bytes_sent", txBytes.coerceAtLeast(0L))
        put("lan_bytes_received", rxBytes.coerceAtLeast(0L))
        put("blocked", blocked)
        put("egress_blocked", blocked)
        put("hard_locked", hardLocked)
        if (!resolvedIp.isNullOrBlank()) put("resolved_ip", resolvedIp)
        if (statusCode != null) put("status_code", statusCode)
        if (!blockReason.isNullOrBlank()) put("block_reason", blockReason)
        if (!deviceId.isNullOrBlank()) put("device_id", deviceId)
        if (!devicePublicKeyHex.isNullOrBlank()) put("device_public_key_hex", devicePublicKeyHex)
        if (timestampMs != null && timestampMs > 0L) put("timestamp_ms", timestampMs)
        if (!desktopPublicKeyHex.isNullOrBlank()) put("desktop_public_key_hex", desktopPublicKeyHex)
        if (!desktopFingerprintHex.isNullOrBlank()) put("desktop_fingerprint_hex", desktopFingerprintHex)
        if (!desktopSignatureHex.isNullOrBlank()) put("desktop_signature_hex", desktopSignatureHex)
    }.toString()
}

internal fun formatScalarValue(raw: Any?): String = when (raw) {
    null, JSONObject.NULL -> ""
    is Boolean -> if (raw) "true" else "false"
    is Double -> if (raw % 1.0 == 0.0 && kotlin.math.abs(raw) < 1e15) raw.toLong().toString() else raw.toString()
    is Float -> if (raw % 1.0f == 0.0f) raw.toLong().toString() else raw.toString()
    else -> raw.toString()
}

/**
 * Dependency-free JSON decoder supporting both snake_case (Rust `serde_json` default)
 * and camelCase keys for all C-ABI JSON payloads.
 */
object SelfwareJsonParser {

    fun parseMicroAppBundle(json: String): MicroAppBundle {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "Rust mobile core returned error"))
        }
        val bundleObj = root.optJSONObject("bundle") ?: root
        var parsed = parseMicroAppBundleObject(bundleObj)
        val snapArr = root.optJSONArray("snapshot_versions")
        if (snapArr != null && parsed.previousVersions.isEmpty()) {
            val versions = List(snapArr.length()) { i -> snapArr.optInt(i) }
            parsed = parsed.copy(previousVersions = versions)
        }
        val envelopeStateObj = root.optJSONObject("rendered_state") ?: root.optJSONObject("renderedState")
        if (envelopeStateObj != null && parsed.renderedState == null) {
            val state = parseRenderedAppStateObject(envelopeStateObj)
            parsed = parsed.copy(
                renderedState = state,
                accentHex = parsed.accentHex ?: state.accentHex
            )
        }
        return parsed
    }

    fun parseMicroAppList(json: String): List<MicroAppBundle> {
        val trimmed = json.trim()
        if (trimmed.startsWith("{")) {
            val root = JSONObject(trimmed)
            val arr = root.optJSONArray("apps") ?: return emptyList()
            return List(arr.length()) { idx ->
                val item = arr.getJSONObject(idx)
                if (item.has("ui_tree") || item.has("ui") || item.has("root")) {
                    parseMicroAppBundleObject(item)
                } else {
                    MicroAppBundle(
                        appId = item.firstString("id", "app_id") ?: "app-$idx",
                        name = item.firstString("title", "name") ?: "Micro-App",
                        version = item.optInt("version", 1),
                        summary = item.firstString("description", "summary") ?: "",
                        ui = UiNode(id = "placeholder-$idx", kind = UiNodeKind.VStack),
                        accentHex = item.firstString("accent_hex", "accentHex")
                    )
                }
            }
        }
        val arr = JSONArray(trimmed)
        return List(arr.length()) { idx -> parseMicroAppBundleObject(arr.getJSONObject(idx)) }
    }

    private fun parseMicroAppBundleObject(obj: JSONObject): MicroAppBundle {
        val appId = obj.firstString("app_id", "appId", "id")
            ?: throw IllegalArgumentException("MicroAppBundle missing app_id/id")
        val name = obj.firstString("name", "title") ?: appId
        val version = obj.optInt("version", 1)
        val summary = obj.firstString("summary", "description") ?: ""
        val uiObj = obj.optJSONObject("ui_tree")
            ?: obj.optJSONObject("ui")
            ?: obj.optJSONObject("ui_root")
            ?: obj.optJSONObject("root")
            ?: throw IllegalArgumentException("MicroAppBundle missing ui_tree/ui root node")

        val stateMap = mutableMapOf<String, String>()
        obj.optJSONObject("state")?.let { st ->
            val keys = st.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                stateMap[k] = formatScalarValue(st.opt(k))
            }
        }

        val prevVersions = mutableListOf<Int>()
        val prevArr = obj.optJSONArray("previous_versions")
            ?: obj.optJSONArray("previousVersions")
            ?: obj.optJSONArray("snapshot_versions")
        if (prevArr != null) {
            for (i in 0 until prevArr.length()) {
                prevVersions.add(prevArr.optInt(i))
            }
        }

        val renderedState = (obj.optJSONObject("rendered_state") ?: obj.optJSONObject("renderedState"))
            ?.let { parseRenderedAppStateObject(it) }

        return MicroAppBundle(
            appId = appId,
            name = name,
            version = version,
            summary = summary,
            ui = parseUiNode(uiObj),
            state = stateMap,
            previousVersions = prevVersions,
            updatedAt = obj.firstString("updated_at", "updatedAt"),
            accentHex = obj.firstString("accent_hex", "accentHex") ?: renderedState?.accentHex,
            renderedState = renderedState
        )
    }

    fun parseUiNode(obj: JSONObject): UiNode {
        val kindStr = obj.firstString("kind", "type")
            ?: throw IllegalArgumentException("UiNode missing kind/type")
        val kind = UiNodeKind.fromWire(kindStr)
        val title = obj.firstString("title", "label")
        val id = obj.firstString("id") ?: "${kind.wireName}-${title ?: obj.hashCode()}"

        val columns = mutableListOf<String>()
        val columnKeys = mutableListOf<String>()
        (obj.optJSONArray("columns") ?: obj.optJSONArray("headers"))?.let { arr ->
            for (i in 0 until arr.length()) {
                val entry = arr.opt(i)
                when (entry) {
                    is JSONObject -> {
                        val lbl = entry.firstString("label", "key") ?: ""
                        val key = entry.firstString("key", "label") ?: lbl
                        columns.add(lbl)
                        columnKeys.add(key)
                    }
                    else -> {
                        val s = arr.optString(i)
                        columns.add(s)
                        columnKeys.add(s)
                    }
                }
            }
        }

        val rows = mutableListOf<List<String>>()
        obj.optJSONArray("rows")?.let { arr ->
            for (i in 0 until arr.length()) {
                val rowArr = arr.optJSONArray(i) ?: continue
                rows.add(List(rowArr.length()) { c -> rowArr.optString(c) })
            }
        }

        val items = mutableListOf<UiListItem>()
        obj.optJSONArray("items")?.let { arr ->
            for (i in 0 until arr.length()) {
                val raw = arr.opt(i)
                when (raw) {
                    is JSONObject -> {
                        val itemTitle = raw.firstString("title", "label") ?: ""
                        items.add(
                            UiListItem(
                                id = raw.firstString("id") ?: "$id-item-$i",
                                title = itemTitle,
                                subtitle = raw.firstString("subtitle"),
                                badge = raw.firstString("badge")
                            )
                        )
                    }
                    is String -> items.add(UiListItem(id = "$id-item-$i", title = raw))
                }
            }
        }

        val points = mutableListOf<UiChartPoint>()
        (obj.optJSONArray("points") ?: obj.optJSONArray("series"))?.let { arr ->
            for (i in 0 until arr.length()) {
                val pt = arr.optJSONObject(i) ?: continue
                val ptLabel = pt.firstString("label", "x") ?: "$i"
                val ptVal = if (pt.has("value")) pt.optDouble("value", 0.0) else pt.optDouble("y", 0.0)
                points.add(
                    UiChartPoint(
                        id = pt.firstString("id") ?: "$ptLabel-$i",
                        label = ptLabel,
                        value = ptVal
                    )
                )
            }
        }

        val children = mutableListOf<UiNode>()
        obj.optJSONArray("children")?.let { arr ->
            for (i in 0 until arr.length()) {
                arr.optJSONObject(i)?.let { children.add(parseUiNode(it)) }
            }
        }
        if (children.isEmpty()) {
            obj.optJSONObject("item_template")?.let { children.add(parseUiNode(it)) }
        }

        val tabs = mutableListOf<TabItem>()
        obj.optJSONArray("tabs")?.let { arr ->
            for (i in 0 until arr.length()) {
                val t = arr.optJSONObject(i) ?: continue
                val contentObj = t.optJSONObject("content") ?: continue
                tabs.add(
                    TabItem(
                        id = t.firstString("id") ?: "tab-$i",
                        title = t.firstString("title", "label") ?: "Tab ${i + 1}",
                        icon = t.firstString("icon"),
                        content = parseUiNode(contentObj)
                    )
                )
            }
        }

        val options = mutableListOf<String>()
        obj.optJSONArray("options")?.let { arr ->
            for (i in 0 until arr.length()) {
                options.add(arr.optString(i))
            }
        }

        val filterFields = mutableListOf<String>()
        (obj.optJSONArray("filter_fields") ?: obj.optJSONArray("filterFields"))?.let { arr ->
            for (i in 0 until arr.length()) {
                filterFields.add(arr.optString(i))
            }
        }

        val valueKey = obj.firstString("value_key", "valueKey")
        val rawValue = when {
            obj.has("value") && !obj.isNull("value") -> formatScalarValue(obj.opt("value"))
            obj.has("default_value") && !obj.isNull("default_value") -> formatScalarValue(obj.opt("default_value"))
            valueKey != null -> valueKey
            else -> null
        }
        val duration = obj.firstNullableInt("duration_seconds", "durationSeconds")

        return UiNode(
            id = id,
            kind = kind,
            title = title,
            text = obj.firstString("text", "content", "markdown", "subtitle"),
            value = rawValue,
            valueKey = valueKey,
            unit = obj.firstString("unit"),
            delta = obj.firstString("delta", "trend_key"),
            placeholder = obj.firstString("placeholder"),
            stateKey = obj.firstString(
                "field",
                "field_key",
                "state_key",
                "stateKey",
                "collection",
                "collection_key",
                "target_collection",
                "series_key"
            ),
            collection = obj.firstString("collection", "collection_key", "target_collection", "series_key"),
            action = obj.firstString("action", "action_id", "submit_action_id", "on_complete_action_id"),
            prompt = obj.firstString("prompt", "prompt_hint"),
            durationSeconds = duration,
            spacing = if (obj.has("spacing")) obj.optDouble("spacing").toFloat() else null,
            columns = columns,
            columnKeys = columnKeys,
            rows = rows,
            items = items,
            points = points,
            children = children,
            tabs = tabs,
            activeTabId = obj.firstString("active_tab_id", "activeTabId"),
            minValue = obj.firstNullableDouble("min", "min_value", "minValue"),
            maxValue = obj.firstNullableDouble("max", "max_value", "maxValue"),
            stepValue = obj.firstNullableDouble("step", "step_value", "stepValue"),
            goal = obj.firstNullableDouble("goal"),
            accentHex = obj.firstString("accent_hex", "accentHex"),
            xField = obj.firstString("x_field", "xField"),
            yField = obj.firstString("y_field", "yField"),
            maxBars = obj.firstNullableInt("max_bars", "maxBars"),
            labelField = obj.firstString("label_field", "labelField"),
            checkedField = obj.firstString("checked_field", "checkedField"),
            toggleActionId = obj.firstString("toggle_action_id", "toggleActionId"),
            addActionId = obj.firstString("add_action_id", "addActionId"),
            options = options,
            selected = obj.firstString("selected"),
            includeTime = obj.firstNullableBool("include_time", "includeTime"),
            filterFields = filterFields,
            sourceKey = obj.firstString("source_key", "sourceKey", "key", "value_key", "valueKey"),
            maxChips = obj.firstNullableInt("max_chips", "maxChips"),
            titleField = obj.firstString("title_field", "titleField"),
            statusField = obj.firstString("status_field", "statusField"),
            moveActionId = obj.firstString("move_action_id", "moveActionId"),
            frontField = obj.firstString("front_field", "frontField"),
            backField = obj.firstString("back_field", "backField"),
            stabilityField = obj.firstString("stability_field", "stabilityField"),
            difficultyField = obj.firstString("difficulty_field", "difficultyField"),
            dueField = obj.firstString("due_field", "dueField"),
            reviewActionId = obj.firstString("review_action_id", "reviewActionId")
        )
    }

    fun parseRenderedAppState(json: String): RenderedAppState =
        parseRenderedAppStateObject(JSONObject(json))

    private fun parseRenderedAppStateObject(obj: JSONObject): RenderedAppState {
        val metrics = mutableMapOf<String, String>()
        obj.optJSONObject("metrics")?.let { m ->
            val keys = m.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                metrics[k] = formatScalarValue(m.opt(k))
            }
        }

        val progress = mutableMapOf<String, Double>()
        obj.optJSONObject("progress")?.let { p ->
            val keys = p.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                val v = p.optDouble(k, Double.NaN)
                if (!v.isNaN()) progress[k] = v
            }
        }

        val collections = mutableMapOf<String, List<Map<String, Any?>>>()
        obj.optJSONObject("collections")?.let { cols ->
            val keys = cols.keys()
            while (keys.hasNext()) {
                val colName = keys.next()
                val arr = cols.optJSONArray(colName) ?: continue
                val records = mutableListOf<Map<String, Any?>>()
                for (i in 0 until arr.length()) {
                    val recObj = arr.optJSONObject(i) ?: continue
                    records.add(recObj.toKotlinMap())
                }
                collections[colName] = records
            }
        }

        val stateValues = (obj.optJSONObject("state_values") ?: obj.optJSONObject("stateValues"))
            ?.toKotlinMap()
            ?: emptyMap()

        val recordCounts = mutableMapOf<String, Int>()
        (obj.optJSONObject("record_counts") ?: obj.optJSONObject("recordCounts"))?.let { rc ->
            val keys = rc.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                recordCounts[k] = rc.optInt(k, 0)
            }
        }

        return RenderedAppState(
            appId = obj.firstString("app_id", "appId") ?: "",
            version = obj.optInt("version", 1),
            accentHex = obj.firstString("accent_hex", "accentHex"),
            activeTabId = obj.firstString("active_tab_id", "activeTabId"),
            metrics = metrics,
            progress = progress,
            collections = collections,
            stateValues = stateValues,
            recordCounts = recordCounts
        )
    }

    fun parseLoadedModelsReport(json: String): LoadedModelsReport {
        val root = JSONObject(json)
        val src = root.optJSONObject("report") ?: root
        val models = mutableListOf<VerifiedModelEntry>()
        val rawModels = root.optJSONArray("verified_models")
            ?: root.optJSONArray("verifiedModels")
            ?: src.optJSONArray("verified_models")
            ?: src.optJSONArray("verifiedModels")
            ?: src.optJSONArray("verified_badges")
            ?: src.optJSONArray("verifiedBadges")
            ?: root.optJSONArray("verified_badges")
            ?: root.optJSONArray("verifiedBadges")
        rawModels?.let { arr ->
            for (i in 0 until arr.length()) {
                when (val raw = arr.opt(i)) {
                    is JSONObject -> models.add(parseVerifiedModelEntry(raw, i))
                    is String -> models.add(
                        VerifiedModelEntry(
                            id = raw,
                            name = raw,
                            filename = if (raw.endsWith(".gguf")) raw else "$raw.gguf",
                            role = "unverified-local-model",
                            quantization = "gguf",
                            sizeBytes = 0L,
                            sha256 = "",
                            sha256Verified = false,
                            loaded = false
                        )
                    )
                }
            }
        }

        val routerReady = src.firstBool(
            "router_loaded", "routerLoaded", "router_ready", "routerReady",
            defaultValue = if (src !== root) {
                root.firstBool("router_loaded", "routerLoaded", "router_ready", "routerReady", defaultValue = false)
            } else {
                false
            }
        )
        val builderReady =
            src.optBoolean("builder_loaded", false) ||
            src.optBoolean("builderLoaded", false) ||
            src.optBoolean("builder_available", false) ||
            src.optBoolean("builderAvailable", false) ||
            src.optBoolean("builder_ready", false) ||
            src.optBoolean("builderReady", false) ||
            (src !== root && (
                root.optBoolean("builder_loaded", false) ||
                root.optBoolean("builderLoaded", false) ||
                root.optBoolean("builder_available", false) ||
                root.optBoolean("builderAvailable", false) ||
                root.optBoolean("builder_ready", false) ||
                root.optBoolean("builderReady", false)
            ))

        val backend = src.firstNonBlankString(
            "builder_backend", "builderBackend",
            "router_backend", "routerBackend",
            "backend"
        ) ?: root.firstNonBlankString(
            "builder_backend", "builderBackend",
            "router_backend", "routerBackend",
            "backend"
        ) ?: "cpu"

        val residency = src.firstNonBlankString(
            "residency_policy", "residencyPolicy",
            "residency",
            "memory_mode", "memoryMode"
        ) ?: root.firstNonBlankString(
            "residency_policy", "residencyPolicy",
            "residency",
            "memory_mode", "memoryMode"
        ) ?: "offline"

        val rawKvPrecision = src.firstNonNullAny("kv_precision", "kvPrecision")
            ?: root.firstNonNullAny("kv_precision", "kvPrecision")

        val explicitRouterVerified = src.firstNullableBool(
            "router_verified", "routerVerified",
            "router_available", "routerAvailable"
        ) ?: root.firstNullableBool(
            "router_verified", "routerVerified",
            "router_available", "routerAvailable"
        )

        return LoadedModelsReport(
            ok = root.optBoolean("ok", src.optBoolean("ok", false)),
            modelsDir = src.firstNonBlankString("models_dir", "modelsDir")
                ?: root.firstNonBlankString("models_dir", "modelsDir")
                ?: "",
            routerReady = routerReady,
            builderReady = builderReady,
            backend = backend,
            kvPrecision = KvPrecision.fromJsonAnyOrNull(rawKvPrecision),
            verifiedModels = models,
            memoryMode = residency,
            error = root.firstNonBlankString("error") ?: src.firstNonBlankString("error"),
            routerVerified = explicitRouterVerified
        )
    }

    fun parseVoiceCommandResult(json: String): VoiceCommandResult {
        val obj = JSONObject(json)
        val renderedState = (obj.optJSONObject("rendered_state") ?: obj.optJSONObject("renderedState"))
            ?.let { parseRenderedAppStateObject(it) }
        val snapVersions = obj.optJSONArray("snapshot_versions")?.let { arr ->
            List(arr.length()) { i -> arr.optInt(i) }
        } ?: emptyList()
        val bundle = obj.optJSONObject("bundle")?.let { bObj ->
            val parsed = parseMicroAppBundleObject(bObj)
            parsed.copy(
                previousVersions = parsed.previousVersions.ifEmpty { snapVersions },
                renderedState = parsed.renderedState ?: renderedState,
                accentHex = parsed.accentHex ?: renderedState?.accentHex
            )
        }
        val ledger = (obj.optJSONObject("privacy_ledger") ?: obj.optJSONObject("privacyLedger") ?: obj.optJSONObject("ledger"))
            ?.let { parsePrivacyLedgerObject(obj, it) }

        val routerTelemetry = obj.optJSONObject("router_telemetry")
        val builderTelemetry = obj.optJSONObject("builder_telemetry")

        val timings = mutableMapOf<String, Double>()
        (obj.optJSONObject("timings_ms") ?: obj.optJSONObject("timingsMs"))?.let { tObj ->
            val keys = tObj.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                val v = tObj.optDouble(k, Double.NaN)
                if (!v.isNaN()) timings[k] = v
            }
        }
        if (timings.isEmpty()) {
            val routeMs = extractTelemetryElapsedMs(routerTelemetry)
            val buildMs = extractTelemetryElapsedMs(builderTelemetry)
            if (routeMs != null) timings["route_ms"] = routeMs
            if (buildMs != null) timings["build_ms"] = buildMs
            builderTelemetry?.firstNullableDouble("prefill_ms", "prefillMs")?.let { timings["prefill_ms"] = it }
            builderTelemetry?.firstNullableDouble("decode_ms", "decodeMs")?.let { timings["decode_ms"] = it }
            builderTelemetry?.firstNullableDouble("decode_tps", "decodeTps")?.takeIf { it > 0.0 }?.let { timings["decode_tps"] = it }
            if (routeMs != null || buildMs != null) {
                timings["total_ms"] = (routeMs ?: 0.0) + (buildMs ?: 0.0)
            }
        }

        val telemetryReused =
            (routerTelemetry?.firstInt("reused_prefix_tokens", "reusedPrefixTokens", defaultValue = 0) ?: 0) +
            (builderTelemetry?.firstInt("reused_prefix_tokens", "reusedPrefixTokens", defaultValue = 0) ?: 0)
        val reusedPrefixTokens = (
            obj.firstNullableInt("reused_prefix_tokens", "reusedPrefixTokens") ?: telemetryReused
        ).coerceAtLeast(0)

        val telemetryGenerated =
            (routerTelemetry?.firstInt("generated_tokens", "generatedTokens", defaultValue = 0) ?: 0) +
            (builderTelemetry?.firstInt("generated_tokens", "generatedTokens", defaultValue = 0) ?: 0)
        val generatedTokens = (
            obj.firstNullableInt("generated_tokens", "generatedTokens") ?: telemetryGenerated
        ).coerceAtLeast(0)

        val rawMode = InferenceMode.fromWire(obj.firstString("inference_mode", "inferenceMode"))
        val routerModeRaw = routerTelemetry?.firstNonBlankString("inference_mode", "inferenceMode")
        val builderModeRaw = builderTelemetry?.firstNonBlankString("inference_mode", "inferenceMode")
        val explicitRouterVerified = obj.firstNullableBool("router_verified", "routerVerified")
            ?: routerTelemetry?.firstNullableBool("router_verified", "routerVerified", "sha256_verified", "sha256Verified")
        val routerDisqualifiesLive =
            explicitRouterVerified == false ||
                (routerModeRaw != null && InferenceMode.fromWire(routerModeRaw) != InferenceMode.NEURAL_LIVE) ||
                (builderModeRaw != null && InferenceMode.fromWire(builderModeRaw) != InferenceMode.NEURAL_LIVE)
        val effectiveInferenceMode = if (rawMode == InferenceMode.NEURAL_LIVE && routerDisqualifiesLive) {
            InferenceMode.OFFLINE_DETERMINISTIC
        } else {
            rawMode
        }

        return VoiceCommandResult(
            ok = obj.optBoolean("ok", false),
            inferenceMode = effectiveInferenceMode,
            toolName = obj.firstString("tool_name", "toolName", "tool") ?: "",
            spokenReply = obj.firstString("spoken_reply", "spokenReply") ?: "",
            activeAppId = obj.firstString("active_app_id", "activeAppId") ?: bundle?.appId ?: renderedState?.appId,
            bundle = bundle,
            renderedState = renderedState,
            privacyLedger = ledger,
            timingsMs = timings,
            reusedPrefixTokens = reusedPrefixTokens,
            generatedTokens = generatedTokens,
            error = obj.firstNonBlankString("error")
        )
    }

    private fun extractTelemetryElapsedMs(telemetry: JSONObject?): Double? {
        if (telemetry == null) return null
        telemetry.firstNullableDouble("elapsed_ms", "elapsedMs")?.let { return it }
        val prefill = telemetry.firstNullableDouble("prefill_ms", "prefillMs")
        val decode = telemetry.firstNullableDouble("decode_ms", "decodeMs")
        return if (prefill != null || decode != null) (prefill ?: 0.0) + (decode ?: 0.0) else null
    }

    fun parseActionDispatchResult(json: String): ActionDispatchResult {
        val obj = JSONObject(json)
        val inner = obj.optJSONObject("result")
        val renderedObj = obj.optJSONObject("rendered_state")
            ?: obj.optJSONObject("renderedState")
            ?: inner?.optJSONObject("rendered_state")
            ?: inner?.optJSONObject("renderedState")
        val parsedState = renderedObj?.let { parseRenderedAppStateObject(it) }
        val appId = obj.firstString("app_id", "appId")
            ?: inner?.firstString("app_id", "appId")
            ?: parsedState?.appId
            ?: ""
        val renderedState = parsedState ?: RenderedAppState(appId = appId)
        return ActionDispatchResult(
            ok = obj.optBoolean("ok", false),
            appId = appId,
            actionId = obj.firstString("action_id", "actionId")
                ?: inner?.firstString("action_id", "actionId")
                ?: "",
            renderedState = renderedState,
            spokenReply = obj.firstString("spoken_reply", "spokenReply")
                ?: inner?.firstString("spoken_reply", "spokenReply"),
            exportPath = obj.firstString("export_path", "exportPath")
                ?: inner?.firstString("export_path", "exportPath"),
            error = obj.firstNonBlankString("error") ?: inner?.firstNonBlankString("error"),
            expectedVersion = obj.firstNullableInt("expected_version", "expectedVersion")
                ?: inner?.firstNullableInt("expected_version", "expectedVersion"),
            opGeneration = obj.firstNullableLong("op_generation", "opGeneration")
                ?: inner?.firstNullableLong("op_generation", "opGeneration")
        )
    }

    fun encodeActionPayload(
        actionId: String,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null
    ): String {
        val payload = JSONObject()
        payload.put("action_id", actionId)
        val inputsObj = JSONObject()
        for ((key, value) in inputs) {
            inputsObj.put(key, toJsonCompatible(value))
        }
        payload.put("inputs", inputsObj)
        if (searchQuery != null) {
            payload.put("search_query", searchQuery)
        }
        if (activeTab != null) {
            payload.put("active_tab", activeTab)
        }
        return payload.toString()
    }

    fun parsePrivacyLedger(json: String): PrivacyLedger {
        val root = JSONObject(json)
        val obj = root.optJSONObject("ledger") ?: root
        return parsePrivacyLedgerObject(root, obj)
    }

    private fun parsePrivacyModeStrict(rawMode: Any?): PrivacyMode? = when (rawMode) {
        null, JSONObject.NULL, is Boolean, is JSONObject, is JSONArray -> null
        is Int -> when (rawMode) {
            0 -> PrivacyMode.SOVEREIGN_DEVICE_ONLY
            1 -> PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
            else -> null
        }
        is Long -> when (rawMode) {
            0L -> PrivacyMode.SOVEREIGN_DEVICE_ONLY
            1L -> PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
            else -> null
        }
        is Number -> {
            val d = rawMode.toDouble()
            when {
                !d.isFinite() || d % 1.0 != 0.0 -> null
                d.toInt() == 0 -> PrivacyMode.SOVEREIGN_DEVICE_ONLY
                d.toInt() == 1 -> PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                else -> null
            }
        }
        is String -> when (rawMode.trim().lowercase(Locale.US)) {
            "sovereign_device_only", "sovereigndeviceonly", "air_gap", "airgap", "0" ->
                PrivacyMode.SOVEREIGN_DEVICE_ONLY
            "allow_private_lan_pairing", "allowprivatelanpairing", "private_lan", "private_lan_pairing", "1" ->
                PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
            else -> null
        }
        else -> null
    }

    private fun parsePrivacyLedgerObject(root: JSONObject, obj: JSONObject): PrivacyLedger {
        val rawMode = obj.firstNonNullAny("privacy_mode", "privacyMode")
            ?: root.firstNonNullAny("privacy_mode", "privacyMode")
        val strictMode = parsePrivacyModeStrict(rawMode)
        val strictCloudBytes = obj.firstNullableLong("cloud_bytes_sent", "cloudBytesSent")
            ?.takeIf { it >= 0L }
        val strictLanBytes = obj.firstNullableLong("lan_bytes_sent", "lanBytesSent")
            ?.takeIf { it >= 0L }

        val models = mutableListOf<VerifiedModelEntry>()
        (obj.optJSONArray("verified_models") ?: obj.optJSONArray("active_models") ?: obj.optJSONArray("activeModels"))?.let { arr ->
            for (i in 0 until arr.length()) {
                val m = arr.optJSONObject(i) ?: continue
                models.add(parseVerifiedModelEntry(m, i))
            }
        }

        val egressBlocks = obj.firstNullableLong("egress_blocks", "egressBlocks")?.coerceAtLeast(0L) ?: 0L
        val consentBlocks = obj.firstNullableLong("consent_blocks", "consentBlocks")?.coerceAtLeast(0L) ?: 0L
        val allSecurityFieldsValid = strictMode != null && strictCloudBytes != null && strictLanBytes != null

        if (!allSecurityFieldsValid) {
            return PrivacyLedger(
                privacyMode = strictMode ?: PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                airGapLocked = false,
                cloudBytesSent = strictCloudBytes ?: -1L,
                lanBytesSent = strictLanBytes ?: -1L,
                kvPrecision = KvPrecision.fromJsonAnyOrNull(obj.opt("kv_precision") ?: obj.opt("kvPrecision")),
                kvCacheBytes = obj.firstNullableLong("kv_cache_bytes", "kvCacheBytes")?.takeIf { it >= 0L },
                kvCompressionRatio = obj.firstNullableDouble("kv_compression_ratio", "kvCompressionRatio"),
                vaultEncrypted = obj.firstNullableBool("vault_encrypted", "vaultEncrypted"),
                activeModels = models,
                lastAuditTimestamp = obj.firstString("last_audit_timestamp", "lastAuditTimestamp"),
                cloudBytesMeasured = strictCloudBytes != null,
                lanBytesMeasured = strictLanBytes != null,
                egressBlocks = egressBlocks,
                consentBlocks = consentBlocks,
                securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED
            )
        }

        val resolvedMode = strictMode!!
        val airGapLocked = root.firstNullableBool("airgapped")
            ?: obj.firstNullableBool("air_gap_locked", "airGapLocked")
            ?: (resolvedMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)

        return PrivacyLedger(
            privacyMode = resolvedMode,
            airGapLocked = airGapLocked,
            cloudBytesSent = strictCloudBytes!!,
            lanBytesSent = strictLanBytes!!,
            kvPrecision = KvPrecision.fromJsonAnyOrNull(obj.opt("kv_precision") ?: obj.opt("kvPrecision")),
            kvCacheBytes = obj.firstNullableLong("kv_cache_bytes", "kvCacheBytes")?.takeIf { it >= 0L },
            kvCompressionRatio = obj.firstNullableDouble("kv_compression_ratio", "kvCompressionRatio"),
            vaultEncrypted = obj.firstNullableBool("vault_encrypted", "vaultEncrypted"),
            activeModels = models,
            lastAuditTimestamp = obj.firstString("last_audit_timestamp", "lastAuditTimestamp"),
            cloudBytesMeasured = true,
            lanBytesMeasured = true,
            egressBlocks = egressBlocks,
            consentBlocks = consentBlocks,
            securityStatus = LedgerSecurityStatus.MEASURED
        )
    }

    private fun parseVerifiedModelEntry(m: JSONObject, idx: Int): VerifiedModelEntry {
        val modelId = m.firstString("model_id", "id") ?: "local-model-$idx"
        val filename = m.optString("filename", "$modelId.gguf")
        val hasExplicitSha256Key = m.has("sha256")
        val sha256 = if (hasExplicitSha256Key && !m.isNull("sha256")) {
            m.optString("sha256", "").trim()
        } else {
            ""
        }
        val rawVerified = m.firstNullableBool("sha256_verified", "sha256Verified") ?: false
        val sha256Verified = if (hasExplicitSha256Key && sha256.isEmpty()) false else rawVerified
        val loaded = m.firstNullableBool("loaded") ?: sha256Verified
        return VerifiedModelEntry(
            id = modelId,
            name = m.firstString("name") ?: modelId,
            filename = filename,
            role = m.optString("role", "verified-local-model"),
            quantization = m.firstString("quantization", "quant_format") ?: "unknown",
            sizeBytes = m.firstLong("size_bytes", "sizeBytes", defaultValue = 0L),
            sha256 = sha256,
            sha256Verified = sha256Verified,
            loaded = loaded
        )
    }

    fun parseVoiceIntentResult(json: String): VoiceIntentResult {
        val root = JSONObject(json)
        val obj = root.optJSONObject("command") ?: root
        val args = obj.optJSONObject("arguments")
        return VoiceIntentResult(
            intent = obj.firstString("tool", "intent") ?: "create_micro_app",
            targetAppId = obj.firstString("target_app_id", "targetAppId")
                ?: args?.firstString("app_id", "suggested_id"),
            spokenReply = obj.firstString("spoken_reply", "spokenReply") ?: "",
            confidence = obj.optDouble("confidence", 0.0),
            routedByModel = obj.firstString("routed_by", "routed_by_model", "routedByModel")
                ?: "functiongemma-270m-it"
        )
    }

    fun parseDeviceProbeReport(json: String): DeviceProbeReport {
        val obj = JSONObject(json)
        val profile = obj.optJSONObject("profile")
        val plan = obj.optJSONObject("plan")
        val totalRamBytes = obj.firstLong("total_ram_bytes", "totalRamBytes", defaultValue = -1L)
            .takeIf { it >= 0L }
            ?: profile?.firstLong("total_ram_mb", "totalRamMb", defaultValue = 0L)?.times(1024L * 1024L)
            ?: 0L
        val availableRamBytes = obj.firstLong("available_ram_bytes", "availableRamBytes", defaultValue = -1L)
            .takeIf { it >= 0L }
            ?: profile?.firstLong("available_ram_mb", "availableRamMb", defaultValue = 0L)?.times(1024L * 1024L)
            ?: 0L
        val deviceTier = obj.firstString("jetsam_tier", "device_tier", "deviceTier")
            ?: plan?.firstString("recommended_tier", "recommendedTier")
            ?: "mobile"
        val recommendedKv = obj.opt("recommended_kv_precision")
            ?: obj.opt("recommendedKvPrecision")
            ?: plan?.opt("kv_precision")
            ?: plan?.opt("kvPrecision")
        val maxContext = obj.firstNullableInt("recommended_max_context", "recommendedMaxContext")
            ?: plan?.firstNullableInt("max_context_tokens", "maxContextTokens")
            ?: 4096
        val gpuBackend = obj.firstString("gpu_backend", "gpuBackend")
            ?: plan?.firstString("backend")
            ?: "Vulkan/CPU"
        return DeviceProbeReport(
            totalRamBytes = totalRamBytes,
            availableRamBytes = availableRamBytes,
            deviceTier = deviceTier,
            recommendedKvPrecision = KvPrecision.fromJsonAnyOrNull(recommendedKv),
            recommendedMaxContext = maxContext,
            gpuBackend = gpuBackend
        )
    }

    fun parseJepaPredictionReport(json: String): JepaPredictionReport {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_jepa_suggest_next_steps failed"))
        }
        val obj = root.optJSONObject("report") ?: root
        val sugArr = obj.optJSONArray("suggestions") ?: JSONArray()
        val suggestions = List(sugArr.length()) { idx ->
            val s = sugArr.getJSONObject(idx)
            JepaNextStepSuggestion(
                id = s.firstString("id") ?: "chip-$idx",
                chipLabel = s.firstString("chip_label", "chipLabel") ?: "",
                voicePrompt = s.firstString("voice_prompt", "voicePrompt") ?: "",
                rationale = s.firstString("rationale") ?: "",
                confidence = s.firstDouble("confidence", defaultValue = 0.0),
                energyScore = s.firstDouble("energy_score", "energyScore", defaultValue = 1.0)
            )
        }
        val ackObj = obj.optJSONObject("speculative_voice_ack") ?: obj.optJSONObject("speculativeVoiceAck")
        val ack = if (ackObj != null) {
            val clauseArr = ackObj.optJSONArray("clauses") ?: JSONArray()
            val clauses = List(clauseArr.length()) { idx ->
                val c = clauseArr.getJSONObject(idx)
                JepaSpokenClause(
                    text = c.firstString("text") ?: "",
                    pitchMultiplier = c.firstDouble("pitch_multiplier", "pitchMultiplier", defaultValue = 1.0),
                    rateMultiplier = c.firstDouble("rate_multiplier", "rateMultiplier", defaultValue = 1.0),
                    pauseAfterMs = c.firstInt("pause_after_ms", "pauseAfterMs", defaultValue = 0),
                    visemeHint = c.firstString("viseme_hint", "visemeHint") ?: "rest"
                )
            }
            JepaNaturalVoicePlan(
                fullText = ackObj.firstString("full_text", "fullText") ?: "",
                clauses = clauses,
                estimatedTotalMs = ackObj.firstInt("estimated_total_ms", "estimatedTotalMs", defaultValue = 0),
                planningLatencyUs = ackObj.firstLong("planning_latency_us", "planningLatencyUs", defaultValue = 0L)
            )
        } else {
            JepaNaturalVoicePlan(fullText = "")
        }
        return JepaPredictionReport(
            suggestions = suggestions,
            speculativeVoiceAck = ack,
            encoderLatencyUs = obj.firstLong("encoder_latency_us", "encoderLatencyUs", defaultValue = 0L),
            generatedTokens = obj.firstInt("generated_tokens", "generatedTokens", defaultValue = 0),
            modelFootprintBytes = obj.firstInt("model_footprint_bytes", "modelFootprintBytes", defaultValue = 0),
            neuralFusionUsed = obj.firstBool("neural_fusion_used", "neuralFusionUsed", defaultValue = false),
            latentDim = obj.firstInt("latent_dim", "latentDim", defaultValue = 128)
        )
    }

    fun parseAirlockShareReport(json: String): AirlockShareReport {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_airlock_sanitize_outbound_share failed"))
        }
        val obj = root.optJSONObject("report") ?: root
        val findingsArr = obj.optJSONArray("findings") ?: JSONArray()
        val findings = MutableList(findingsArr.length()) { idx ->
            val f = findingsArr.getJSONObject(idx)
            AirlockFinding(
                code = f.firstString("code") ?: "finding",
                count = f.firstInt("count", defaultValue = 1),
                summary = f.firstString("summary") ?: ""
            )
        }
        val haptic = (obj.optJSONObject("haptic_trigger") ?: obj.optJSONObject("hapticTrigger"))
            ?.let { parseHapticTrigger(it) }

        val explicitBlocked = obj.firstNullableBool("blocked")
        val hasSanitizedTextKey =
            (obj.has("sanitized_text") && !obj.isNull("sanitized_text") && obj.opt("sanitized_text") is String) ||
                (obj.has("sanitizedText") && !obj.isNull("sanitizedText") && obj.opt("sanitizedText") is String)

        if (explicitBlocked == null || !hasSanitizedTextKey) {
            findings.add(
                AirlockFinding(
                    code = "unknown_blocked_missing_security_verdict",
                    count = 1,
                    summary = "UNKNOWN / BLOCKED: Airlock response omitted required blocked or sanitized_text fields"
                )
            )
            return AirlockShareReport(
                sanitizedText = "",
                blocked = true,
                modified = obj.firstNullableBool("modified") ?: false,
                secretsRedacted = obj.firstInt("secrets_redacted", "secretsRedacted", defaultValue = 0),
                piiRedacted = obj.firstInt("pii_redacted", "piiRedacted", defaultValue = 0),
                urlTrackersStripped = obj.firstInt("url_trackers_stripped", "urlTrackersStripped", defaultValue = 0),
                exifTagsStripped = obj.firstInt("exif_tags_stripped", "exifTagsStripped", defaultValue = 0),
                gpsTagsRemaining = obj.firstInt("gps_tags_remaining", "gpsTagsRemaining", defaultValue = 0),
                findings = findings,
                sanitizedAttachmentBase64 = null,
                hapticTrigger = haptic ?: HapticTriggerSpec(pattern = "warning_double", intensity = 0.9, durationMs = 120)
            )
        }

        val sanitizedText = if (obj.has("sanitized_text") && !obj.isNull("sanitized_text")) {
            obj.optString("sanitized_text", "")
        } else {
            obj.optString("sanitizedText", "")
        }

        return AirlockShareReport(
            sanitizedText = sanitizedText,
            blocked = explicitBlocked,
            modified = obj.firstBool("modified", defaultValue = false),
            secretsRedacted = obj.firstInt("secrets_redacted", "secretsRedacted", defaultValue = 0),
            piiRedacted = obj.firstInt("pii_redacted", "piiRedacted", defaultValue = 0),
            urlTrackersStripped = obj.firstInt("url_trackers_stripped", "urlTrackersStripped", defaultValue = 0),
            exifTagsStripped = obj.firstInt("exif_tags_stripped", "exifTagsStripped", defaultValue = 0),
            gpsTagsRemaining = obj.firstInt("gps_tags_remaining", "gpsTagsRemaining", defaultValue = 0),
            findings = findings,
            sanitizedAttachmentBase64 = obj.firstNonBlankString("sanitized_attachment_base64", "sanitizedAttachmentBase64"),
            hapticTrigger = haptic
        )
    }

    fun parseSeekerTxPreflightReport(json: String): SeekerTxPreflightReport {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_seeker_tx_preflight failed"))
        }
        val obj = root.optJSONObject("report") ?: root
        val findingsArr = obj.optJSONArray("findings") ?: JSONArray()
        val findings = List(findingsArr.length()) { idx ->
            val f = findingsArr.getJSONObject(idx)
            PreflightFinding(
                code = f.firstString("code") ?: "unknown",
                severity = f.firstString("severity") ?: "warn",
                summary = f.firstString("summary") ?: "",
                instructionIndex = f.firstNullableInt("instruction_index", "instructionIndex"),
                programId = f.firstNonBlankString("program_id", "programId"),
                detail = f.firstNonBlankString("detail")
            )
        }
        val haptic = (obj.optJSONObject("haptic_trigger") ?: obj.optJSONObject("hapticTrigger"))
            ?.let { parseHapticTrigger(it) }

        val rawVerdict = obj.firstNonBlankString("verdict")?.lowercase(Locale.US)
        val rawRiskLevel = obj.firstNonBlankString("risk_level", "riskLevel")?.lowercase(Locale.US)
        val rawExplicitBlock = obj.firstNullableBool("requires_explicit_block", "requiresExplicitBlock")
        val strictSecurityVerdict = PreflightSecurityVerdict.fromStrictWire(rawVerdict)

        // Fail closed (`P1 #7`): missing or unrecognized verdict, risk_level, or requires_explicit_block -> UNKNOWN_BLOCKED!
        if (strictSecurityVerdict == null || rawRiskLevel.isNullOrEmpty() || rawExplicitBlock == null) {
            val rawExplanation = obj.firstString("explanation").orEmpty()
            return SeekerTxPreflightReport(
                riskLevel = PreflightSecurityVerdict.UNKNOWN_BLOCKED.wireValue,
                verdict = PreflightSecurityVerdict.UNKNOWN_BLOCKED.wireValue,
                requiresExplicitBlock = true,
                findings = findings,
                explanation = rawExplanation.ifBlank {
                    "UNKNOWN / BLOCKED: preflight response omitted required security verdict fields."
                },
                hapticTrigger = haptic ?: HapticTriggerSpec(pattern = "warning_double", intensity = 0.9, durationMs = 120),
                decodedInstructionCount = obj.firstInt("decoded_instruction_count", "decodedInstructionCount", defaultValue = 0),
                securityVerdict = PreflightSecurityVerdict.UNKNOWN_BLOCKED
            )
        }

        return SeekerTxPreflightReport(
            riskLevel = rawRiskLevel,
            verdict = rawVerdict ?: strictSecurityVerdict.wireValue,
            requiresExplicitBlock = rawExplicitBlock || strictSecurityVerdict == PreflightSecurityVerdict.BLOCK,
            findings = findings,
            explanation = obj.firstString("explanation") ?: "",
            hapticTrigger = haptic,
            decodedInstructionCount = obj.firstInt("decoded_instruction_count", "decodedInstructionCount", defaultValue = 0),
            securityVerdict = strictSecurityVerdict
        )
    }

    fun parseMeshPairingUriReport(json: String): MeshParsedPairingUri {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_mesh_parse_pairing_uri failed"))
        }
        return MeshParsedPairingUri(
            version = root.firstInt("version", defaultValue = 1),
            endpoint = root.firstString("endpoint") ?: "",
            desktopPublicKeyHex = root.firstString("desktop_public_key_hex", "desktopPublicKeyHex") ?: "",
            fingerprint = root.firstString("fingerprint") ?: "",
            fingerprintVerified = root.firstBool("fingerprint_verified", "fingerprintVerified", defaultValue = false),
            privacyTier = root.firstString("privacy_tier", "privacyTier") ?: "private_lan_compute",
            totpCode = root.firstString("totp_code", "totpCode") ?: "",
            timestampMs = root.firstLong("timestamp_ms", "timestampMs", defaultValue = 0L)
        )
    }

    fun parseMeshPairHandshakeBundle(json: String): MeshPairHandshakeBundle {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_pair_lan_node failed"))
        }
        val reqBody = root.optJSONObject("request_body") ?: JSONObject()
        return MeshPairHandshakeBundle(
            endpoint = root.firstString("endpoint") ?: "",
            pairUrl = root.firstString("pair_url", "pairUrl") ?: "",
            desktopPublicKeyHex = root.firstString("desktop_public_key_hex", "desktopPublicKeyHex") ?: "",
            desktopFingerprintHex = root.firstString("desktop_fingerprint_hex", "desktopFingerprintHex") ?: "",
            deviceId = root.firstString("device_id", "deviceId") ?: "",
            devicePublicKeyHex = root.firstString("device_public_key_hex", "devicePublicKeyHex") ?: "",
            deviceFingerprintHex = root.firstString("device_fingerprint_hex", "deviceFingerprintHex") ?: "",
            totpCode = root.firstString("totp_code", "totpCode") ?: "",
            timestampMs = root.firstLong("timestamp_ms", "timestampMs", defaultValue = 0L),
            requestBodyJson = reqBody.toString(),
            cloudBytesSent = root.firstLong("cloud_bytes_sent", "cloudBytesSent", defaultValue = 0L)
        )
    }

    fun parseMeshApprovalDecisionBundle(json: String): MeshApprovalDecisionBundle {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val err = root.firstNonBlankString("error") ?: "sw_mobile_decide_remote_approval failed"
            val detail = root.firstNonBlankString("detail")
            throw IllegalStateException(if (detail != null && detail != err) "$err: $detail" else err)
        }
        val reqBody = root.optJSONObject("request_body") ?: JSONObject()
        return MeshApprovalDecisionBundle(
            approvalId = root.firstString("approval_id", "approvalId") ?: "",
            decision = root.firstString("decision") ?: "",
            biometricModality = root.firstString("biometric_modality", "biometricModality") ?: "",
            deviceId = root.firstString("device_id", "deviceId") ?: "",
            devicePublicKeyHex = root.firstString("device_public_key_hex", "devicePublicKeyHex") ?: "",
            timestampMs = root.firstLong("timestamp_ms", "timestampMs", defaultValue = 0L),
            requestBodyJson = reqBody.toString(),
            cloudBytesSent = root.firstLong("cloud_bytes_sent", "cloudBytesSent", defaultValue = 0L),
            biometricChallengeNonce = root.firstString("biometric_challenge_nonce", "biometricChallengeNonce")
                ?: reqBody.firstString("biometric_challenge_nonce").orEmpty(),
            biometricPubkeyHex = root.firstString("biometric_pubkey_hex", "biometricPubkeyHex")
                ?: reqBody.firstString("biometric_pubkey_hex", "biometric_p256_pubkey_hex").orEmpty(),
            biometricAssertionSigHex = root.firstString("biometric_assertion_sig_hex", "biometricAssertionSigHex")
                ?: reqBody.firstString("biometric_assertion_sig_hex", "biometric_p256_sig_der_hex").orEmpty()
        )
    }

    fun parseMeshSignedPollHeaders(json: String): MeshSignedPollHeaders {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val err = root.firstNonBlankString("error") ?: "sw_mobile_sign_mesh_poll_headers failed"
            val detail = root.firstNonBlankString("detail")
            throw IllegalStateException(if (detail != null && detail != err) "$err: $detail" else err)
        }
        val nested = root.optJSONObject("headers")
        val deviceId = nested?.firstNonBlankString(MeshSignedPollHeaders.HEADER_DEVICE)
            ?: root.firstNonBlankString(MeshSignedPollHeaders.HEADER_DEVICE, "device_id", "deviceId")
            ?: throw IllegalArgumentException("Missing x-selfware-mesh-device in signed poll headers")
        val tsMs = root.firstNullableLong("timestamp_ms", "timestampMs", MeshSignedPollHeaders.HEADER_TIMESTAMP)
            ?: nested?.firstNullableLong(MeshSignedPollHeaders.HEADER_TIMESTAMP)
            ?: throw IllegalArgumentException("Missing x-selfware-mesh-ts in signed poll headers")
        val sigHex = nested?.firstNonBlankString(MeshSignedPollHeaders.HEADER_SIGNATURE)
            ?: root.firstNonBlankString(MeshSignedPollHeaders.HEADER_SIGNATURE, "signature_hex", "signatureHex")
            ?: throw IllegalArgumentException("Missing x-selfware-mesh-sig in signed poll headers")
        return MeshSignedPollHeaders(
            deviceId = deviceId.trim(),
            timestampMs = tsMs,
            signatureHex = sigHex.trim().lowercase(Locale.US)
        )
    }

    fun parseMeshPollApprovalsEnvelope(json: String): MeshPollApprovalsEnvelope {
        val root = JSONObject(json)
        if (root.has("error") && !root.isNull("error") && !root.has("approvals")) {
            val err = root.firstNonBlankString("error") ?: "mesh_poll_error"
            val detail = root.firstNonBlankString("detail")
            throw IllegalStateException(if (detail != null) "$err: $detail" else err)
        }
        val arr = root.optJSONArray("approvals")
            ?: throw IllegalArgumentException("Desktop approvals response missing 'approvals' array")
        val declaredCount = root.firstNullableInt("count")
            ?: throw IllegalArgumentException("Desktop approvals response missing 'count' integer")
        if (declaredCount != arr.length()) {
            throw IllegalArgumentException(
                "Desktop approvals envelope count mismatch: declared $declaredCount, actual ${arr.length()}"
            )
        }
        val cloudBytes = if (root.has("cloud_bytes_sent") && !root.isNull("cloud_bytes_sent")) {
            root.firstNullableLong("cloud_bytes_sent")
                ?: throw IllegalArgumentException("Malformed cloud_bytes_sent in mesh approvals envelope")
        } else {
            0L
        }
        if (cloudBytes != 0L) {
            throw IllegalStateException("Desktop mesh approvals envelope reported non-zero cloud_bytes_sent ($cloudBytes)")
        }

        val cards = List(arr.length()) { idx ->
            val c = arr.optJSONObject(idx)
                ?: throw IllegalArgumentException("Malformed approval card at index $idx")
            val approvalId = c.firstNonBlankString("approval_id", "approvalId")?.trim()
                ?: throw IllegalArgumentException("Approval card at index $idx missing approval_id")
            if (!MeshWireValidator.isValidMeshSlug(approvalId, 4, 64)) {
                throw IllegalArgumentException("Invalid approval_id slug '$approvalId'")
            }
            val toolName = c.firstNonBlankString("tool_name", "toolName")?.trim()
                ?: throw IllegalArgumentException("Approval card '$approvalId' missing tool_name")
            val payloadSha256 = c.firstNonBlankString("payload_sha256", "payloadSha256")
                ?.trim()
                ?.lowercase(Locale.US)
                ?: throw IllegalArgumentException("Approval card '$approvalId' missing payload_sha256")
            if (!MeshWireValidator.isValidHex(payloadSha256, 32)) {
                throw IllegalArgumentException("Approval card '$approvalId' has invalid 64-hex payload_sha256")
            }
            val challengeNonce = c.firstNonBlankString("biometric_challenge_nonce", "biometricChallengeNonce")
                ?.trim()
                ?.lowercase(Locale.US)
                ?: throw IllegalArgumentException("Approval card '$approvalId' missing biometric_challenge_nonce")
            if (!MeshWireValidator.isValidMeshSlug(challengeNonce, 8, 128)) {
                throw IllegalArgumentException("Approval card '$approvalId' has invalid biometric_challenge_nonce")
            }
            MeshRemoteApprovalCard(
                approvalId = approvalId,
                toolName = toolName,
                riskLabel = c.firstNonBlankString("risk_label", "riskLabel") ?: "[review]",
                summary = c.firstString("summary") ?: "",
                diffOrPreview = c.firstString("diff_or_preview", "diffOrPreview") ?: "",
                payloadSha256 = payloadSha256,
                biometricChallengeNonce = challengeNonce,
                createdAtMs = c.firstLong("created_at_ms", "createdAtMs", defaultValue = 0L),
                expiresAtMs = c.firstLong("expires_at_ms", "expiresAtMs", defaultValue = 0L)
            )
        }

        return MeshPollApprovalsEnvelope(
            approvals = cards,
            count = declaredCount,
            cloudBytesSent = cloudBytes
        )
    }

    fun parseAndVerifyMeshPairServerAck(
        json: String,
        expectedHandshake: MeshPairHandshakeBundle,
        requireJcaSignatureIfNoNative: Boolean = true
    ): MeshPairServerAck {
        val root = JSONObject(json)
        val status = root.firstNonBlankString("status")
            ?: throw IllegalStateException("Desktop pairing response missing 'status'")
        if (status != "paired") {
            val detail = root.firstNonBlankString("detail", "error") ?: status
            throw IllegalStateException("Desktop pairing rejected: expected status 'paired', got '$detail'")
        }
        val deviceId = root.firstNonBlankString("device_id", "deviceId")
            ?: throw IllegalStateException("Desktop pairing ack missing device_id")
        if (deviceId != expectedHandshake.deviceId) {
            throw IllegalStateException(
                "Desktop pairing ack device_id '$deviceId' != expected '${expectedHandshake.deviceId}'"
            )
        }
        val cloudBytes = root.firstNullableLong("cloud_bytes_sent", "cloudBytesSent")
            ?: throw IllegalStateException("Desktop pairing ack missing cloud_bytes_sent")
        if (cloudBytes != 0L) {
            throw IllegalStateException("Desktop pairing ack reported non-zero cloud_bytes_sent ($cloudBytes)")
        }
        val desktopPkHex = root.firstNonBlankString("desktop_public_key_hex", "desktopPublicKeyHex")
            ?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop pairing ack missing desktop_public_key_hex")
        if (!desktopPkHex.equals(expectedHandshake.desktopPublicKeyHex, ignoreCase = true)) {
            throw IllegalStateException("Desktop public key mismatch against pairing URI")
        }
        val desktopPkBytes = MeshWireValidator.decodeHexOrNull(desktopPkHex, 32)
            ?: throw IllegalStateException("Malformed 32-byte desktop_public_key_hex")
        val computedFp = MeshWireValidator.sha256Hex(desktopPkBytes)
        val desktopFpHex = root.firstNonBlankString("desktop_fingerprint_hex", "desktopFingerprintHex")
            ?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop pairing ack missing desktop_fingerprint_hex")
        if (!computedFp.startsWith(expectedHandshake.desktopFingerprintHex.lowercase(Locale.US)) ||
            !desktopFpHex.startsWith(expectedHandshake.desktopFingerprintHex.lowercase(Locale.US))
        ) {
            throw IllegalStateException("Desktop public key SHA-256 fingerprint mismatch")
        }
        val desktopSigHex = root.firstNonBlankString("desktop_signature_hex", "desktopSignatureHex")
            ?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop pairing ack missing desktop_signature_hex")
        val desktopSigBytes = MeshWireValidator.decodeHexOrNull(desktopSigHex, 64)
            ?: throw IllegalStateException("Malformed 64-byte desktop_signature_hex")

        val transcript = MeshWireValidator.buildPairedAckTranscript(
            deviceId = expectedHandshake.deviceId,
            devicePublicKeyHex = expectedHandshake.devicePublicKeyHex,
            timestampMs = expectedHandshake.timestampMs
        )
        val jcaVerified = MeshWireValidator.verifyEd25519SignatureOrNull(
            publicKey32 = desktopPkBytes,
            messageUtf8 = transcript.toByteArray(StandardCharsets.UTF_8),
            signature64 = desktopSigBytes
        )
        if (jcaVerified == false) {
            throw IllegalStateException("Desktop Ed25519 signature over paired-ack transcript failed verification")
        }
        if (jcaVerified == null && requireJcaSignatureIfNoNative) {
            throw IllegalStateException("Ed25519 signature verifier unavailable for desktop_signature_hex")
        }

        return MeshPairServerAck(
            status = status,
            hubId = root.firstNonBlankString("hub_id", "hubId") ?: "",
            deviceId = deviceId,
            deviceFingerprintHex = root.firstNonBlankString("device_fingerprint_hex", "deviceFingerprintHex") ?: "",
            desktopPublicKeyHex = desktopPkHex,
            desktopFingerprintHex = desktopFpHex,
            desktopSignatureHex = desktopSigHex,
            upstreamPrivacyTier = root.firstNonBlankString("upstream_privacy_tier", "upstreamPrivacyTier")
                ?: "private_lan_compute",
            stateVersion = root.firstLong("state_version", "stateVersion", defaultValue = 1L),
            cloudBytesSent = cloudBytes,
            biometricHardwareAttested = root.firstBool("biometric_hardware_attested", "biometricHardwareAttested", defaultValue = false)
        )
    }

    fun parseAndVerifyMeshDecisionServerAck(
        json: String,
        expectedApprovalId: String,
        expectedPayloadSha256: String,
        requestedDecision: String
    ): MeshDecisionServerAck {
        val canonicalRequested = when (requestedDecision.trim().lowercase(Locale.US)) {
            "once", "approve_once" -> "once"
            "deny", "reject" -> "deny"
            else -> throw IllegalArgumentException("Unsupported remote approval decision '$requestedDecision'")
        }
        val root = JSONObject(json)
        val status = root.firstNonBlankString("status")
            ?: throw IllegalStateException("Desktop decision response missing 'status'")
        if (status != "decided") {
            val detail = root.firstNonBlankString("detail", "error") ?: status
            throw IllegalStateException("Desktop decision not committed: expected 'decided', got '$detail'")
        }
        val approvalId = root.firstNonBlankString("approval_id", "approvalId")
            ?: throw IllegalStateException("Desktop decision ack missing approval_id")
        if (approvalId != expectedApprovalId) {
            throw IllegalStateException("Desktop decision ack approval_id '$approvalId' != '$expectedApprovalId'")
        }
        val decision = root.firstNonBlankString("decision")?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop decision ack missing decision")
        val permissionAnswer = root.firstNonBlankString("permission_answer", "permissionAnswer")
            ?.lowercase(Locale.US)
            ?: decision
        if (decision != canonicalRequested || permissionAnswer != canonicalRequested) {
            throw IllegalStateException(
                "Desktop decision ack '$decision/$permissionAnswer' != requested '$canonicalRequested'"
            )
        }
        val payloadSha = root.firstNonBlankString("payload_sha256", "payloadSha256")?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop decision ack missing payload_sha256")
        if (!payloadSha.equals(expectedPayloadSha256, ignoreCase = true)) {
            throw IllegalStateException("Desktop decision ack payload_sha256 diverged from staged approval digest")
        }
        val cloudBytes = if (root.has("cloud_bytes_sent") && !root.isNull("cloud_bytes_sent")) {
            root.firstNullableLong("cloud_bytes_sent")
                ?: throw IllegalStateException("Malformed cloud_bytes_sent in desktop decision ack")
        } else {
            0L
        }
        if (cloudBytes != 0L) {
            throw IllegalStateException("Desktop decision ack reported non-zero cloud_bytes_sent ($cloudBytes)")
        }
        val bioSigValid = root.firstNullableBool("biometric_key_signature_valid", "biometricKeySignatureValid") ?: false
        val hwAttested = root.firstNullableBool("hardware_attestation_verified", "hardwareAttestationVerified") ?: false
        val bioVerified = root.firstNullableBool("biometric_verified", "biometricVerified") ?: hwAttested
        val toctouVerified = root.firstNullableBool("toctou_verified", "toctouVerified") ?: false

        if (canonicalRequested == "once") {
            if (!bioSigValid || !hwAttested || !bioVerified) {
                throw IllegalStateException(
                    "Desktop hub did not confirm hardware_attestation_verified == true for 'once' decision; keeping approval pending"
                )
            }
        }

        return MeshDecisionServerAck(
            status = status,
            approvalId = approvalId,
            decision = decision,
            permissionAnswer = permissionAnswer,
            payloadSha256 = payloadSha,
            toctouVerified = toctouVerified,
            biometricKeySignatureValid = bioSigValid,
            hardwareAttestationVerified = hwAttested,
            biometricVerified = bioVerified,
            cloudBytesSent = cloudBytes
        )
    }

    private fun parseHapticTrigger(obj: JSONObject): HapticTriggerSpec = HapticTriggerSpec(
        pattern = obj.firstString("pattern") ?: "warning_double",
        intensity = obj.firstDouble("intensity", defaultValue = 0.9),
        durationMs = obj.firstInt("duration_ms", "durationMs", defaultValue = 120)
    )

    private fun toJsonCompatible(value: Any?): Any = when (value) {
        null -> JSONObject.NULL
        is Boolean, is Int, is Long, is Double, is Float, is String -> value
        is Map<*, *> -> JSONObject().apply {
            for ((k, v) in value) {
                if (k != null) put(k.toString(), toJsonCompatible(v))
            }
        }
        is Collection<*> -> JSONArray().apply {
            for (item in value) put(toJsonCompatible(item))
        }
        else -> value.toString()
    }

    private fun JSONObject.toKotlinMap(): Map<String, Any?> {
        val out = mutableMapOf<String, Any?>()
        val keys = keys()
        while (keys.hasNext()) {
            val k = keys.next()
            val v = opt(k)
            out[k] = when (v) {
                JSONObject.NULL -> null
                is JSONObject -> v.toKotlinMap()
                is JSONArray -> List(v.length()) { idx ->
                    val el = v.opt(idx)
                    when (el) {
                        JSONObject.NULL -> null
                        is JSONObject -> el.toKotlinMap()
                        else -> el
                    }
                }
                else -> v
            }
        }
        return out
    }

    private fun JSONObject.firstString(vararg keys: String): String? {
        for (k in keys) {
            if (has(k) && !isNull(k)) {
                val value = optString(k)
                if (value.isNotEmpty()) return value
            }
        }
        return null
    }

    private fun JSONObject.firstNonBlankString(vararg keys: String): String? {
        for (k in keys) {
            if (has(k) && !isNull(k)) {
                val value = optString(k).trim()
                if (value.isNotEmpty() && !value.equals("null", ignoreCase = true)) {
                    return value
                }
            }
        }
        return null
    }

    private fun JSONObject.firstNonNullAny(vararg keys: String): Any? {
        for (k in keys) {
            if (has(k) && !isNull(k)) {
                val value = opt(k)
                if (value != null && value != JSONObject.NULL) return value
            }
        }
        return null
    }

    private fun JSONObject.firstLong(vararg keys: String, defaultValue: Long): Long {
        for (k in keys) {
            if (has(k) && !isNull(k)) return optLong(k, defaultValue)
        }
        return defaultValue
    }

    private fun parseStrictLong(raw: Any?): Long? = when (raw) {
        null, JSONObject.NULL -> null
        is Boolean, is JSONObject, is JSONArray -> null
        is Int -> raw.toLong()
        is Long -> raw
        is Double -> if (raw.isFinite() && raw % 1.0 == 0.0 && raw >= Long.MIN_VALUE.toDouble() && raw <= Long.MAX_VALUE.toDouble()) {
            raw.toLong()
        } else {
            null
        }
        is Float -> if (raw.isFinite() && raw % 1.0f == 0.0f && raw >= Long.MIN_VALUE.toFloat() && raw <= Long.MAX_VALUE.toFloat()) {
            raw.toLong()
        } else {
            null
        }
        is Number -> {
            val d = raw.toDouble()
            if (d.isFinite() && d % 1.0 == 0.0 && d >= Long.MIN_VALUE.toDouble() && d <= Long.MAX_VALUE.toDouble()) {
                raw.toLong()
            } else {
                null
            }
        }
        is String -> raw.trim().toLongOrNull()
        else -> null
    }

    private fun JSONObject.firstNullableLong(vararg keys: String): Long? {
        for (k in keys) {
            if (has(k) && !isNull(k)) {
                parseStrictLong(opt(k))?.let { return it }
            }
        }
        return null
    }

    private fun parseStrictInt(raw: Any?): Int? = when (raw) {
        null, JSONObject.NULL -> null
        is Boolean, is JSONObject, is JSONArray -> null
        is Int -> raw
        is Long -> if (raw in Int.MIN_VALUE.toLong()..Int.MAX_VALUE.toLong()) raw.toInt() else null
        is Double -> if (raw.isFinite() && raw % 1.0 == 0.0 && raw >= Int.MIN_VALUE.toDouble() && raw <= Int.MAX_VALUE.toDouble()) {
            raw.toInt()
        } else {
            null
        }
        is Float -> if (raw.isFinite() && raw % 1.0f == 0.0f && raw >= Int.MIN_VALUE.toFloat() && raw <= Int.MAX_VALUE.toFloat()) {
            raw.toInt()
        } else {
            null
        }
        is Number -> {
            val d = raw.toDouble()
            if (d.isFinite() && d % 1.0 == 0.0 && d >= Int.MIN_VALUE.toDouble() && d <= Int.MAX_VALUE.toDouble()) {
                d.toInt()
            } else {
                null
            }
        }
        is String -> raw.trim().toIntOrNull()
        else -> null
    }

    private fun JSONObject.firstInt(vararg keys: String, defaultValue: Int): Int =
        firstNullableInt(*keys) ?: defaultValue

    private fun JSONObject.firstNullableInt(vararg keys: String): Int? {
        for (k in keys) {
            if (has(k) && !isNull(k)) {
                parseStrictInt(opt(k))?.let { return it }
            }
        }
        return null
    }

    private fun JSONObject.firstDouble(vararg keys: String, defaultValue: Double): Double {
        for (k in keys) {
            if (has(k) && !isNull(k)) return optDouble(k, defaultValue)
        }
        return defaultValue
    }

    private fun JSONObject.firstNullableDouble(vararg keys: String): Double? {
        for (k in keys) {
            if (has(k) && !isNull(k)) {
                val raw = opt(k)
                val v = when (raw) {
                    is Boolean, is JSONObject, is JSONArray, null, JSONObject.NULL -> Double.NaN
                    is Number -> raw.toDouble()
                    is String -> raw.trim().toDoubleOrNull() ?: Double.NaN
                    else -> Double.NaN
                }
                if (v.isFinite()) return v
            }
        }
        return null
    }

    private fun JSONObject.firstBool(vararg keys: String, defaultValue: Boolean): Boolean {
        for (k in keys) {
            if (has(k) && !isNull(k)) return optBoolean(k, defaultValue)
        }
        return defaultValue
    }

    private fun JSONObject.firstNullableBool(vararg keys: String): Boolean? {
        for (k in keys) {
            if (has(k) && !isNull(k)) {
                val raw = opt(k)
                if (raw is Boolean) return raw
            }
        }
        return null
    }
}
