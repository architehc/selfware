package design.selfware.substrate.bridge

import org.json.JSONArray
import org.json.JSONObject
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
    F16(3, "F16 (16-bit)");

    companion object {
        fun fromWire(value: Int): KvPrecision =
            entries.firstOrNull { it.wireValue.toInt() == value } ?: ROTATED_Q4_0

        fun fromJsonAny(raw: Any?): KvPrecision = when (raw) {
            is Number -> fromWire(raw.toInt())
            is String -> when (raw.lowercase()) {
                "auto" -> AUTO
                "rotatedq4_0", "rotated_q4_0", "q4_0" -> ROTATED_Q4_0
                "q8_0", "q8" -> Q8_0
                "f16", "fp16" -> F16
                else -> ROTATED_Q4_0
            }
            else -> ROTATED_Q4_0
        }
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
    CRITICAL(3, "Critical")
}

/** All 24 native Jetpack Compose declarative widget primitives (15 original + 9 Phase 4 interactive). */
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
    SearchBar("SearchBar");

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
    val filterFields: List<String> = emptyList()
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

data class PrivacyLedger(
    val privacyMode: PrivacyMode,
    val airGapLocked: Boolean,
    val cloudBytesSent: Long,
    val lanBytesSent: Long,
    val kvPrecision: KvPrecision,
    val kvCacheBytes: Long,
    val kvCompressionRatio: Double,
    val vaultEncrypted: Boolean,
    val activeModels: List<VerifiedModelEntry>,
    val lastAuditTimestamp: String? = null
)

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
    val recommendedKvPrecision: KvPrecision,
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
    val kvPrecision: KvPrecision,
    val verifiedModels: List<VerifiedModelEntry> = emptyList(),
    val memoryMode: String = "offline",
    val error: String? = null
) {
    val isNeuralLiveReady: Boolean
        get() = (routerReady && builderReady) ||
            (ok && builderReady &&
                memoryMode.equals("single_resident_swap", ignoreCase = true) &&
                verifiedModels.any { it.sha256Verified })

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

/** Response from `sw_mobile_dispatch_action`. */
data class ActionDispatchResult(
    val ok: Boolean,
    val appId: String,
    val actionId: String,
    val renderedState: RenderedAppState,
    val spokenReply: String? = null,
    val exportPath: String? = null,
    val error: String? = null
)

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
        val duration = when {
            obj.has("duration_seconds") -> obj.optInt("duration_seconds")
            obj.has("durationSeconds") -> obj.optInt("durationSeconds")
            else -> null
        }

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
            filterFields = filterFields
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
                            role = "verified-local-model",
                            quantization = "gguf",
                            sizeBytes = 0L,
                            sha256 = "",
                            sha256Verified = true,
                            loaded = true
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

        return LoadedModelsReport(
            ok = root.optBoolean("ok", src.optBoolean("ok", false)),
            modelsDir = src.firstNonBlankString("models_dir", "modelsDir")
                ?: root.firstNonBlankString("models_dir", "modelsDir")
                ?: "",
            routerReady = routerReady,
            builderReady = builderReady,
            backend = backend,
            kvPrecision = KvPrecision.fromJsonAny(rawKvPrecision),
            verifiedModels = models,
            memoryMode = residency,
            error = root.firstNonBlankString("error") ?: src.firstNonBlankString("error")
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

        return VoiceCommandResult(
            ok = obj.optBoolean("ok", false),
            inferenceMode = InferenceMode.fromWire(obj.firstString("inference_mode", "inferenceMode")),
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
            error = obj.firstNonBlankString("error") ?: inner?.firstNonBlankString("error")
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

    private fun parsePrivacyLedgerObject(root: JSONObject, obj: JSONObject): PrivacyLedger {
        val rawMode = obj.opt("privacy_mode") ?: obj.opt("privacyMode")
        val mode = when (rawMode) {
            is Number -> PrivacyMode.fromWire(rawMode.toInt())
            is String -> if (rawMode.lowercase().contains("lan")) {
                PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
            } else {
                PrivacyMode.SOVEREIGN_DEVICE_ONLY
            }
            else -> PrivacyMode.SOVEREIGN_DEVICE_ONLY
        }

        val models = mutableListOf<VerifiedModelEntry>()
        (obj.optJSONArray("verified_models") ?: obj.optJSONArray("active_models") ?: obj.optJSONArray("activeModels"))?.let { arr ->
            for (i in 0 until arr.length()) {
                val m = arr.optJSONObject(i) ?: continue
                models.add(parseVerifiedModelEntry(m, i))
            }
        }

        return PrivacyLedger(
            privacyMode = mode,
            airGapLocked = root.firstBool(
                "airgapped",
                defaultValue = obj.firstBool("air_gap_locked", "airGapLocked", defaultValue = mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
            ),
            cloudBytesSent = obj.firstLong("cloud_bytes_sent", "cloudBytesSent", defaultValue = 0L),
            lanBytesSent = obj.firstLong("lan_bytes_sent", "lanBytesSent", defaultValue = 0L),
            kvPrecision = KvPrecision.fromJsonAny(obj.opt("kv_precision") ?: obj.opt("kvPrecision")),
            kvCacheBytes = obj.firstLong("kv_cache_bytes", "kvCacheBytes", defaultValue = 0L),
            kvCompressionRatio = obj.firstDouble("kv_compression_ratio", "kvCompressionRatio", defaultValue = 3.56),
            vaultEncrypted = obj.firstBool("vault_encrypted", "vaultEncrypted", defaultValue = true),
            activeModels = models,
            lastAuditTimestamp = obj.firstString("last_audit_timestamp", "lastAuditTimestamp")
        )
    }

    private fun parseVerifiedModelEntry(m: JSONObject, idx: Int): VerifiedModelEntry {
        val modelId = m.firstString("model_id", "id") ?: "local-model-$idx"
        val filename = m.optString("filename", "$modelId.gguf")
        return VerifiedModelEntry(
            id = modelId,
            name = m.firstString("name") ?: modelId,
            filename = filename,
            role = m.optString("role", "verified-local-model"),
            quantization = m.firstString("quantization", "quant_format") ?: "unknown",
            sizeBytes = m.firstLong("size_bytes", "sizeBytes", defaultValue = 0L),
            sha256 = m.optString("sha256", ""),
            sha256Verified = m.firstBool("sha256_verified", "sha256Verified", defaultValue = false),
            loaded = m.optBoolean("loaded", true)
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
            recommendedKvPrecision = KvPrecision.fromJsonAny(recommendedKv),
            recommendedMaxContext = maxContext,
            gpuBackend = gpuBackend
        )
    }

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

    private fun JSONObject.firstInt(vararg keys: String, defaultValue: Int): Int {
        for (k in keys) {
            if (has(k) && !isNull(k)) return optInt(k, defaultValue)
        }
        return defaultValue
    }

    private fun JSONObject.firstNullableInt(vararg keys: String): Int? {
        for (k in keys) {
            if (has(k) && !isNull(k)) return optInt(k)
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
                val v = optDouble(k, Double.NaN)
                if (!v.isNaN()) return v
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
            if (has(k) && !isNull(k)) return optBoolean(k)
        }
        return null
    }
}
