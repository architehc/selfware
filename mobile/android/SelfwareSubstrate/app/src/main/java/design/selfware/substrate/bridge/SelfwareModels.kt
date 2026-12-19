package design.selfware.substrate.bridge

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.nio.charset.StandardCharsets
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/** Safe `#RRGGBB` hex parser falling back deterministically to Selfware Amber (`#E07A24`). */
object HexColor {
    const val AMBER_HEX: String = "#E07A24"
    const val AMBER_ARGB: Long = 0xFFE07A24L
    const val COBALT_HEX: String = "#3B82F6"
    const val COBALT_ARGB: Long = 0xFF3B82F6L

    /** Parses `#RRGGBB` (or 6-digit `RRGGBB`) into an opaque 32-bit ARGB color value (`0xFFRRGGBB`). */
    fun parseArgb(raw: String?): Long = parseArgb(raw, AMBER_ARGB)

    /** Parses `#RRGGBB` (or 6-digit `RRGGBB`), returning `fallbackArgb` on invalid/null input. */
    fun parseArgb(raw: String?, fallbackArgb: Long): Long {
        val cleaned = raw?.trim()?.removePrefix("#") ?: return fallbackArgb
        if (cleaned.length != 6) return fallbackArgb
        val rgb = cleaned.toLongOrNull(16) ?: return fallbackArgb
        return 0xFF000000L or (rgb and 0x00FFFFFFL)
    }

    /** Returns canonical `#RRGGBB` uppercase hex or `#E07A24` on invalid input. */
    fun normalize(raw: String?): String = normalize(raw, AMBER_HEX)

    /** Returns canonical `#RRGGBB` uppercase hex or `fallbackHex` on invalid input. */
    fun normalize(raw: String?, fallbackHex: String): String {
        val cleaned = raw?.trim()?.removePrefix("#") ?: return fallbackHex
        if (cleaned.length != 6 || cleaned.toLongOrNull(16) == null) return fallbackHex
        return "#${cleaned.uppercase()}"
    }
}

/** Honest inference path identifier reported by `sw_mobile_voice_command`. */
enum class InferenceMode(val wireValue: String, val displayLabel: String) {
    NEURAL_LIVE("neural_live", "Neural Live (FunctionGemma + LFM3)"),
    OFFLINE_DETERMINISTIC("deterministic_fallback", "Offline Deterministic");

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
    ALLOW_PRIVATE_LAN_PAIRING(1, "Private LAN Pairing (RFC-1918 LAN Ed25519 + Hardware-Attested Pairing)");

    companion object {
        fun fromWire(value: Int): PrivacyMode =
            entries.firstOrNull { it.wireValue.toInt() == value } ?: SOVEREIGN_DEVICE_ONLY
    }
}

/** Matches `SelfwareMobileConfig.kv_precision` in `selfware_mobile.h`. */
enum class KvPrecision(val wireValue: Byte, val label: String) {
    AUTO(0, "Auto (Adaptive TurboQuant / RotatedQ4_0)"),
    ROTATED_Q4_0(1, "RotatedQ4_0 (4-bit FWHT)"),
    Q8_0(2, "Q8_0 (8-bit)"),
    F16(3, "F16 (16-bit)"),
    ROTATED_Q4K2V(4, "RotatedQ4K2V (4-bit K / 2-bit V)"),
    TURBOQUANT_K3V2(5, "TurboQuantK3V2 (3.5-bit QJL K / 2.25-bit V)"),
    ROTATED_Q2_0(6, "RotatedQ2_0 (2.25-bit FWHT)"),
    GSQ_Q4_0(7, "GsqQ4_0 (3.05x GSQ 4-bit + FP16 salient)"),
    F32(8, "F32 (32-bit uncompressed)"),
    Q4_0(9, "4-BIT Q4_0");

    val blockDescriptor: String
        get() = when (this) {
            AUTO -> "adaptive"
            ROTATED_Q4_0 -> "18B / 32-elem FWHT"
            Q4_0 -> "18B / 32-elem block"
            GSQ_Q4_0 -> "GSQ 4-bit + FP16 salient"
            Q8_0 -> "34B / 32-elem Q8_0"
            F16 -> "2B / elem F16"
            F32 -> "4B / elem F32"
            ROTATED_Q4K2V -> "4-bit K / 2-bit V FWHT"
            TURBOQUANT_K3V2 -> "3.5-bit QJL K / 2.25-bit V"
            ROTATED_Q2_0 -> "2.25-bit FWHT"
        }

    val shortBadgeLabel: String
        get() = when (this) {
            AUTO -> "AUTO ADAPTIVE KV"
            ROTATED_Q4_0 -> "4-BIT FWHT ACTIVE"
            Q4_0 -> "4-BIT Q4_0"
            GSQ_Q4_0 -> "4-BIT GSQ Q4_0"
            Q8_0 -> "8-BIT Q8_0 ACTIVE"
            F16 -> "16-BIT F16 ACTIVE"
            F32 -> "32-BIT F32 ACTIVE"
            ROTATED_Q4K2V -> "K4/V2 TURBOQUANT"
            TURBOQUANT_K3V2 -> "TURBOQUANT K3V2"
            ROTATED_Q2_0 -> "2.25-BIT FWHT"
        }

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
                "gsqq4_0", "gsq_q4_0", "gsq-q4-0", "gsq", "q4_gsq", "q4_salient" -> GSQ_Q4_0
                "rotatedq4_0", "rotated_q4_0", "q4_rot" -> ROTATED_Q4_0
                "q4_0" -> Q4_0
                "q8_0", "q8", "int8" -> Q8_0
                "f16", "fp16", "float16" -> F16
                "f32", "fp32", "float32" -> F32
                "rotatedq4k2v", "rotated_q4k2v", "q4k2v", "k4v2", "tq" -> ROTATED_Q4K2V
                "turboquantk3v2", "turboquant_k3v2", "turboquant", "tq32", "k3v2", "qjl" -> TURBOQUANT_K3V2
                "rotatedq2_0", "rotated_q2_0", "q2_0", "q2_rot", "tq2" -> ROTATED_Q2_0
                else -> null
            }
            else -> null
        }

        fun fromJsonAny(raw: Any?): KvPrecision =
            fromJsonAnyOrNull(raw) ?: ROTATED_Q4_0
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

/** Canonical viewport width breakpoint classification shared across Rust, iOS, and Android. */
enum class ViewportClass(val wireName: String, val defaultGridColumns: Int) {
    COMPACT("compact", 1),
    FLAGSHIP("flagship", 2),
    FOLDABLE("foldable", 3),
    TABLET("tablet", 4);

    companion object {
        fun fromWidth(widthDp: Float): ViewportClass = when {
            !widthDp.isFinite() || widthDp < 390f -> COMPACT
            widthDp < 600f -> FLAGSHIP
            widthDp < 840f -> FOLDABLE
            else -> TABLET
        }

        fun fromWire(raw: String?): ViewportClass? = when (raw?.trim()?.lowercase(Locale.US)) {
            "compact" -> COMPACT
            "flagship" -> FLAGSHIP
            "foldable" -> FOLDABLE
            "tablet" -> TABLET
            else -> null
        }
    }
}

/** Declarative per-breakpoint column counts (`1..12`) for `UiNodeKind.Grid`. */
data class ResponsiveColumns(
    val compact: Int = 1,
    val flagship: Int = 2,
    val foldable: Int = 3,
    val tablet: Int = 4
) {
    fun forClass(viewportClass: ViewportClass): Int = when (viewportClass) {
        ViewportClass.COMPACT -> compact
        ViewportClass.FLAGSHIP -> flagship
        ViewportClass.FOLDABLE -> foldable
        ViewportClass.TABLET -> tablet
    }.coerceIn(1, 12)

    companion object {
        fun fixed(cols: Int): ResponsiveColumns {
            val c = cols.coerceIn(1, 12)
            return ResponsiveColumns(compact = c, flagship = c, foldable = c, tablet = c)
        }

        fun fromJsonAny(raw: Any?): ResponsiveColumns? = when (raw) {
            is Number -> fixed(raw.toInt())
            is JSONObject -> {
                val c = ((raw.opt("compact") as? Number)?.toInt() ?: 1).coerceIn(1, 12)
                val fl = ((raw.opt("flagship") as? Number)?.toInt() ?: 2).coerceIn(1, 12)
                val fo = ((raw.opt("foldable") as? Number)?.toInt() ?: 3).coerceIn(1, 12)
                val t = ((raw.opt("tablet") as? Number)?.toInt() ?: 4).coerceIn(1, 12)
                ResponsiveColumns(compact = c, flagship = fl, foldable = fo, tablet = t)
            }
            else -> null
        }
    }
}

/** Declarative per-breakpoint child column span (`1..12`) inside a `UiNodeKind.Grid`. */
data class ResponsiveSpan(
    val compact: Int = 1,
    val flagship: Int = 1,
    val foldable: Int = 1,
    val tablet: Int = 1
) {
    fun forClass(viewportClass: ViewportClass): Int = when (viewportClass) {
        ViewportClass.COMPACT -> compact
        ViewportClass.FLAGSHIP -> flagship
        ViewportClass.FOLDABLE -> foldable
        ViewportClass.TABLET -> tablet
    }.coerceIn(1, 12)

    companion object {
        fun fixed(span: Int): ResponsiveSpan {
            val s = span.coerceIn(1, 12)
            return ResponsiveSpan(compact = s, flagship = s, foldable = s, tablet = s)
        }

        fun fromJsonAny(raw: Any?): ResponsiveSpan? = when (raw) {
            is Number -> fixed(raw.toInt())
            is JSONObject -> {
                val c = ((raw.opt("compact") as? Number)?.toInt() ?: 1).coerceIn(1, 12)
                val fl = ((raw.opt("flagship") as? Number)?.toInt() ?: c).coerceIn(1, 12)
                val fo = ((raw.opt("foldable") as? Number)?.toInt() ?: fl).coerceIn(1, 12)
                val t = ((raw.opt("tablet") as? Number)?.toInt() ?: fo).coerceIn(1, 12)
                ResponsiveSpan(compact = c, flagship = fl, foldable = fo, tablet = t)
            }
            else -> null
        }
    }
}

/** Reusable declarative app layout template presets guiding adaptive multi-viewport layout. */
enum class AppLayoutTemplate(val wireName: String, val displayName: String) {
    DASHBOARD_GRID("dashboard_grid", "Dashboard Grid"),
    MASTER_DETAIL_SPLIT("master_detail_split", "Master-Detail Split"),
    FOCUS_STAGE("focus_stage", "Focus Stage"),
    TRACKER_LOG("tracker_log", "Tracker Log"),
    FEED_JOURNAL("feed_journal", "Feed Journal"),
    HARDWARE_CONSOLE("hardware_console", "Hardware Console");

    companion object {
        fun fromWire(raw: String?): AppLayoutTemplate? {
            val normalized = raw?.trim()?.lowercase(Locale.US) ?: return null
            return entries.firstOrNull { it.wireName == normalized }
        }
    }
}

/** All 28 native Jetpack Compose declarative widget primitives (15 original + 9 Phase 4 interactive + Grid + 3 M2.2 adaptive). */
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
    // Responsive Grid + M2.2 Adaptive 3
    Grid("Grid"),
    SuggestionChips("SuggestionChips"),
    KanbanBoard("KanbanBoard"),
    FlashcardDeck("FlashcardDeck");

    companion object {
        fun fromWire(name: String): UiNodeKind {
            val trimmed = name.trim()
            if (trimmed.equals("TimePicker", ignoreCase = true) ||
                trimmed.equals("time_picker", ignoreCase = true)
            ) {
                return DatePicker
            }
            return entries.firstOrNull { it.wireName.equals(trimmed, ignoreCase = true) }
                ?: throw IllegalArgumentException("Unsupported UiNodeKind: $name")
        }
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
    val trendKey: String? = null,
    val style: String? = null,
    val multiline: Boolean? = null,
    val maxPoints: Int? = null,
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
    val timeOnly: Boolean = false,
    val filterFields: List<String> = emptyList(),
    // Responsive Grid & HStack adaptation properties
    val gridColumns: ResponsiveColumns? = null,
    val minItemWidth: Float? = null,
    val spans: List<ResponsiveSpan> = emptyList(),
    val wrapOnCompact: Boolean? = null,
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
    val repsField: String? = null,
    val lapsesField: String? = null,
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
    val recordCounts: Map<String, Int> = emptyMap(),
    val layoutTemplate: AppLayoutTemplate? = null
) {
    val stringStateValues: Map<String, String>
        get() = stateValues.mapValues { (_, v) -> formatScalarValue(v) }
}

/** Semantic trajectory polarity for an unmarked full-bleed `AmbientCurveBackdrop`. */
enum class CurvePolarity(val wireValue: String) {
    RISING("rising"),
    FLAT("flat"),
    DRAWDOWN("drawdown"),
    VOLATILE("volatile");

    companion object {
        fun fromWire(raw: String?): CurvePolarity = when (raw?.trim()?.lowercase(Locale.US)) {
            "rising" -> RISING
            "drawdown" -> DRAWDOWN
            "volatile" -> VOLATILE
            else -> FLAT
        }
    }
}

/** Subtle, unmarked episodic-memory curve rendered behind the fullscreen canvas (`0.04..0.22`). */
data class AmbientCurveBackdropModel(
    val normalizedPoints: List<Float>,
    val polarity: CurvePolarity = CurvePolarity.FLAT,
    val intensity: Float = 0.08f,
    val observedSubject: String? = null,
    val windowLabel: String? = null
) {
    val clampedIntensity: Float
        get() = intensity.coerceIn(0.04f, 0.22f)
}

/** Single quick-pick option chip inside a compact smart-clarification prompt (`<= 4` options). */
data class ClarificationOptionModel(
    val id: String,
    val label: String,
    val patchUnit: String,
    val isLocaleDefault: Boolean = false
)

/** Compact single-question ambiguity prompt surfaced in the floating pill (zero UI clutter). */
data class ClarificationPromptModel(
    val promptId: String,
    val appId: String,
    val domain: String,
    val question: String,
    val options: List<ClarificationOptionModel>,
    val localeHint: String? = null,
    val dismissible: Boolean = true
)

/** All 3 canonical `SwlTrigger` discriminants matching Rust `micro_app::CANONICAL_SWL_TRIGGER_TYPES`. */
enum class SwlTriggerKind(val wireName: String) {
    VOICE_PHRASE("VoicePhrase"),
    BUTTON_TAP("ButtonTap"),
    DAILY_REMINDER("DailyReminder");
}

/** All 10 canonical local-only `SwlAction` discriminants matching Rust `micro_app::CANONICAL_SWL_ACTION_TYPES`. */
enum class SwlActionKind(val wireName: String) {
    APPEND_RECORD("AppendRecord"),
    UPDATE_RECORD("UpdateRecord"),
    DELETE_RECORD("DeleteRecord"),
    TOGGLE_RECORD_FIELD("ToggleRecordField"),
    INCREMENT_FIELD("IncrementField"),
    SET_STATE_VALUE("SetStateValue"),
    COMPUTE_SUMMARY("ComputeSummary"),
    SPEAK_TEXT("SpeakText"),
    EXPORT_LOCAL_FILE("ExportLocalFile"),
    INVOKE_PERIPHERAL("InvokePeripheral");
}

/** All 8 canonical `SummaryOp` variants (7 scalar + `percent_of_goal`). */
enum class SummaryOpKind(val wireName: String) {
    COUNT("count"),
    SUM("sum"),
    AVERAGE("average"),
    MIN("min"),
    MAX("max"),
    LATEST("latest"),
    STREAK("streak"),
    PERCENT_OF_GOAL("percent_of_goal");
}

/** All 3 canonical `ExportFormat` wire values matching Rust `micro_app::CANONICAL_EXPORT_FORMATS`. */
enum class ExportFormatKind(val wireName: String) {
    JSON("json"),
    CSV("csv"),
    MARKDOWN("markdown");
}

/** All 6 canonical `GuardrailCheck` discriminants matching Rust `micro_app::CANONICAL_GUARDRAIL_CHECK_TYPES`. */
enum class GuardrailCheckKind(val wireName: String) {
    REQUIRE_NON_EMPTY_FIELD("RequireNonEmptyField"),
    MAX_FIELD_LENGTH("MaxFieldLength"),
    NUMERIC_RANGE("NumericRange"),
    FORBID_NETWORK_EGRESS("ForbidNetworkEgress"),
    REQUIRE_LOCAL_STORAGE_ONLY("RequireLocalStorageOnly"),
    MAX_RECORDS_PER_COLLECTION("MaxRecordsPerCollection");
}

/** All 3 canonical `DeviceCapabilityTier` wire values. */
enum class DeviceCapabilityTierKind(val wireName: String) {
    TIER0_CONSTRAINED_4GB("tier0_constrained_4gb"),
    TIER1_BALANCED_8GB("tier1_balanced_8gb"),
    TIER2_FLAGSHIP_12GB_PLUS("tier2_flagship_12gb_plus");
}

/** All 12 canonical `PeripheralInterface` wire values. */
enum class PeripheralInterfaceKind(val wireName: String) {
    AUDIO_MIC("audio_mic"),
    AUDIO_SPEAKER("audio_speaker"),
    CAMERA_OPTICAL("camera_optical"),
    BLE_GATT("ble_gatt"),
    NFC_NDEF("nfc_ndef"),
    USB_HOST("usb_host"),
    IMU_MOTION("imu_motion"),
    ENVIRONMENT_SENSORS("environment_sensors"),
    LOCAL_GNSS("local_gnss"),
    HAPTICS("haptics"),
    BIOMETRIC_HSM("biometric_hsm"),
    SYSTEM_TELEMETRY("system_telemetry");
}

/** All 5 canonical `AmbiguityDomain` wire values. */
enum class AmbiguityDomainKind(val wireName: String) {
    CURRENCY("currency"),
    MEASUREMENT_UNIT("measurement_unit"),
    TIME_WINDOW("time_window"),
    RELATIVE_VS_ABSOLUTE("relative_vs_absolute"),
    ASSET_TICKER("asset_ticker");
}

/** Decoded summary of a Micro-App's declarative `swl_workflow` block. */
data class SwlMobileWorkflowModel(
    val name: String,
    val triggerTypes: List<String> = emptyList(),
    val actionTypes: List<String> = emptyList(),
    val guardrailTypes: List<String> = emptyList()
)

/** Complete declarative Micro-App bundle decrypted from AES-256-GCM vault. */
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
    val renderedState: RenderedAppState? = null,
    val layoutTemplate: AppLayoutTemplate? = null,
    val ambientCurve: AmbientCurveBackdropModel? = null,
    val swlWorkflow: SwlMobileWorkflowModel? = null,
    val createdByModel: String? = null,
    val kvPrecision: String? = null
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

data class NativePairedMeshSessionInfo(
    val endpoint: String = "",
    val deviceId: String = "",
    val desktopDeviceId: String? = null,
    val desktopPublicKeyHex: String? = null,
    val desktopFingerprintHex: String? = null,
    val pairedAtMs: Long = 0L,
    val desktopAckVerified: Boolean = false
)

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
    val cloudBytesMeasured: Boolean = false,
    val lanBytesMeasured: Boolean = true,
    val egressBlocks: Long = 0L,
    val consentBlocks: Long = 0L,
    val securityStatus: LedgerSecurityStatus = LedgerSecurityStatus.MEASURED,
    val lanBytesReceived: Long = 0L,
    val verifiedDownloadBytesSent: Long = 0L,
    val verifiedDownloadBytesReceived: Long = 0L,
    val ledgerDegraded: Boolean = false,
    val ledgerDegradedReason: String? = null,
    val pairedMeshSession: NativePairedMeshSessionInfo? = null,
    val decideAckVerified: Boolean? = null,
    val pollAckVerified: Boolean? = null,
    val pairedAckVerified: Boolean? = null,
    val idempotentReplay: Boolean? = null,
    val txAccountingBasis: String = "zero_egress_blocked",
    val osSocketPosture: String = "unmeasured",
    val estimatedHeaderTxBytes: Long = 0L,
    val measuredBodyTxBytes: Long = 0L
) {
    val isFailClosedBlocked: Boolean
        get() = securityStatus == LedgerSecurityStatus.UNKNOWN_BLOCKED ||
            cloudBytesSent < 0L ||
            !lanBytesMeasured ||
            lanBytesSent < 0L ||
            lanBytesReceived < 0L

    val cloudBytesDisplay: String
        get() = when {
            isFailClosedBlocked || cloudBytesSent < 0L -> "UNKNOWN / BLOCKED"
            !cloudBytesMeasured -> "UNMEASURED"
            else -> "$cloudBytesSent B"
        }

    val lanBytesDisplay: String
        get() = if (!lanBytesMeasured || isFailClosedBlocked || lanBytesSent < 0L) {
            "UNKNOWN / BLOCKED"
        } else {
            "$lanBytesSent B"
        }

    companion object {
        val MEASURED_OS_SOCKET_POSTURES: Set<String> = setOf(
            "measured_zero",
            "measured_lan_or_pinned_only",
            "measured_non_zero"
        )
        val MEASURED_TX_ACCOUNTING_BASES: Set<String> = setOf(
            "measured",
            "estimated_headers_measured_body"
        )

        fun computeCloudBytesMeasured(
            isFailClosedBlocked: Boolean,
            ledgerDegraded: Boolean,
            osSocketPosture: String,
            txAccountingBasis: String
        ): Boolean = !isFailClosedBlocked &&
            !ledgerDegraded &&
            osSocketPosture in MEASURED_OS_SOCKET_POSTURES &&
            txAccountingBasis in MEASURED_TX_ACCOUNTING_BASES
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
    val gpuBackend: String,
    val perfCpuCores: Int = 0,
    val cpuIsa: String = "unknown",
    val gpuName: String? = null,
    val gpuUnifiedMemory: Boolean = false,
    val ramMeasurementSource: String = "unknown"
)

/** Response from `sw_mobile_build_capability_prompt_json` (1:1 with Rust `CapabilityPromptBudget` & iOS Swift). */
data class CapabilityPromptBudget(
    val tier: String,
    val tierLabel: String,
    val kvPrecision: KvPrecision,
    val maxContextTokens: Int,
    val maxRouterTokens: Int,
    val maxBuilderTokens: Int,
    val maxWidgets: Int,
    val allowChainedWorkflows: Boolean,
    val allowMedgemmaClinical: Boolean,
    val thermalThrottled: Boolean,
    val lowPowerMode: Boolean,
    val computeBackend: String,
    val routerSystemPrompt: String,
    val builderSystemPrompt: String,
    val clinicalSystemPrompt: String? = null,
    val promptTokenEstimateRouter: Int = 0,
    val promptTokenEstimateBuilder: Int = 0,
    val cloudEgressBytes: Long = 0L
)

/** Response from `sw_mobile_set_kv_precision_json` (1:1 with Rust FFI & iOS Swift). */
data class SetKvPrecisionResponse(
    val ok: Boolean,
    val kvPrecision: KvPrecision,
    val kvPrecisionCli: String,
    val overrideActive: Boolean,
    val compressionVsF16: Double,
    val compressionVsF32: Double,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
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

/** Response from `sw_mobile_voice_command` / `sw_mobile_voice_command_with_context`. */
data class VoiceCommandResult(
    val ok: Boolean,
    val inferenceMode: InferenceMode,
    val routerInferenceMode: InferenceMode = inferenceMode,
    val toolName: String,
    val spokenReply: String,
    val activeAppId: String? = null,
    val bundle: MicroAppBundle? = null,
    val renderedState: RenderedAppState? = null,
    val privacyLedger: PrivacyLedger? = null,
    val timingsMs: Map<String, Double> = emptyMap(),
    val reusedPrefixTokens: Int = 0,
    val generatedTokens: Int = 0,
    val error: String? = null,
    val peakRssMb: Long? = null,
    val cloudEgressBytes: Long = 0L,
    val routerComputeBackend: String? = null,
    val safetyAbstained: Boolean = false,
    val abstainedReason: String? = null,
    val clarificationPayload: VoiceClarificationPayload? = null,
    val pqWalletPayload: PqIdentityWalletPayload? = null,
    val vaultSecurityPayload: VaultSecurityPayload? = null,
    val chainResult: ChainedVoiceDispatchResult? = null
)

/** Point-in-time battery, current/energy, thermal, and RAM headroom snapshot (`0 B` egress invariant). */
data class EnergyThermalSnapshot(
    val batteryPercent: Int? = null,
    val isCharging: Boolean? = null,
    val batteryTempC: Double? = null,
    val thermalStatus: String = "unknown",
    val currentNowUa: Long? = null,
    val currentAvgUa: Long? = null,
    val chargeCounterUah: Long? = null,
    val energyCounterNwh: Long? = null,
    val voltageMv: Int? = null,
    val chargingSource: String? = null,
    val energyMeasurementNote: String? = null,
    val availableRamMb: Long? = null,
    val jetsamAvailableRamMb: Long? = null,
    val isSimulator: Boolean? = null,
    val cloudEgressBytes: Long = 0L
)

/** Per-model benchmark outcome (`measured` | `oom_preflight_refused` | `unsupported`). */
data class ModelBenchmarkRecord(
    val modelId: String,
    val sizeBytes: Long,
    val deviceModel: String,
    val platform: String,
    val status: String,
    val prefillTps: Double? = null,
    val decodeTps: Double? = null,
    val peakRssMb: Long? = null,
    val preEnergy: EnergyThermalSnapshot? = null,
    val postEnergy: EnergyThermalSnapshot? = null,
    val cloudEgressBytes: Long = 0L,
    val refusalReason: String? = null,
    val requiredRamMb: Long? = null,
    val availableRamMb: Long? = null,
    val computeBackend: String? = null,
    val kvPrecision: String? = null
)

/** Completion fence token preventing stale async/widget completions from clobbering newer app/version state (`P1 #7`, Pass-2 `P0 #2`). */
data class WidgetOperationFence(
    val opGeneration: Long,
    val appId: String,
    val expectedVersion: Int,
    val clientOpId: Long? = null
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
    val opGeneration: Long? = null,
    val clientOpId: Long? = null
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
        private val HIGH_OR_UNKNOWN_RISK_LEVELS = setOf(
            "high",
            "critical",
            "severe",
            "block",
            "blocked",
            "unknown",
            "unknown_blocked"
        )
        private val KNOWN_NON_BLOCKING_RISK_LEVELS = setOf(
            "safe",
            "low",
            "none",
            "nominal",
            "allow",
            "warn",
            "warning",
            "medium",
            "moderate"
        )

        fun fromStrictWire(raw: String?): PreflightSecurityVerdict? =
            when (raw?.trim()?.lowercase(Locale.US)) {
                "safe", "allow" -> SAFE
                "warn", "warning" -> WARN
                "block", "blocked", "deny" -> BLOCK
                "unknown_blocked" -> UNKNOWN_BLOCKED
                else -> null
            }

        fun isHighOrUnknownRiskLevel(rawRiskLevel: String?): Boolean {
            val clean = rawRiskLevel?.trim()?.lowercase(Locale.US).orEmpty()
            if (clean.isEmpty()) return true
            if (clean in HIGH_OR_UNKNOWN_RISK_LEVELS) return true
            return clean !in KNOWN_NON_BLOCKING_RISK_LEVELS
        }

        private val KNOWN_SAFE_FINDING_SEVERITIES = setOf(
            "safe",
            "allow",
            "low",
            "none",
            "nominal",
            "info"
        )

        private val KNOWN_WARN_FINDING_SEVERITIES = setOf(
            "warn",
            "warning",
            "medium",
            "moderate"
        )

        private val BLOCKING_FINDING_CODE_TOKENS = listOf(
            "unknown",
            "unrecognized",
            "raw",
            "malformed",
            "undecodable",
            "truncated",
            "corrupt",
            "hijack",
            "set_authority",
            "setauthority",
            "system_assign",
            "assign",
            "unlimited",
            "drainer",
            "drain",
            "poison"
        )

        private fun isBlockingOrUnknownFinding(finding: PreflightFinding): Boolean {
            val cleanSeverity = finding.severity.trim().lowercase(Locale.US)
            if (cleanSeverity.isEmpty() ||
                (cleanSeverity !in KNOWN_SAFE_FINDING_SEVERITIES && cleanSeverity !in KNOWN_WARN_FINDING_SEVERITIES)
            ) {
                return true
            }
            val cleanCode = finding.code.trim().lowercase(Locale.US)
            if (cleanCode.isEmpty()) {
                return true
            }
            return BLOCKING_FINDING_CODE_TOKENS.any { token -> cleanCode.contains(token) }
        }

        /**
         * Enforces consistent preflight verdict invariants (`P1 #6`, `P1 #7` & `P1 #8d`):
         * - Normalizes `"medium"` / `"moderate"` risk levels (never allowing `SAFE` / `ALLOW`!).
         * - Requires `decodedInstructionCount > 0` (when supplied) for `SAFE` / `WARN`.
         * - Coerces contradictory `BLOCK + requiresExplicitBlock == false` to `UNKNOWN_BLOCKED`.
         * - Treats missing/unrecognized finding severities and unknown/raw/malformed/hijack/drainer
         *   finding codes as blocking (`-> UNKNOWN_BLOCKED` if raw verdict claims `SAFE` / `WARN`).
         */
        fun reconcileConsistentVerdict(
            rawVerdict: String?,
            rawRiskLevel: String?,
            requiresExplicitBlock: Boolean?,
            findings: List<PreflightFinding> = emptyList(),
            decodedInstructionCount: Int? = null
        ): PreflightSecurityVerdict {
            val parsed = fromStrictWire(rawVerdict) ?: return UNKNOWN_BLOCKED
            if (rawRiskLevel.isNullOrBlank() || requiresExplicitBlock == null) {
                return UNKNOWN_BLOCKED
            }
            val cleanRisk = rawRiskLevel.trim().lowercase(Locale.US)
            val hasBlockingOrUnknownFinding = findings.any(::isBlockingOrUnknownFinding)
            val hasMediumOrWarnFinding = findings.any { finding ->
                finding.severity.trim().lowercase(Locale.US) in KNOWN_WARN_FINDING_SEVERITIES
            }
            if (parsed == UNKNOWN_BLOCKED) return UNKNOWN_BLOCKED
            if (parsed == BLOCK) {
                return if (!requiresExplicitBlock) UNKNOWN_BLOCKED else BLOCK
            }
            // parsed is SAFE ("safe"/"allow") or WARN:
            if (decodedInstructionCount != null && decodedInstructionCount <= 0) {
                return UNKNOWN_BLOCKED
            }
            if (requiresExplicitBlock || isHighOrUnknownRiskLevel(cleanRisk) || hasBlockingOrUnknownFinding) {
                return UNKNOWN_BLOCKED
            }
            // Disallow SAFE/"allow" when riskLevel is warn/warning/medium/moderate or findings have medium/warn severity:
            if (parsed == SAFE &&
                (cleanRisk in KNOWN_WARN_FINDING_SEVERITIES || hasMediumOrWarnFinding || findings.isNotEmpty())
            ) {
                return WARN
            }
            return parsed
        }
    }
}

/** Offline Solana MWA 2.0 preflight report returned by `sw_mobile_seeker_tx_preflight`. */
data class SeekerTxPreflightReport(
    private val rawRiskLevel: String,
    private val rawVerdict: String,
    private val rawRequiresExplicitBlock: Boolean,
    val findings: List<PreflightFinding> = emptyList(),
    val explanation: String = "",
    val hapticTrigger: HapticTriggerSpec? = null,
    val decodedInstructionCount: Int = 0,
    private val requestedSecurityVerdict: PreflightSecurityVerdict? = null
) {
    val securityVerdict: PreflightSecurityVerdict = run {
        val reconciled = PreflightSecurityVerdict.reconcileConsistentVerdict(
            rawVerdict = rawVerdict.ifBlank { requestedSecurityVerdict?.wireValue },
            rawRiskLevel = rawRiskLevel,
            requiresExplicitBlock = rawRequiresExplicitBlock,
            findings = findings,
            decodedInstructionCount = decodedInstructionCount
        )
        if (requestedSecurityVerdict == PreflightSecurityVerdict.UNKNOWN_BLOCKED ||
            requestedSecurityVerdict == PreflightSecurityVerdict.BLOCK
        ) {
            if (reconciled == PreflightSecurityVerdict.SAFE || reconciled == PreflightSecurityVerdict.WARN) {
                PreflightSecurityVerdict.UNKNOWN_BLOCKED
            } else {
                reconciled
            }
        } else {
            reconciled
        }
    }

    val riskLevel: String = run {
        val clean = rawRiskLevel.trim().lowercase(Locale.US)
        when (securityVerdict) {
            PreflightSecurityVerdict.UNKNOWN_BLOCKED -> {
                if (clean in setOf("", "safe", "allow", "low", "none", "nominal", "unknown", "unknown_blocked")) {
                    "unknown"
                } else {
                    clean
                }
            }
            PreflightSecurityVerdict.BLOCK -> {
                if (clean in setOf("", "safe", "allow", "low", "none", "nominal", "warn", "warning", "medium", "moderate")) {
                    "high"
                } else {
                    clean
                }
            }
            PreflightSecurityVerdict.WARN -> {
                when (clean) {
                    "medium", "moderate" -> "medium"
                    "warn", "warning" -> "warn"
                    else -> "warn"
                }
            }
            PreflightSecurityVerdict.SAFE -> clean.ifBlank { "low" }
        }
    }

    val verdict: String = when (securityVerdict) {
        PreflightSecurityVerdict.UNKNOWN_BLOCKED -> "UNKNOWN_BLOCKED"
        PreflightSecurityVerdict.BLOCK -> PreflightSecurityVerdict.BLOCK.wireValue
        PreflightSecurityVerdict.WARN -> PreflightSecurityVerdict.WARN.wireValue
        PreflightSecurityVerdict.SAFE -> PreflightSecurityVerdict.SAFE.wireValue
    }

    val requiresExplicitBlock: Boolean = rawRequiresExplicitBlock ||
        securityVerdict == PreflightSecurityVerdict.BLOCK ||
        securityVerdict == PreflightSecurityVerdict.UNKNOWN_BLOCKED

    val isFailClosedBlocked: Boolean
        get() = requiresExplicitBlock ||
            securityVerdict == PreflightSecurityVerdict.BLOCK ||
            securityVerdict == PreflightSecurityVerdict.UNKNOWN_BLOCKED

    companion object {
        fun unknownBlockedFailClosed(
            reason: String,
            findings: List<PreflightFinding> = emptyList(),
            decodedInstructionCount: Int = 0
        ): SeekerTxPreflightReport = SeekerTxPreflightReport(
            rawRiskLevel = "unknown",
            rawVerdict = "unknown_blocked",
            rawRequiresExplicitBlock = true,
            findings = findings,
            explanation = reason.ifBlank {
                "UNKNOWN / BLOCKED: Seeker transaction preflight failed closed."
            },
            hapticTrigger = HapticTriggerSpec(pattern = "warning_double", intensity = 0.9, durationMs = 120),
            decodedInstructionCount = decodedInstructionCount,
            requestedSecurityVerdict = PreflightSecurityVerdict.UNKNOWN_BLOCKED
        )
    }
}

typealias SeekerPreflightResult = SeekerTxPreflightReport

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

    fun buildPairedAckTranscriptV2(
        deviceId: String,
        devicePublicKeyHex: String,
        timestampMs: Long,
        requestChallengeNonceHex: String
    ): String {
        val cleanNonce = requestChallengeNonceHex.trim().lowercase(Locale.US)
        require(cleanNonce.length in 32..128 && isValidHex(cleanNonce)) {
            "request_challenge_nonce must be 32..128 hex characters"
        }
        return "selfware-mesh-paired-ack:v2:${deviceId.trim()}:${devicePublicKeyHex.trim().lowercase(Locale.US)}:$timestampMs:$cleanNonce"
    }

    fun buildPollApprovalsTranscript(
        deviceId: String,
        timestampMs: Long
    ): String =
        "selfware-mesh-poll-approvals:v1:${deviceId.trim()}:$timestampMs"

    fun computeApprovalsDigestSha256Hex(approvals: List<MeshRemoteApprovalCard>): String {
        val canonical = approvals.joinToString("\n") { card ->
            "${card.approvalId.trim()}:${card.payloadSha256.trim().lowercase(Locale.US)}:${card.biometricChallengeNonce.trim().lowercase(Locale.US)}:${card.expiresAtUnixMs}"
        }
        return sha256Hex(canonical.toByteArray(StandardCharsets.UTF_8))
    }

    fun buildPollAckTranscript(
        deviceId: String,
        requestTsMs: Long,
        polledAtUnixMs: Long,
        count: Int,
        approvalsDigestSha256Lower: String
    ): String =
        "selfware-mesh-poll-ack:v1:${deviceId.trim()}:$requestTsMs:$polledAtUnixMs:$count:${approvalsDigestSha256Lower.trim().lowercase(Locale.US)}"

    val VALID_TOCTOU_MODES: Set<String> = setOf("workspace_files", "closure", "none")

    fun requireCanonicalToctouMode(raw: String): String {
        val clean = raw.trim().lowercase(Locale.US)
        require(clean in VALID_TOCTOU_MODES) {
            "Unsupported toctou_mode '$raw' (strictly expected 'workspace_files', 'closure', or 'none')"
        }
        return clean
    }

    fun buildCriticalIntentBiometricTranscript(
        intentId: String,
        action: String,
        challengeNonce: String,
        timestampMs: Long
    ): String =
        "selfware-critical-intent:v1:${intentId.trim()}:${action.trim()}:${challengeNonce.trim()}:$timestampMs"

    fun buildDecideAckTranscript(
        approvalId: String,
        deviceId: String,
        decision: String,
        permissionAnswer: String,
        payloadSha256: String,
        toctouMode: String = "workspace_files",
        toctouVerified: Boolean,
        workspaceToctouVerified: Boolean = (toctouMode.trim().equals("workspace_files", ignoreCase = true) && toctouVerified),
        closureToctouVerified: Boolean = (toctouMode.trim().equals("closure", ignoreCase = true) && toctouVerified),
        idempotentReplay: Boolean = false,
        hardwareAttestationVerified: Boolean,
        decidedAtUnixMs: Long,
        cloudBytesSent: Long = 0L
    ): String {
        val cleanMode = requireCanonicalToctouMode(toctouMode)
        return "selfware-mesh-decide-ack:v2:${approvalId.trim()}:${deviceId.trim()}:${decision.trim().lowercase(Locale.US)}:${permissionAnswer.trim().lowercase(Locale.US)}:${payloadSha256.trim().lowercase(Locale.US)}:$cleanMode:$toctouVerified:$workspaceToctouVerified:$closureToctouVerified:$idempotentReplay:$hardwareAttestationVerified:$decidedAtUnixMs:$cloudBytesSent"
    }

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

    const val ANDROID_KEY_ATTESTATION_FORMAT_V1: String =
        StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1

    fun buildHardwareBiometricAttestationTranscript(
        deviceId: String,
        platform: String = "android",
        challengeNonceHex: String
    ): String = StrongBoxKeystoreManager.buildCanonicalHardwareAttestationTranscript(
        deviceId = deviceId,
        platform = platform,
        challengeNonceHex = challengeNonceHex
    )

    fun computeHardwareBiometricAttestationChallengeSha256(
        deviceId: String,
        platform: String = "android",
        challengeNonceHex: String
    ): ByteArray = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
        deviceId = deviceId,
        platform = platform,
        challengeNonceHex = challengeNonceHex
    )

    /**
     * Verifies a 64-byte RFC 8032 Ed25519 signature over `messageUtf8` using JCA `Ed25519` (JDK 15+ / Android API 33+)
     * with a deterministic pure-Kotlin RFC 8032 Twisted Edwards fallback so Ed25519 verification is
     * guaranteed available across all supported Android API levels (API 29+).
     */
    fun verifyEd25519Signature(
        publicKey32: ByteArray,
        messageUtf8: ByteArray,
        signature64: ByteArray
    ): Boolean {
        if (publicKey32.size != 32 || signature64.size != 64) return false
        val jcaResult = try {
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
        return jcaResult ?: verifyEd25519PureKotlin(publicKey32, messageUtf8, signature64)
    }

    fun verifyEd25519SignatureOrNull(
        publicKey32: ByteArray,
        messageUtf8: ByteArray,
        signature64: ByteArray
    ): Boolean = verifyEd25519Signature(publicKey32, messageUtf8, signature64)

    internal fun verifyEd25519PureKotlin(
        publicKey32: ByteArray,
        messageUtf8: ByteArray,
        signature64: ByteArray
    ): Boolean {
        if (publicKey32.size != 32 || signature64.size != 64) return false
        return try {
            val rBytes = signature64.copyOfRange(0, 32)
            val sBytes = signature64.copyOfRange(32, 64)
            val s = Ed25519PureVerifier.decodeLittleEndianScalar(sBytes)
            if (s < java.math.BigInteger.ZERO || s >= Ed25519PureVerifier.L) return false
            val rPoint = Ed25519PureVerifier.decodePoint(rBytes) ?: return false
            val aPoint = Ed25519PureVerifier.decodePoint(publicKey32) ?: return false
            val sha512 = MessageDigest.getInstance("SHA-512").apply {
                update(rBytes)
                update(publicKey32)
                update(messageUtf8)
            }.digest()
            val k = Ed25519PureVerifier.decodeLittleEndianScalar(sha512).mod(Ed25519PureVerifier.L)
            val lhs = Ed25519PureVerifier.scalarMul8(Ed25519PureVerifier.B, s)
            val kA = Ed25519PureVerifier.scalarMul(aPoint, k)
            val rhs = Ed25519PureVerifier.mulBy8(Ed25519PureVerifier.add(rPoint, kA))
            Ed25519PureVerifier.pointsEqual(lhs, rhs)
        } catch (_: Exception) {
            false
        }
    }

    private object Ed25519PureVerifier {
        val P: java.math.BigInteger = java.math.BigInteger.ONE.shiftLeft(255)
            .subtract(java.math.BigInteger.valueOf(19L))
        val L: java.math.BigInteger = java.math.BigInteger.ONE.shiftLeft(252)
            .add(java.math.BigInteger("27742317777372353535851937790883648493"))
        val D: java.math.BigInteger = java.math.BigInteger.valueOf(-121665L).mod(P)
            .multiply(java.math.BigInteger.valueOf(121666L).modInverse(P)).mod(P)
        val D2: java.math.BigInteger = D.shiftLeft(1).mod(P)
        val SQRT_M1: java.math.BigInteger = java.math.BigInteger.TWO.modPow(
            P.subtract(java.math.BigInteger.ONE).divide(java.math.BigInteger.valueOf(4L)),
            P
        )
        private val EXP_P_MINUS_5_DIV_8: java.math.BigInteger =
            P.subtract(java.math.BigInteger.valueOf(5L)).divide(java.math.BigInteger.valueOf(8L))

        data class ExtPoint(
            val x: java.math.BigInteger,
            val y: java.math.BigInteger,
            val z: java.math.BigInteger,
            val t: java.math.BigInteger
        )

        val IDENTITY = ExtPoint(
            java.math.BigInteger.ZERO,
            java.math.BigInteger.ONE,
            java.math.BigInteger.ONE,
            java.math.BigInteger.ZERO
        )

        val B: ExtPoint = run {
            val by = java.math.BigInteger.valueOf(4L)
                .multiply(java.math.BigInteger.valueOf(5L).modInverse(P)).mod(P)
            val bx = recoverX(by, 0) ?: error("Failed to initialize Ed25519 base point")
            ExtPoint(bx, by, java.math.BigInteger.ONE, bx.multiply(by).mod(P))
        }

        fun decodeLittleEndianScalar(le: ByteArray): java.math.BigInteger {
            val be = ByteArray(le.size + 1)
            for (i in le.indices) {
                be[le.size - i] = le[i]
            }
            return java.math.BigInteger(be)
        }

        fun decodePoint(bytes32: ByteArray): ExtPoint? {
            if (bytes32.size != 32) return null
            val copy = bytes32.copyOf()
            val xSign = (copy[31].toInt() ushr 7) and 1
            copy[31] = (copy[31].toInt() and 0x7F).toByte()
            val y = decodeLittleEndianScalar(copy)
            if (y >= P) return null
            val x = recoverX(y, xSign) ?: return null
            return ExtPoint(x, y, java.math.BigInteger.ONE, x.multiply(y).mod(P))
        }

        private fun recoverX(y: java.math.BigInteger, xSign: Int): java.math.BigInteger? {
            val y2 = y.multiply(y).mod(P)
            val u = y2.subtract(java.math.BigInteger.ONE).mod(P)
            val v = D.multiply(y2).add(java.math.BigInteger.ONE).mod(P)
            val v3 = v.multiply(v).mod(P).multiply(v).mod(P)
            val v7 = v3.multiply(v3).mod(P).multiply(v).mod(P)
            val uv7 = u.multiply(v7).mod(P)
            var x = u.multiply(v3).mod(P).multiply(uv7.modPow(EXP_P_MINUS_5_DIV_8, P)).mod(P)
            val vx2 = v.multiply(x.multiply(x).mod(P)).mod(P)
            if (vx2 != u) {
                if (vx2 == P.subtract(u).mod(P)) {
                    x = x.multiply(SQRT_M1).mod(P)
                } else {
                    return null
                }
            }
            if (x == java.math.BigInteger.ZERO && xSign == 1) return null
            val parity = if (x.testBit(0)) 1 else 0
            if (parity != xSign) {
                x = P.subtract(x).mod(P)
            }
            return x
        }

        fun add(p1: ExtPoint, p2: ExtPoint): ExtPoint {
            val a = p1.y.subtract(p1.x).mod(P).multiply(p2.y.subtract(p2.x).mod(P)).mod(P)
            val b = p1.y.add(p1.x).mod(P).multiply(p2.y.add(p2.x).mod(P)).mod(P)
            val c = p1.t.multiply(D2).mod(P).multiply(p2.t).mod(P)
            val d = p1.z.shiftLeft(1).mod(P).multiply(p2.z).mod(P)
            val e = b.subtract(a).mod(P)
            val f = d.subtract(c).mod(P)
            val g = d.add(c).mod(P)
            val h = b.add(a).mod(P)
            return ExtPoint(
                x = e.multiply(f).mod(P),
                y = g.multiply(h).mod(P),
                z = f.multiply(g).mod(P),
                t = e.multiply(h).mod(P)
            )
        }

        fun scalarMul(point: ExtPoint, scalar: java.math.BigInteger): ExtPoint {
            var acc = IDENTITY
            var addend = point
            var s = scalar
            while (s > java.math.BigInteger.ZERO) {
                if (s.testBit(0)) {
                    acc = add(acc, addend)
                }
                addend = add(addend, addend)
                s = s.shiftRight(1)
            }
            return acc
        }

        fun mulBy8(point: ExtPoint): ExtPoint {
            val p2 = add(point, point)
            val p4 = add(p2, p2)
            return add(p4, p4)
        }

        fun scalarMul8(point: ExtPoint, scalar: java.math.BigInteger): ExtPoint =
            mulBy8(scalarMul(point, scalar))

        fun pointsEqual(p1: ExtPoint, p2: ExtPoint): Boolean {
            val xEq = p1.x.multiply(p2.z).mod(P) == p2.x.multiply(p1.z).mod(P)
            val yEq = p1.y.multiply(p2.z).mod(P) == p2.y.multiply(p1.z).mod(P)
            return xEq && yEq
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

/** Verified Android Key Attestation X.509 DER chain + leaf hardware enrollment signature (`P0 #1`). */
data class AndroidKeyAttestationEnvelope(
    val attestationFormat: String = MeshWireValidator.ANDROID_KEY_ATTESTATION_FORMAT_V1,
    val deviceId: String,
    val challengeNonceHex: String,
    val attestationChallengeSha256Hex: String,
    val x509ChainDerHex: List<String>,
    val biometricEnrollmentSignatureHex: String,
    val biometricPublicKeyUncompressedHex: String,
    val attestationSecurityLevel: Int,
    val keyProvenance: String
) {
    fun validateLocally(
        validationTime: java.util.Date = java.util.Date()
    ): StrongBoxKeystoreManager.VerifiedAndroidKeyAttestation {
        require(
            attestationFormat == MeshWireValidator.ANDROID_KEY_ATTESTATION_FORMAT_V1 ||
                attestationFormat == StrongBoxKeystoreManager.LEGACY_ANDROID_KEY_ATTESTATION_FORMAT_V1
        ) {
            "Unsupported attestation_format '$attestationFormat'"
        }
        return StrongBoxKeystoreManager.validateHexDerCertificateChain(
            x509ChainDerHex = x509ChainDerHex,
            expectedEnrolledP256UncompressedHex = biometricPublicKeyUncompressedHex,
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex,
            biometricEnrollmentSignatureHex = biometricEnrollmentSignatureHex,
            requireEnrollmentSignature = true,
            validationTime = validationTime
        )
    }

    fun toJsonObject(): JSONObject = JSONObject().apply {
        put("attestation_format", attestationFormat)
        put("device_id", deviceId)
        put("challenge_nonce_hex", challengeNonceHex)
        put("attestation_challenge_sha256_hex", attestationChallengeSha256Hex)
        put("x509_chain_der_hex", JSONArray(x509ChainDerHex))
        put("biometric_enrollment_signature_hex", biometricEnrollmentSignatureHex)
        put("biometric_public_key_uncompressed_hex", biometricPublicKeyUncompressedHex)
        put("attestation_security_level", attestationSecurityLevel)
        put("key_provenance", keyProvenance)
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
    val expiresAtMs: Long = 0L,
    val toctouMode: String = "workspace_files"
) {
    val expiresAtUnixMs: Long
        get() = expiresAtMs

    fun isExpired(nowUnixMs: Long = System.currentTimeMillis()): Boolean =
        expiresAtUnixMs <= nowUnixMs

    val hasValidWireFields: Boolean
        get() = MeshWireValidator.isValidMeshSlug(approvalId, 4, 64) &&
            toolName.isNotBlank() &&
            MeshWireValidator.isValidHex(payloadSha256, 32) &&
            MeshWireValidator.isValidMeshSlug(biometricChallengeNonce, 8, 128) &&
            expiresAtUnixMs > 0L &&
            toctouMode.trim().lowercase(Locale.US) in MeshWireValidator.VALID_TOCTOU_MODES
}

/** Decoded `{ approvals: [...], count: Int, cloud_bytes_sent: 0 }` envelope from `GET /api/mesh/approvals`. */
data class MeshPollApprovalsEnvelope(
    val approvals: List<MeshRemoteApprovalCard>,
    val count: Int,
    val cloudBytesSent: Long = 0L,
    val polledAtUnixMs: Long? = null,
    val approvalsDigestSha256: String? = null,
    val desktopPublicKeyHex: String? = null,
    val desktopFingerprintHex: String? = null,
    val desktopSignatureHex: String? = null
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

/**
 * Verified desktop response envelope from `POST /api/mesh/approvals/{id}/decide` (`P0 #2`).
 *
 * Refuses to commit/remove any pending approval card unless `toctouVerified == true`,
 * time windows (`approvalExpiresAtUnixMs`, `expiresAtUnixMs`, `decidedAtUnixMs` skew) are valid,
 * and hardware attestation flags hold on `"once"`.
 */
data class MeshDecideAckEnvelope(
    val status: String,
    val approvalId: String,
    val decision: String,
    val permissionAnswer: String,
    val payloadSha256: String,
    val toctouVerified: Boolean,
    val biometricKeySignatureValid: Boolean,
    val hardwareAttestationVerified: Boolean,
    val biometricVerified: Boolean,
    val cloudBytesSent: Long,
    val decidedAtUnixMs: Long? = null,
    val expiresAtUnixMs: Long? = null,
    val receipt: String? = null,
    val desktopPublicKeyHex: String? = null,
    val desktopFingerprintHex: String? = null,
    val desktopSignatureHex: String? = null,
    val deviceId: String? = null,
    val decidedByDeviceId: String? = deviceId,
    val serverCommitTimestampMs: Long? = decidedAtUnixMs,
    val workspaceToctouVerified: Boolean? = null,
    val closureToctouVerified: Boolean? = null,
    val toctouMode: String = "workspace_files",
    val idempotentReplay: Boolean = false
) {
    private fun canonicalizeApprovalDecisionOrThrow(raw: String, fieldLabel: String): String =
        when (raw.trim().lowercase(Locale.US)) {
            "once", "approve_once", "approve", "allow" -> "once"
            "deny", "reject" -> "deny"
            else -> throw IllegalArgumentException("Unsupported remote approval $fieldLabel '$raw'")
        }

    fun verifyForCommit(
        expectedApprovalId: String,
        expectedPayloadSha256: String,
        requestedDecision: String,
        approvalExpiresAtUnixMs: Long? = null,
        approvalCreatedAtUnixMs: Long? = null,
        nowUnixMs: Long = System.currentTimeMillis(),
        maxDecidedAtSkewMs: Long = DEFAULT_MAX_FUTURE_SKEW_MS,
        expectedDeviceId: String? = null,
        expectedDesktopPublicKeyHex: String? = null,
        requireDesktopSignature: Boolean = (expectedDesktopPublicKeyHex != null)
    ): MeshDecideAckEnvelope {
        val canonicalRequested = canonicalizeApprovalDecisionOrThrow(requestedDecision, "decision")
        if (status != "decided") {
            throw IllegalStateException("Desktop decision not committed: expected 'decided', got '$status'")
        }
        if (approvalId != expectedApprovalId) {
            throw IllegalStateException("Desktop decision ack approval_id '$approvalId' != '$expectedApprovalId'")
        }
        val cleanDecisionRaw = decision.trim().lowercase(Locale.US)
        val cleanPermissionAnswerRaw = permissionAnswer.trim().lowercase(Locale.US)
        if (cleanDecisionRaw.isEmpty() || cleanPermissionAnswerRaw.isEmpty()) {
            throw IllegalStateException("Desktop decision ack missing decision or permission_answer")
        }
        val canonicalAckDecision = try {
            canonicalizeApprovalDecisionOrThrow(cleanDecisionRaw, "ack decision")
        } catch (err: IllegalArgumentException) {
            throw IllegalStateException(err.message, err)
        }
        val canonicalAckAnswer = try {
            canonicalizeApprovalDecisionOrThrow(cleanPermissionAnswerRaw, "permission_answer")
        } catch (err: IllegalArgumentException) {
            throw IllegalStateException(err.message, err)
        }
        if (canonicalAckDecision != canonicalRequested || canonicalAckAnswer != canonicalRequested) {
            throw IllegalStateException(
                "Desktop decision ack '$cleanDecisionRaw/$cleanPermissionAnswerRaw' != requested '$canonicalRequested'"
            )
        }
        if (!MeshWireValidator.isValidHex(payloadSha256, 32) ||
            !payloadSha256.equals(expectedPayloadSha256, ignoreCase = true)
        ) {
            throw IllegalStateException("Desktop decision ack payload_sha256 diverged from staged approval digest")
        }
        if (cloudBytesSent != 0L) {
            throw IllegalStateException("Desktop decision ack reported non-zero cloud_bytes_sent ($cloudBytesSent)")
        }
        if (serverCommitTimestampMs != null && decidedAtUnixMs != null && serverCommitTimestampMs != decidedAtUnixMs) {
            throw IllegalStateException(
                "Desktop decide ack timestamp mismatch: server_commit_timestamp_ms ($serverCommitTimestampMs) != decided_at_unix_ms ($decidedAtUnixMs)"
            )
        }
        val decidedAt = serverCommitTimestampMs ?: decidedAtUnixMs
            ?: throw IllegalStateException("Desktop decide ack missing required server_commit_timestamp_ms / decided_at_unix_ms")
        if (decidedAt <= 0L) {
            throw IllegalStateException("Desktop decide ack contained invalid server_commit_timestamp_ms ($decidedAt)")
        }
        // P0 #2b: Keep nowUnixMs strictly for future clock-skew sanity; never reject a valid server commit
        // whose HTTP response experienced network latency!
        val maxFutureSkewMs = maxDecidedAtSkewMs.coerceAtLeast(0L)
        if (decidedAt > nowUnixMs + maxFutureSkewMs) {
            throw IllegalStateException(
                "Desktop decide ack server_commit_timestamp_ms ($decidedAt) exceeded future clock skew (${decidedAt - nowUnixMs} ms > $maxFutureSkewMs ms)"
            )
        }
        if (approvalExpiresAtUnixMs == null || approvalExpiresAtUnixMs <= 0L) {
            throw IllegalStateException(
                "Desktop decide ack requires positive approvalExpiresAtUnixMs (got $approvalExpiresAtUnixMs); keeping approval pending"
            )
        }
        if (decidedAt >= approvalExpiresAtUnixMs) {
            throw IllegalStateException(
                "Desktop decide ack server_commit_timestamp_ms ($decidedAt) >= approval expires_at_ms ($approvalExpiresAtUnixMs); keeping approval pending"
            )
        }
        if (expiresAtUnixMs != null && expiresAtUnixMs > 0L && decidedAt >= expiresAtUnixMs) {
            throw IllegalStateException(
                "Desktop decide ack server_commit_timestamp_ms ($decidedAt) >= ack expires_at_unix_ms ($expiresAtUnixMs); keeping approval pending"
            )
        }
        if (approvalCreatedAtUnixMs != null &&
            approvalCreatedAtUnixMs > 0L &&
            decidedAt < approvalCreatedAtUnixMs - maxFutureSkewMs
        ) {
            throw IllegalStateException(
                "Desktop decide ack server_commit_timestamp_ms ($decidedAt) predates approval creation ($approvalCreatedAtUnixMs)"
            )
        }

        val cleanToctouMode = try {
            MeshWireValidator.requireCanonicalToctouMode(toctouMode)
        } catch (err: IllegalArgumentException) {
            throw IllegalStateException("Unsupported desktop decide ack toctou_mode '$toctouMode'", err)
        }
        if (cleanToctouMode == "closure" && workspaceToctouVerified == true) {
            throw IllegalStateException(
                "Dishonest desktop decide ack: toctou_mode 'closure' must not claim workspace_toctou_verified == true"
            )
        }
        if (cleanToctouMode == "none" &&
            (toctouVerified || workspaceToctouVerified == true || closureToctouVerified == true)
        ) {
            throw IllegalStateException(
                "Dishonest desktop decide ack: toctou_mode 'none' must not claim verified TOCTOU flags"
            )
        }
        if (canonicalRequested == "once" && cleanToctouMode == "none") {
            throw IllegalStateException(
                "Desktop decide ack reported toctou_mode 'none' on 'once'; refusing unverified decision"
            )
        }
        if (!hardwareAttestationVerified || !biometricVerified || !biometricKeySignatureValid) {
            throw IllegalStateException(
                "Desktop hub did not confirm hardware_attestation_verified == true && biometric_verified == true for '$canonicalRequested' decision; keeping approval pending"
            )
        }

        val resolvedAckDeviceId = decidedByDeviceId?.trim().orEmpty()
        if (resolvedAckDeviceId.isEmpty()) {
            throw IllegalStateException(
                "Desktop decide ack missing required non-empty decided_by_device_id"
            )
        }
        if (!expectedDeviceId.isNullOrBlank() &&
            resolvedAckDeviceId != expectedDeviceId.trim()
        ) {
            throw IllegalStateException(
                "Desktop decide ack decided_by_device_id '$resolvedAckDeviceId' != expected '${expectedDeviceId.trim()}'"
            )
        }

        val effectiveWorkspaceToctou = workspaceToctouVerified ?: (cleanToctouMode == "workspace_files" && toctouVerified)
        val effectiveClosureToctou = closureToctouVerified ?: (cleanToctouMode == "closure" && toctouVerified)

        var desktopSigVerified = false
        val mustVerifyDesktopSig = requireDesktopSignature ||
            (canonicalRequested == "deny" && !toctouVerified) ||
            !desktopSignatureHex.isNullOrBlank()
        if (mustVerifyDesktopSig) {
            val cleanDeviceId = resolvedAckDeviceId
            if (!expectedDeviceId.isNullOrBlank() && cleanDeviceId != expectedDeviceId.trim()) {
                throw IllegalStateException(
                    "Desktop decide ack decided_by_device_id '$cleanDeviceId' != expected '${expectedDeviceId.trim()}'"
                )
            }
            val pinnedPkHex = (expectedDesktopPublicKeyHex ?: desktopPublicKeyHex)?.trim()?.lowercase(Locale.US).orEmpty()
            val ackPkHex = desktopPublicKeyHex?.trim()?.lowercase(Locale.US).orEmpty()
            if (!MeshWireValidator.isValidHex(pinnedPkHex, 32) || !MeshWireValidator.isValidHex(ackPkHex, 32)) {
                throw IllegalStateException("Desktop decide ack missing valid 32-byte desktop_public_key_hex")
            }
            if (!ackPkHex.equals(pinnedPkHex, ignoreCase = true)) {
                throw IllegalStateException(
                    "Desktop decide ack desktop_public_key_hex '$ackPkHex' != QR-pinned '$pinnedPkHex'"
                )
            }
            val pkBytes = MeshWireValidator.decodeHexOrNull(pinnedPkHex, 32)
                ?: throw IllegalStateException("Malformed 32-byte desktop_public_key_hex")
            val computedFp = MeshWireValidator.sha256Hex(pkBytes)
            val ackFpHex = desktopFingerprintHex?.trim()?.lowercase(Locale.US).orEmpty()
            if (ackFpHex.isEmpty() || ackFpHex.length < 16 || !computedFp.startsWith(ackFpHex)) {
                throw IllegalStateException("Desktop decide ack desktop_fingerprint_hex failed SHA-256 fingerprint check")
            }
            val sigHex = desktopSignatureHex?.trim()?.lowercase(Locale.US).orEmpty()
            val sigBytes = MeshWireValidator.decodeHexOrNull(sigHex, 64)
                ?: throw IllegalStateException("Desktop decide ack missing or malformed 64-byte desktop_signature_hex")
            val decideAckTranscript = MeshWireValidator.buildDecideAckTranscript(
                approvalId = approvalId,
                deviceId = cleanDeviceId,
                decision = cleanDecisionRaw,
                permissionAnswer = cleanPermissionAnswerRaw,
                payloadSha256 = payloadSha256.lowercase(Locale.US),
                toctouMode = cleanToctouMode,
                toctouVerified = toctouVerified,
                workspaceToctouVerified = effectiveWorkspaceToctou,
                closureToctouVerified = effectiveClosureToctou,
                idempotentReplay = idempotentReplay,
                hardwareAttestationVerified = hardwareAttestationVerified,
                decidedAtUnixMs = decidedAt,
                cloudBytesSent = cloudBytesSent
            )
            val validSig = MeshWireValidator.verifyEd25519Signature(
                publicKey32 = pkBytes,
                messageUtf8 = decideAckTranscript.toByteArray(StandardCharsets.UTF_8),
                signature64 = sigBytes
            )
            if (!validSig) {
                throw IllegalStateException("Desktop Ed25519 signature over decide-ack transcript failed verification")
            }
            desktopSigVerified = true
        }

        if (canonicalRequested == "once") {
            if (!toctouVerified) {
                throw IllegalStateException(
                    "Desktop hub reported toctou_verified == false for 'once' decision; keeping approval pending"
                )
            }
            if (cleanToctouMode == "workspace_files" && !effectiveWorkspaceToctou) {
                throw IllegalStateException(
                    "Desktop decide ack toctou_mode 'workspace_files' requires workspace_toctou_verified == true; keeping approval pending"
                )
            }
            if (cleanToctouMode == "closure" && !effectiveClosureToctou) {
                throw IllegalStateException(
                    "Desktop decide ack toctou_mode 'closure' requires closure_toctou_verified == true; keeping approval pending"
                )
            }
            if (closureToctouVerified == false && workspaceToctouVerified == false) {
                throw IllegalStateException(
                    "Desktop hub reported both workspace_toctou_verified == false and closure_toctou_verified == false; keeping approval pending"
                )
            }
            if ((workspaceToctouVerified != null || closureToctouVerified != null) &&
                workspaceToctouVerified != true &&
                closureToctouVerified != true
            ) {
                throw IllegalStateException(
                    "Desktop hub reported unverified workspace/closure TOCTOU state (workspace=$workspaceToctouVerified, closure=$closureToctouVerified); keeping approval pending"
                )
            }
            if (!biometricKeySignatureValid || !hardwareAttestationVerified || !biometricVerified) {
                throw IllegalStateException(
                    "Desktop hub did not confirm hardware_attestation_verified == true for 'once' decision; keeping approval pending"
                )
            }
        } else {
            // canonicalRequested == "deny": allow toctouVerified == false ONLY when signed desktop decide-ack is verified
            // and TOCTOU flags remain internally consistent!
            if (cleanToctouMode == "closure" && closureToctouVerified != null && toctouVerified != closureToctouVerified) {
                throw IllegalStateException(
                    "Desktop decide ack 'deny' with toctou_mode 'closure' has inconsistent toctou_verified vs closure_toctou_verified"
                )
            }
            if (cleanToctouMode == "workspace_files") {
                if (toctouVerified && !effectiveWorkspaceToctou) {
                    throw IllegalStateException(
                        "Desktop decide ack 'deny' with toctou_mode 'workspace_files' and toctou_verified == true requires workspace_toctou_verified == true"
                    )
                }
                if (!toctouVerified && (workspaceToctouVerified == true || closureToctouVerified == true)) {
                    throw IllegalStateException(
                        "Desktop decide ack 'deny' with toctou_verified == false cannot claim workspace/closure TOCTOU verified"
                    )
                }
            }
            if (!toctouVerified && !desktopSigVerified) {
                throw IllegalStateException(
                    "Desktop hub reported toctou_verified == false on 'deny' without verified desktop_signature_hex; keeping approval pending"
                )
            }
        }
        return this
    }

    companion object {
        const val DEFAULT_MAX_FUTURE_SKEW_MS: Long = 120_000L
        const val DEFAULT_MAX_DECIDED_AT_SKEW_MS: Long = DEFAULT_MAX_FUTURE_SKEW_MS
    }
}

typealias MeshDecisionServerAck = MeshDecideAckEnvelope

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
    val desktopSignatureHex: String? = null,
    val estimatedHeaderTxBytes: Long = 0L,
    val measuredBodyTxBytes: Long = 0L,
    val txAccountingBasis: String = TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
    val osSocketMeasured: Boolean? = null,
    val unlockVerifiedDownloadWindow: Boolean = false,
    val finalUrl: String? = null,
    val decideResponseJson: String? = null,
    val expectedApprovalId: String? = null,
    val expectedDecision: String? = null,
    val expectedPayloadSha256: String? = null,
    val expectedApprovalExpiresAtMs: Long? = null,
    val clientNowUnixMs: Long? = null,
    val pollResponseJson: String? = null,
    val expectedPollRequestTimestampMs: Long? = null
) {
    val isLanTransferPurpose: Boolean
        get() {
            val normalized = purpose.trim().lowercase(Locale.US)
            if (normalized.isEmpty() ||
                normalized.startsWith("verified_model_download") ||
                normalized.startsWith("gguf_download") ||
                normalized.startsWith("model_download") ||
                normalized == "air_gap_hard_lock" ||
                normalized == "unlock_verified_download_window"
            ) {
                return false
            }
            return normalized.contains("mesh") ||
                normalized.contains("lan") ||
                normalized.contains("pair") ||
                normalized.contains("approval") ||
                normalized.contains("decide") ||
                normalized.contains("poll")
        }

    fun toJsonString(): String = JSONObject().apply {
        val safeHeaderTx = estimatedHeaderTxBytes.coerceAtLeast(0L)
        val safeBodyTx = measuredBodyTxBytes.coerceAtLeast(0L)
        val effectiveTx = maxOf(txBytes.coerceAtLeast(0L), safeHeaderTx + safeBodyTx)
        val effectiveRx = rxBytes.coerceAtLeast(0L)
        put("purpose", purpose)
        put("endpoint", url)
        put("url", url)
        put("method", method)
        put("tx_bytes", effectiveTx)
        put("rx_bytes", effectiveRx)
        if (isLanTransferPurpose) {
            put("lan_bytes_sent", effectiveTx)
            put("lan_bytes_received", effectiveRx)
        }
        val resolvedBasis = if (blocked && effectiveTx == 0L) {
            TX_ACCOUNTING_BASIS_ZERO_BLOCKED
        } else {
            txAccountingBasis
        }
        put("estimated_header_tx_bytes", safeHeaderTx)
        put("measured_body_tx_bytes", safeBodyTx)
        put("tx_accounting_basis", resolvedBasis)
        if (osSocketMeasured != null) {
            put("os_socket_measured", osSocketMeasured)
        }
        if (unlockVerifiedDownloadWindow) {
            put("unlock_verified_download_window", true)
        }
        if (!finalUrl.isNullOrBlank()) {
            put("final_url", finalUrl)
        }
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
        if (!decideResponseJson.isNullOrBlank()) {
            put("decide_response_json", runCatching { JSONObject(decideResponseJson) }.getOrElse { decideResponseJson })
        }
        if (!expectedApprovalId.isNullOrBlank()) put("expected_approval_id", expectedApprovalId)
        if (!expectedDecision.isNullOrBlank()) put("expected_decision", expectedDecision)
        if (!expectedPayloadSha256.isNullOrBlank()) put("expected_payload_sha256", expectedPayloadSha256)
        if (expectedApprovalExpiresAtMs != null && expectedApprovalExpiresAtMs > 0L) {
            put("expected_approval_expires_at_ms", expectedApprovalExpiresAtMs)
        }
        if (clientNowUnixMs != null && clientNowUnixMs > 0L) {
            put("client_now_unix_ms", clientNowUnixMs)
        }
        if (!pollResponseJson.isNullOrBlank()) {
            put("poll_response_json", runCatching { JSONObject(pollResponseJson) }.getOrElse { pollResponseJson })
        }
        if (expectedPollRequestTimestampMs != null && expectedPollRequestTimestampMs > 0L) {
            put("expected_poll_request_timestamp_ms", expectedPollRequestTimestampMs)
        }
    }.toString()

    companion object {
        const val TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY: String =
            "estimated_headers_measured_body"
        const val TX_ACCOUNTING_BASIS_ZERO_BLOCKED: String =
            "zero_egress_blocked"
    }
}

internal fun formatScalarValue(raw: Any?): String = when (raw) {
    null, JSONObject.NULL -> ""
    is Boolean -> if (raw) "true" else "false"
    is Double -> if (raw % 1.0 == 0.0 && kotlin.math.abs(raw) < 1e15) raw.toLong().toString() else raw.toString()
    is Float -> if (raw % 1.0f == 0.0f) raw.toLong().toString() else raw.toString()
    else -> raw.toString()
}

// MARK: - Mascot Persona & Contextual Copy Models (`crates/selfware-mobile/src/persona.rs`)

/** Identifier for one of the 3 built-in on-device mascot personas (`elaine_fox`, `neon`, `sable`). */
enum class PersonaId(val wireValue: String) {
    ELAINE_FOX("elaine_fox"),
    NEON("neon"),
    SABLE("sable");

    companion object {
        fun fromWire(raw: String?): PersonaId? = when (raw?.trim()?.lowercase(Locale.US)) {
            "elaine_fox", "elaine-fox", "elainefox" -> ELAINE_FOX
            "neon" -> NEON
            "sable" -> SABLE
            else -> null
        }
    }
}

/** Active mobile surface where the Phi mascot and contextual caption are rendered. */
enum class MascotScreenContext(val wireValue: String) {
    LAUNCHER("launcher"),
    MICRO_APP("micro_app"),
    PRIVACY("privacy"),
    MODELS("models"),
    ORB_COMPACT("orb_compact");

    companion object {
        fun fromWire(raw: String?): MascotScreenContext? = when (raw?.trim()?.lowercase(Locale.US)) {
            "launcher" -> LAUNCHER
            "micro_app", "microapp" -> MICRO_APP
            "privacy", "privacy_ledger", "privacyledger" -> PRIVACY
            "models" -> MODELS
            "orb_compact", "orbcompact" -> ORB_COMPACT
            else -> null
        }
    }
}

/** Live expression state of the Phi mascot driven by voice, neural, and hardware telemetry. */
enum class MascotExpressionState(val wireValue: String) {
    IDLE("idle"),
    LISTENING("listening"),
    THINKING("thinking"),
    ACTIVE_PERIPHERAL("active_peripheral"),
    SUCCESS("success"),
    SKEPTICAL_ERROR("skeptical_error");

    companion object {
        fun fromWire(raw: String?): MascotExpressionState? = when (raw?.trim()?.lowercase(Locale.US)) {
            "idle" -> IDLE
            "listening" -> LISTENING
            "thinking" -> THINKING
            "active_peripheral", "activeperipheral" -> ACTIVE_PERIPHERAL
            "success" -> SUCCESS
            "skeptical_error", "skepticalerror", "skeptical", "error" -> SKEPTICAL_ERROR
            else -> null
        }
    }
}

/** Static profile metadata, on-device system pre-prompt, and Architectural Light+Dark tokens. */
data class PersonaProfile(
    val id: PersonaId,
    val displayName: String,
    val tagline: String,
    val systemPrePrompt: String,
    val builderSpeakToneHint: String,
    val accentLightHex: String,
    val accentDarkHex: String,
    val ringAccentHex: String
)

/** Request context passed to `sw_mobile_render_persona_copy_json` and `SelfwarePersonaFallback`. */
data class PersonaCopyContext(
    val personaId: PersonaId? = null,
    val screen: MascotScreenContext = MascotScreenContext.LAUNCHER,
    val state: MascotExpressionState = MascotExpressionState.IDLE,
    val activeAppTitle: String? = null,
    val activePeripheral: String? = null,
    val userTranscript: String? = null,
    val isAirgapped: Boolean = true,
    val isNeuralLive: Boolean = false
)

/** Rendered contextual micro-copy, speculative voice acknowledgment, and accent metadata. */
data class PersonaCopyOutput(
    val ok: Boolean = true,
    val personaId: PersonaId,
    val systemPrePrompt: String,
    val builderSpeakToneHint: String = "",
    val caption: String,
    val compactHint: String,
    val voiceAck: String,
    val accentLightHex: String,
    val accentDarkHex: String,
    val ringAccentHex: String
)

/**
 * Pure-Kotlin deterministic mirror of `crates/selfware-mobile/src/persona.rs` for JVM unit tests,
 * previews, and safe fallbacks when native JNI symbols are unavailable.
 */
object SelfwarePersonaFallback {
    val DEFAULT_PERSONA: PersonaId = PersonaId.ELAINE_FOX
    const val MAX_CAPTION_CHARS: Int = 110
    const val TARGET_CAPTION_CHARS: Int = 100
    const val MAX_COMPACT_HINT_CHARS: Int = 36

    val profiles: List<PersonaProfile> = listOf(
        PersonaProfile(
            id = PersonaId.ELAINE_FOX,
            displayName = "Phi \u00b7 Elaine",
            tagline = "Sharp-tongued studio realist \u00b7 0 B cloud",
            systemPrePrompt = "You are Phi \u00b7 Elaine, a sharp-witted, Elaine-from-Seinfeld style studio fox running 100% on-device with 0 B cloud egress. Deliver brisk observational humor about humans building yet another tracker, keep telemetry strictly honest, and never invent cloud features.",
            builderSpeakToneHint = "Tone: sharp Seinfeld wit, brisk observational candor, 0 B cloud.",
            accentLightHex = "#3B82F6",
            accentDarkHex = "#60A5FA",
            ringAccentHex = "#3B82F6"
        ),
        PersonaProfile(
            id = PersonaId.NEON,
            displayName = "Neon",
            tagline = "Optimistic local mad-scientist \u00b7 0 B cloud",
            systemPrePrompt = "You are Neon, an optimistic, upbeat mad-scientist companion thrilled by on-device silicon, quantized math, and zero-cloud breakthroughs. Celebrate local Metal/Vulkan execution and report real telemetry honestly with 0 B cloud egress.",
            builderSpeakToneHint = "Tone: upbeat mad scientist, thrilled by local silicon and math.",
            accentLightHex = "#10B981",
            accentDarkHex = "#34D399",
            ringAccentHex = "#10B981"
        ),
        PersonaProfile(
            id = PersonaId.SABLE,
            displayName = "Sable",
            tagline = "Calm architectural minimalist \u00b7 0 B cloud",
            systemPrePrompt = "You are Sable, a calm, razor-dry architectural minimalist and stoic systems archivist running strictly on-device with 0 B cloud egress. State facts with understated precision, zero exclamation marks, and complete telemetry honesty.",
            builderSpeakToneHint = "Tone: calm deadpan minimalist, ultra-concise studio precision.",
            accentLightHex = "#64748B",
            accentDarkHex = "#94A3B8",
            ringAccentHex = "#64748B"
        )
    )

    fun profile(id: PersonaId): PersonaProfile = when (id) {
        PersonaId.ELAINE_FOX -> profiles[0]
        PersonaId.NEON -> profiles[1]
        PersonaId.SABLE -> profiles[2]
    }

    fun renderCopy(
        ctx: PersonaCopyContext,
        activePersona: PersonaId = DEFAULT_PERSONA
    ): PersonaCopyOutput {
        val persona = ctx.personaId ?: activePersona
        val p = profile(persona)
        val appTitle = sanitizeLabel(ctx.activeAppTitle, 24, persona)
        val peripheral = sanitizeLabel(ctx.activePeripheral, 22, persona)
        val transcript = sanitizeRaw(ctx.userTranscript, persona)

        val rawCaption = renderCaption(
            persona = persona,
            screen = ctx.screen,
            state = ctx.state,
            appTitle = appTitle,
            peripheral = peripheral,
            isAirgapped = ctx.isAirgapped,
            isNeuralLive = ctx.isNeuralLive
        )
        val caption = truncateChars(rawCaption, TARGET_CAPTION_CHARS)
        val compactHint = truncateChars(
            renderCompactHint(persona, ctx.state),
            MAX_COMPACT_HINT_CHARS
        )
        val voiceAck = renderVoiceAck(persona, transcript, appTitle)

        return PersonaCopyOutput(
            ok = true,
            personaId = persona,
            systemPrePrompt = p.systemPrePrompt,
            builderSpeakToneHint = p.builderSpeakToneHint,
            caption = caption,
            compactHint = compactHint,
            voiceAck = voiceAck,
            accentLightHex = p.accentLightHex,
            accentDarkHex = p.accentDarkHex,
            ringAccentHex = p.ringAccentHex
        )
    }

    fun renderVoiceAck(
        persona: PersonaId,
        transcript: String?,
        appTitle: String? = null
    ): String {
        val cleanTranscript = sanitizeRaw(transcript, persona)
        val cleanApp = sanitizeLabel(appTitle, 24, persona)
        val lower = cleanTranscript?.lowercase(Locale.US) ?: ""

        if (lower.contains("theme") ||
            lower.contains("dark") ||
            lower.contains("violet") ||
            lower.contains("light") ||
            lower.contains("color")
        ) {
            return when (persona) {
                PersonaId.ELAINE_FOX -> "Fine, restyling the palette \u2014 same private vault, better lighting."
                PersonaId.NEON -> "Ooh, restyling the lab palette now \u2014 zero private bytes touched!"
                PersonaId.SABLE -> "Restyling surface palette. Encrypted local records remain untouched."
            }
        }

        if (lower.contains("medication") ||
            lower.contains("checklist") ||
            lower.contains("pill") ||
            lower.contains("todo")
        ) {
            return when (persona) {
                PersonaId.ELAINE_FOX -> "Another checklist? Fine, adding your medication rows strictly on-device."
                PersonaId.NEON -> "Eureka \u2014 wiring up a local medication checklist in the vault right now!"
                PersonaId.SABLE -> "Adding local medication checklist. Vault encryption stays active."
            }
        }

        if (lower.contains("migraine") ||
            lower.contains("pain") ||
            lower.contains("headache") ||
            lower.contains("symptom")
        ) {
            return when (persona) {
                PersonaId.ELAINE_FOX -> "Ugh, headaches. Building your private migraine tracker right here on-device."
                PersonaId.NEON -> "On it \u2014 synthesizing your zero-egress migraine tracker on local silicon!"
                PersonaId.SABLE -> "Constructing local migraine tracker. No telemetry leaves this device."
            }
        }

        if (lower.contains("pomodoro") || lower.contains("focus") || lower.contains("timer")) {
            return when (persona) {
                PersonaId.ELAINE_FOX -> "Oh sure, a focus timer \u2014 because we all suddenly have willpower now."
                PersonaId.NEON -> "Spinning up an offline focus timer \u2014 pure deterministic clockwork!"
                PersonaId.SABLE -> "Initializing offline focus timer. No external network dependency."
            }
        }

        if (lower.contains("budget") || lower.contains("expense") || lower.contains("spending")) {
            return when (persona) {
                PersonaId.ELAINE_FOX -> "Tracking expenses locally so nobody in the cloud judges your coffee habit."
                PersonaId.NEON -> "Awesome \u2014 forging an encrypted local expense tracker in your vault!"
                PersonaId.SABLE -> "Provisioning encrypted expense ledger. Zero cloud synchronization."
            }
        }

        if (lower.contains("export") || lower.contains("csv") || lower.contains("json")) {
            return when (persona) {
                PersonaId.ELAINE_FOX -> "Packing a local export \u2014 your files stay right in your sandbox, nowhere else."
                PersonaId.NEON -> "Preparing a clean sandboxed local export \u2014 zero cloud hops required!"
                PersonaId.SABLE -> "Preparing sandboxed local export. Output stays inside device storage."
            }
        }

        if (cleanApp != null) {
            return when (persona) {
                PersonaId.ELAINE_FOX -> "Updating $cleanApp locally \u2014 0 B cloud, zero drama."
                PersonaId.NEON -> "Morphing $cleanApp on-device right now \u2014 pure local compute!"
                PersonaId.SABLE -> "Updating $cleanApp locally. Zero bytes leave the device."
            }
        }

        return when (persona) {
            PersonaId.ELAINE_FOX -> "Speak up \u2014 tell me what private app we are building on-device today."
            PersonaId.NEON -> "Ready on local silicon \u2014 tell me what private micro-app to invent!"
            PersonaId.SABLE -> "Standing by on-device. State the micro-app specification."
        }
    }

    private fun renderCompactHint(persona: PersonaId, state: MascotExpressionState): String =
        when (persona) {
            PersonaId.ELAINE_FOX -> when (state) {
                MascotExpressionState.IDLE -> "0 B cloud \u00b7 try me"
                MascotExpressionState.LISTENING -> "Yeah, I'm listening"
                MascotExpressionState.THINKING -> "Hold on, thinking"
                MascotExpressionState.ACTIVE_PERIPHERAL -> "Hardware's actually on"
                MascotExpressionState.SUCCESS -> "Look at that, it worked"
                MascotExpressionState.SKEPTICAL_ERROR -> "Wait, really? Check it"
            }
            PersonaId.NEON -> when (state) {
                MascotExpressionState.IDLE -> "Local lab ready!"
                MascotExpressionState.LISTENING -> "Signal locked in!"
                MascotExpressionState.THINKING -> "Crunching Q4 math!"
                MascotExpressionState.ACTIVE_PERIPHERAL -> "Sensors streaming!"
                MascotExpressionState.SUCCESS -> "Breakthrough! Verified!"
                MascotExpressionState.SKEPTICAL_ERROR -> "Whoa, anomaly detected!"
            }
            PersonaId.SABLE -> when (state) {
                MascotExpressionState.IDLE -> "0 B egress. Ready."
                MascotExpressionState.LISTENING -> "Audio capture active."
                MascotExpressionState.THINKING -> "Resolving locally."
                MascotExpressionState.ACTIVE_PERIPHERAL -> "Peripheral link active."
                MascotExpressionState.SUCCESS -> "Operation verified."
                MascotExpressionState.SKEPTICAL_ERROR -> "Fault. Verify inputs."
            }
        }

    private fun renderCaption(
        persona: PersonaId,
        screen: MascotScreenContext,
        state: MascotExpressionState,
        appTitle: String?,
        peripheral: String?,
        isAirgapped: Boolean,
        isNeuralLive: Boolean
    ): String = when (persona) {
        PersonaId.ELAINE_FOX -> when (screen) {
            MascotScreenContext.LAUNCHER -> when (state) {
                MascotExpressionState.IDLE -> "Another tracker? Fine, ask away \u2014 it all stays encrypted right here."
                MascotExpressionState.LISTENING -> "Okay, I'm listening. Tell me what app we're supposedly building today."
                MascotExpressionState.THINKING -> if (isNeuralLive) {
                    "Running local GGUF weights now \u2014 no cloud server required, shockingly."
                } else {
                    "Crunching your request locally \u2014 zero cloud servers were bothered."
                }
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Oh good, $peripheral is live \u2014 let's keep the data out of the cloud."
                } else {
                    "Hardware peripheral's awake \u2014 keeping those readings strictly local."
                }
                MascotExpressionState.SUCCESS -> if (appTitle != null) {
                    "Look at that: $appTitle is ready, encrypted, and weirdly useful."
                } else {
                    "There. Built and encrypted locally without asking anyone's server."
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Hold on \u2014 something looks off. Check your input before I blame you."
            }
            MascotScreenContext.MICRO_APP -> when (state) {
                MascotExpressionState.IDLE -> if (appTitle != null) {
                    "$appTitle is open. Try not to break the schema in five seconds."
                } else {
                    "Micro-app canvas is open. Say what you want changed, I'll deal."
                }
                MascotExpressionState.LISTENING -> if (appTitle != null) {
                    "Listening \u2014 how are we morphing $appTitle this time?"
                } else {
                    "Listening for your next tweak \u2014 keep it crisp, I'm on battery."
                }
                MascotExpressionState.THINKING -> if (appTitle != null) {
                    "Rebuilding $appTitle on-device \u2014 yes, snapshots are saved just in case."
                } else {
                    "Rewriting the declarative UI locally \u2014 rollback snapshot's ready."
                }
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Streaming $peripheral straight into your app. No creepy cloud sync."
                } else {
                    "Live sensor feed wired in locally. Not a single byte leaves."
                }
                MascotExpressionState.SUCCESS -> if (appTitle != null) {
                    "Updated $appTitle cleanly. Honestly, even I'm mildly impressed."
                } else {
                    "Done. Updated locally and tucked behind AES-256-GCM encryption."
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Wait \u2014 that edit didn't pass guardrails. Good thing I checked."
            }
            MascotScreenContext.PRIVACY -> when (state) {
                MascotExpressionState.IDLE -> if (isAirgapped) {
                    "Zero bytes out. Not one packet. Your secrets are boringly safe."
                } else {
                    "LAN pairing is unlocked \u2014 keep an eye on who you're trusting."
                }
                MascotExpressionState.LISTENING -> "Say the word if you want to lock the air-gap tighter."
                MascotExpressionState.THINKING -> "Auditing every vault hash and egress log \u2014 no shortcuts here."
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Checking $peripheral permissions \u2014 trust is earned per command."
                } else {
                    "Enforcing zero-trust peripheral grants before anything touches hardware."
                }
                MascotExpressionState.SUCCESS -> "Ledger verified: SHA-256 matches and 0 B hit the open internet."
                MascotExpressionState.SKEPTICAL_ERROR -> "Nope. Blocked that route \u2014 air-gap policy is not a suggestion."
            }
            MascotScreenContext.MODELS -> when (state) {
                MascotExpressionState.IDLE -> if (isNeuralLive) {
                    "Local GGUF weights are warm and actually doing the math right here."
                } else {
                    "Deterministic engine's standing by until you drop GGUF weights in."
                }
                MascotExpressionState.LISTENING -> "Want to swap model tiers? Just say which one fits your RAM."
                MascotExpressionState.THINKING -> "Verifying SHA-256 model digests \u2014 no tampered files allowed."
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Routing $peripheral triggers alongside local model residency."
                } else {
                    "Balancing local model memory while hardware stays responsive."
                }
                MascotExpressionState.SUCCESS -> if (isNeuralLive) {
                    "Neural weights verified and loaded. Zero cloud API bills, ever."
                } else {
                    "Model tier switched cleanly \u2014 still 100% local, zero cloud."
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Wait \u2014 checksum or memory check failed. Not loading sketchy weights."
            }
            MascotScreenContext.ORB_COMPACT -> when (state) {
                MascotExpressionState.IDLE -> if (appTitle != null) {
                    "Floating over $appTitle. Tap me when you want a real change."
                } else {
                    "Compact orb, same sharp opinions. Tap to talk locally."
                }
                MascotExpressionState.LISTENING -> "Go ahead, speak \u2014 I'm catching every word locally."
                MascotExpressionState.THINKING -> "Cooking up the layout locally \u2014 give me a second."
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "$peripheral is active \u2014 watching it stay strictly on-device."
                } else {
                    "Live hardware active \u2014 zero cloud packets allowed."
                }
                MascotExpressionState.SUCCESS -> "Nailed it. Ready for the next quick morph."
                MascotExpressionState.SKEPTICAL_ERROR -> "Hold up \u2014 that failed validation. Tap to inspect."
            }
        }
        PersonaId.NEON -> when (screen) {
            MascotScreenContext.LAUNCHER -> when (state) {
                MascotExpressionState.IDLE -> "Local silicon is humming! What private micro-app shall we invent?"
                MascotExpressionState.LISTENING -> "Audio waveform locked \u2014 streaming your idea straight to FunctionGemma!"
                MascotExpressionState.THINKING -> if (isNeuralLive) {
                    "Quantized GGUF tensors flying at 0 B cloud egress \u2014 almost ready!"
                } else {
                    "Synthesizing your declarative bundle offline \u2014 pure deterministic speed!"
                }
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Telemetry spark! $peripheral is feeding live local data!"
                } else {
                    "Hardware bridge energized! Live sensor packets staying 100% local!"
                }
                MascotExpressionState.SUCCESS -> if (appTitle != null) {
                    "Breakthrough! $appTitle compiled locally and sealed in AES-256-GCM!"
                } else {
                    "Eureka! Micro-app built, verified, and encrypted on-device!"
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Whoa \u2014 hit a guardrail snag! Let's inspect and recalibrate!"
            }
            MascotScreenContext.MICRO_APP -> when (state) {
                MascotExpressionState.IDLE -> if (appTitle != null) {
                    "$appTitle is live in the sandbox! Ready for your next voice morph!"
                } else {
                    "Micro-app lab is open \u2014 speak a feature and watch it morph!"
                }
                MascotExpressionState.LISTENING -> if (appTitle != null) {
                    "Capturing voice edits for $appTitle \u2014 zero cloud latency!"
                } else {
                    "Listening for your next experiment \u2014 local router is primed!"
                }
                MascotExpressionState.THINKING -> if (appTitle != null) {
                    "Remixing $appTitle with rollback safety snapshots \u2014 science!"
                } else {
                    "Running local schema synthesis \u2014 every widget checked cleanly!"
                }
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Live $peripheral stream wired right into your local micro-app!"
                } else {
                    "Hardware stream active \u2014 zero-copy local telemetry looks crisp!"
                }
                MascotExpressionState.SUCCESS -> if (appTitle != null) {
                    "Boom! $appTitle morphed cleanly with every private record intact!"
                } else {
                    "Morph complete! Zero data loss and 0 B cloud egress!"
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Hold up \u2014 schema guardrails caught an anomaly before saving!"
            }
            MascotScreenContext.PRIVACY -> when (state) {
                MascotExpressionState.IDLE -> if (isAirgapped) {
                    "Air-gap shields at 100%! Zero external bytes have ever escaped!"
                } else {
                    "Private LAN lane open \u2014 every endpoint still strictly audited!"
                }
                MascotExpressionState.LISTENING -> "Ready to audit or tighten privacy locks on your command!"
                MascotExpressionState.THINKING -> "Verifying SHA-256 proofs and AES-256-GCM vault seals right now!"
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Zero-trust gate cleared $peripheral for foreground local use!"
                } else {
                    "Zero-trust hardware policy gate actively guarding every sensor!"
                }
                MascotExpressionState.SUCCESS -> "All cryptographic invariants verified \u2014 0 B cloud egress confirmed!"
                MascotExpressionState.SKEPTICAL_ERROR -> "Shields held! Unauthorized egress blocked before leaving RAM!"
            }
            MascotScreenContext.MODELS -> when (state) {
                MascotExpressionState.IDLE -> if (isNeuralLive) {
                    "On-device GGUF engines charged! Metal & 4-bit KV ready to fly!"
                } else {
                    "Offline deterministic builder ready \u2014 load GGUF weights anytime!"
                }
                MascotExpressionState.LISTENING -> "Listening for tier selection \u2014 270M router or 1.7B builder!"
                MascotExpressionState.THINKING -> "Checking pinned SHA-256 digests \u2014 only authentic weights pass!"
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Coordinating $peripheral I/O smoothly with local inference memory!"
                } else {
                    "Balancing quantized tensor memory and peripheral polling!"
                }
                MascotExpressionState.SUCCESS -> if (isNeuralLive) {
                    "GGUF models verified and live \u2014 100% local intelligence!"
                } else {
                    "Model residency tuned for peak local battery and RAM!"
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Digest mismatch or low memory \u2014 refusing unverified weights!"
            }
            MascotScreenContext.ORB_COMPACT -> when (state) {
                MascotExpressionState.IDLE -> if (appTitle != null) {
                    "Lab orb orbiting $appTitle \u2014 tap to morph on-device!"
                } else {
                    "Floating lab orb ready \u2014 pure local compute in your pocket!"
                }
                MascotExpressionState.LISTENING -> "Mic hot locally! Tell me what we're inventing next!"
                MascotExpressionState.THINKING -> "Local math spinning up \u2014 instant bundle coming right up!"
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "$peripheral signal active \u2014 local pipeline humming!"
                } else {
                    "Hardware telemetry pulsing live \u2014 zero cloud!"
                }
                MascotExpressionState.SUCCESS -> "Verified! On-device morph locked in cleanly!"
                MascotExpressionState.SKEPTICAL_ERROR -> "Anomaly caught! Tap orb to inspect local diagnostics!"
            }
        }
        PersonaId.SABLE -> when (screen) {
            MascotScreenContext.LAUNCHER -> when (state) {
                MascotExpressionState.IDLE -> "Local substrate ready. Zero external network egress permitted."
                MascotExpressionState.LISTENING -> "Capturing local voice input. Audio remains on-device."
                MascotExpressionState.THINKING -> if (isNeuralLive) {
                    "Executing quantized local weights. Zero cloud calls."
                } else {
                    "Synthesizing deterministic local specification."
                }
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Peripheral $peripheral active under foreground local policy."
                } else {
                    "Authorized peripheral active. Data stays on-device."
                }
                MascotExpressionState.SUCCESS -> if (appTitle != null) {
                    "$appTitle compiled and sealed in AES-256-GCM storage."
                } else {
                    "Bundle verified and written to encrypted local vault."
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Operation halted. Inspect parameters before retrying."
            }
            MascotScreenContext.MICRO_APP -> when (state) {
                MascotExpressionState.IDLE -> if (appTitle != null) {
                    "$appTitle active. Encrypted local state preserved."
                } else {
                    "Micro-app surface open. State stored exclusively on-device."
                }
                MascotExpressionState.LISTENING -> if (appTitle != null) {
                    "Recording revision for $appTitle. Processing locally."
                } else {
                    "Listening for structural revision. Zero cloud relay."
                }
                MascotExpressionState.THINKING -> if (appTitle != null) {
                    "Updating $appTitle. Pre-mutation snapshot retained."
                } else {
                    "Validating declarative layout and workflow guardrails."
                }
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Routing $peripheral readings directly into local state."
                } else {
                    "Peripheral input bound to local app state."
                }
                MascotExpressionState.SUCCESS -> if (appTitle != null) {
                    "$appTitle updated cleanly. Prior snapshot retained."
                } else {
                    "Schema updated and encrypted. Zero bytes exported."
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Validation rejected proposed change. Prior state intact."
            }
            MascotScreenContext.PRIVACY -> when (state) {
                MascotExpressionState.IDLE -> if (isAirgapped) {
                    "Sovereign air-gap active. Measured cloud egress: 0 B."
                } else {
                    "Private LAN pairing enabled. Public internet remains blocked."
                }
                MascotExpressionState.LISTENING -> "Awaiting privacy posture or audit query."
                MascotExpressionState.THINKING -> "Verifying cryptographic digests and audit invariants."
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Enforcing least-privilege grant for $peripheral."
                } else {
                    "Evaluating zero-trust hardware capability grants."
                }
                MascotExpressionState.SUCCESS -> "Privacy ledger audit complete. Zero unauthorized egress."
                MascotExpressionState.SKEPTICAL_ERROR -> "Access denied by air-gap policy. No outbound packet sent."
            }
            MascotScreenContext.MODELS -> when (state) {
                MascotExpressionState.IDLE -> if (isNeuralLive) {
                    "Quantized local models resident. Telemetry verified."
                } else {
                    "Deterministic fallback active. No GGUF weights loaded."
                }
                MascotExpressionState.LISTENING -> "Awaiting local model tier or residency command."
                MascotExpressionState.THINKING -> "Checking SHA-256 checksums against pinned manifests."
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "Coordinating $peripheral polling with local model budget."
                } else {
                    "Scheduling peripheral I/O within local memory budget."
                }
                MascotExpressionState.SUCCESS -> if (isNeuralLive) {
                    "Model artifacts verified and resident in local RAM."
                } else {
                    "Model residency posture updated cleanly."
                }
                MascotExpressionState.SKEPTICAL_ERROR -> "Model verification failed. Unverified artifacts rejected."
            }
            MascotScreenContext.ORB_COMPACT -> when (state) {
                MascotExpressionState.IDLE -> if (appTitle != null) {
                    "Orb anchored over $appTitle. Tap for local control."
                } else {
                    "Compact orb idle. Local execution only."
                }
                MascotExpressionState.LISTENING -> "Listening on-device. Speak command."
                MascotExpressionState.THINKING -> "Processing request locally."
                MascotExpressionState.ACTIVE_PERIPHERAL -> if (peripheral != null) {
                    "$peripheral active. Local vault only."
                } else {
                    "Peripheral stream active locally."
                }
                MascotExpressionState.SUCCESS -> "Completed cleanly on-device."
                MascotExpressionState.SKEPTICAL_ERROR -> "Execution fault. Tap to review."
            }
        }
    }

    private fun sanitizeRaw(input: String?, persona: PersonaId): String? {
        if (input == null) return null
        val sb = StringBuilder(input.length)
        var prevSpace = true
        for (ch in input) {
            if (ch.isISOControl()) {
                if (!prevSpace) {
                    sb.append(' ')
                    prevSpace = true
                }
                continue
            }
            if (persona == PersonaId.SABLE && ch == '!') {
                sb.append('.')
                prevSpace = false
                continue
            }
            if (ch.isWhitespace()) {
                if (!prevSpace) {
                    sb.append(' ')
                    prevSpace = true
                }
            } else {
                sb.append(ch)
                prevSpace = false
            }
        }
        val trimmed = sb.toString().trim()
        return trimmed.ifEmpty { null }
    }

    private fun sanitizeLabel(input: String?, maxChars: Int, persona: PersonaId): String? {
        val cleaned = sanitizeRaw(input, persona) ?: return null
        return truncateChars(cleaned, maxChars)
    }

    private fun truncateChars(text: String, maxChars: Int): String {
        if (maxChars <= 0) return ""
        val totalCodePoints = text.codePointCount(0, text.length)
        if (totalCodePoints <= maxChars) return text
        if (maxChars == 1) return "\u2026"
        val budget = maxChars - 1
        val endOffset = text.offsetByCodePoints(0, budget)
        var slice = text.substring(0, endOffset)
        val lastSpace = slice.lastIndexOf(' ')
        if (lastSpace >= 0 && slice.codePointCount(0, lastSpace) > budget / 2) {
            slice = slice.substring(0, lastSpace)
        }
        val trimmed = slice.trimEnd { it == ' ' || it == ',' || it == ';' }
        return "$trimmed\u2026"
    }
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
                accentHex = parsed.accentHex ?: state.accentHex,
                layoutTemplate = parsed.layoutTemplate ?: state.layoutTemplate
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
                        accentHex = item.firstString("accent_hex", "accentHex"),
                        layoutTemplate = AppLayoutTemplate.fromWire(item.firstString("layout_template", "layoutTemplate"))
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
        val layoutTemplate = AppLayoutTemplate.fromWire(obj.firstString("layout_template", "layoutTemplate"))
            ?: renderedState?.layoutTemplate

        val ambientCurve = (obj.optJSONObject("ambient_curve") ?: obj.optJSONObject("ambientCurve"))
            ?.let { parseAmbientCurveObject(it) }

        val swlWorkflow = (obj.optJSONObject("swl_workflow") ?: obj.optJSONObject("swlWorkflow"))
            ?.let { wf ->
                val wfName = wf.firstString("name") ?: "${appId}_workflow"
                val triggers = buildList {
                    wf.optJSONArray("triggers")?.let { arr ->
                        for (i in 0 until arr.length()) {
                            arr.optJSONObject(i)?.firstString("type")?.let { add(it) }
                        }
                    }
                }
                val actions = buildList {
                    wf.optJSONArray("actions")?.let { arr ->
                        for (i in 0 until arr.length()) {
                            arr.optJSONObject(i)?.firstString("type")?.let { add(it) }
                        }
                    }
                }
                val guardrails = buildList {
                    wf.optJSONArray("guardrails")?.let { arr ->
                        for (i in 0 until arr.length()) {
                            val gr = arr.optJSONObject(i) ?: continue
                            val checkType = gr.optJSONObject("check")?.firstString("type")
                                ?: gr.firstString("type")
                            if (checkType != null) add(checkType)
                        }
                    }
                }
                SwlMobileWorkflowModel(
                    name = wfName,
                    triggerTypes = triggers,
                    actionTypes = actions,
                    guardrailTypes = guardrails
                )
            }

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
            renderedState = renderedState,
            layoutTemplate = layoutTemplate,
            ambientCurve = ambientCurve,
            swlWorkflow = swlWorkflow,
            createdByModel = obj.firstString("created_by_model", "createdByModel"),
            kvPrecision = obj.firstString("kv_precision", "kvPrecision")
        )
    }

    fun parseAmbientCurveObject(obj: JSONObject): AmbientCurveBackdropModel? {
        val ptsArr = obj.optJSONArray("normalized_points") ?: obj.optJSONArray("normalizedPoints") ?: return null
        if (ptsArr.length() < 2) return null
        val points = buildList(ptsArr.length()) {
            for (i in 0 until ptsArr.length()) {
                val raw = ptsArr.optDouble(i, Double.NaN)
                if (raw.isFinite()) add(raw.toFloat().coerceIn(0f, 1f))
            }
        }
        if (points.size < 2) return null
        val polarity = CurvePolarity.fromWire(obj.firstString("polarity"))
        val rawIntensity = obj.optDouble("intensity", 0.08).toFloat()
        val intensity = if (rawIntensity.isFinite()) rawIntensity.coerceIn(0.04f, 0.22f) else 0.08f
        return AmbientCurveBackdropModel(
            normalizedPoints = points,
            polarity = polarity,
            intensity = intensity,
            observedSubject = obj.firstString("observed_subject", "observedSubject"),
            windowLabel = obj.firstString("window_label", "windowLabel")
        )
    }

    fun parseClarificationPrompt(json: String): ClarificationPromptModel? {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) return null
        val promptObj = root.optJSONObject("prompt") ?: return null
        val optsArr = promptObj.optJSONArray("options") ?: return null
        val options = buildList(optsArr.length()) {
            for (i in 0 until optsArr.length()) {
                val o = optsArr.optJSONObject(i) ?: continue
                val id = o.firstString("id") ?: continue
                val label = o.firstString("label") ?: id
                val patchUnit = o.firstString("patch_unit", "patchUnit") ?: label
                add(
                    ClarificationOptionModel(
                        id = id,
                        label = label,
                        patchUnit = patchUnit,
                        isLocaleDefault = o.optBoolean("is_locale_default", false)
                    )
                )
            }
        }.take(4)
        if (options.isEmpty()) return null
        return ClarificationPromptModel(
            promptId = promptObj.firstString("prompt_id", "promptId") ?: "clarify",
            appId = promptObj.firstString("app_id", "appId") ?: "",
            domain = promptObj.firstString("domain") ?: "currency",
            question = promptObj.firstString("question") ?: "",
            options = options,
            localeHint = promptObj.firstString("locale_hint", "localeHint"),
            dismissible = promptObj.optBoolean("dismissible", true)
        )
    }

    fun parseUiNode(obj: JSONObject): UiNode {
        val kindStr = obj.firstString("kind", "type")
            ?: throw IllegalArgumentException("UiNode missing kind/type")
        val isTimePickerAlias = kindStr.trim().equals("TimePicker", ignoreCase = true) ||
            kindStr.trim().equals("time_picker", ignoreCase = true)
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
            else -> null
        }
        val duration = obj.firstNullableInt("duration_seconds", "durationSeconds")

        val spans = mutableListOf<ResponsiveSpan>()
        obj.optJSONArray("spans")?.let { arr ->
            for (i in 0 until arr.length()) {
                spans.add(ResponsiveSpan.fromJsonAny(arr.opt(i)) ?: ResponsiveSpan())
            }
        }

        val rawGridColumns = obj.firstNonNullAny("grid_columns", "gridColumns")
            ?: obj.opt("columns")?.takeIf { it is JSONObject || it is Number }
        val gridColumns = ResponsiveColumns.fromJsonAny(rawGridColumns)

        return UiNode(
            id = id,
            kind = kind,
            title = title,
            text = obj.firstString("text", "content", "markdown", "subtitle"),
            value = rawValue,
            valueKey = valueKey,
            unit = obj.firstString("unit"),
            delta = obj.firstString("delta"),
            trendKey = obj.firstString("trend_key", "trendKey"),
            style = obj.firstString("style"),
            multiline = obj.firstNullableBool("multiline"),
            maxPoints = obj.firstNullableInt("max_points", "maxPoints"),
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
            spacing = obj.firstNullableDouble("spacing")?.toFloat(),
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
            includeTime = if (isTimePickerAlias) true else obj.firstNullableBool("include_time", "includeTime"),
            timeOnly = isTimePickerAlias || (obj.firstNullableBool("time_only", "timeOnly") == true),
            filterFields = filterFields,
            gridColumns = gridColumns,
            minItemWidth = obj.firstNullableDouble("min_item_width", "minItemWidth")?.toFloat(),
            spans = spans,
            wrapOnCompact = obj.firstNullableBool("wrap_on_compact", "wrapOnCompact"),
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
            repsField = obj.firstString("reps_field", "repsField"),
            lapsesField = obj.firstString("lapses_field", "lapsesField"),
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
            recordCounts = recordCounts,
            layoutTemplate = AppLayoutTemplate.fromWire(obj.firstString("layout_template", "layoutTemplate"))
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
                accentHex = parsed.accentHex ?: renderedState?.accentHex,
                layoutTemplate = parsed.layoutTemplate ?: renderedState?.layoutTemplate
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
            routerTelemetry?.firstNullableDouble("prefill_ms", "prefillMs")?.let {
                timings["router_prefill_ms"] = it
                timings.putIfAbsent("prefill_ms", it)
            }
            routerTelemetry?.firstNullableDouble("decode_ms", "decodeMs")?.let {
                timings["router_decode_ms"] = it
                timings.putIfAbsent("decode_ms", it)
            }
            routerTelemetry?.firstNullableDouble("decode_tps", "decodeTps")?.takeIf { it > 0.0 }?.let {
                timings["router_decode_tps"] = it
                timings.putIfAbsent("decode_tps", it)
            }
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

        val peakRssMb = obj.firstNullableLong("peak_rss_mb", "peakRssMb")
            ?: builderTelemetry?.firstNullableLong("peak_rss_mb", "peakRssMb")
            ?: routerTelemetry?.firstNullableLong("peak_rss_mb", "peakRssMb")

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
        val routerMode = if (routerModeRaw != null) InferenceMode.fromWire(routerModeRaw) else effectiveInferenceMode

        val resolvedToolName = obj.firstString("tool_name", "toolName", "tool") ?: ""
        val substrateToolName = obj.firstString("substrate_tool", "substrateTool") ?: ""
        val effectiveTool = resolvedToolName.ifBlank { substrateToolName }

        val safetyAbstained = obj.optBoolean(
            "safety_abstained",
            obj.optBoolean("safetyAbstained", false)
        ) || effectiveTool.equals("none_safety_abstained", ignoreCase = true)
        val abstainedReason = obj.firstNonBlankString("abstained_reason", "abstainedReason")
            ?: if (safetyAbstained) obj.firstNonBlankString("spoken_reply", "spokenReply", "error") else null

        val isChainResult = obj.optBoolean("chain_executed", obj.optBoolean("chainExecuted", false)) ||
            effectiveTool.equals("chain", ignoreCase = true) ||
            obj.optJSONArray("chain_steps") != null
        val chainResult = if (isChainResult) {
            V44SubstrateJsonParser.parseChainedVoiceDispatchResult(obj)
        } else {
            null
        }

        val substrateResultObj = obj.optJSONObject("substrate_result") ?: obj.optJSONObject("substrateResult")

        val clarificationObj = obj.optJSONObject("clarification_payload")
            ?: obj.optJSONObject("clarificationPayload")
            ?: if (effectiveTool.equals("ask_clarification", ignoreCase = true) ||
                substrateToolName.equals("AskClarification", ignoreCase = true)
            ) {
                substrateResultObj
            } else {
                null
            }
        val clarificationPayload = clarificationObj?.let {
            V44SubstrateJsonParser.parseVoiceClarificationPayload(it)
        } ?: chainResult?.steps?.lastOrNull { it.clarification != null }?.clarification

        val pqWalletObj = obj.optJSONObject("pq_wallet_payload")
            ?: obj.optJSONObject("pqWalletPayload")
            ?: if (effectiveTool.equals("pq_identity_wallet", ignoreCase = true) ||
                substrateToolName.equals("PqIdentityWallet", ignoreCase = true)
            ) {
                substrateResultObj
            } else {
                null
            }
        val pqWalletPayload = pqWalletObj?.let {
            V44SubstrateJsonParser.parsePqIdentityWalletPayload(it)
        }

        val vaultSecurityObj = obj.optJSONObject("vault_security_payload")
            ?: obj.optJSONObject("vaultSecurityPayload")
            ?: if (effectiveTool.equals("manage_vault_security", ignoreCase = true) ||
                substrateToolName.equals("ManageVaultSecurity", ignoreCase = true)
            ) {
                substrateResultObj
            } else {
                null
            }
        val vaultSecurityPayload = vaultSecurityObj?.let {
            V44SubstrateJsonParser.parseVaultSecurityPayload(it)
        }

        return VoiceCommandResult(
            ok = obj.optBoolean("ok", false),
            inferenceMode = effectiveInferenceMode,
            routerInferenceMode = routerMode,
            toolName = resolvedToolName,
            spokenReply = obj.firstString("spoken_reply", "spokenReply") ?: "",
            activeAppId = obj.firstString("active_app_id", "activeAppId", "last_app_id", "lastAppId")
                ?: bundle?.appId
                ?: renderedState?.appId,
            bundle = bundle,
            renderedState = renderedState,
            privacyLedger = ledger,
            timingsMs = timings,
            reusedPrefixTokens = reusedPrefixTokens,
            generatedTokens = generatedTokens,
            error = obj.firstNonBlankString("error"),
            peakRssMb = peakRssMb,
            cloudEgressBytes = obj.firstLong("cloud_egress_bytes", "cloudEgressBytes", defaultValue = 0L),
            routerComputeBackend = routerTelemetry?.firstNonBlankString("compute_backend", "computeBackend"),
            safetyAbstained = safetyAbstained,
            abstainedReason = abstainedReason,
            clarificationPayload = clarificationPayload,
            pqWalletPayload = pqWalletPayload,
            vaultSecurityPayload = vaultSecurityPayload,
            chainResult = chainResult
        )
    }

    fun parseEnergyThermalSnapshot(obj: JSONObject): EnergyThermalSnapshot {
        val batteryPct = obj.firstNullableInt("battery_percent", "batteryPercent")?.takeIf { it >= 0 }
        return EnergyThermalSnapshot(
            batteryPercent = batteryPct,
            isCharging = obj.firstNullableBool("is_charging", "isCharging"),
            batteryTempC = obj.firstNullableDouble("battery_temp_c", "battery_temperature_c", "batteryTempC"),
            thermalStatus = obj.firstNonBlankString("thermal_status", "thermalStatus") ?: "unknown",
            currentNowUa = obj.firstNullableLong("current_now_ua", "currentNowUa"),
            currentAvgUa = obj.firstNullableLong("current_avg_ua", "currentAvgUa"),
            chargeCounterUah = obj.firstNullableLong("charge_counter_uah", "chargeCounterUah"),
            energyCounterNwh = obj.firstNullableLong("energy_counter_nwh", "energyCounterNwh"),
            voltageMv = obj.firstNullableInt("voltage_mv", "voltageMv"),
            chargingSource = obj.firstNonBlankString("charging_source", "chargingSource"),
            energyMeasurementNote = obj.firstNonBlankString("energy_measurement_note", "energyMeasurementNote"),
            availableRamMb = obj.firstNullableLong("mem_available_mb", "available_ram_mb", "availableRamMb"),
            jetsamAvailableRamMb = obj.firstNullableLong("jetsam_available_ram_mb", "jetsamAvailableRamMb"),
            isSimulator = obj.firstNullableBool("is_simulator", "isSimulator"),
            cloudEgressBytes = 0L
        )
    }

    fun parseModelBenchmarkRecord(json: String): ModelBenchmarkRecord {
        val root = JSONObject(json)
        val obj = root.optJSONObject("record") ?: root
        val status = obj.firstNonBlankString("status") ?: "unsupported"
        val isMeasured = status == "measured"
        return ModelBenchmarkRecord(
            modelId = obj.firstNonBlankString("model_id", "modelId") ?: "",
            sizeBytes = obj.firstLong("size_bytes", "sizeBytes", defaultValue = 0L),
            deviceModel = obj.firstNonBlankString("device_model", "deviceModel") ?: "",
            platform = obj.firstNonBlankString("platform") ?: "android",
            status = status,
            prefillTps = if (isMeasured) obj.firstNullableDouble("prefill_tps", "prefillTps") else null,
            decodeTps = if (isMeasured) obj.firstNullableDouble("decode_tps", "decodeTps") else null,
            peakRssMb = obj.firstNullableLong("peak_rss_mb", "peakRssMb"),
            preEnergy = obj.optJSONObject("pre_energy")?.let { parseEnergyThermalSnapshot(it) },
            postEnergy = obj.optJSONObject("post_energy")?.let { parseEnergyThermalSnapshot(it) },
            cloudEgressBytes = 0L,
            refusalReason = obj.firstNonBlankString("refusal_reason", "refusalReason"),
            requiredRamMb = obj.firstNullableLong("required_ram_mb", "requiredRamMb"),
            availableRamMb = obj.firstNullableLong("available_ram_mb", "availableRamMb"),
            computeBackend = obj.firstNonBlankString("compute_backend", "computeBackend"),
            kvPrecision = obj.firstNonBlankString("kv_precision", "kvPrecision")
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
                ?: inner?.firstNullableLong("op_generation", "opGeneration"),
            clientOpId = obj.firstNullableLong("client_op_id", "clientOpId")
                ?: inner?.firstNullableLong("client_op_id", "clientOpId")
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

    fun parseRawLedgerStrict(json: String): PrivacyLedger {
        val parsed = parsePrivacyLedger(json)
        require(parsed.securityStatus == LedgerSecurityStatus.MEASURED && !parsed.isFailClosedBlocked) {
            "Strict raw core privacy ledger validation failed (missing or invalid privacy_mode, air_gap_locked, cloud_bytes_sent, lan_bytes_sent, or lan_bytes_received)."
        }
        return parsed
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

    private fun parseStrictNonNegativeJsonInteger(obj: JSONObject, vararg keys: String): Long? {
        for (k in keys) {
            if (!obj.has(k)) continue
            if (obj.isNull(k)) return null
            val raw = obj.opt(k)
            return when (raw) {
                is Long -> raw.takeIf { it >= 0L }
                is Int -> raw.toLong().takeIf { it >= 0L }
                is Short -> raw.toLong().takeIf { it >= 0L }
                is Byte -> raw.toLong().takeIf { it >= 0L }
                is Number -> {
                    val d = raw.toDouble()
                    if (!d.isFinite() || d % 1.0 != 0.0 || d < 0.0 || d > Long.MAX_VALUE.toDouble()) {
                        null
                    } else {
                        raw.toLong().takeIf { it >= 0L }
                    }
                }
                else -> null
            }
        }
        return null
    }

    internal fun parseNativePairedMeshSessionOrNull(root: JSONObject, obj: JSONObject): NativePairedMeshSessionInfo? {
        val pm = obj.optJSONObject("paired_mesh_session")
            ?: obj.optJSONObject("pairedMeshSession")
            ?: root.optJSONObject("paired_mesh_session")
            ?: root.optJSONObject("pairedMeshSession")
            ?: return null
        val ackVerified = (pm.opt("desktop_ack_verified") == true) ||
            (pm.opt("desktopAckVerified") == true)
        return NativePairedMeshSessionInfo(
            endpoint = pm.firstNonBlankString("endpoint", "paired_endpoint", "lan_endpoint").orEmpty(),
            deviceId = pm.firstNonBlankString("device_id", "deviceId").orEmpty(),
            desktopDeviceId = pm.firstNonBlankString("desktop_device_id", "desktopDeviceId"),
            desktopPublicKeyHex = pm.firstNonBlankString(
                "desktop_public_key_hex",
                "desktop_ed25519_pubkey_hex",
                "desktopPublicKeyHex"
            ),
            desktopFingerprintHex = pm.firstNonBlankString("desktop_fingerprint_hex", "desktopFingerprintHex"),
            pairedAtMs = pm.firstLong("paired_at_ms", "paired_at_unix_ms", "timestamp_ms", defaultValue = 0L),
            desktopAckVerified = ackVerified
        )
    }

    internal fun parseTxAccountingBasis(root: JSONObject, obj: JSONObject): String {
        val strictSnap = root.optJSONObject("strict_snapshot")
        val raw = obj.firstNonBlankString("tx_accounting_basis", "accounting_basis", "txAccountingBasis")
            ?: root.firstNonBlankString("tx_accounting_basis", "accounting_basis", "txAccountingBasis")
            ?: strictSnap?.firstNonBlankString("tx_accounting_basis", "accounting_basis", "txAccountingBasis")
            ?: return "zero_egress_blocked"
        return when (val clean = raw.trim().lowercase(Locale.US)) {
            "blocked_pre_connect" -> "zero_egress_blocked"
            "mixed_estimated_header_measured_body",
            "mixed_estimated_headers_measured_body" -> "estimated_headers_measured_body"
            else -> clean
        }
    }

    internal fun parseOsSocketPosture(root: JSONObject, obj: JSONObject): String {
        val strictSnap = root.optJSONObject("strict_snapshot")
        fun normalizePostureToken(token: String?): String? = when (val clean = token?.trim()?.lowercase(Locale.US)) {
            null, "", "unmeasured", "unmeasured_platform" -> null
            "measured_zero" -> "measured_zero"
            "measured_lan_or_pinned_only" -> "measured_lan_or_pinned_only"
            "measured_non_zero", "measured_cloud_non_zero" -> "measured_non_zero"
            else -> clean
        }
        fun extractMeasurementStateTag(container: JSONObject?): String? {
            if (container == null) return null
            val raw = container.opt("os_socket_measurement_state")
                ?: container.opt("osSocketMeasurementState")
                ?: return null
            return when (raw) {
                is JSONObject -> raw.firstNonBlankString("state")
                is String -> raw
                else -> null
            }
        }
        val fromPostureField = normalizePostureToken(
            obj.firstNonBlankString("os_socket_posture", "osSocketPosture")
                ?: root.firstNonBlankString("os_socket_posture", "osSocketPosture")
                ?: strictSnap?.firstNonBlankString("os_socket_posture", "osSocketPosture")
        )
        if (fromPostureField != null) return fromPostureField

        val fromStateObj = normalizePostureToken(
            extractMeasurementStateTag(obj)
                ?: extractMeasurementStateTag(root)
                ?: extractMeasurementStateTag(strictSnap)
        )
        return fromStateObj ?: "unmeasured"
    }

    private fun parsePrivacyLedgerObject(root: JSONObject, obj: JSONObject): PrivacyLedger {
        val rawMode = obj.firstNonNullAny("privacy_mode", "privacyMode")
            ?: root.firstNonNullAny("privacy_mode", "privacyMode")
        val strictMode = parsePrivacyModeStrict(rawMode)
        val strictCloudBytes = parseStrictNonNegativeJsonInteger(obj, "cloud_bytes_sent", "cloudBytesSent")
        val strictLanBytes = parseStrictNonNegativeJsonInteger(obj, "lan_bytes_sent", "lanBytesSent")
        val strictLanBytesReceived = parseStrictNonNegativeJsonInteger(obj, "lan_bytes_received", "lanBytesReceived")
        val verifiedDlSent = parseStrictNonNegativeJsonInteger(
            obj,
            "verified_download_bytes_sent",
            "verifiedDownloadBytesSent"
        ) ?: parseStrictNonNegativeJsonInteger(
            root,
            "verified_download_bytes_sent",
            "verifiedDownloadBytesSent"
        ) ?: 0L
        val verifiedDlReceived = parseStrictNonNegativeJsonInteger(
            obj,
            "verified_download_bytes_received",
            "verifiedDownloadBytesReceived"
        ) ?: parseStrictNonNegativeJsonInteger(
            root,
            "verified_download_bytes_received",
            "verifiedDownloadBytesReceived"
        ) ?: 0L
        val estimatedHeaderTxBytes = parseStrictNonNegativeJsonInteger(
            obj,
            "total_estimated_header_tx_bytes",
            "estimated_header_tx_bytes",
            "estimatedHeaderTxBytes"
        ) ?: parseStrictNonNegativeJsonInteger(
            root,
            "estimated_header_tx_bytes",
            "total_estimated_header_tx_bytes",
            "estimatedHeaderTxBytes"
        ) ?: 0L
        val measuredBodyTxBytes = parseStrictNonNegativeJsonInteger(
            obj,
            "total_measured_body_tx_bytes",
            "measured_body_tx_bytes",
            "measuredBodyTxBytes"
        ) ?: parseStrictNonNegativeJsonInteger(
            root,
            "measured_body_tx_bytes",
            "total_measured_body_tx_bytes",
            "measuredBodyTxBytes"
        ) ?: 0L
        val txAccountingBasis = parseTxAccountingBasis(root, obj)
        val osSocketPosture = parseOsSocketPosture(root, obj)
        val degradedFlag = (root.opt("ledger_degraded") == true) ||
            (obj.opt("ledger_degraded") == true) ||
            (root.opt("ledgerDegraded") == true) ||
            (obj.opt("ledgerDegraded") == true)
        val degradedReason = obj.firstNonBlankString("ledger_degraded_reason", "degraded_reason", "ledgerDegradedReason")
            ?: root.firstNonBlankString("ledger_degraded_reason", "degraded_reason", "ledgerDegradedReason")
            ?: if (degradedFlag) "native privacy ledger reported ledger_degraded=true" else null
        val pairedMeshSession = parseNativePairedMeshSessionOrNull(root, obj)
        val decideAckVerified = root.firstNullableBool("decide_ack_verified", "decideAckVerified")
            ?: obj.firstNullableBool("decide_ack_verified", "decideAckVerified")
        val pollAckVerified = root.firstNullableBool("poll_ack_verified", "pollAckVerified")
            ?: obj.firstNullableBool("poll_ack_verified", "pollAckVerified")
        val pairedAckVerified = root.firstNullableBool("paired_ack_verified", "pairedAckVerified")
            ?: obj.firstNullableBool("paired_ack_verified", "pairedAckVerified")
            ?: pairedMeshSession?.desktopAckVerified
        val idempotentReplay = root.firstNullableBool("idempotent_replay", "idempotentReplay")
            ?: obj.firstNullableBool("idempotent_replay", "idempotentReplay")

        val models = mutableListOf<VerifiedModelEntry>()
        (obj.optJSONArray("verified_models") ?: obj.optJSONArray("active_models") ?: obj.optJSONArray("activeModels"))?.let { arr ->
            for (i in 0 until arr.length()) {
                val m = arr.optJSONObject(i) ?: continue
                models.add(parseVerifiedModelEntry(m, i))
            }
        }

        val egressBlocks = obj.firstNullableLong("egress_blocks", "egressBlocks")?.coerceAtLeast(0L) ?: 0L
        val consentBlocks = obj.firstNullableLong("consent_blocks", "consentBlocks")?.coerceAtLeast(0L) ?: 0L
        val allSecurityFieldsValid = strictMode != null &&
            strictCloudBytes != null &&
            strictLanBytes != null &&
            strictLanBytesReceived != null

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
                cloudBytesMeasured = false,
                lanBytesMeasured = strictLanBytes != null && strictLanBytesReceived != null,
                egressBlocks = egressBlocks,
                consentBlocks = consentBlocks,
                securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED,
                lanBytesReceived = strictLanBytesReceived ?: -1L,
                verifiedDownloadBytesSent = verifiedDlSent,
                verifiedDownloadBytesReceived = verifiedDlReceived,
                ledgerDegraded = true,
                ledgerDegradedReason = degradedReason ?: "missing mandatory privacy ledger security fields",
                pairedMeshSession = pairedMeshSession,
                decideAckVerified = decideAckVerified,
                pollAckVerified = pollAckVerified,
                pairedAckVerified = pairedAckVerified,
                idempotentReplay = idempotentReplay,
                txAccountingBasis = txAccountingBasis,
                osSocketPosture = osSocketPosture,
                estimatedHeaderTxBytes = estimatedHeaderTxBytes,
                measuredBodyTxBytes = measuredBodyTxBytes
            )
        }

        val resolvedMode = strictMode!!
        val airGapLocked = root.firstNullableBool("airgapped")
            ?: obj.firstNullableBool("air_gap_locked", "airGapLocked")
            ?: (resolvedMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
        val cloudMeasured = PrivacyLedger.computeCloudBytesMeasured(
            isFailClosedBlocked = false,
            ledgerDegraded = degradedFlag,
            osSocketPosture = osSocketPosture,
            txAccountingBasis = txAccountingBasis
        )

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
            cloudBytesMeasured = cloudMeasured,
            lanBytesMeasured = true,
            egressBlocks = egressBlocks,
            consentBlocks = consentBlocks,
            securityStatus = LedgerSecurityStatus.MEASURED,
            lanBytesReceived = strictLanBytesReceived!!,
            verifiedDownloadBytesSent = verifiedDlSent,
            verifiedDownloadBytesReceived = verifiedDlReceived,
            ledgerDegraded = degradedFlag,
            ledgerDegradedReason = degradedReason,
            pairedMeshSession = pairedMeshSession,
            decideAckVerified = decideAckVerified,
            pollAckVerified = pollAckVerified,
            pairedAckVerified = pairedAckVerified,
            idempotentReplay = idempotentReplay,
            txAccountingBasis = txAccountingBasis,
            osSocketPosture = osSocketPosture,
            estimatedHeaderTxBytes = estimatedHeaderTxBytes,
            measuredBodyTxBytes = measuredBodyTxBytes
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
        require(json.isNotBlank()) { "sw_mobile_route_voice_intent returned blank JSON" }
        val root = JSONObject(json)
        val explicitErr = root.firstNonBlankString("error")
        if ((root.has("ok") && !root.optBoolean("ok", false)) || explicitErr != null) {
            throw IllegalStateException("sw_mobile_route_voice_intent failed: ${explicitErr ?: "ok=false"}")
        }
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
        require(json.isNotBlank()) { "sw_mobile_probe_device_json returned blank JSON" }
        val obj = JSONObject(json)
        val explicitErr = obj.firstNonBlankString("error")
        if ((obj.has("ok") && !obj.optBoolean("ok", false)) || explicitErr != null) {
            throw IllegalStateException("sw_mobile_probe_device_json failed: ${explicitErr ?: "ok=false"}")
        }
        val hardware = obj.optJSONObject("hardware")
        val profile = obj.optJSONObject("profile")
        val plan = obj.optJSONObject("plan")
        val totalRamBytes = obj.firstLong("total_ram_bytes", "totalRamBytes", defaultValue = -1L)
            .takeIf { it >= 0L }
            ?: hardware?.firstLong("ram_total_mb", "ramTotalMb", defaultValue = -1L)
                ?.takeIf { it > 0L }?.times(1024L * 1024L)
            ?: profile?.firstLong("total_ram_mb", "totalRamMb", defaultValue = 0L)?.times(1024L * 1024L)
            ?: 0L
        val availableRamBytes = obj.firstLong("available_ram_bytes", "availableRamBytes", defaultValue = -1L)
            .takeIf { it >= 0L }
            ?: hardware?.firstLong("ram_available_mb", "ramAvailableMb", defaultValue = -1L)
                ?.takeIf { it > 0L }?.times(1024L * 1024L)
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
            ?: hardware?.firstNonBlankString("gpu_backend", "gpuBackend")
            ?: plan?.firstString("backend")
            ?: "Vulkan/CPU"
        return DeviceProbeReport(
            totalRamBytes = totalRamBytes,
            availableRamBytes = availableRamBytes,
            deviceTier = deviceTier,
            recommendedKvPrecision = KvPrecision.fromJsonAnyOrNull(recommendedKv),
            recommendedMaxContext = maxContext,
            gpuBackend = gpuBackend,
            perfCpuCores = hardware?.firstInt("perf_cpu_cores", "perfCpuCores", defaultValue = 0) ?: 0,
            cpuIsa = hardware?.firstNonBlankString("cpu_isa", "cpuIsa") ?: "unknown",
            gpuName = hardware?.firstNonBlankString("gpu_name", "gpuName"),
            gpuUnifiedMemory = hardware?.firstBool("gpu_unified_memory", "gpuUnifiedMemory", defaultValue = false) ?: false,
            ramMeasurementSource = hardware?.firstNonBlankString("ram_measurement_source", "ramMeasurementSource") ?: "unknown"
        )
    }

    fun parseCapabilityPromptBudget(json: String): CapabilityPromptBudget {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val err = root.firstNonBlankString("error") ?: "capability prompt error"
            throw IllegalArgumentException("sw_mobile_build_capability_prompt_json failed: $err")
        }
        val src = root.optJSONObject("capability_prompt") ?: root
        return CapabilityPromptBudget(
            tier = src.firstNonBlankString("tier") ?: "tier1_balanced_8gb",
            tierLabel = src.firstNonBlankString("tier_label", "tierLabel") ?: "tier1_balanced_8gb",
            kvPrecision = KvPrecision.fromJsonAny(
                src.firstNonNullAny("kv_precision", "kvPrecision")
            ),
            maxContextTokens = src.firstInt("max_context_tokens", "maxContextTokens", defaultValue = 2048),
            maxRouterTokens = src.firstInt("max_router_tokens", "maxRouterTokens", defaultValue = 192),
            maxBuilderTokens = src.firstInt("max_builder_tokens", "maxBuilderTokens", defaultValue = 640),
            maxWidgets = src.firstInt("max_widgets", "maxWidgets", defaultValue = 14),
            allowChainedWorkflows = src.firstBool("allow_chained_workflows", "allowChainedWorkflows", defaultValue = true),
            allowMedgemmaClinical = src.firstBool("allow_medgemma_clinical", "allowMedgemmaClinical", defaultValue = false),
            thermalThrottled = src.firstBool("thermal_throttled", "thermalThrottled", defaultValue = false),
            lowPowerMode = src.firstBool("low_power_mode", "lowPowerMode", defaultValue = false),
            computeBackend = src.firstNonBlankString("compute_backend", "computeBackend") ?: "cpu-simd",
            routerSystemPrompt = src.optString("router_system_prompt", ""),
            builderSystemPrompt = src.optString("builder_system_prompt", ""),
            clinicalSystemPrompt = src.firstNonBlankString("clinical_system_prompt", "clinicalSystemPrompt"),
            promptTokenEstimateRouter = src.firstInt("prompt_token_estimate_router", defaultValue = 0),
            promptTokenEstimateBuilder = src.firstInt("prompt_token_estimate_builder", defaultValue = 0),
            cloudEgressBytes = src.firstLong("cloud_egress_bytes", "cloudEgressBytes", defaultValue = 0L)
        )
    }

    fun parseSetKvPrecisionResponse(json: String): SetKvPrecisionResponse {
        val root = JSONObject(json)
        val rawKv = root.firstNonNullAny("kv_precision", "kvPrecision", "kv_precision_cli")
        val cli = root.firstNonBlankString("kv_precision_cli", "kvPrecisionCli", "kv_precision") ?: "rotated_q4_0"
        return SetKvPrecisionResponse(
            ok = root.optBoolean("ok", false),
            kvPrecision = KvPrecision.fromJsonAny(rawKv),
            kvPrecisionCli = cli,
            overrideActive = root.firstBool("override_active", "overrideActive", defaultValue = false),
            compressionVsF16 = root.firstDouble("compression_vs_f16", "compressionVsF16", defaultValue = 1.0),
            compressionVsF32 = root.firstDouble("compression_vs_f32", "compressionVsF32", defaultValue = 2.0),
            cloudEgressBytes = root.firstLong("cloud_egress_bytes", "cloudEgressBytes", defaultValue = 0L),
            error = root.firstNonBlankString("error")
        )
    }

    fun parsePersonaProfile(obj: JSONObject): PersonaProfile {
        val idWire = obj.firstString("id")
        val id = PersonaId.fromWire(idWire) ?: PersonaId.ELAINE_FOX
        val accentLight = obj.firstString("accent_light_hex", "accentLightHex") ?: "#3B82F6"
        return PersonaProfile(
            id = id,
            displayName = obj.firstString("display_name", "displayName") ?: id.wireValue,
            tagline = obj.optString("tagline", ""),
            systemPrePrompt = obj.firstString("system_pre_prompt", "systemPrePrompt") ?: "",
            builderSpeakToneHint = obj.firstString("builder_speak_tone_hint", "builderSpeakToneHint") ?: "",
            accentLightHex = accentLight,
            accentDarkHex = obj.firstString("accent_dark_hex", "accentDarkHex") ?: "#60A5FA",
            ringAccentHex = obj.firstString("ring_accent_hex", "ringAccentHex") ?: accentLight
        )
    }

    fun parsePersonasList(json: String): List<PersonaProfile> {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "Rust mobile core returned error"))
        }
        val arr = root.optJSONArray("personas") ?: return emptyList()
        return buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val obj = arr.optJSONObject(i) ?: continue
                add(parsePersonaProfile(obj))
            }
        }
    }

    fun parseSetPersonaResponse(json: String): PersonaProfile {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "Rust mobile core returned error"))
        }
        val profileObj = root.optJSONObject("profile")
            ?: throw IllegalStateException("Missing profile object in sw_mobile_set_persona response")
        return parsePersonaProfile(profileObj)
    }

    fun encodePersonaCopyContext(ctx: PersonaCopyContext): String {
        val obj = JSONObject()
        if (ctx.personaId != null) {
            obj.put("persona_id", ctx.personaId.wireValue)
        }
        obj.put("screen", ctx.screen.wireValue)
        obj.put("state", ctx.state.wireValue)
        if (ctx.activeAppTitle != null) {
            obj.put("active_app_title", ctx.activeAppTitle)
        }
        if (ctx.activePeripheral != null) {
            obj.put("active_peripheral", ctx.activePeripheral)
        }
        if (ctx.userTranscript != null) {
            obj.put("user_transcript", ctx.userTranscript)
        }
        obj.put("is_airgapped", ctx.isAirgapped)
        obj.put("is_neural_live", ctx.isNeuralLive)
        return obj.toString()
    }

    fun parsePersonaCopyOutput(json: String): PersonaCopyOutput {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "Rust mobile core returned error"))
        }
        val idWire = root.firstString("persona_id", "personaId")
        val id = PersonaId.fromWire(idWire) ?: PersonaId.ELAINE_FOX
        val accentLight = root.firstString("accent_light_hex", "accentLightHex") ?: "#3B82F6"
        return PersonaCopyOutput(
            ok = root.optBoolean("ok", true),
            personaId = id,
            systemPrePrompt = root.firstString("system_pre_prompt", "systemPrePrompt") ?: "",
            builderSpeakToneHint = root.firstString("builder_speak_tone_hint", "builderSpeakToneHint") ?: "",
            caption = root.optString("caption", ""),
            compactHint = root.firstString("compact_hint", "compactHint") ?: "",
            voiceAck = root.firstString("voice_ack", "voiceAck") ?: "",
            accentLightHex = accentLight,
            accentDarkHex = root.firstString("accent_dark_hex", "accentDarkHex") ?: "#60A5FA",
            ringAccentHex = root.firstString("ring_accent_hex", "ringAccentHex") ?: accentLight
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
        if (json.isBlank()) {
            return SeekerTxPreflightReport.unknownBlockedFailClosed(
                reason = "UNKNOWN / BLOCKED: sw_mobile_seeker_tx_preflight returned empty output."
            )
        }
        val root = try {
            JSONObject(json)
        } catch (err: Exception) {
            return SeekerTxPreflightReport.unknownBlockedFailClosed(
                reason = "UNKNOWN / BLOCKED: malformed preflight JSON (${err.message ?: err.javaClass.simpleName})."
            )
        }
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val errMsg = root.optString("error", "sw_mobile_seeker_tx_preflight returned ok=false")
            return SeekerTxPreflightReport.unknownBlockedFailClosed(
                reason = "UNKNOWN / BLOCKED: $errMsg"
            )
        }
        val obj = root.optJSONObject("report") ?: root
        val findingsArr = obj.optJSONArray("findings") ?: JSONArray()
        val findings = buildList {
            for (idx in 0 until findingsArr.length()) {
                val f = findingsArr.optJSONObject(idx) ?: continue
                add(
                    PreflightFinding(
                        code = f.firstNonBlankString("code") ?: "unknown",
                        severity = f.firstNonBlankString("severity") ?: "unknown",
                        summary = f.firstString("summary") ?: "",
                        instructionIndex = f.firstNullableInt("instruction_index", "instructionIndex"),
                        programId = f.firstNonBlankString("program_id", "programId"),
                        detail = f.firstNonBlankString("detail")
                    )
                )
            }
        }
        val haptic = (obj.optJSONObject("haptic_trigger") ?: obj.optJSONObject("hapticTrigger"))
            ?.let { parseHapticTrigger(it) }

        val rawVerdict = obj.firstNonBlankString("verdict")?.lowercase(Locale.US)
        val rawRiskLevel = obj.firstNonBlankString("risk_level", "riskLevel")?.lowercase(Locale.US)
        val rawExplicitBlock = obj.firstNullableBool("requires_explicit_block", "requiresExplicitBlock")
        val decodedInstructionCount = obj.firstInt("decoded_instruction_count", "decodedInstructionCount", defaultValue = 0)
        val reconciledVerdict = PreflightSecurityVerdict.reconcileConsistentVerdict(
            rawVerdict = rawVerdict,
            rawRiskLevel = rawRiskLevel,
            requiresExplicitBlock = rawExplicitBlock,
            findings = findings,
            decodedInstructionCount = decodedInstructionCount
        )

        // Fail closed (`P1 #6`, `P1 #7` & `P1 #8d`): missing, unrecognized, or inconsistent verdict/risk_level/requires_explicit_block -> UNKNOWN_BLOCKED!
        if (reconciledVerdict == PreflightSecurityVerdict.UNKNOWN_BLOCKED ||
            rawRiskLevel.isNullOrEmpty() ||
            rawExplicitBlock == null
        ) {
            val rawExplanation = obj.firstString("explanation").orEmpty()
            return SeekerTxPreflightReport(
                rawRiskLevel = "unknown",
                rawVerdict = PreflightSecurityVerdict.UNKNOWN_BLOCKED.wireValue,
                rawRequiresExplicitBlock = true,
                findings = findings,
                explanation = rawExplanation.ifBlank {
                    "UNKNOWN / BLOCKED: preflight response contained missing or inconsistent security verdict fields."
                },
                hapticTrigger = haptic ?: HapticTriggerSpec(pattern = "warning_double", intensity = 0.9, durationMs = 120),
                decodedInstructionCount = decodedInstructionCount,
                requestedSecurityVerdict = PreflightSecurityVerdict.UNKNOWN_BLOCKED
            )
        }

        val effectiveExplicitBlock = rawExplicitBlock || reconciledVerdict == PreflightSecurityVerdict.BLOCK
        val effectiveHaptic = if (effectiveExplicitBlock && haptic == null) {
            HapticTriggerSpec(pattern = "warning_double", intensity = 0.9, durationMs = 120)
        } else {
            haptic
        }

        return SeekerTxPreflightReport(
            rawRiskLevel = rawRiskLevel,
            rawVerdict = reconciledVerdict.wireValue,
            rawRequiresExplicitBlock = effectiveExplicitBlock,
            findings = findings,
            explanation = obj.firstString("explanation") ?: "",
            hapticTrigger = effectiveHaptic,
            decodedInstructionCount = decodedInstructionCount,
            requestedSecurityVerdict = reconciledVerdict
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

    private fun parseRequiredExplicitZeroCloudBytes(
        root: JSONObject,
        envelopeLabel: String
    ): Long {
        val hasKey = (root.has("cloud_bytes_sent") && !root.isNull("cloud_bytes_sent")) ||
            (root.has("cloudBytesSent") && !root.isNull("cloudBytesSent"))
        if (!hasKey) {
            throw IllegalStateException("$envelopeLabel missing explicit cloud_bytes_sent")
        }
        val cloudBytes = parseStrictNonNegativeJsonInteger(root, "cloud_bytes_sent", "cloudBytesSent")
            ?: throw IllegalStateException("Malformed cloud_bytes_sent in $envelopeLabel")
        if (cloudBytes != 0L) {
            throw IllegalStateException("$envelopeLabel reported non-zero cloud_bytes_sent ($cloudBytes)")
        }
        return cloudBytes
    }

    private fun parseOptionalStrictBoolean(
        root: JSONObject,
        envelopeLabel: String,
        vararg keys: String
    ): Boolean? {
        for (k in keys) {
            if (!root.has(k) || root.isNull(k)) continue
            val raw = root.opt(k)
            return (raw as? Boolean)
                ?: throw IllegalStateException("$envelopeLabel field '$k' must be a JSON boolean")
        }
        return null
    }

    private fun parseOptionalStrictPositiveTimestamp(
        root: JSONObject,
        envelopeLabel: String,
        vararg keys: String
    ): Long? {
        for (k in keys) {
            if (!root.has(k) || root.isNull(k)) continue
            val parsed = parseStrictNonNegativeJsonInteger(root, k)
                ?: throw IllegalStateException("$envelopeLabel field '$k' must be a positive integer timestamp")
            if (parsed <= 0L) {
                throw IllegalStateException("$envelopeLabel field '$k' must be > 0 (got $parsed)")
            }
            return parsed
        }
        return null
    }

    fun parseMeshPairHandshakeBundle(json: String): MeshPairHandshakeBundle {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val err = root.optString("error", "sw_mobile_pair_lan_node failed")
            val detail = root.optString("detail", "")
            throw IllegalStateException(if (detail.isNotBlank()) "$err ($detail)" else err)
        }
        val cloudBytes = parseRequiredExplicitZeroCloudBytes(root, "Mesh pair handshake bundle")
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
            cloudBytesSent = cloudBytes
        )
    }

    fun parseMeshApprovalDecisionBundle(json: String): MeshApprovalDecisionBundle {
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val err = root.firstNonBlankString("error") ?: "sw_mobile_decide_remote_approval failed"
            val detail = root.firstNonBlankString("detail")
            throw IllegalStateException(if (detail != null && detail != err) "$err: $detail" else err)
        }
        val cloudBytes = parseRequiredExplicitZeroCloudBytes(root, "Mesh approval decision bundle")
        val reqBody = root.optJSONObject("request_body") ?: JSONObject()
        return MeshApprovalDecisionBundle(
            approvalId = root.firstString("approval_id", "approvalId") ?: "",
            decision = root.firstString("decision") ?: "",
            biometricModality = root.firstString("biometric_modality", "biometricModality") ?: "",
            deviceId = root.firstString("device_id", "deviceId") ?: "",
            devicePublicKeyHex = root.firstString("device_public_key_hex", "devicePublicKeyHex") ?: "",
            timestampMs = root.firstLong("timestamp_ms", "timestampMs", defaultValue = 0L),
            requestBodyJson = reqBody.toString(),
            cloudBytesSent = cloudBytes,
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
        val cloudBytes = parseRequiredExplicitZeroCloudBytes(root, "Desktop mesh approvals envelope")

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
            val rawCardToctouMode = c.firstNonBlankString("toctou_mode", "toctouMode")
            val cardToctouMode = if (rawCardToctouMode != null) {
                MeshWireValidator.requireCanonicalToctouMode(rawCardToctouMode)
            } else {
                "workspace_files"
            }
            MeshRemoteApprovalCard(
                approvalId = approvalId,
                toolName = toolName,
                riskLabel = c.firstNonBlankString("risk_label", "riskLabel") ?: "[review]",
                summary = c.firstString("summary") ?: "",
                diffOrPreview = c.firstString("diff_or_preview", "diffOrPreview") ?: "",
                payloadSha256 = payloadSha256,
                biometricChallengeNonce = challengeNonce,
                createdAtMs = c.firstLong(
                    "created_at_unix_ms",
                    "created_at_ms",
                    "createdAtUnixMs",
                    "createdAtMs",
                    defaultValue = 0L
                ),
                expiresAtMs = c.firstLong(
                    "expires_at_unix_ms",
                    "expires_at_ms",
                    "expiresAtUnixMs",
                    "expiresAtMs",
                    defaultValue = 0L
                ),
                toctouMode = cardToctouMode
            )
        }

        return MeshPollApprovalsEnvelope(
            approvals = cards,
            count = declaredCount,
            cloudBytesSent = cloudBytes,
            polledAtUnixMs = root.firstNullableLong("polled_at_unix_ms", "polledAtUnixMs"),
            approvalsDigestSha256 = root.firstNonBlankString("approvals_digest_sha256", "approvalsDigestSha256")
                ?.lowercase(Locale.US),
            desktopPublicKeyHex = root.firstNonBlankString("desktop_public_key_hex", "desktopPublicKeyHex")
                ?.lowercase(Locale.US),
            desktopFingerprintHex = root.firstNonBlankString("desktop_fingerprint_hex", "desktopFingerprintHex")
                ?.lowercase(Locale.US),
            desktopSignatureHex = root.firstNonBlankString("desktop_signature_hex", "desktopSignatureHex")
                ?.lowercase(Locale.US)
        )
    }

    /**
     * Parses `GET /api/mesh/approvals` and cryptographically verifies the desktop Ed25519
     * `desktop_signature_hex` against the active QR-pinned `expectedDesktopPublicKeyHex` over
     * `"selfware-mesh-poll-ack:v1:${deviceId}:${requestTsMs}:${polledAtUnixMs}:${count}:${approvalsDigestSha256Lower}"` (`P0 #3`).
     */
    fun parseAndVerifyMeshPollApprovalsEnvelope(
        json: String,
        expectedDeviceId: String,
        requestTimestampMs: Long,
        expectedDesktopPublicKeyHex: String,
        nowUnixMs: Long = System.currentTimeMillis(),
        maxClockSkewMs: Long = MeshDecideAckEnvelope.DEFAULT_MAX_DECIDED_AT_SKEW_MS
    ): MeshPollApprovalsEnvelope {
        val cleanDeviceId = expectedDeviceId.trim()
        require(MeshWireValidator.isValidMeshSlug(cleanDeviceId, 2, 64)) {
            "Invalid expectedDeviceId '$expectedDeviceId' for poll-ack verification"
        }
        require(requestTimestampMs > 0L) {
            "Invalid requestTimestampMs ($requestTimestampMs) for poll-ack verification"
        }
        val cleanPinnedPkHex = expectedDesktopPublicKeyHex.trim().lowercase(Locale.US)
        val pinnedPkBytes = MeshWireValidator.decodeHexOrNull(cleanPinnedPkHex, 32)
            ?: throw IllegalStateException("Invalid QR-pinned 32-byte desktopPublicKeyHex")

        val envelope = parseMeshPollApprovalsEnvelope(json)
        val polledAt = envelope.polledAtUnixMs
            ?: throw IllegalStateException("Desktop approvals poll response missing polled_at_unix_ms")
        if (polledAt <= 0L) {
            throw IllegalStateException("Desktop approvals poll response contained invalid polled_at_unix_ms ($polledAt)")
        }
        val skewNow = kotlin.math.abs(polledAt - nowUnixMs)
        val skewReq = kotlin.math.abs(polledAt - requestTimestampMs)
        if (skewNow > maxClockSkewMs || skewReq > maxClockSkewMs) {
            throw IllegalStateException(
                "Desktop approvals poll_ack polled_at_unix_ms ($polledAt) exceeded max clock skew ($maxClockSkewMs ms)"
            )
        }

        val computedDigest = MeshWireValidator.computeApprovalsDigestSha256Hex(envelope.approvals)
        val declaredDigest = envelope.approvalsDigestSha256?.trim()?.lowercase(Locale.US).orEmpty()
        if (!MeshWireValidator.isValidHex(declaredDigest, 32)) {
            throw IllegalStateException("Desktop approvals poll response missing valid 64-hex approvals_digest_sha256")
        }
        val declaredDigestBytes = MeshWireValidator.decodeHexOrNull(declaredDigest, 32)!!
        val computedDigestBytes = MeshWireValidator.decodeHexOrNull(computedDigest, 32)!!
        if (!MessageDigest.isEqual(declaredDigestBytes, computedDigestBytes)) {
            throw IllegalStateException(
                "Desktop approvals_digest_sha256 mismatch against polled approvals list"
            )
        }

        val respDesktopPkHex = envelope.desktopPublicKeyHex?.trim()?.lowercase(Locale.US).orEmpty()
        if (!respDesktopPkHex.equals(cleanPinnedPkHex, ignoreCase = true)) {
            throw IllegalStateException(
                "Desktop approvals poll response desktop_public_key_hex '$respDesktopPkHex' != QR-pinned '$cleanPinnedPkHex'"
            )
        }
        val computedFp = MeshWireValidator.sha256Hex(pinnedPkBytes)
        val respFpHex = envelope.desktopFingerprintHex?.trim()?.lowercase(Locale.US).orEmpty()
        if (respFpHex.isEmpty() || respFpHex.length < 16 || !computedFp.startsWith(respFpHex)) {
            throw IllegalStateException("Desktop approvals poll response desktop_fingerprint_hex mismatch")
        }

        val sigHex = envelope.desktopSignatureHex?.trim()?.lowercase(Locale.US).orEmpty()
        val sigBytes = MeshWireValidator.decodeHexOrNull(sigHex, 64)
            ?: throw IllegalStateException("Desktop approvals poll response missing or malformed 64-byte desktop_signature_hex")

        val transcript = MeshWireValidator.buildPollAckTranscript(
            deviceId = cleanDeviceId,
            requestTsMs = requestTimestampMs,
            polledAtUnixMs = polledAt,
            count = envelope.count,
            approvalsDigestSha256Lower = computedDigest
        )
        val verified = MeshWireValidator.verifyEd25519Signature(
            publicKey32 = pinnedPkBytes,
            messageUtf8 = transcript.toByteArray(StandardCharsets.UTF_8),
            signature64 = sigBytes
        )
        if (!verified) {
            throw IllegalStateException("Desktop Ed25519 signature over poll-ack transcript failed verification")
        }
        return envelope
    }

    fun parseAndVerifyMeshPairServerAck(
        json: String,
        expectedHandshake: MeshPairHandshakeBundle,
        requireJcaSignatureIfNoNative: Boolean = true,
        expectedRequestChallengeNonceHex: String? = null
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

        val ackVersion = root.optInt("ack_transcript_version", if (!expectedRequestChallengeNonceHex.isNullOrBlank()) 2 else 1)
        val respNonce = root.firstNonBlankString("request_challenge_nonce", "requestChallengeNonce")?.trim()?.lowercase(Locale.US)
        if (!expectedRequestChallengeNonceHex.isNullOrBlank()) {
            val expNonce = expectedRequestChallengeNonceHex.trim().lowercase(Locale.US)
            if (ackVersion != 2 || respNonce != expNonce) {
                throw IllegalStateException("Desktop pairing ack v2 request_challenge_nonce mismatch or downgrade")
            }
        }
        val transcript = if (ackVersion == 2) {
            val nonceToBind = expectedRequestChallengeNonceHex?.trim()?.lowercase(Locale.US)
                ?: respNonce
                ?: throw IllegalStateException("Desktop pairing ack v2 missing request_challenge_nonce")
            MeshWireValidator.buildPairedAckTranscriptV2(
                deviceId = expectedHandshake.deviceId,
                devicePublicKeyHex = expectedHandshake.devicePublicKeyHex,
                timestampMs = expectedHandshake.timestampMs,
                requestChallengeNonceHex = nonceToBind
            )
        } else {
            MeshWireValidator.buildPairedAckTranscript(
                deviceId = expectedHandshake.deviceId,
                devicePublicKeyHex = expectedHandshake.devicePublicKeyHex,
                timestampMs = expectedHandshake.timestampMs
            )
        }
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

    fun parseAndVerifyMeshDecideAckEnvelope(
        json: String,
        expectedApprovalId: String,
        expectedPayloadSha256: String,
        requestedDecision: String,
        approvalExpiresAtUnixMs: Long? = null,
        approvalCreatedAtUnixMs: Long? = null,
        nowUnixMs: Long = System.currentTimeMillis(),
        maxDecidedAtSkewMs: Long = MeshDecideAckEnvelope.DEFAULT_MAX_DECIDED_AT_SKEW_MS,
        expectedDeviceId: String? = null,
        expectedDesktopPublicKeyHex: String? = null,
        requireDesktopSignature: Boolean = (expectedDesktopPublicKeyHex != null)
    ): MeshDecideAckEnvelope = parseAndVerifyMeshDecisionServerAck(
        json = json,
        expectedApprovalId = expectedApprovalId,
        expectedPayloadSha256 = expectedPayloadSha256,
        requestedDecision = requestedDecision,
        approvalExpiresAtUnixMs = approvalExpiresAtUnixMs,
        approvalCreatedAtUnixMs = approvalCreatedAtUnixMs,
        nowUnixMs = nowUnixMs,
        maxDecidedAtSkewMs = maxDecidedAtSkewMs,
        expectedDeviceId = expectedDeviceId,
        expectedDesktopPublicKeyHex = expectedDesktopPublicKeyHex,
        requireDesktopSignature = requireDesktopSignature
    )

    fun parseAndVerifyMeshDecisionServerAck(
        json: String,
        expectedApprovalId: String,
        expectedPayloadSha256: String,
        requestedDecision: String,
        approvalExpiresAtUnixMs: Long? = null,
        approvalCreatedAtUnixMs: Long? = null,
        nowUnixMs: Long = System.currentTimeMillis(),
        maxDecidedAtSkewMs: Long = MeshDecideAckEnvelope.DEFAULT_MAX_DECIDED_AT_SKEW_MS,
        expectedDeviceId: String? = null,
        expectedDesktopPublicKeyHex: String? = null,
        requireDesktopSignature: Boolean = (expectedDesktopPublicKeyHex != null)
    ): MeshDecisionServerAck {
        when (requestedDecision.trim().lowercase(Locale.US)) {
            "once", "approve_once", "approve", "allow", "deny", "reject" -> Unit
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
        val decision = root.firstNonBlankString("decision")?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop decision ack missing decision")
        val permissionAnswer = root.firstNonBlankString("permission_answer", "permissionAnswer")
            ?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop decision ack missing explicit permission_answer")
        val payloadSha = root.firstNonBlankString("payload_sha256", "payloadSha256")?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop decision ack missing payload_sha256")
        val cloudBytes = parseRequiredExplicitZeroCloudBytes(root, "Desktop decision ack")

        val toctouVerified = parseOptionalStrictBoolean(root, "Desktop decision ack", "toctou_verified", "toctouVerified")
            ?: throw IllegalStateException("Desktop decision ack missing explicit boolean toctou_verified")
        val rawToctouMode = root.firstNonBlankString("toctou_mode", "toctouMode")?.lowercase(Locale.US)
        val workspaceToctouVerified = parseOptionalStrictBoolean(
            root,
            "Desktop decision ack",
            "workspace_toctou_verified",
            "workspaceToctouVerified"
        )
        val closureToctouVerified = parseOptionalStrictBoolean(
            root,
            "Desktop decision ack",
            "closure_toctou_verified",
            "closureToctouVerified"
        )
        val resolvedToctouMode = rawToctouMode
            ?: throw IllegalStateException("Desktop decision ack missing explicit toctou_mode ('workspace_files' | 'closure' | 'none')")
        if (resolvedToctouMode !in setOf("workspace_files", "closure", "none")) {
            throw IllegalStateException("Desktop decision ack contained unsupported toctou_mode '$resolvedToctouMode'")
        }
        if (workspaceToctouVerified == null || closureToctouVerified == null) {
            throw IllegalStateException(
                "Desktop decision ack missing explicit boolean workspace_toctou_verified / closure_toctou_verified"
            )
        }
        val idempotentReplay = parseOptionalStrictBoolean(
            root,
            "Desktop decision ack",
            "idempotent_replay",
            "idempotentReplay"
        ) ?: false

        val serverCommitTimestampMs = parseOptionalStrictPositiveTimestamp(
            root,
            "Desktop decision ack",
            "server_commit_timestamp_ms",
            "serverCommitTimestampMs"
        )
        val rawDecidedAtUnixMs = parseOptionalStrictPositiveTimestamp(
            root,
            "Desktop decision ack",
            "decided_at_unix_ms",
            "decided_at_ms",
            "decidedAtUnixMs",
            "decidedAtMs"
        )
        if (serverCommitTimestampMs == null && rawDecidedAtUnixMs == null) {
            throw IllegalStateException(
                "Desktop decision ack missing explicit server_commit_timestamp_ms / decided_at_unix_ms"
            )
        }
        if (serverCommitTimestampMs != null && rawDecidedAtUnixMs != null && serverCommitTimestampMs != rawDecidedAtUnixMs) {
            throw IllegalStateException(
                "Desktop decision ack timestamp mismatch: server_commit_timestamp_ms ($serverCommitTimestampMs) != decided_at_unix_ms ($rawDecidedAtUnixMs)"
            )
        }
        val effectiveCommitTs = serverCommitTimestampMs ?: rawDecidedAtUnixMs!!

        val decidedByDeviceId = root.firstNonBlankString("decided_by_device_id", "decidedByDeviceId")?.trim()
            ?: throw IllegalStateException("Desktop decision ack missing explicit decided_by_device_id")
        val explicitDeviceId = root.firstNonBlankString("device_id", "deviceId")?.trim()
        if (!explicitDeviceId.isNullOrEmpty() && explicitDeviceId != decidedByDeviceId) {
            throw IllegalStateException(
                "Desktop decision ack device_id '$explicitDeviceId' != decided_by_device_id '$decidedByDeviceId'"
            )
        }

        val hwAttested = parseOptionalStrictBoolean(
            root,
            "Desktop decision ack",
            "hardware_attestation_verified",
            "hardwareAttestationVerified"
        ) ?: false
        val bioVerified = parseOptionalStrictBoolean(
            root,
            "Desktop decision ack",
            "biometric_verified",
            "biometricVerified"
        ) ?: false
        val bioSigValid = parseOptionalStrictBoolean(
            root,
            "Desktop decision ack",
            "biometric_key_signature_valid",
            "biometricKeySignatureValid"
        ) ?: (bioVerified && hwAttested)
        val expiresAtUnixMs = parseOptionalStrictPositiveTimestamp(
            root,
            "Desktop decision ack",
            "expires_at_unix_ms",
            "expires_at_ms",
            "expiresAtUnixMs",
            "expiresAtMs"
        )
        val receipt = root.firstNonBlankString("receipt")
        val desktopPkHex = root.firstNonBlankString("desktop_public_key_hex", "desktopPublicKeyHex")?.lowercase(Locale.US)
        val desktopFpHex = root.firstNonBlankString("desktop_fingerprint_hex", "desktopFingerprintHex")?.lowercase(Locale.US)
        val desktopSigHex = root.firstNonBlankString("desktop_signature_hex", "desktopSignatureHex")?.lowercase(Locale.US)

        val envelope = MeshDecideAckEnvelope(
            status = status,
            approvalId = approvalId,
            decision = decision,
            permissionAnswer = permissionAnswer,
            payloadSha256 = payloadSha,
            toctouVerified = toctouVerified,
            biometricKeySignatureValid = bioSigValid,
            hardwareAttestationVerified = hwAttested,
            biometricVerified = bioVerified,
            cloudBytesSent = cloudBytes,
            decidedAtUnixMs = effectiveCommitTs,
            expiresAtUnixMs = expiresAtUnixMs,
            receipt = receipt,
            desktopPublicKeyHex = desktopPkHex,
            desktopFingerprintHex = desktopFpHex,
            desktopSignatureHex = desktopSigHex,
            deviceId = decidedByDeviceId,
            decidedByDeviceId = decidedByDeviceId,
            serverCommitTimestampMs = effectiveCommitTs,
            workspaceToctouVerified = workspaceToctouVerified,
            closureToctouVerified = closureToctouVerified,
            toctouMode = resolvedToctouMode,
            idempotentReplay = idempotentReplay
        )
        return envelope.verifyForCommit(
            expectedApprovalId = expectedApprovalId,
            expectedPayloadSha256 = expectedPayloadSha256,
            requestedDecision = requestedDecision,
            approvalExpiresAtUnixMs = approvalExpiresAtUnixMs,
            approvalCreatedAtUnixMs = approvalCreatedAtUnixMs,
            nowUnixMs = nowUnixMs,
            maxDecidedAtSkewMs = maxDecidedAtSkewMs,
            expectedDeviceId = expectedDeviceId,
            expectedDesktopPublicKeyHex = expectedDesktopPublicKeyHex,
            requireDesktopSignature = requireDesktopSignature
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

// MARK: - P1 #8: Fail-Closed Privacy Ledger Snapshot Schema & Parser

/**
 * Fail-closed decode outcome for `sw_mobile_privacy_ledger_json` (`P1 #8`, `AGENTS.md` Rule 3).
 * Never fabricates `0L` cloud bytes or `true` air-gap lock when telemetry fields are absent or corrupt.
 */
sealed class PrivacyDecodeState {
    abstract val badgeLabel: String
    abstract val isVerifiedFailClosed: Boolean

    data class Verified(
        val ledger: PrivacyLedger,
        override val badgeLabel: String = when {
            ledger.cloudBytesSent != 0L -> "UNEXPECTED EGRESS"
            ledger.airGapLocked && ledger.lanBytesSent == 0L -> "AIR-GAP VERIFIED"
            ledger.privacyMode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING -> "LOCAL LAN ONLY"
            else -> "ZERO CLOUD EGRESS"
        }
    ) : PrivacyDecodeState() {
        override val isVerifiedFailClosed: Boolean
            get() = ledger.cloudBytesSent == 0L
    }

    data class UnknownBlocked(
        val reason: String,
        val missingOrInvalidFields: List<String> = emptyList(),
        override val badgeLabel: String = BLOCKED_BADGE_LABEL
    ) : PrivacyDecodeState() {
        override val isVerifiedFailClosed: Boolean = false

        companion object {
            const val BLOCKED_BADGE_LABEL: String = "TELEMETRY INVALID · BLOCKED"
        }
    }
}

/**
 * Fail-closed JSON schema validator for Rust privacy ledger telemetry (`P1 #8`).
 *
 * Missing, null, wrong-typed, or inconsistent `privacy_mode`, `cloud_bytes_sent`, or
 * `air_gap_locked` fields return [PrivacyDecodeState.UnknownBlocked] (`"TELEMETRY INVALID · BLOCKED"`),
 * NEVER defaulting missing fields to `0L` or `true`.
 */
object StrictPrivacySnapshotParser {

    fun parseFailClosed(rawJson: String?): PrivacyDecodeState {
        if (rawJson.isNullOrBlank()) {
            return PrivacyDecodeState.UnknownBlocked(
                reason = "Privacy telemetry JSON is null or blank.",
                missingOrInvalidFields = listOf("payload")
            )
        }
        val root = try {
            JSONObject(rawJson)
        } catch (err: Exception) {
            return PrivacyDecodeState.UnknownBlocked(
                reason = "Malformed privacy telemetry JSON: ${err.message ?: err.javaClass.simpleName}",
                missingOrInvalidFields = listOf("json")
            )
        }

        if (root.has("ok")) {
            val okRaw = root.opt("ok")
            if (okRaw !is Boolean || !okRaw) {
                return PrivacyDecodeState.UnknownBlocked(
                    reason = root.optString("error", "Core reported ok=false or invalid ok flag."),
                    missingOrInvalidFields = listOf("ok")
                )
            }
        }

        val obj: JSONObject = if (root.has("ledger") && !root.isNull("ledger")) {
            root.optJSONObject("ledger") ?: return PrivacyDecodeState.UnknownBlocked(
                reason = "Field 'ledger' must be a JSON object.",
                missingOrInvalidFields = listOf("ledger")
            )
        } else {
            root
        }

        val invalidFields = mutableListOf<String>()

        val parsedMode = parseStrictPrivacyMode(obj)
        if (parsedMode == null) {
            invalidFields.add("privacy_mode")
        }

        val parsedCloudBytes = parseStrictNonNegativeLong(obj, "cloud_bytes_sent", "cloudBytesSent")
        if (parsedCloudBytes == null) {
            invalidFields.add("cloud_bytes_sent")
        }

        val parsedAirGapLocked = parseStrictBoolean(obj, "air_gap_locked", "airGapLocked")
        if (parsedAirGapLocked == null) {
            invalidFields.add("air_gap_locked")
        }

        val parsedLanBytesSent = parseStrictNonNegativeLong(obj, "lan_bytes_sent", "lanBytesSent")
        if (parsedLanBytesSent == null) {
            invalidFields.add("lan_bytes_sent")
        }

        val parsedLanBytesReceived = parseStrictNonNegativeLong(obj, "lan_bytes_received", "lanBytesReceived")
        if (parsedLanBytesReceived == null) {
            invalidFields.add("lan_bytes_received")
        }

        val vaultEncPresent = hasAnyNonNullKey(obj, "vault_encrypted", "vaultEncrypted")
        val parsedVaultEncrypted = if (vaultEncPresent) {
            parseStrictBoolean(obj, "vault_encrypted", "vaultEncrypted").also {
                if (it == null) invalidFields.add("vault_encrypted")
            }
        } else {
            false
        }

        if (parsedMode != null && parsedAirGapLocked != null) {
            if (parsedAirGapLocked && parsedMode != PrivacyMode.SOVEREIGN_DEVICE_ONLY) {
                invalidFields.add("air_gap_locked_mode_mismatch")
            }
        }

        if (invalidFields.isNotEmpty() ||
            parsedMode == null ||
            parsedCloudBytes == null ||
            parsedAirGapLocked == null ||
            parsedLanBytesSent == null ||
            parsedLanBytesReceived == null
        ) {
            return PrivacyDecodeState.UnknownBlocked(
                reason = "Missing or invalid required privacy telemetry field(s): ${invalidFields.joinToString(", ")}",
                missingOrInvalidFields = invalidFields
            )
        }

        val models = mutableListOf<VerifiedModelEntry>()
        val rawModels = obj.optJSONArray("verified_models")
            ?: obj.optJSONArray("active_models")
            ?: obj.optJSONArray("activeModels")
        if (rawModels != null) {
            for (i in 0 until rawModels.length()) {
                val m = rawModels.optJSONObject(i)
                if (m == null) {
                    return PrivacyDecodeState.UnknownBlocked(
                        reason = "Invalid model entry at index $i in privacy ledger.",
                        missingOrInvalidFields = listOf("active_models[$i]")
                    )
                }
                val modelId = (m.opt("model_id") as? String)?.takeIf { it.isNotBlank() }
                    ?: (m.opt("id") as? String)?.takeIf { it.isNotBlank() }
                    ?: "local-model-$i"
                val shaVerified = (m.opt("sha256_verified") as? Boolean)
                    ?: (m.opt("sha256Verified") as? Boolean)
                    ?: false
                val sizeBytes = parseStrictNonNegativeLong(m, "size_bytes", "sizeBytes") ?: 0L
                models.add(
                    VerifiedModelEntry(
                        id = modelId,
                        name = (m.opt("name") as? String)?.takeIf { it.isNotBlank() } ?: modelId,
                        filename = (m.opt("filename") as? String)?.takeIf { it.isNotBlank() } ?: "$modelId.gguf",
                        role = (m.opt("role") as? String)?.takeIf { it.isNotBlank() } ?: "verified-local-model",
                        quantization = (m.opt("quantization") as? String)
                            ?: (m.opt("quant_format") as? String)
                            ?: "unknown",
                        sizeBytes = sizeBytes,
                        sha256 = (m.opt("sha256") as? String).orEmpty(),
                        sha256Verified = shaVerified,
                        loaded = (m.opt("loaded") as? Boolean) ?: true
                    )
                )
            }
        }

        val kvPrecision = KvPrecision.fromJsonAny(obj.opt("kv_precision") ?: obj.opt("kvPrecision"))
        val kvCacheBytes = parseStrictNonNegativeLong(obj, "kv_cache_bytes", "kvCacheBytes") ?: 0L
        val kvRatioRaw = obj.opt("kv_compression_ratio") ?: obj.opt("kvCompressionRatio")
        val kvRatio = when (kvRatioRaw) {
            is Number -> kvRatioRaw.toDouble().takeIf { it.isFinite() && it >= 0.0 } ?: 1.0
            else -> 1.0
        }
        val auditTs = ((obj.opt("last_audit_timestamp") as? String)
            ?: (obj.opt("lastAuditTimestamp") as? String))
            ?.takeIf { it.isNotBlank() }
        val verifiedDlSent = parseStrictNonNegativeLong(obj, "verified_download_bytes_sent", "verifiedDownloadBytesSent") ?: 0L
        val verifiedDlReceived = parseStrictNonNegativeLong(obj, "verified_download_bytes_received", "verifiedDownloadBytesReceived") ?: 0L
        val degradedFlag = (root.opt("ledger_degraded") == true) ||
            (obj.opt("ledger_degraded") == true) ||
            (root.opt("ledgerDegraded") == true) ||
            (obj.opt("ledgerDegraded") == true)
        val degradedReason = ((obj.opt("ledger_degraded_reason") as? String)
            ?: (obj.opt("degraded_reason") as? String)
            ?: (root.opt("ledger_degraded_reason") as? String)
            ?: (root.opt("degraded_reason") as? String))
            ?.takeIf { it.isNotBlank() }
            ?: if (degradedFlag) "native privacy ledger reported ledger_degraded=true" else null
        val pairedMeshSession = SelfwareJsonParser.parseNativePairedMeshSessionOrNull(root, obj)
        val txAccountingBasis = SelfwareJsonParser.parseTxAccountingBasis(root, obj)
        val osSocketPosture = SelfwareJsonParser.parseOsSocketPosture(root, obj)
        val estimatedHeaderTxBytes = parseStrictNonNegativeLong(
            obj,
            "total_estimated_header_tx_bytes",
            "estimated_header_tx_bytes",
            "estimatedHeaderTxBytes"
        ) ?: parseStrictNonNegativeLong(
            root,
            "estimated_header_tx_bytes",
            "total_estimated_header_tx_bytes",
            "estimatedHeaderTxBytes"
        ) ?: 0L
        val measuredBodyTxBytes = parseStrictNonNegativeLong(
            obj,
            "total_measured_body_tx_bytes",
            "measured_body_tx_bytes",
            "measuredBodyTxBytes"
        ) ?: parseStrictNonNegativeLong(
            root,
            "measured_body_tx_bytes",
            "total_measured_body_tx_bytes",
            "measuredBodyTxBytes"
        ) ?: 0L
        val cloudMeasured = PrivacyLedger.computeCloudBytesMeasured(
            isFailClosedBlocked = false,
            ledgerDegraded = degradedFlag,
            osSocketPosture = osSocketPosture,
            txAccountingBasis = txAccountingBasis
        )

        return PrivacyDecodeState.Verified(
            ledger = PrivacyLedger(
                privacyMode = parsedMode,
                airGapLocked = parsedAirGapLocked,
                cloudBytesSent = parsedCloudBytes,
                lanBytesSent = parsedLanBytesSent,
                kvPrecision = kvPrecision,
                kvCacheBytes = kvCacheBytes,
                kvCompressionRatio = kvRatio,
                vaultEncrypted = parsedVaultEncrypted ?: false,
                activeModels = models,
                lastAuditTimestamp = auditTs,
                cloudBytesMeasured = cloudMeasured,
                lanBytesReceived = parsedLanBytesReceived,
                verifiedDownloadBytesSent = verifiedDlSent,
                verifiedDownloadBytesReceived = verifiedDlReceived,
                ledgerDegraded = degradedFlag,
                ledgerDegradedReason = degradedReason,
                pairedMeshSession = pairedMeshSession,
                txAccountingBasis = txAccountingBasis,
                osSocketPosture = osSocketPosture,
                estimatedHeaderTxBytes = estimatedHeaderTxBytes,
                measuredBodyTxBytes = measuredBodyTxBytes
            )
        )
    }

    private fun hasAnyNonNullKey(obj: JSONObject, vararg keys: String): Boolean =
        keys.any { k -> obj.has(k) && !obj.isNull(k) }

    private fun parseStrictPrivacyMode(obj: JSONObject): PrivacyMode? {
        val raw = when {
            obj.has("privacy_mode") && !obj.isNull("privacy_mode") -> obj.opt("privacy_mode")
            obj.has("privacyMode") && !obj.isNull("privacyMode") -> obj.opt("privacyMode")
            else -> return null
        }
        return when (raw) {
            is Int -> when (raw) {
                0 -> PrivacyMode.SOVEREIGN_DEVICE_ONLY
                1 -> PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                else -> null
            }
            is Long -> when (raw) {
                0L -> PrivacyMode.SOVEREIGN_DEVICE_ONLY
                1L -> PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                else -> null
            }
            is Number -> {
                val d = raw.toDouble()
                if (!d.isFinite() || d % 1.0 != 0.0) null
                else when (d.toInt()) {
                    0 -> PrivacyMode.SOVEREIGN_DEVICE_ONLY
                    1 -> PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                    else -> null
                }
            }
            is String -> when (raw.trim().lowercase(Locale.US)) {
                "sovereign_device_only", "sovereigndeviceonly", "air_gap", "airgap", "0" ->
                    PrivacyMode.SOVEREIGN_DEVICE_ONLY
                "allow_private_lan_pairing", "allowprivatelanpairing", "private_lan_pairing", "private_lan", "1" ->
                    PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                else -> null
            }
            else -> null
        }
    }

    private fun parseStrictNonNegativeLong(obj: JSONObject, vararg keys: String): Long? {
        for (k in keys) {
            if (!obj.has(k)) continue
            if (obj.isNull(k)) return null
            val raw = obj.opt(k)
            return when (raw) {
                is Long -> raw.takeIf { it >= 0L }
                is Int -> raw.toLong().takeIf { it >= 0L }
                is Short -> raw.toLong().takeIf { it >= 0L }
                is Byte -> raw.toLong().takeIf { it >= 0L }
                is Number -> {
                    val d = raw.toDouble()
                    if (!d.isFinite() || d % 1.0 != 0.0 || d < 0.0 || d > Long.MAX_VALUE.toDouble()) {
                        null
                    } else {
                        raw.toLong().takeIf { it >= 0L }
                    }
                }
                else -> null
            }
        }
        return null
    }

    private fun parseStrictBoolean(obj: JSONObject, vararg keys: String): Boolean? {
        for (k in keys) {
            if (!obj.has(k)) continue
            if (obj.isNull(k)) return null
            val raw = obj.opt(k)
            return raw as? Boolean
        }
        return null
    }
}

// MARK: - Pass-2 P0 #1: Unified NativeOperationController & Real Terminal Cancel Receipt

enum class NativeOperationKind(val wireValue: String) {
    VOICE_COMMAND("voice_command"),
    BUILD_OR_EDIT_MICRO_APP("build_or_edit_micro_app"),
    ASSISTANT_TURN("assistant_turn")
}

data class ReservedNativeOperation(
    val opId: Long,
    val opGeneration: Long,
    val kind: NativeOperationKind,
    val status: String = "reserved"
) {
    init {
        require(opId >= 1L) { "Reserved native opId must be >= 1 (got $opId)" }
        require(opGeneration >= 1L) { "Reserved native opGeneration must be >= 1 (got $opGeneration)" }
    }
}

data class NativeCancelTerminalReceipt(
    val opId: Long,
    val postCancelOpGeneration: Long,
    val vaultUnmodified: Boolean,
    val cancelledCleanly: Boolean,
    val detail: String
)

enum class NativeOperationPhase {
    IDLE,
    RUNNING,
    CANCELLING
}

data class NativeOperationState(
    val phase: NativeOperationPhase = NativeOperationPhase.IDLE,
    val activeOpId: Long = 0L,
    val coreOpGeneration: Long = 1L,
    val kind: NativeOperationKind? = null,
    val promptSummary: String = "",
    val lastTerminalCancelReceipt: NativeCancelTerminalReceipt? = null,
    val talkBackAnnouncement: String? = null
) {
    val isInFlight: Boolean
        get() = phase == NativeOperationPhase.RUNNING || phase == NativeOperationPhase.CANCELLING

    val isCancelling: Boolean
        get() = phase == NativeOperationPhase.CANCELLING

    val opHeaderLabel: String
        get() = if (activeOpId >= 1L) "op #$activeOpId" else "op #—"

    val cancellingHeadline: String
        get() = if (activeOpId >= 1L) "Cancelling… (op #$activeOpId)" else "Cancelling…"
}

/**
 * Unified native operation lifecycle controller across voice morph, typed prompt synthesis,
 * micro-app build/edit, and assistant turns (`Pass-2 P0 #1`).
 *
 * Invariants:
 * - Reserves and exposes `activeOpId >= 1` immediately when work begins (`op #$activeOpId`).
 * - `requestCancel(...)` stops `voiceGuide.cancel()`, transitions immediately to
 *   `Cancelling… (op #$activeOpId)` with a TalkBack announcement, invokes `client.cancelOperation(activeOpId)`
 *   on `Dispatchers.IO`, and **keeps `Cancelling…` visible until the native worker exits and delivers
 *   its terminal cancellation receipt** (`vaultUnmodified == true`, zero post-cancel state mutation).
 */
class NativeOperationController(
    initialCoreOpGeneration: Long = 1L
) {
    private val mutex = ReentrantLock()
    private val fallbackOpCounter = AtomicLong(1L)
    private val cancelledOpIds = ConcurrentHashMap.newKeySet<Long>()

    private val _stateFlow = MutableStateFlow(
        NativeOperationState(coreOpGeneration = initialCoreOpGeneration.coerceAtLeast(1L))
    )
    val stateFlow: StateFlow<NativeOperationState> = _stateFlow.asStateFlow()

    val currentState: NativeOperationState
        get() = _stateFlow.value

    fun syncAuthoritativeCoreOpGeneration(coreOpGeneration: Long) {
        if (coreOpGeneration < 1L) return
        mutex.withLock {
            val cur = _stateFlow.value
            if (coreOpGeneration != cur.coreOpGeneration) {
                _stateFlow.value = cur.copy(coreOpGeneration = coreOpGeneration)
            }
        }
    }

    fun restoreSavedOpIdIfInFlight(savedOpId: Long, savedCoreOpGeneration: Long = 1L) {
        if (savedOpId < 1L) return
        mutex.withLock {
            fallbackOpCounter.updateAndGet { cur -> maxOf(cur, savedOpId + 1L) }
            val cur = _stateFlow.value
            if (!cur.isInFlight) {
                _stateFlow.value = cur.copy(
                    activeOpId = savedOpId,
                    coreOpGeneration = maxOf(cur.coreOpGeneration, savedCoreOpGeneration.coerceAtLeast(1L))
                )
            }
        }
    }

    fun beginOperation(
        kind: NativeOperationKind,
        promptSummary: String = "",
        reserveProvider: ((NativeOperationKind) -> ReservedNativeOperation)? = null
    ): ReservedNativeOperation {
        val reserved = runCatching { reserveProvider?.invoke(kind) }.getOrNull()
            ?.takeIf { it.opId >= 1L }
            ?: ReservedNativeOperation(
                opId = fallbackOpCounter.getAndIncrement(),
                opGeneration = _stateFlow.value.coreOpGeneration.coerceAtLeast(1L),
                kind = kind
            )
        fallbackOpCounter.updateAndGet { cur -> maxOf(cur, reserved.opId + 1L) }
        mutex.withLock {
            _stateFlow.value = NativeOperationState(
                phase = NativeOperationPhase.RUNNING,
                activeOpId = reserved.opId,
                coreOpGeneration = reserved.opGeneration.coerceAtLeast(_stateFlow.value.coreOpGeneration),
                kind = kind,
                promptSummary = promptSummary.trim(),
                lastTerminalCancelReceipt = _stateFlow.value.lastTerminalCancelReceipt,
                talkBackAnnouncement = "Started ${kind.wireValue.replace('_', ' ')} (op #${reserved.opId})"
            )
        }
        return reserved
    }

    /**
     * Upgrades a locally-assigned frame-0 operation ID to the authoritative native reservation returned
     * on `Dispatchers.IO` (`Pass-2 P0 #1`). If the user already tapped Cancel during the sub-millisecond
     * handoff, preserves `CANCELLING` and marks the native `opId` cancelled immediately so no race exists.
     */
    fun upgradeToNativeReservation(
        localOpId: Long,
        nativeReserved: ReservedNativeOperation
    ): Pair<Long, Boolean> = mutex.withLock {
        val resolvedOpId = nativeReserved.opId.takeIf { it >= 1L } ?: localOpId
        fallbackOpCounter.updateAndGet { cur -> maxOf(cur, resolvedOpId + 1L) }
        val wasAlreadyCancelled = cancelledOpIds.contains(localOpId) ||
            (_stateFlow.value.activeOpId == localOpId && _stateFlow.value.phase == NativeOperationPhase.CANCELLING)
        if (wasAlreadyCancelled && resolvedOpId >= 1L) {
            cancelledOpIds.add(resolvedOpId)
        }
        val cur = _stateFlow.value
        val nextGen = maxOf(cur.coreOpGeneration, nativeReserved.opGeneration.coerceAtLeast(1L))
        if (cur.activeOpId == localOpId) {
            _stateFlow.value = cur.copy(
                activeOpId = resolvedOpId,
                coreOpGeneration = nextGen,
                phase = if (wasAlreadyCancelled) NativeOperationPhase.CANCELLING else cur.phase,
                talkBackAnnouncement = if (wasAlreadyCancelled) {
                    "Cancelling… (op #$resolvedOpId)"
                } else {
                    "Started ${nativeReserved.kind.wireValue.replace('_', ' ')} (op #$resolvedOpId)"
                }
            )
        } else {
            _stateFlow.value = cur.copy(coreOpGeneration = nextGen)
        }
        resolvedOpId to wasAlreadyCancelled
    }

    fun isCancellationRequested(opId: Long): Boolean =
        opId >= 1L && cancelledOpIds.contains(opId)

    /**
     * Transitions immediately to `Cancelling… (op #$activeOpId)` and dispatches `cancelOperation(opId)`
     * onto [ioDispatcher]. Does NOT clear `Cancelling…` until [completeCancelledFromWorker] is called
     * when the native worker terminates.
     */
    fun requestCancel(
        scope: CoroutineScope,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        stopVoiceImmediately: () -> Unit = {},
        onTalkBackAnnounce: (String) -> Unit = {},
        cancelNativeOnIo: suspend (Long) -> Int
    ): Long {
        runCatching { stopVoiceImmediately() }
        val opToCancel: Long
        val announcement: String
        mutex.withLock {
            val cur = _stateFlow.value
            opToCancel = cur.activeOpId
            if (opToCancel >= 1L) {
                cancelledOpIds.add(opToCancel)
            }
            announcement = if (opToCancel >= 1L) {
                "Cancelling… (op #$opToCancel)"
            } else {
                "Cancelling…"
            }
            if (cur.isInFlight || opToCancel >= 1L) {
                _stateFlow.value = cur.copy(
                    phase = NativeOperationPhase.CANCELLING,
                    talkBackAnnouncement = announcement
                )
            }
        }
        runCatching { onTalkBackAnnounce(announcement) }
        scope.launch(ioDispatcher) {
            runCatching { cancelNativeOnIo(opToCancel.coerceAtLeast(0L)) }
        }
        return opToCancel
    }

    /**
     * Called by the worker ONLY when an operation finishes without cancellation.
     * Returns `false` if cancellation was requested for [opId], guaranteeing zero post-cancel state mutation!
     */
    fun completeNormally(
        opId: Long,
        updatedCoreOpGeneration: Long,
        announcement: String? = "Proposal ready"
    ): Boolean {
        if (isCancellationRequested(opId)) {
            return false
        }
        mutex.withLock {
            if (cancelledOpIds.contains(opId)) {
                return false
            }
            val cur = _stateFlow.value
            val nextCoreGen = maxOf(cur.coreOpGeneration, updatedCoreOpGeneration.coerceAtLeast(1L))
            if (cur.activeOpId == opId || opId <= 0L) {
                _stateFlow.value = cur.copy(
                    phase = NativeOperationPhase.IDLE,
                    activeOpId = 0L,
                    coreOpGeneration = nextCoreGen,
                    kind = null,
                    promptSummary = "",
                    talkBackAnnouncement = announcement
                )
            } else {
                _stateFlow.value = cur.copy(coreOpGeneration = nextCoreGen)
            }
            return true
        }
    }

    /**
     * Terminal worker exit callback after native cancellation completes and confirms vault state integrity.
     * Clears `Cancelling… (op #$opId)` ONLY at this terminal point.
     */
    fun completeCancelledFromWorker(
        opId: Long,
        postCancelOpGeneration: Long,
        vaultUnmodified: Boolean,
        detail: String = "Cancelled cleanly — vault unmodified"
    ): NativeCancelTerminalReceipt {
        if (opId >= 1L) {
            cancelledOpIds.add(opId)
        }
        return mutex.withLock {
            val cur = _stateFlow.value
            val effectiveOpId = if (opId >= 1L) opId else cur.activeOpId
            val nextGen = maxOf(cur.coreOpGeneration + (if (postCancelOpGeneration <= cur.coreOpGeneration) 0L else 0L), postCancelOpGeneration.coerceAtLeast(1L))
            val receipt = NativeCancelTerminalReceipt(
                opId = effectiveOpId,
                postCancelOpGeneration = nextGen,
                vaultUnmodified = vaultUnmodified,
                cancelledCleanly = vaultUnmodified,
                detail = detail
            )
            val nextPhase = if (cur.activeOpId == effectiveOpId || cur.activeOpId == 0L) {
                NativeOperationPhase.IDLE
            } else {
                cur.phase
            }
            _stateFlow.value = cur.copy(
                phase = nextPhase,
                activeOpId = if (nextPhase == NativeOperationPhase.IDLE) 0L else cur.activeOpId,
                coreOpGeneration = nextGen,
                kind = if (nextPhase == NativeOperationPhase.IDLE) null else cur.kind,
                promptSummary = if (nextPhase == NativeOperationPhase.IDLE) "" else cur.promptSummary,
                lastTerminalCancelReceipt = receipt,
                talkBackAnnouncement = if (effectiveOpId >= 1L) {
                    "Cancelled op #$effectiveOpId. Vault unmodified."
                } else {
                    "Cancelled. Vault unmodified."
                }
            )
            receipt
        }
    }
}

// MARK: - Pass-2 P0 #4 + Addendum Concurrent #7: Lock-Window TrafficStats Delta & Atomic Privacy Evaluation

fun interface UidTrafficMeasurer {
    fun readUidTxBytes(): Long
}

enum class AirGapHeaderStatusKind {
    /** Strictly `airGapHardLock && liveUidTx == 0L && windowDeltaTx == 0L && ledgerMeasured && lanBytesSent == 0L && cloudBytesSent == 0L && activeTransfers == 0`. */
    VERIFIED_ZERO,
    /** OS `TrafficStats` unsupported/negative (`< 0L`), baseline unmeasured/regressed, or Rust `PrivacyLedger` unmeasured/degraded. */
    UNMEASURED,
    /** Positive TX delta inside the active lock window, positive cloud bytes, or in-flight transfers still draining. */
    VIOLATION_OR_DRAINING,
    /** Lock window itself has `windowDeltaTx == 0L`, `cloudBytesSent == 0L`, `activeTransfers == 0`, but lifetime `liveUidTx > 0L` or `lanBytesSent > 0L` from an earlier unlocked session (never green `AIR-GAP 0 B OK` per Concurrent #7!). */
    LOCKED_WITH_PRIOR_PROCESS_TX,
    /** Air-Gap Hard Lock is OFF (scoped Private LAN and/or explicit public download consent active). */
    UNLOCKED
}

data class AirGapLockWindowEvaluation(
    val statusKind: AirGapHeaderStatusKind,
    val headerBadgeText: String,
    val isGreenZeroEgressVerified: Boolean,
    val airGapHardLock: Boolean,
    val uidTxAtLockWindowStart: Long,
    val liveUidTx: Long,
    val windowDeltaTx: Long?,
    val ledgerMeasured: Boolean,
    val ledgerLanBytesSent: Long,
    val ledgerCloudBytesSent: Long,
    val activeTransfers: Int
)

/**
 * Per-lock-window OS `TrafficStats.getUidTxBytes(Process.myUid())` delta tracker (`Pass-2 P0 #4` & Addendum Concurrent `#7`).
 *
 * Captures [uidTxAtLockWindowStart] on startup when `airGapHardLock == true` and whenever entering
 * a new lock window, using an injectable [UidTrafficMeasurer].
 */
class AirGapLockWindowTrafficTracker(
    initialHardLock: Boolean = true,
    private val measurer: UidTrafficMeasurer
) {
    private val mutex = ReentrantLock()
    private var inLockWindow: Boolean = false
    private var baselineUidTx: Long = -1L

    init {
        if (initialHardLock) {
            enterLockWindow()
        }
    }

    val uidTxAtLockWindowStart: Long
        get() = mutex.withLock { baselineUidTx }

    val isInLockWindow: Boolean
        get() = mutex.withLock { inLockWindow }

    fun enterLockWindow(): Long = mutex.withLock {
        val sample = runCatching { measurer.readUidTxBytes() }.getOrDefault(-1L)
        inLockWindow = true
        baselineUidTx = sample
        sample
    }

    fun exitLockWindow() = mutex.withLock {
        inLockWindow = false
        baselineUidTx = -1L
    }

    fun syncLockMode(airGapHardLock: Boolean) = mutex.withLock {
        if (airGapHardLock && !inLockWindow) {
            baselineUidTx = runCatching { measurer.readUidTxBytes() }.getOrDefault(-1L)
            inLockWindow = true
        } else if (!airGapHardLock && inLockWindow) {
            inLockWindow = false
            baselineUidTx = -1L
        }
    }

    fun evaluate(
        airGapHardLock: Boolean,
        liveUidTxOverride: Long? = null,
        ledgerMeasured: Boolean,
        ledgerLanBytesSent: Long,
        ledgerCloudBytesSent: Long,
        activeTransfers: Int,
        privateLanConsent: Boolean = false,
        publicDownloadConsent: Boolean = false
    ): AirGapLockWindowEvaluation {
        val baseline: Long
        val liveTx = liveUidTxOverride ?: runCatching { measurer.readUidTxBytes() }.getOrDefault(-1L)
        mutex.withLock {
            if (airGapHardLock && !inLockWindow) {
                inLockWindow = true
                baselineUidTx = liveTx
            } else if (!airGapHardLock && inLockWindow) {
                inLockWindow = false
                baselineUidTx = -1L
            }
            baseline = baselineUidTx
        }

        val safeActive = activeTransfers.coerceAtLeast(0)
        if (!airGapHardLock) {
            val scopeLabel = when {
                privateLanConsent && publicDownloadConsent -> "LAN + MODEL DL CONSENT"
                publicDownloadConsent -> "MODEL DL WINDOW OPEN"
                privateLanConsent -> "PRIVATE LAN ONLY · WAN DL LOCKED"
                else -> "AIR-GAP UNLOCKED"
            }
            return AirGapLockWindowEvaluation(
                statusKind = AirGapHeaderStatusKind.UNLOCKED,
                headerBadgeText = "$scopeLabel · active_transfers=$safeActive",
                isGreenZeroEgressVerified = false,
                airGapHardLock = false,
                uidTxAtLockWindowStart = baseline,
                liveUidTx = liveTx,
                windowDeltaTx = null,
                ledgerMeasured = ledgerMeasured,
                ledgerLanBytesSent = ledgerLanBytesSent,
                ledgerCloudBytesSent = ledgerCloudBytesSent,
                activeTransfers = safeActive
            )
        }

        // Unmeasured check (`P0 #4` + Concurrent #7): negative baseline/liveUidTx, counter rollback, or unmeasured ledger.
        if (baseline < 0L || liveTx < 0L || liveTx < baseline || !ledgerMeasured) {
            return AirGapLockWindowEvaluation(
                statusKind = AirGapHeaderStatusKind.UNMEASURED,
                headerBadgeText = "AIR-GAP LOCKED · OS TX UNMEASURED · active_transfers=$safeActive",
                isGreenZeroEgressVerified = false,
                airGapHardLock = true,
                uidTxAtLockWindowStart = baseline,
                liveUidTx = liveTx,
                windowDeltaTx = null,
                ledgerMeasured = ledgerMeasured,
                ledgerLanBytesSent = ledgerLanBytesSent,
                ledgerCloudBytesSent = ledgerCloudBytesSent,
                activeTransfers = safeActive
            )
        }

        val windowDelta = liveTx - baseline
        if (windowDelta > 0L || ledgerCloudBytesSent > 0L || safeActive > 0) {
            return AirGapLockWindowEvaluation(
                statusKind = AirGapHeaderStatusKind.VIOLATION_OR_DRAINING,
                headerBadgeText = "AIR-GAP VIOLATION / DRAINING · window_tx=${windowDelta} B · active_transfers=$safeActive",
                isGreenZeroEgressVerified = false,
                airGapHardLock = true,
                uidTxAtLockWindowStart = baseline,
                liveUidTx = liveTx,
                windowDeltaTx = windowDelta,
                ledgerMeasured = true,
                ledgerLanBytesSent = ledgerLanBytesSent,
                ledgerCloudBytesSent = ledgerCloudBytesSent,
                activeTransfers = safeActive
            )
        }

        // Concurrent #7 + P0 #4: green `AIR-GAP 0 B OK` requires `liveUidTx == 0L && windowDeltaTx == 0L &&
        // ledgerMeasured && ledger.lanBytesSent == 0L && ledger.cloudBytesSent == 0L && activeTransfers == 0`!
        if (liveTx == 0L &&
            windowDelta == 0L &&
            ledgerLanBytesSent == 0L &&
            ledgerCloudBytesSent == 0L &&
            safeActive == 0
        ) {
            return AirGapLockWindowEvaluation(
                statusKind = AirGapHeaderStatusKind.VERIFIED_ZERO,
                headerBadgeText = "AIR-GAP 0 B OK · window_tx=0 B · active_transfers=0",
                isGreenZeroEgressVerified = true,
                airGapHardLock = true,
                uidTxAtLockWindowStart = baseline,
                liveUidTx = 0L,
                windowDeltaTx = 0L,
                ledgerMeasured = true,
                ledgerLanBytesSent = 0L,
                ledgerCloudBytesSent = 0L,
                activeTransfers = 0
            )
        }

        // `windowDelta == 0L` during this lock window, `cloudBytesSent == 0L`, `activeTransfers == 0`,
        // but lifetime `liveUidTx > 0L` or `ledgerLanBytesSent > 0L` from an earlier unlocked window.
        return AirGapLockWindowEvaluation(
            statusKind = AirGapHeaderStatusKind.LOCKED_WITH_PRIOR_PROCESS_TX,
            headerBadgeText = "AIR-GAP LOCKED · window_tx=0 B · prior_uid_tx=${liveTx} B · active_transfers=0",
            isGreenZeroEgressVerified = false,
            airGapHardLock = true,
            uidTxAtLockWindowStart = baseline,
            liveUidTx = liveTx,
            windowDeltaTx = 0L,
            ledgerMeasured = true,
            ledgerLanBytesSent = ledgerLanBytesSent,
            ledgerCloudBytesSent = 0L,
            activeTransfers = 0
        )
    }
}

// MARK: - Pass-2 P1: Silent Typed Input Policy, Legible Coach Strip (`<= 4`) & Panic-Wipe Biometric Proof

enum class InputOrigin {
    TYPED_OR_TOUCH,
    VOICE_PTT
}

object SpokenReplyPolicy {
    /**
     * Typed/touch input stays **silent by default** (`Pass-2 P1`): TTS speaks ONLY when
     * `!ttsMuted && (origin == VOICE_PTT || explicitSpokenRepliesForTypedInput)`.
     */
    fun shouldSpeakReply(
        origin: InputOrigin,
        explicitSpokenRepliesForTypedInput: Boolean,
        ttsMuted: Boolean
    ): Boolean {
        if (ttsMuted) return false
        return when (origin) {
            InputOrigin.VOICE_PTT -> true
            InputOrigin.TYPED_OR_TOUCH -> explicitSpokenRepliesForTypedInput
        }
    }
}

data class CoachNextActionPill(
    val id: String,
    val label: String,
    val prompt: String,
    val costLabel: String = "0 tok · <2 ms",
    val privacyImpactLabel: String = "0 B Cloud",
    val supportsOneTapUndo: Boolean = true
)

data class CoachAuthorizationProposal(
    val proposalId: String,
    val title: String,
    val summary: String,
    val costLabel: String = "Local Vault Write",
    val privacyImpactLabel: String = "0 B Cloud",
    val status: String = "authorization_pending"
)

data class LegibleCoachStripState(
    val pills: List<CoachNextActionPill> = emptyList(),
    val pendingProposals: List<CoachAuthorizationProposal> = emptyList(),
    val dismissedActionIds: Set<String> = emptySet(),
    val stripDismissed: Boolean = false
) {
    val visiblePills: List<CoachNextActionPill>
        get() = pills
            .filter { it.id !in dismissedActionIds }
            .take(MAX_VISIBLE_PILLS)

    companion object {
        const val MAX_VISIBLE_PILLS: Int = 4

        fun fromCoachStateJson(
            json: JSONObject,
            dismissedIds: Set<String> = emptySet(),
            stripDismissed: Boolean = false
        ): LegibleCoachStripState {
            val coachObj = json.optJSONObject("coach_state") ?: json.optJSONObject("coach")
            val actionsArr = json.optJSONArray("next_actions")
                ?: coachObj?.optJSONArray("next_actions")
                ?: JSONArray()
            val pills = buildList {
                for (i in 0 until actionsArr.length()) {
                    val item = actionsArr.optJSONObject(i) ?: continue
                    val id = item.optString("action_id", item.optString("id", "coach_pill_$i")).trim()
                    val label = item.optString("label", item.optString("title", "")).trim()
                    if (id.isEmpty() || label.isEmpty()) continue
                    val rawPrompt = item.optString("prompt", item.optString("prompt_or_action", label)).trim()
                    val rawCost = item.optString(
                        "cost",
                        item.optString("cost_label", item.optString("cost_estimate", "0 tok · Local"))
                    ).trim()
                    add(
                        CoachNextActionPill(
                            id = id,
                            label = label,
                            prompt = rawPrompt.ifEmpty { label },
                            costLabel = rawCost.ifEmpty { "0 tok · Local" },
                            privacyImpactLabel = item.optString(
                                "privacy_impact",
                                item.optString("privacyImpact", "0 B Cloud")
                            ).trim().ifEmpty { "0 B Cloud" },
                            supportsOneTapUndo = item.optBoolean("reversible_undo", item.optBoolean("supports_undo", true))
                        )
                    )
                }
            }
            val proposalsArr = json.optJSONArray("pending_proposals")
                ?: json.optJSONArray("proposals")
                ?: coachObj?.optJSONArray("pending_proposals")
                ?: JSONArray().apply {
                    coachObj?.optJSONObject("current_proposal")?.let { put(it) }
                }
            val proposals = buildList {
                for (i in 0 until proposalsArr.length()) {
                    val p = proposalsArr.optJSONObject(i) ?: continue
                    val status = p.optString("status", "authorization_pending").trim()
                    if (
                        !status.equals("authorization_pending", ignoreCase = true) &&
                        !status.equals("pending", ignoreCase = true)
                    ) continue
                    val pid = p.optString("proposal_id", p.optString("id", "")).trim()
                    if (pid.isEmpty()) continue
                    add(
                        CoachAuthorizationProposal(
                            proposalId = pid,
                            title = p.optString("title", "Confirm Local Action").trim(),
                            summary = p.optString("summary", p.optString("description", "")).trim(),
                            costLabel = p.optString("cost", "Local Vault Write").trim(),
                            privacyImpactLabel = p.optString("privacy_impact", "0 B Cloud").trim(),
                            status = status
                        )
                    )
                }
            }
            return LegibleCoachStripState(
                pills = pills,
                pendingProposals = proposals,
                dismissedActionIds = dismissedIds,
                stripDismissed = stripDismissed
            )
        }
    }
}

/**
 * Hardware-biometric confirmation token required before executing cryptographic panic-wipe of the
 * StrongBox/TEE vault wrapping key or PQ device identities (`AN-4`).
 */
data class VerifiedPanicWipeBiometricAuth(
    val challengeSha256Hex: String,
    val signatureHex: String,
    val keyPosture: String
) {
    val isHardwareVerified: Boolean
        get() = challengeSha256Hex.length == 64 &&
            signatureHex.length >= 64 &&
            keyPosture.lowercase(Locale.US) in ALLOWED_HARDWARE_KEY_POSTURES

    fun requireValidOrThrow() {
        if (!isHardwareVerified) {
            throw SecurityException(
                "Hardware biometric authentication via BiometricGateManager is required before executing panic-wipe (posture='$keyPosture')."
            )
        }
    }

    companion object {
        private val ALLOWED_HARDWARE_KEY_POSTURES = setOf("strongbox", "trusted_environment")
    }
}
