package design.selfware.substrate.bridge

import org.json.JSONArray
import org.json.JSONObject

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

/** Matches `event` in `sw_mobile_on_lifecycle_event(SwHandle* h, uint8_t event, uint8_t thermal_level)`. */
enum class MobileLifecycleEvent(val wireValue: Byte) {
    FOREGROUND(0),
    BACKGROUND(1),
    MEMORY_WARNING(2),
    THERMAL_CHANGE(3)
}

/** Matches `thermal_level` in `sw_mobile_on_lifecycle_event(SwHandle* h, uint8_t event, uint8_t thermal_level)`. */
enum class MobileThermalLevel(val wireValue: Byte, val label: String) {
    NOMINAL(0, "Nominal"),
    FAIR(1, "Fair"),
    SERIOUS(2, "Serious"),
    CRITICAL(3, "Critical")
}

/** All 15 native Jetpack Compose declarative widget primitives. */
enum class UiNodeKind(val wireName: String) {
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
    VoicePromptButton("VoicePromptButton");

    companion object {
        fun fromWire(name: String): UiNodeKind =
            entries.firstOrNull { it.wireName.equals(name, ignoreCase = true) }
                ?: throw IllegalArgumentException("Unsupported UiNodeKind: $name")
    }
}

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
    val unit: String? = null,
    val delta: String? = null,
    val placeholder: String? = null,
    val stateKey: String? = null,
    val action: String? = null,
    val prompt: String? = null,
    val durationSeconds: Int? = null,
    val spacing: Float? = null,
    val columns: List<String> = emptyList(),
    val rows: List<List<String>> = emptyList(),
    val items: List<UiListItem> = emptyList(),
    val points: List<UiChartPoint> = emptyList(),
    val children: List<UiNode> = emptyList()
) {
    fun distinctKinds(maxDepth: Int = 32): Set<UiNodeKind> {
        val acc = mutableSetOf(kind)
        if (maxDepth > 0) {
            children.forEach { acc.addAll(it.distinctKinds(maxDepth - 1)) }
        }
        return acc
    }

    fun totalNodeCount(maxDepth: Int = 32): Int {
        if (maxDepth <= 0) return 1
        return 1 + children.sumOf { it.totalNodeCount(maxDepth - 1) }
    }
}

data class MicroAppBundle(
    val appId: String,
    val name: String,
    val version: Int,
    val summary: String,
    val ui: UiNode,
    val state: Map<String, String> = emptyMap(),
    val previousVersions: List<Int> = emptyList(),
    val updatedAt: String? = null
) {
    val canRollback: Boolean
        get() = previousVersions.isNotEmpty() || version > 1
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
        val parsed = parseMicroAppBundleObject(bundleObj)
        val snapArr = root.optJSONArray("snapshot_versions")
        if (snapArr != null && parsed.previousVersions.isEmpty()) {
            val versions = List(snapArr.length()) { i -> snapArr.optInt(i) }
            return parsed.copy(previousVersions = versions)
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
                        ui = UiNode(id = "placeholder-$idx", kind = UiNodeKind.VStack)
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
                stateMap[k] = st.opt(k)?.toString() ?: ""
            }
        }

        val prevVersions = mutableListOf<Int>()
        val prevArr = obj.optJSONArray("previous_versions") ?: obj.optJSONArray("previousVersions")
        if (prevArr != null) {
            for (i in 0 until prevArr.length()) {
                prevVersions.add(prevArr.optInt(i))
            }
        }

        return MicroAppBundle(
            appId = appId,
            name = name,
            version = version,
            summary = summary,
            ui = parseUiNode(uiObj),
            state = stateMap,
            previousVersions = prevVersions,
            updatedAt = obj.firstString("updated_at", "updatedAt")
        )
    }

    fun parseUiNode(obj: JSONObject): UiNode {
        val kindStr = obj.firstString("kind", "type")
            ?: throw IllegalArgumentException("UiNode missing kind/type")
        val kind = UiNodeKind.fromWire(kindStr)
        val title = obj.firstString("title", "label")
        val id = obj.firstString("id") ?: "${kind.wireName}-${title ?: obj.hashCode()}"

        val columns = mutableListOf<String>()
        (obj.optJSONArray("columns") ?: obj.optJSONArray("headers"))?.let { arr ->
            for (i in 0 until arr.length()) {
                val entry = arr.opt(i)
                when (entry) {
                    is JSONObject -> columns.add(entry.firstString("label", "key") ?: "")
                    else -> columns.add(arr.optString(i))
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
                        val itemTitle = raw.optString("title")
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

        val rawValue = when {
            obj.has("value") && !obj.isNull("value") -> obj.opt("value")?.toString()
            obj.has("default_value") && !obj.isNull("default_value") -> obj.opt("default_value")?.toString()
            obj.has("value_key") && !obj.isNull("value_key") -> obj.optString("value_key")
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
            unit = obj.firstString("unit"),
            delta = obj.firstString("delta", "trend_key"),
            placeholder = obj.firstString("placeholder"),
            stateKey = obj.firstString("state_key", "stateKey", "field_key", "collection_key", "series_key"),
            action = obj.firstString("action", "action_id", "submit_action_id", "on_complete_action_id"),
            prompt = obj.firstString("prompt", "prompt_hint"),
            durationSeconds = duration,
            spacing = if (obj.has("spacing")) obj.optDouble("spacing").toFloat() else null,
            columns = columns,
            rows = rows,
            items = items,
            points = points,
            children = children
        )
    }

    fun parsePrivacyLedger(json: String): PrivacyLedger {
        val root = JSONObject(json)
        val obj = root.optJSONObject("ledger") ?: root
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
                val modelId = m.firstString("model_id", "id") ?: "local-model-$i"
                val filename = m.optString("filename", "$modelId.gguf")
                models.add(
                    VerifiedModelEntry(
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
                )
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
        return DeviceProbeReport(
            totalRamBytes = obj.firstLong("total_ram_bytes", "totalRamBytes", defaultValue = 0L),
            availableRamBytes = obj.firstLong("available_ram_bytes", "availableRamBytes", defaultValue = 0L),
            deviceTier = obj.firstString("jetsam_tier", "device_tier", "deviceTier") ?: "mobile",
            recommendedKvPrecision = KvPrecision.fromJsonAny(
                obj.opt("recommended_kv_precision") ?: obj.opt("recommendedKvPrecision")
            ),
            recommendedMaxContext = obj.firstInt("recommended_max_context", "recommendedMaxContext", defaultValue = 4096),
            gpuBackend = obj.firstString("gpu_backend", "gpuBackend") ?: "Vulkan/CPU"
        )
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

    private fun JSONObject.firstDouble(vararg keys: String, defaultValue: Double): Double {
        for (k in keys) {
            if (has(k) && !isNull(k)) return optDouble(k, defaultValue)
        }
        return defaultValue
    }

    private fun JSONObject.firstBool(vararg keys: String, defaultValue: Boolean): Boolean {
        for (k in keys) {
            if (has(k) && !isNull(k)) return optBoolean(k, defaultValue)
        }
        return defaultValue
    }
}
