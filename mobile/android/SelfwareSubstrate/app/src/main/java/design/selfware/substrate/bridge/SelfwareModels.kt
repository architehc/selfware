package design.selfware.substrate.bridge

import org.json.JSONArray
import org.json.JSONObject
import java.nio.charset.StandardCharsets
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Locale

/**
 * Typed fail-closed exception thrown when `sw_mobile_record_network_outcome` (or preflight
 * outcome schema validation) fails, marking `ledgerDegraded = true` instead of swallowing errors (`P0 #1` / `P0 #2`).
 */
class PrivacyLedgerOutcomeException(
    val errorCode: String = "ledger_outcome_failed",
    message: String,
    cause: Throwable? = null
) : IllegalStateException(message, cause)

/** Base typed exception for fatal native FFI error envelopes (`M6`). */
open class NativeBridgeFatalException(
    val errorCode: String,
    message: String,
    cause: Throwable? = null
) : IllegalStateException(message, cause)

/** Thrown distinctly when native Rust `catch_unwind` reports `error_code == "ffi_panic_caught"` (`M6`). */
class NativeFfiPanicException(
    message: String = "Native Rust FFI panic caught at C ABI boundary",
    val detail: String? = null,
    cause: Throwable? = null
) : NativeBridgeFatalException(
    errorCode = ERROR_CODE_FFI_PANIC_CAUGHT,
    message = message,
    cause = cause
) {
    companion object {
        const val ERROR_CODE_FFI_PANIC_CAUGHT: String = "ffi_panic_caught"
    }
}

/** Thrown distinctly when native Rust reports `error_code == "mutex_poisoned"` (`M6`). */
class NativeMutexPoisonedException(
    message: String = "Native Rust runtime state mutex is poisoned",
    val detail: String? = null,
    cause: Throwable? = null
) : NativeBridgeFatalException(
    errorCode = ERROR_CODE_MUTEX_POISONED,
    message = message,
    cause = cause
) {
    companion object {
        const val ERROR_CODE_MUTEX_POISONED: String = "mutex_poisoned"
    }
}

/**
 * Honest Android Keystore key provenance classification (`P0 #3`, `AGENTS.md` Rule 3).
 * Rejects software keys (`"software_untrusted_blocked"`) fail-closed for all hardware-gated operations.
 */
enum class HonestKeystoreKeyProvenance(
    val wireLabel: String,
    val rustHsmPosture: String,
    val isTrustedHardware: Boolean
) {
    STRONGBOX_HARDWARE("strongbox_hardware", "strongbox", true),
    TEE_HARDWARE("tee_hardware", "hardware_tee", true),
    ENROLLED_P256_ROOT("enrolled_p256_root", "enrolled_p256_root", false),
    UNKNOWN_SECURE_UNVERIFIED("unknown_secure_unverified", "unknown_secure_unverified", false),
    SOFTWARE_UNTRUSTED_BLOCKED("software_untrusted_blocked", "software_untrusted_blocked", false);

    fun requireTrustedHardwareOrThrow(operation: String): HonestKeystoreKeyProvenance {
        if (!isTrustedHardware) {
            throw SecurityException(
                "Blocked hardware-gated operation '$operation': untrusted key provenance '$wireLabel' (StrongBox or Hardware TEE required)"
            )
        }
        return this
    }

    internal fun requireTrustedOrDebugEnrolledRootOrThrow(operation: String): HonestKeystoreKeyProvenance {
        if (isTrustedHardware || (this == ENROLLED_P256_ROOT && design.selfware.substrate.BuildConfig.DEBUG)) {
            return this
        }
        throw SecurityException(
            "Blocked hardware-gated operation '$operation': untrusted key provenance '$wireLabel' (StrongBox or Hardware TEE required)"
        )
    }

    companion object {
        fun fromKeystoreSecurityLevel(
            securityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel,
            @Suppress("UNUSED_PARAMETER") insideSecureHardwareFallback: Boolean = false
        ): HonestKeystoreKeyProvenance = when (securityLevel) {
            StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX -> STRONGBOX_HARDWARE
            StrongBoxKeystoreManager.KeystoreSecurityLevel.TRUSTED_ENVIRONMENT -> TEE_HARDWARE
            StrongBoxKeystoreManager.KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED ->
                UNKNOWN_SECURE_UNVERIFIED
            StrongBoxKeystoreManager.KeystoreSecurityLevel.SOFTWARE,
            StrongBoxKeystoreManager.KeystoreSecurityLevel.UNMEASURED -> SOFTWARE_UNTRUSTED_BLOCKED
        }

        fun fromKeyProvenance(provenance: StrongBoxKeystoreManager.KeyProvenance): HonestKeystoreKeyProvenance =
            when (provenance) {
                StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX -> STRONGBOX_HARDWARE
                StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE -> TEE_HARDWARE
                StrongBoxKeystoreManager.KeyProvenance.UNKNOWN_SECURE_UNVERIFIED -> UNKNOWN_SECURE_UNVERIFIED
                StrongBoxKeystoreManager.KeyProvenance.LEGACY_UNATTESTED,
                StrongBoxKeystoreManager.KeyProvenance.LEGACY_MIGRATED,
                StrongBoxKeystoreManager.KeyProvenance.SOFTWARE_FALLBACK -> SOFTWARE_UNTRUSTED_BLOCKED
            }

        fun canonicalizeTrustedRustHsmPostureOrNull(raw: String?): String? =
            when (raw?.trim()?.lowercase(Locale.US)) {
                "strongbox", "strongbox_hardware", "android_strongbox", "strongbox_keystore" -> "strongbox"
                "hardware_tee", "tee_hardware", "tee", "android_tee", "trustzone" -> "hardware_tee"
                "secure_enclave", "ios_secure_enclave", "apple_secure_enclave", "sep" -> "secure_enclave"
                "enrolled_p256_root", "enrolled_p256_root_transcript" ->
                    if (design.selfware.substrate.BuildConfig.DEBUG) "enrolled_p256_root" else null
                "seed_vault", "solana_seed_vault", "seeker_seed_vault" -> "seed_vault"
                else -> null
            }
    }
}

/** Single-use core-issued biometric challenge for PQ export, shred, Shamir split & vault backup (`P0 #3`). */
data class BiometricIntentChallenge(
    val intentKind: String,
    val challengeNonce: String,
    val payloadSha256: String,
    val issuedAtMs: Long = 0L,
    val expiresAtMs: Long = 0L
)

/**
 * Injectable hardware P-256 ECDSA biometric proof signer registered on [SelfwareSubstrateClient]
 * so PQ export, shred, Shamir split, recovery, and backup sealing require real hardware-signed proofs (`P0 #3`).
 */
fun interface BiometricIntentSigner {
    fun signBiometricIntent(challenge: BiometricIntentChallenge): BiometricApprovalProofModel?
}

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
        const val DEFAULT_ROUTER_MODEL_ID: String = "functiongemma-270m-it"
        val DEFAULT_GSQ_RCO_FALLBACK: KvPrecision = GSQ_Q4_0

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
                "gsqq4_0", "gsq_q4_0", "gsq-q4-0", "gsq-q4_0", "gsq", "gsq_rco", "gsq-rco", "gsqrco", "rco_gsq", "q4_gsq", "q4_salient" -> GSQ_Q4_0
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

        fun fromJsonOrGsqRcoFallback(raw: Any?): KvPrecision =
            fromJsonAnyOrNull(raw) ?: GSQ_Q4_0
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

data class PrivacyLedger(
    val privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
    val airGapLocked: Boolean = true,
    val cloudBytesSent: Long = 0L,
    val lanBytesSent: Long = 0L,
    val kvPrecision: KvPrecision? = null,
    val kvCacheBytes: Long? = null,
    val kvCompressionRatio: Double? = null,
    val vaultEncrypted: Boolean? = null,
    val activeModels: List<VerifiedModelEntry> = emptyList(),
    val lastAuditTimestamp: String? = null,
    val cloudBytesMeasured: Boolean = false,
    val lanBytesMeasured: Boolean = false,
    val egressBlocks: Long = 0L,
    val consentBlocks: Long = 0L,
    val securityStatus: LedgerSecurityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED,
    val txAccountingBasis: String = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED,
    val osSocketPosture: String = OS_SOCKET_POSTURE_UNMEASURED,
    val ledgerDegraded: Boolean = false
) {
    val isFailClosedBlocked: Boolean
        get() = securityStatus == LedgerSecurityStatus.UNKNOWN_BLOCKED ||
            ledgerDegraded ||
            cloudBytesSent < 0L ||
            lanBytesSent < 0L ||
            !cloudBytesMeasured ||
            !lanBytesMeasured

    /** True when telemetry schema validation failed or the runtime bridge latched `ledgerDegraded`. */
    val isTelemetrySchemaOrBridgeBlocked: Boolean
        get() = securityStatus == LedgerSecurityStatus.UNKNOWN_BLOCKED ||
            ledgerDegraded ||
            cloudBytesSent < 0L ||
            lanBytesSent < 0L ||
            !lanBytesMeasured

    /**
     * Authoritative zero-cloud-egress Rust ledger check (`AGENTS.md` Rules 3 & 4):
     * requires non-degraded `MEASURED` status, `cloudBytesMeasured == true`, `cloudBytesSent == 0L`,
     * `osSocketPosture == "measured_zero"`, and `txAccountingBasis == "measured"`.
     */
    val isAuthoritativeMeasuredZeroCloud: Boolean
        get() = airGapLocked &&
            !isFailClosedBlocked &&
            !ledgerDegraded &&
            securityStatus == LedgerSecurityStatus.MEASURED &&
            cloudBytesMeasured &&
            cloudBytesSent == 0L &&
            osSocketPosture == OS_SOCKET_POSTURE_MEASURED_ZERO &&
            txAccountingBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED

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

    companion object {
        const val OS_SOCKET_POSTURE_UNMEASURED: String = "unmeasured"
        const val OS_SOCKET_POSTURE_MEASURED_ZERO: String = "measured_zero"
        const val OS_SOCKET_POSTURE_MEASURED_LAN_OR_PINNED_ONLY: String = "measured_lan_or_pinned_only"
        const val OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO: String = "measured_cloud_non_zero"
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
    val ramMeasurementSource: String = "unknown",
    val ok: Boolean = true,
    val error: String? = null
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

/** Deterministic, Rust-authored approval metadata for sensitive voice tool calls (`P1-1`). */
data class BoundedVoiceApprovalDescriptor(
    val canonicalAction: String,
    val targetScope: String,
    val riskClass: String,
    val approvalBindingSha256: String,
    val title: String,
    val approvalText: String,
    val modelAuthoredProseExcluded: Boolean = true
)

/** One-time core-staged approval prompt returned when a voice tool call needs explicit user confirmation. */
data class BoundedVoiceApprovalPrompt(
    val approvalId: String,
    val approvalBindingSha256: String,
    val canonicalAction: String,
    val targetScope: String,
    val opGeneration: Long,
    val descriptor: BoundedVoiceApprovalDescriptor,
    val appId: String? = null,
    val targetVersion: Long? = null,
    val originalTranscript: String = "",
    val activeAppId: String? = null,
    val activeWorkspaceId: String? = null
) {
    /** Serialize the exact `host_approval` JSON object expected by Rust `extract_host_bounded_approval`. */
    fun toHostApprovalJson(approved: Boolean = true): JSONObject = JSONObject().apply {
        put("approved", approved)
        put("approval_id", approvalId)
        put("approval_binding_sha256", approvalBindingSha256)
        put("canonical_action", canonicalAction)
        put("target_scope", targetScope)
        put("op_generation", opGeneration)
        if (!appId.isNullOrBlank()) put("app_id", appId)
        if (targetVersion != null) put("target_version", targetVersion)
    }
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
    val chainResult: ChainedVoiceDispatchResult? = null,
    val executed: Boolean = ok,
    val decision: String? = null,
    val requiresUserApproval: Boolean = false,
    val boundedApproval: BoundedVoiceApprovalPrompt? = null,
    val opGeneration: Long? = null,
    val errorCode: String? = null
)

/** Point-in-time battery, current/energy, thermal, and RAM headroom snapshot (`0 B` egress invariant). */
data class EnergyThermalSnapshot(
    val batteryPercent: Int? = null,
    val isCharging: Boolean? = null,
    val batteryTempC: Double? = null,
    val thermalStatus: String = "unknown",
    val thermalMeasured: Boolean? = null,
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
    val timestampMs: Long,
    val tlsCertFingerprintSha256Hex: String? = null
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

    fun constantTimeEquals(lhs: ByteArray, rhs: ByteArray): Boolean {
        if (lhs.size != rhs.size) return false
        var diff = 0
        for (i in lhs.indices) {
            diff = diff or (lhs[i].toInt() xor rhs[i].toInt())
        }
        return diff == 0
    }

    fun constantTimeHexEquals(lhsHex: String, rhsHex: String): Boolean {
        val a = lhsHex.trim().lowercase(Locale.US).toByteArray(StandardCharsets.US_ASCII)
        val b = rhsHex.trim().lowercase(Locale.US).toByteArray(StandardCharsets.US_ASCII)
        return constantTimeEquals(a, b)
    }

    fun normalizeCanonicalApprovalDecision(raw: String): String =
        when (raw.trim().lowercase(Locale.US)) {
            "once", "approve_once" -> "once"
            "deny", "reject" -> "deny"
            else -> throw IllegalArgumentException("Unsupported remote approval decision '$raw'")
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

    /**
     * Legacy desktop v1 11-field approval card transcript builder retained for compatibility only;
     * **rejected by all verifiers**, which strictly require [buildApprovalCardTranscriptV2] (`P2-1`).
     */
    fun buildApprovalCardTranscriptV1(
        hubId: String,
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        createdAtMs: Long,
        expiresAtMs: Long
    ): String {
        val summarySha256Hex = sha256Hex(summary.toByteArray(StandardCharsets.UTF_8))
        val previewSha256Hex = sha256Hex(diffOrPreview.toByteArray(StandardCharsets.UTF_8))
        val payloadDigestLower = payloadSha256.trim().lowercase(Locale.US)
        val nonceLower = biometricChallengeNonce.trim().lowercase(Locale.US)
        return "selfware-mesh-approval-card:v1:${hubId.trim()}:${approvalId.trim()}:${toolName.trim()}:${riskLabel.trim()}:$summarySha256Hex:$previewSha256Hex:$payloadDigestLower:$nonceLower:${toctouMode.trim()}:$createdAtMs:$expiresAtMs"
    }

    /**
     * Canonical 12-field desktop v2 approval card transcript signed by the desktop hub's Ed25519
     * identity key, binding `preview_sandbox` isolation (`P2-1`, 1:1 with Desktop/Mobile Rust/Swift).
     */
    fun buildApprovalCardTranscriptV2(
        hubId: String,
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        createdAtMs: Long,
        expiresAtMs: Long,
        previewSandbox: Boolean
    ): String {
        val summarySha256Hex = sha256Hex(summary.toByteArray(StandardCharsets.UTF_8))
        val previewSha256Hex = sha256Hex(diffOrPreview.toByteArray(StandardCharsets.UTF_8))
        val payloadDigestLower = payloadSha256.trim().lowercase(Locale.US)
        val nonceLower = biometricChallengeNonce.trim().lowercase(Locale.US)
        val resolvedMode = toctouMode.trim().lowercase(Locale.US)
        return "selfware-mesh-approval-card:v2:${hubId.trim()}:${approvalId.trim()}:${toolName.trim()}:${riskLabel.trim()}:$summarySha256Hex:$previewSha256Hex:$payloadDigestLower:$nonceLower:$resolvedMode:$createdAtMs:$expiresAtMs:$previewSandbox"
    }

    /**
     * Computes `cardsDigestLower` (`SHA-256` over `concat(cardTranscriptSha256Lower + "\n")`)
     * matching `src/evolve/server/device_mesh.rs:18071-18103`.
     */
    fun computeApprovalCardsDigestSha256(cardTranscriptSha256List: List<String>): String {
        val digest = MessageDigest.getInstance("SHA-256")
        for (txSha in cardTranscriptSha256List) {
            digest.update(txSha.trim().lowercase(Locale.US).toByteArray(StandardCharsets.UTF_8))
            digest.update('\n'.code.toByte())
        }
        return encodeHex(digest.digest())
    }

    /**
     * Canonical desktop v1 poll approvals envelope transcript signed by the desktop hub's Ed25519 key
     * (`src/evolve/server/device_mesh.rs:667-679`).
     */
    fun buildPollApprovalsListTranscriptV1(
        hubId: String,
        deviceId: String,
        requestTimestampMs: Long,
        cardsDigestSha256: String
    ): String {
        val cardsDigestLower = cardsDigestSha256.trim().lowercase(Locale.US)
        return "selfware-mesh-approvals-list:v1:${hubId.trim()}:${deviceId.trim()}:$requestTimestampMs:$cardsDigestLower"
    }

    val CANONICAL_TOCTOU_MODES: Set<String> = setOf(
        "workspace_files",
        "closure",
        "none"
    )

    fun validateCanonicalToctouModeOrThrow(raw: String?): String {
        val cleaned = raw?.trim()?.lowercase(Locale.US)
            ?: throw SecurityException("Missing required toctou_mode")
        if (cleaned !in CANONICAL_TOCTOU_MODES) {
            throw SecurityException(
                "Unsupported mesh toctou_mode '$raw' (strictly expected 'workspace_files', 'closure', or 'none')"
            )
        }
        return cleaned
    }

    /**
     * Legacy desktop v1 7-field `/decide` acknowledgement transcript builder retained for compatibility only;
     * **rejected by all verifiers**, which strictly require [buildApprovalDecideAckTranscriptV2] (`P2-1`).
     */
    fun buildApprovalDecideAckTranscriptV1(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        serverCommitTimestampMs: Long
    ): String {
        val canonicalDecisionLower = normalizeCanonicalApprovalDecision(decision)
        val payloadDigestLower = payloadSha256.trim().lowercase(Locale.US)
        val nonceLower = biometricChallengeNonce.trim().lowercase(Locale.US)
        return "selfware-mesh-approval-decide-ack:v1:${hubId.trim()}:${approvalId.trim()}:${deviceId.trim()}:$canonicalDecisionLower:$payloadDigestLower:$nonceLower:$serverCommitTimestampMs"
    }

    /**
     * Canonical 8-field desktop v2 `/decide` acknowledgement transcript signed by the desktop hub's
     * Ed25519 key, binding `preview_sandbox` isolation (`P2-1`, 1:1 with Desktop/Mobile Rust/Swift).
     */
    fun buildApprovalDecideAckTranscriptV2(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        serverCommitTimestampMs: Long,
        previewSandbox: Boolean
    ): String {
        val canonicalDecisionLower = normalizeCanonicalApprovalDecision(decision)
        val payloadDigestLower = payloadSha256.trim().lowercase(Locale.US)
        val nonceLower = biometricChallengeNonce.trim().lowercase(Locale.US)
        return "selfware-mesh-approval-decide-ack:v2:${hubId.trim()}:${approvalId.trim()}:${deviceId.trim()}:$canonicalDecisionLower:$payloadDigestLower:$nonceLower:$serverCommitTimestampMs:$previewSandbox"
    }

    /**
     * Legacy v1 13-field TOCTOU transcript builder retained for compatibility only;
     * **rejected by all verifiers**, which strictly require [buildApprovalDecideAckToctouTranscriptV2] (`P2-1`).
     */
    fun buildApprovalDecideAckToctouTranscript(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        toctouVerified: Boolean,
        workspaceToctouVerified: Boolean,
        closureToctouVerified: Boolean,
        biometricVerified: Boolean,
        hardwareAttestationVerified: Boolean,
        serverCommitTimestampMs: Long
    ): String {
        val dec = normalizeCanonicalApprovalDecision(decision)
        val digest = payloadSha256.trim().lowercase(Locale.US)
        val nonce = biometricChallengeNonce.trim().lowercase(Locale.US)
        val mode = validateCanonicalToctouModeOrThrow(toctouMode)
        return "selfware-mesh-approval-decide-ack-toctou:v1:${hubId.trim()}:${approvalId.trim()}:${deviceId.trim()}:$dec:$digest:$nonce:$mode:$toctouVerified:$workspaceToctouVerified:$closureToctouVerified:$biometricVerified:$hardwareAttestationVerified:$serverCommitTimestampMs"
    }

    fun buildApprovalDecideAckToctouTranscriptV1(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        toctouVerified: Boolean,
        workspaceToctouVerified: Boolean,
        closureToctouVerified: Boolean,
        biometricVerified: Boolean,
        hardwareAttestationVerified: Boolean,
        serverCommitTimestampMs: Long
    ): String = buildApprovalDecideAckToctouTranscript(
        hubId = hubId,
        approvalId = approvalId,
        deviceId = deviceId,
        decision = decision,
        payloadSha256 = payloadSha256,
        biometricChallengeNonce = biometricChallengeNonce,
        toctouMode = toctouMode,
        toctouVerified = toctouVerified,
        workspaceToctouVerified = workspaceToctouVerified,
        closureToctouVerified = closureToctouVerified,
        biometricVerified = biometricVerified,
        hardwareAttestationVerified = hardwareAttestationVerified,
        serverCommitTimestampMs = serverCommitTimestampMs
    )

    /**
     * Canonical 14-field v2 TOCTOU companion transcript binding `preview_sandbox` (`M3`, `P2-1` —
     * 1:1 across Desktop, Mobile Rust, Swift, and Android):
     * `selfware-mesh-approval-decide-ack-toctou:v2:{hub_id}:{approval_id}:{device_id}:{dec}:{digest}:{nonce}:{toctou_mode}:{toctou_verified}:{workspace_toctou_verified}:{closure_toctou_verified}:{biometric_verified}:{hardware_attestation_verified}:{server_commit_timestamp_ms}:{preview_sandbox}`
     */
    fun buildApprovalDecideAckToctouTranscriptV2(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        toctouVerified: Boolean,
        workspaceToctouVerified: Boolean,
        closureToctouVerified: Boolean,
        biometricVerified: Boolean,
        hardwareAttestationVerified: Boolean,
        serverCommitTimestampMs: Long,
        previewSandbox: Boolean
    ): String {
        val dec = normalizeCanonicalApprovalDecision(decision)
        val digest = payloadSha256.trim().lowercase(Locale.US)
        val nonce = biometricChallengeNonce.trim().lowercase(Locale.US)
        val mode = validateCanonicalToctouModeOrThrow(toctouMode)
        return "selfware-mesh-approval-decide-ack-toctou:v2:${hubId.trim()}:${approvalId.trim()}:${deviceId.trim()}:$dec:$digest:$nonce:$mode:$toctouVerified:$workspaceToctouVerified:$closureToctouVerified:$biometricVerified:$hardwareAttestationVerified:$serverCommitTimestampMs:$previewSandbox"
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

    /** Canonical `v1` desktop `GET /api/mesh/health` transcript (`src/evolve/server/device_mesh.rs:757-767`). */
    fun buildMeshHealthTranscript(
        hubId: String,
        tlsPinned: Boolean,
        tlsCertSha256Hex: String?,
        timestampMs: Long
    ): String {
        val hub = hubId.trim()
        val fp = tlsCertSha256Hex?.trim()?.lowercase(Locale.US).orEmpty()
        return "selfware-mesh-health:v1:$hub:$tlsPinned:$fp:$timestampMs"
    }

    /** Canonical `SHA-256` prompt digest bound into `POST /api/mesh/offload` (`src/evolve/server/device_mesh.rs:21346-21353`). */
    fun computeOffloadPromptSha256(systemPrompt: String?, prompt: String): String {
        val digest = MessageDigest.getInstance("SHA-256")
        digest.update((systemPrompt ?: "").toByteArray(StandardCharsets.UTF_8))
        digest.update('\n'.code.toByte())
        digest.update(prompt.toByteArray(StandardCharsets.UTF_8))
        return encodeHex(digest.digest())
    }

    /** Canonical `v1` `POST /api/mesh/offload` request transcript (`src/evolve/server/device_mesh.rs:823-831`). */
    fun buildOffloadTranscript(
        deviceId: String,
        requestId: String,
        timestampMs: Long,
        promptSha256: String
    ): String = "selfware-mesh-offload:v1:${deviceId.trim()}:${requestId.trim()}:$timestampMs:${promptSha256.trim().lowercase(Locale.US)}"

    /** Canonical `v1` desktop `POST /api/mesh/offload` response transcript (`src/evolve/server/device_mesh.rs:21578-21579`). */
    fun buildOffloadResponseTranscript(
        deviceId: String,
        requestId: String,
        contentSha256: String
    ): String = "selfware-mesh-offload-resp:v1:${deviceId.trim()}:${requestId.trim()}:${contentSha256.trim().lowercase(Locale.US)}"

    /** Canonical `v1` `POST /api/mesh/vault/sync` request transcript (`src/evolve/server/device_mesh.rs:834-846`). */
    fun buildVaultSyncTranscript(
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: Long,
        blobSha256: String,
        timestampMs: Long
    ): String =
        "selfware-mesh-vault-sync:v1:${deviceId.trim()}:${appId.trim()}:${artifactKind.trim()}:$version:${blobSha256.trim().lowercase(Locale.US)}:$timestampMs"

    /** Canonical `v1` desktop `POST /api/mesh/vault/sync` ack transcript (`src/evolve/server/device_mesh.rs:22926-22929`). */
    fun buildVaultSyncAckTranscript(
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: Long,
        blobSha256: String
    ): String =
        "selfware-mesh-vault-ack:v1:${deviceId.trim()}:${appId.trim()}:${artifactKind.trim()}:$version:${blobSha256.trim().lowercase(Locale.US)}"

    val ALLOWED_OFFLOAD_PRIVACY_TIERS: Set<String> = setOf(
        "sovereign_loopback",
        "private_lan_compute"
    )

    val SWMV_V1_HEADER_BYTES: ByteArray = byteArrayOf(0x53, 0x57, 0x4D, 0x56, 0x01)
    const val MIN_SWMV_BLOB_BYTES: Int = 33
    const val MAX_SWMV_BLOB_BYTES: Int = 4 * 1024 * 1024

    fun isValidVaultAppSlug(raw: String): Boolean {
        val s = raw.trim()
        if (s.length !in 2..63) return false
        val first = s[0]
        if (first !in 'a'..'z' && first !in '0'..'9') return false
        return s.all { ch -> ch in 'a'..'z' || ch in '0'..'9' || ch == '_' || ch == '-' }
    }

    fun isValidVaultArtifactKind(raw: String): Boolean {
        val s = raw.trim()
        if (s == "bundle" || s == "data") return true
        if (!s.startsWith("snapshot_v")) return false
        val suffix = s.removePrefix("snapshot_v")
        return suffix.isNotEmpty() && suffix.length <= 16 && suffix.all { it in '0'..'9' }
    }

    fun isValidEncryptedSwmvBlob(blob: ByteArray): Boolean {
        if (blob.size !in MIN_SWMV_BLOB_BYTES..MAX_SWMV_BLOB_BYTES) return false
        for (i in SWMV_V1_HEADER_BYTES.indices) {
            if (blob[i] != SWMV_V1_HEADER_BYTES[i]) return false
        }
        // Fail closed on synthetic/placeholder all-zero payloads after the 5-byte SWMV\x01 header.
        for (i in SWMV_V1_HEADER_BYTES.size until blob.size) {
            if (blob[i] != 0.toByte()) return true
        }
        return false
    }

    fun hasValidSwmvV1Envelope(blob: ByteArray): Boolean = isValidEncryptedSwmvBlob(blob)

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
     * Verifies a 64-byte RFC 8032 Ed25519 signature over `messageUtf8` across all supported Android
     * API levels (`minSdk = 29`..`targetSdk = 35+`) and JVM runtimes:
     * - Uses JCA `Ed25519` when present (JDK 15+ / Android API 33+), AND
     * - Falls back deterministically to pure-Kotlin cofactor-verified RFC 8032 (`s < L`, canonical `y < p`,
     *   small-order public-key rejection `[8]A != O`) on Android API 29-32 when JCA lacks `Ed25519`.
     */
    fun verifyEd25519Signature(
        publicKey32: ByteArray,
        messageUtf8: ByteArray,
        signature64: ByteArray
    ): Boolean {
        if (publicKey32.size != 32 || signature64.size != 64) return false
        // Always reject non-canonical S >= L or small-order public keys per RFC 8032 §5.1.7 even if JCA is permissive.
        if (!isCanonicalEd25519Scalar(signature64, 32)) return false
        val pureValid = verifyEd25519PureRfc8032(publicKey32, messageUtf8, signature64)
        if (!pureValid) return false
        // Defense-in-depth JCA cross-check when a single consistent JCA provider implements both
        // KeyFactory("Ed25519") and Signature("Ed25519"). On Android 15 ART, BouncyCastle/Conscrypt
        // split provider priority can throw InvalidKeyException/InvalidKeySpecException during setup,
        // which must fall back to the verified pure-RFC-8032 result rather than false-rejecting.
        val jcaOutcome: Boolean? = try {
            val spki = ByteArray(ED25519_SPKI_PREFIX.size + 32)
            System.arraycopy(ED25519_SPKI_PREFIX, 0, spki, 0, ED25519_SPKI_PREFIX.size)
            System.arraycopy(publicKey32, 0, spki, ED25519_SPKI_PREFIX.size, 32)
            val verifier = findNonKeyStoreEd25519Provider("Signature")
                ?.let { Signature.getInstance("Ed25519", it) }
                ?: Signature.getInstance("Ed25519")
            val keyFactory = try {
                KeyFactory.getInstance("Ed25519", verifier.provider)
            } catch (_: Exception) {
                softwareEd25519KeyFactory()
            }
            val pubKey = keyFactory.generatePublic(X509EncodedKeySpec(spki))
            verifier.initVerify(pubKey)
            verifier.update(messageUtf8)
            try {
                verifier.verify(signature64)
            } catch (_: java.security.SignatureException) {
                false
            }
        } catch (_: Exception) {
            null
        }
        return jcaOutcome != false
    }

    fun verifyEd25519SignatureOrNull(
        publicKey32: ByteArray,
        messageUtf8: ByteArray,
        signature64: ByteArray
    ): Boolean? = verifyEd25519Signature(publicKey32, messageUtf8, signature64)

    /**
     * Selects a software JCA provider for `Ed25519` (`service` in `"KeyPairGenerator"`,
     * `"KeyFactory"`, `"Signature"`), explicitly skipping `AndroidKeyStore*` providers.
     * On Android 15 (API 35) ART, `AndroidKeyStore` registers `KeyPairGenerator.Ed25519` ahead
     * of Conscrypt/BouncyCastle and throws `IllegalStateException: Not initialized` without an
     * `AndroidKeyStore` `KeyGenParameterSpec`.
     */
    fun findNonKeyStoreEd25519Provider(service: String): java.security.Provider? {
        val candidates = java.security.Security.getProviders("$service.Ed25519") ?: return null
        return candidates.firstOrNull { !it.name.contains("KeyStore", ignoreCase = true) }
    }

    fun generateSoftwareEd25519KeyPair(): java.security.KeyPair {
        val provider = findNonKeyStoreEd25519Provider("KeyPairGenerator")
        val kpg = if (provider != null) {
            java.security.KeyPairGenerator.getInstance("Ed25519", provider)
        } else {
            java.security.KeyPairGenerator.getInstance("Ed25519")
        }
        return kpg.generateKeyPair()
    }

    fun softwareEd25519KeyFactory(): KeyFactory {
        val provider = findNonKeyStoreEd25519Provider("KeyFactory")
        return if (provider != null) {
            KeyFactory.getInstance("Ed25519", provider)
        } else {
            KeyFactory.getInstance("Ed25519")
        }
    }

    fun signSoftwareEd25519Hex(privateKey: java.security.PrivateKey, messageUtf8: String): String {
        val provider = findNonKeyStoreEd25519Provider("Signature")
        val sig = if (provider != null) {
            Signature.getInstance("Ed25519", provider)
        } else {
            Signature.getInstance("Ed25519")
        }
        sig.initSign(privateKey)
        sig.update(messageUtf8.toByteArray(StandardCharsets.UTF_8))
        return encodeHex(sig.sign())
    }

    // Pure-Kotlin RFC 8032 Ed25519 implementation for API 29-35+ deterministic verification
    private val ED_P: java.math.BigInteger =
        java.math.BigInteger.ONE.shiftLeft(255).subtract(java.math.BigInteger.valueOf(19L))
    private val ED_L: java.math.BigInteger =
        java.math.BigInteger.ONE.shiftLeft(252)
            .add(java.math.BigInteger("27742317777372353535851937790883648493"))
    private val ED_D: java.math.BigInteger =
        java.math.BigInteger.valueOf(-121665L)
            .multiply(java.math.BigInteger.valueOf(121666L).modInverse(ED_P))
            .mod(ED_P)
    private val ED_2D: java.math.BigInteger =
        ED_D.add(ED_D).mod(ED_P)
    private val ED_SQRT_M1: java.math.BigInteger =
        java.math.BigInteger.valueOf(2L)
            .modPow(ED_P.subtract(java.math.BigInteger.ONE).divide(java.math.BigInteger.valueOf(4L)), ED_P)
    private val ED_EXP_P3_8: java.math.BigInteger =
        ED_P.add(java.math.BigInteger.valueOf(3L)).divide(java.math.BigInteger.valueOf(8L))
    private val ED_EIGHT: java.math.BigInteger = java.math.BigInteger.valueOf(8L)

    private data class EdExtPoint(
        val x: java.math.BigInteger,
        val y: java.math.BigInteger,
        val z: java.math.BigInteger,
        val t: java.math.BigInteger
    )

    private val ED_NEUTRAL = EdExtPoint(
        x = java.math.BigInteger.ZERO,
        y = java.math.BigInteger.ONE,
        z = java.math.BigInteger.ONE,
        t = java.math.BigInteger.ZERO
    )

    private val ED_BASE_POINT: EdExtPoint by lazy {
        val by = java.math.BigInteger.valueOf(4L)
            .multiply(java.math.BigInteger.valueOf(5L).modInverse(ED_P))
            .mod(ED_P)
        val bx = java.math.BigInteger("15112221349535400772501151409588531511454012693041857206046113283949847762202")
        EdExtPoint(x = bx, y = by, z = java.math.BigInteger.ONE, t = bx.multiply(by).mod(ED_P))
    }

    private fun decodeLittleEndianUnsigned(bytes: ByteArray, offset: Int, len: Int): java.math.BigInteger {
        val be = ByteArray(len)
        for (i in 0 until len) {
            be[i] = bytes[offset + (len - 1 - i)]
        }
        return java.math.BigInteger(1, be)
    }

    private fun isCanonicalEd25519Scalar(buf: ByteArray, offset: Int): Boolean {
        if (buf.size < offset + 32) return false
        if ((buf[offset + 31].toInt() and 0xE0) != 0) return false
        val s = decodeLittleEndianUnsigned(buf, offset, 32)
        return s < ED_L
    }

    private fun edwardsAdd(p1: EdExtPoint, p2: EdExtPoint): EdExtPoint {
        val a = p1.y.subtract(p1.x).mod(ED_P).multiply(p2.y.subtract(p2.x).mod(ED_P)).mod(ED_P)
        val b = p1.y.add(p1.x).mod(ED_P).multiply(p2.y.add(p2.x).mod(ED_P)).mod(ED_P)
        val c = p1.t.multiply(ED_2D).mod(ED_P).multiply(p2.t).mod(ED_P)
        val d = p1.z.add(p1.z).mod(ED_P).multiply(p2.z).mod(ED_P)
        val e = b.subtract(a).mod(ED_P)
        val f = d.subtract(c).mod(ED_P)
        val g = d.add(c).mod(ED_P)
        val h = b.add(a).mod(ED_P)
        return EdExtPoint(
            x = e.multiply(f).mod(ED_P),
            y = g.multiply(h).mod(ED_P),
            z = f.multiply(g).mod(ED_P),
            t = e.multiply(h).mod(ED_P)
        )
    }

    private fun edwardsScalarMul(point: EdExtPoint, scalar: java.math.BigInteger): EdExtPoint {
        var acc = ED_NEUTRAL
        var addend = point
        var k = scalar
        while (k.signum() > 0) {
            if (k.testBit(0)) {
                acc = edwardsAdd(acc, addend)
            }
            addend = edwardsAdd(addend, addend)
            k = k.shiftRight(1)
        }
        return acc
    }

    private fun isEdNeutral(pt: EdExtPoint): Boolean =
        pt.x.mod(ED_P).signum() == 0 && pt.y.subtract(pt.z).mod(ED_P).signum() == 0

    private fun edPointsEqual(p1: EdExtPoint, p2: EdExtPoint): Boolean =
        p1.x.multiply(p2.z).subtract(p2.x.multiply(p1.z)).mod(ED_P).signum() == 0 &&
            p1.y.multiply(p2.z).subtract(p2.y.multiply(p1.z)).mod(ED_P).signum() == 0

    private fun decodeEd25519Point(encoded32: ByteArray): EdExtPoint? {
        if (encoded32.size != 32) return null
        val x0 = (encoded32[31].toInt() ushr 7) and 1
        val copy = encoded32.copyOf()
        copy[31] = (copy[31].toInt() and 0x7F).toByte()
        val y = decodeLittleEndianUnsigned(copy, 0, 32)
        if (y >= ED_P) return null
        val y2 = y.multiply(y).mod(ED_P)
        val u = y2.subtract(java.math.BigInteger.ONE).mod(ED_P)
        val v = ED_D.multiply(y2).add(java.math.BigInteger.ONE).mod(ED_P)
        if (v.signum() == 0) return null
        val beta = u.multiply(v.modInverse(ED_P)).mod(ED_P)
        var x = beta.modPow(ED_EXP_P3_8, ED_P)
        if (x.multiply(x).mod(ED_P) != beta) {
            x = x.multiply(ED_SQRT_M1).mod(ED_P)
        }
        if (x.multiply(x).mod(ED_P) != beta) return null
        if (x.signum() == 0 && x0 == 1) return null
        val xLsb = if (x.testBit(0)) 1 else 0
        if (xLsb != x0) {
            x = ED_P.subtract(x)
        }
        return EdExtPoint(
            x = x,
            y = y,
            z = java.math.BigInteger.ONE,
            t = x.multiply(y).mod(ED_P)
        )
    }

    internal fun verifyEd25519PureRfc8032(
        publicKey32: ByteArray,
        messageUtf8: ByteArray,
        signature64: ByteArray
    ): Boolean {
        if (publicKey32.size != 32 || signature64.size != 64) return false
        if (!isCanonicalEd25519Scalar(signature64, 32)) return false
        val aPoint = decodeEd25519Point(publicKey32) ?: return false
        if (isEdNeutral(edwardsScalarMul(aPoint, ED_EIGHT))) return false
        val rPoint = decodeEd25519Point(signature64.copyOfRange(0, 32)) ?: return false
        val sScalar = decodeLittleEndianUnsigned(signature64, 32, 32)
        val sha512 = MessageDigest.getInstance("SHA-512")
        sha512.update(signature64, 0, 32)
        sha512.update(publicKey32)
        sha512.update(messageUtf8)
        val hDigest = sha512.digest()
        val kScalar = decodeLittleEndianUnsigned(hDigest, 0, 64).mod(ED_L)
        val lhs = edwardsScalarMul(ED_BASE_POINT, ED_EIGHT.multiply(sScalar))
        val rhs = edwardsAdd(
            edwardsScalarMul(rPoint, ED_EIGHT),
            edwardsScalarMul(aPoint, ED_EIGHT.multiply(kScalar))
        )
        return edPointsEqual(lhs, rhs)
    }

    private fun encodeLittleEndianUnsigned32(value: java.math.BigInteger): ByteArray {
        val out = ByteArray(32)
        val be = value.toByteArray()
        var srcIdx = be.size - 1
        var dstIdx = 0
        while (srcIdx >= 0 && dstIdx < 32) {
            out[dstIdx] = be[srcIdx]
            srcIdx--
            dstIdx++
        }
        return out
    }

    private fun encodeEd25519Point(pt: EdExtPoint): ByteArray {
        val zInv = pt.z.modInverse(ED_P)
        val x = pt.x.multiply(zInv).mod(ED_P)
        val y = pt.y.multiply(zInv).mod(ED_P)
        val enc = encodeLittleEndianUnsigned32(y)
        if (x.testBit(0)) {
            enc[31] = (enc[31].toInt() or 0x80).toByte()
        }
        return enc
    }

    /** Pure-Kotlin RFC 8032 §5.1.5 32-byte Ed25519 public key derivation (API 29-35+ deterministic, zero JCA provider ambiguity). */
    fun ed25519PublicKeyFromSeedPureRfc8032(seed32: ByteArray): ByteArray {
        require(seed32.size == 32) { "Ed25519 seed must be 32 bytes" }
        val h = MessageDigest.getInstance("SHA-512").digest(seed32)
        val aBytes = h.copyOfRange(0, 32)
        aBytes[0] = (aBytes[0].toInt() and 0xF8).toByte()
        aBytes[31] = ((aBytes[31].toInt() and 0x7F) or 0x40).toByte()
        val aScalar = decodeLittleEndianUnsigned(aBytes, 0, 32)
        return encodeEd25519Point(edwardsScalarMul(ED_BASE_POINT, aScalar))
    }

    /** Pure-Kotlin RFC 8032 §5.1.6 64-byte deterministic Ed25519 signature over `messageUtf8`. */
    fun signEd25519PureRfc8032(seed32: ByteArray, messageUtf8: ByteArray): ByteArray {
        require(seed32.size == 32) { "Ed25519 seed must be 32 bytes" }
        val h = MessageDigest.getInstance("SHA-512").digest(seed32)
        val aBytes = h.copyOfRange(0, 32)
        aBytes[0] = (aBytes[0].toInt() and 0xF8).toByte()
        aBytes[31] = ((aBytes[31].toInt() and 0x7F) or 0x40).toByte()
        val aScalar = decodeLittleEndianUnsigned(aBytes, 0, 32)
        val prefix = h.copyOfRange(32, 64)
        val publicKey32 = encodeEd25519Point(edwardsScalarMul(ED_BASE_POINT, aScalar))

        val rHash = MessageDigest.getInstance("SHA-512").apply {
            update(prefix)
            update(messageUtf8)
        }.digest()
        val rScalar = decodeLittleEndianUnsigned(rHash, 0, 64).mod(ED_L)
        val rEncoded = encodeEd25519Point(edwardsScalarMul(ED_BASE_POINT, rScalar))

        val kHash = MessageDigest.getInstance("SHA-512").apply {
            update(rEncoded)
            update(publicKey32)
            update(messageUtf8)
        }.digest()
        val kScalar = decodeLittleEndianUnsigned(kHash, 0, 64).mod(ED_L)
        val sScalar = rScalar.add(kScalar.multiply(aScalar)).mod(ED_L)
        val sEncoded = encodeLittleEndianUnsigned32(sScalar)

        val sig64 = ByteArray(64)
        System.arraycopy(rEncoded, 0, sig64, 0, 32)
        System.arraycopy(sEncoded, 0, sig64, 32, 32)
        return sig64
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
        validationTime: java.util.Date = java.util.Date(),
        trustedRootSpkiSha256Hex: Set<String> = StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
    ): StrongBoxKeystoreManager.VerifiedAndroidKeyAttestation {
        require(attestationFormat == MeshWireValidator.ANDROID_KEY_ATTESTATION_FORMAT_V1) {
            "Unsupported attestation_format '$attestationFormat'"
        }
        if (biometricEnrollmentSignatureHex.isBlank()) {
            throw SecurityException(
                "Missing biometric_enrollment_signature_hex: hardware biometric enrollment requires a live ECDSA signature."
            )
        }
        return StrongBoxKeystoreManager.validateHexDerCertificateChain(
            x509ChainDerHex = x509ChainDerHex,
            expectedEnrolledP256UncompressedHex = biometricPublicKeyUncompressedHex,
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex,
            biometricEnrollmentSignatureHex = biometricEnrollmentSignatureHex,
            requireEnrollmentSignature = true,
            trustedRootSpkiSha256Hex = trustedRootSpkiSha256Hex,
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
    val hubId: String = "",
    val toctouMode: String = "none",
    val desktopPublicKeyHex: String = "",
    val cardTranscriptSha256: String = "",
    val desktopSignatureHex: String = "",
    val isPreviewFixture: Boolean = false,
    val previewSandbox: Boolean = false
) {
    val expiresAtUnixMs: Long
        get() = expiresAtMs

    fun isExpired(nowUnixMs: Long = System.currentTimeMillis()): Boolean =
        expiresAtUnixMs <= nowUnixMs

    val hasValidWireFields: Boolean
        get() = !isPreviewFixture &&
            MeshWireValidator.isValidMeshSlug(approvalId, 4, 64) &&
            toolName.isNotBlank() &&
            MeshWireValidator.isValidHex(payloadSha256, 32) &&
            MeshWireValidator.isValidMeshSlug(biometricChallengeNonce, 8, 128) &&
            toctouMode.trim().lowercase(Locale.US) in MeshWireValidator.CANONICAL_TOCTOU_MODES

    fun toCanonicalSignedCardJsonOrNull(): String? {
        if (isPreviewFixture || desktopSignatureHex.isBlank()) return null
        return JSONObject()
            .put("approval_id", approvalId)
            .put("hub_id", hubId)
            .put("tool_name", toolName)
            .put("risk_label", riskLabel)
            .put("summary", summary)
            .put("diff_or_preview", diffOrPreview)
            .put("payload_sha256", payloadSha256)
            .put("biometric_challenge_nonce", biometricChallengeNonce)
            .put("created_at_ms", createdAtMs)
            .put("expires_at_ms", expiresAtMs)
            .put("status", "pending")
            .put("toctou_mode", toctouMode)
            .put("preview_sandbox", previewSandbox)
            .put("card_transcript_sha256", cardTranscriptSha256)
            .put("desktop_public_key_hex", desktopPublicKeyHex)
            .put("desktop_signature_hex", desktopSignatureHex)
            .toString()
    }
}

/** Decoded `{ approvals: [...], count: Int, cloud_bytes_sent: 0 }` envelope from `GET /api/mesh/approvals`. */
data class MeshPollApprovalsEnvelope(
    val approvals: List<MeshRemoteApprovalCard>,
    val count: Int,
    val cloudBytesSent: Long = 0L,
    val hubId: String = "",
    val desktopPublicKeyHex: String = "",
    val approvalsTranscriptSha256: String = "",
    val desktopSignatureHex: String = ""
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

/** Verified desktop response from `GET /api/mesh/health` (`0 B` WAN egress). */
data class MeshHealthEnvelope(
    val ok: Boolean,
    val hubId: String,
    val tlsPinned: Boolean,
    val tlsCertSha256Hex: String?,
    val desktopPublicKeyHex: String,
    val timestampMs: Long,
    val desktopSignatureHex: String,
    val cloudBytesSent: Long = 0L
) {
    fun verifyDesktopSignature(
        expectedDesktopPublicKeyHex: String? = null,
        expectedHubId: String? = null,
        expectedTlsCertSha256Hex: String? = null,
        nowUnixMs: Long? = null,
        maxClockSkewMs: Long = 300_000L
    ): MeshHealthEnvelope {
        if (!ok) throw IllegalStateException("Desktop /api/mesh/health reported ok=false")
        if (cloudBytesSent != 0L) throw IllegalStateException("Non-zero cloud_bytes_sent ($cloudBytesSent) in /api/mesh/health")
        if (!tlsPinned) throw IllegalStateException("Desktop /api/mesh/health reported tls_pinned=false")
        if (hubId.isBlank() || timestampMs <= 0L) {
            throw IllegalStateException("Desktop /api/mesh/health missing hub_id or timestamp_ms")
        }
        if (nowUnixMs != null) {
            val skew = kotlin.math.abs(nowUnixMs - timestampMs)
            if (skew > maxClockSkewMs) {
                throw IllegalStateException(
                    "Desktop /api/mesh/health timestamp_ms skew ($skew ms) exceeded $maxClockSkewMs ms freshness window"
                )
            }
        }
        if (!expectedHubId.isNullOrBlank() && hubId != expectedHubId.trim()) {
            throw IllegalStateException("Desktop /api/mesh/health hub_id '$hubId' != pinned '$expectedHubId'")
        }
        if (!expectedTlsCertSha256Hex.isNullOrBlank()) {
            val expectedPin = PinnedTlsSocketFactory.normalizeSha256PinHexOrThrow(expectedTlsCertSha256Hex)
            val actualPin = tlsCertSha256Hex?.trim()?.takeIf { it.isNotEmpty() }
                ?.let { PinnedTlsSocketFactory.normalizeSha256PinHexOrThrow(it) }
                ?: throw IllegalStateException("Desktop /api/mesh/health omitted tls_cert_sha256_hex")
            if (!actualPin.equals(expectedPin, ignoreCase = true)) {
                throw IllegalStateException("Desktop /api/mesh/health tls_cert_sha256_hex diverged from pinned TLS certificate")
            }
        }
        val normPk = desktopPublicKeyHex.trim().lowercase(Locale.US)
        if (!expectedDesktopPublicKeyHex.isNullOrBlank() && !normPk.equals(expectedDesktopPublicKeyHex.trim(), ignoreCase = true)) {
            throw IllegalStateException("Desktop /api/mesh/health desktop_public_key_hex diverged from QR-pinned key")
        }
        if (!MeshWireValidator.isValidHex(normPk, 32) || !MeshWireValidator.isValidHex(desktopSignatureHex, 64)) {
            throw IllegalStateException("Malformed Ed25519 key or signature in /api/mesh/health")
        }
        val transcript = MeshWireValidator.buildMeshHealthTranscript(
            hubId = hubId,
            tlsPinned = tlsPinned,
            tlsCertSha256Hex = tlsCertSha256Hex,
            timestampMs = timestampMs
        )
        val pkBytes = MeshWireValidator.decodeHexOrNull(normPk, 32)
            ?: throw IllegalStateException("Malformed desktop_public_key_hex in /api/mesh/health")
        val sigBytes = MeshWireValidator.decodeHexOrNull(desktopSignatureHex, 64)
            ?: throw IllegalStateException("Malformed desktop_signature_hex in /api/mesh/health")
        val valid = MeshWireValidator.verifyEd25519Signature(
            publicKey32 = pkBytes,
            messageUtf8 = transcript.toByteArray(StandardCharsets.UTF_8),
            signature64 = sigBytes
        )
        if (!valid) {
            throw IllegalStateException("Desktop Ed25519 signature over /api/mesh/health transcript failed verification")
        }
        return this
    }
}

/** Signed request payload for `POST /api/mesh/offload` (`1:1` with `MeshOffloadRequest` in `device_mesh.rs`). */
data class MeshSignedOffloadRequest(
    val deviceId: String,
    val requestId: String,
    val timestampMs: Long,
    val promptSha256: String,
    val signatureHex: String,
    val requestBodyJson: String
)

/** Verified response from `POST /api/mesh/offload` (`0 B` WAN egress). */
data class MeshOffloadResponseEnvelope(
    val status: String,
    val requestId: String,
    val model: String,
    val content: String,
    val contentSha256: String,
    val promptTokens: Int,
    val completionTokens: Int,
    val privacyTier: String,
    val cloudBytesSent: Long = 0L,
    val desktopSignatureHex: String
) {
    fun verifyDesktopSignature(
        expectedDeviceId: String,
        expectedRequestId: String,
        expectedDesktopPublicKeyHex: String
    ): MeshOffloadResponseEnvelope {
        if (status != "ok") throw IllegalStateException("Offload status '$status' != 'ok'")
        if (requestId != expectedRequestId) throw IllegalStateException("Offload request_id '$requestId' != '$expectedRequestId'")
        if (cloudBytesSent != 0L) throw IllegalStateException("Non-zero cloud_bytes_sent ($cloudBytesSent) in /api/mesh/offload")
        val tierLower = privacyTier.trim().lowercase(Locale.US)
        if (tierLower !in MeshWireValidator.ALLOWED_OFFLOAD_PRIVACY_TIERS) {
            throw IllegalStateException("Refusing non-sovereign offload privacy_tier '$privacyTier'")
        }
        val computedSha = MeshWireValidator.sha256Hex(content.toByteArray(StandardCharsets.UTF_8))
        if (!computedSha.equals(contentSha256.trim(), ignoreCase = true)) {
            throw IllegalStateException("Offload response content_sha256 mismatch")
        }
        if (!MeshWireValidator.isValidHex(expectedDesktopPublicKeyHex, 32) || !MeshWireValidator.isValidHex(desktopSignatureHex, 64)) {
            throw IllegalStateException("Malformed Ed25519 key or signature in /api/mesh/offload response")
        }
        val transcript = MeshWireValidator.buildOffloadResponseTranscript(
            deviceId = expectedDeviceId,
            requestId = expectedRequestId,
            contentSha256 = computedSha
        )
        val pkBytes = MeshWireValidator.decodeHexOrNull(expectedDesktopPublicKeyHex, 32)
            ?: throw IllegalStateException("Malformed desktop_public_key_hex")
        val sigBytes = MeshWireValidator.decodeHexOrNull(desktopSignatureHex, 64)
            ?: throw IllegalStateException("Malformed desktop_signature_hex")
        val valid = MeshWireValidator.verifyEd25519Signature(
            publicKey32 = pkBytes,
            messageUtf8 = transcript.toByteArray(StandardCharsets.UTF_8),
            signature64 = sigBytes
        )
        if (!valid) {
            throw IllegalStateException("Desktop Ed25519 signature over /api/mesh/offload response failed verification")
        }
        return this
    }
}

/** Typed reason explaining why desktop offload fell back cleanly to local FunctionGemma-270M. */
enum class MeshOffloadFallbackReason(val wireValue: String) {
    AIR_GAP_HARD_LOCKED("air_gap_hard_locked"),
    UNPAIRED_SESSION("unpaired_session"),
    TIMEOUT("timeout"),
    DESKTOP_UNREACHABLE_OR_ASLEEP("desktop_unreachable_or_asleep"),
    CLOUD_UPSTREAM_BLOCKED("cloud_upstream_blocked"),
    HTTP_REJECTED("http_rejected"),
    INVALID_SIGNATURE_OR_PAYLOAD("invalid_signature_or_payload")
}

/** Structured Big-Brain <-> Small-Brain offload result (`0 B` WAN egress). */
data class MeshOffloadOutcome(
    val servedByDesktop: Boolean,
    val desktopResponse: MeshOffloadResponseEnvelope? = null,
    val fallbackToLocalFg270m: Boolean,
    val fallbackReason: MeshOffloadFallbackReason? = null,
    val fallbackDetail: String? = null,
    val localFg270mOutput: String? = null,
    val cloudBytesSent: Long = 0L
)

/** Signed request payload for `POST /api/mesh/vault/sync` (`1:1` with `MeshVaultSyncRequest` in `device_mesh.rs`). */
data class MeshSignedVaultSyncRequest(
    val deviceId: String,
    val appId: String,
    val artifactKind: String,
    val version: Long,
    val blobHex: String,
    val blobSha256: String,
    val timestampMs: Long,
    val signatureHex: String,
    val requestBodyJson: String
)

/** Verified acknowledgment from `POST /api/mesh/vault/sync` (`0 B` WAN egress). */
data class MeshVaultSyncAckEnvelope(
    val status: String,
    val deviceId: String,
    val appId: String,
    val artifactKind: String,
    val version: Long,
    val stateVersion: Long,
    val storedBytes: Int,
    val blobSha256: String,
    val cloudBytesSent: Long = 0L,
    val desktopSignatureHex: String
) {
    fun verifyDesktopSignature(
        expectedDeviceId: String,
        expectedAppId: String,
        expectedArtifactKind: String,
        expectedVersion: Long,
        expectedBlobSha256: String,
        expectedStoredBytes: Int,
        expectedDesktopPublicKeyHex: String
    ): MeshVaultSyncAckEnvelope {
        if (status != "synced") throw IllegalStateException("Vault sync status '$status' != 'synced'")
        if (cloudBytesSent != 0L) throw IllegalStateException("Non-zero cloud_bytes_sent ($cloudBytesSent) in /api/mesh/vault/sync")
        if (deviceId != expectedDeviceId || appId != expectedAppId || artifactKind != expectedArtifactKind ||
            version != expectedVersion || storedBytes != expectedStoredBytes
        ) {
            throw IllegalStateException("Vault sync ack metadata diverged from uploaded SWMV delta")
        }
        if (!blobSha256.equals(expectedBlobSha256.trim(), ignoreCase = true)) {
            throw IllegalStateException("Vault sync ack blob_sha256 mismatch")
        }
        if (!MeshWireValidator.isValidHex(expectedDesktopPublicKeyHex, 32) || !MeshWireValidator.isValidHex(desktopSignatureHex, 64)) {
            throw IllegalStateException("Malformed Ed25519 key or signature in /api/mesh/vault/sync ack")
        }
        val transcript = MeshWireValidator.buildVaultSyncAckTranscript(
            deviceId = expectedDeviceId,
            appId = expectedAppId,
            artifactKind = expectedArtifactKind,
            version = expectedVersion,
            blobSha256 = expectedBlobSha256.trim().lowercase(Locale.US)
        )
        val pkBytes = MeshWireValidator.decodeHexOrNull(expectedDesktopPublicKeyHex, 32)
            ?: throw IllegalStateException("Malformed desktop_public_key_hex")
        val sigBytes = MeshWireValidator.decodeHexOrNull(desktopSignatureHex, 64)
            ?: throw IllegalStateException("Malformed desktop_signature_hex")
        val valid = MeshWireValidator.verifyEd25519Signature(
            publicKey32 = pkBytes,
            messageUtf8 = transcript.toByteArray(StandardCharsets.UTF_8),
            signature64 = sigBytes
        )
        if (!valid) {
            throw IllegalStateException("Desktop Ed25519 signature over /api/mesh/vault/sync ack failed verification")
        }
        return this
    }
}

/**
 * Verified desktop response envelope from `POST /api/mesh/approvals/{id}/decide` (`P0 #2`, `P1 #4`, `M3`).
 *
 * Refuses to commit/remove any pending approval card unless `toctouVerified == true`,
 * `toctouMode` is canonical (`"workspace_files"` or `"closure"`), time windows are valid,
 * and `biometricVerified && hardwareAttestationVerified` hold across ALL decisions (`"once"` and `"deny"`).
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
    val toctouMode: String = "workspace_files",
    val workspaceToctouVerified: Boolean = toctouVerified,
    val closureToctouVerified: Boolean = false,
    val desktopSignatureHex: String = "",
    val desktopToctouSignatureHex: String = "",
    val previewSandbox: Boolean = false
) {
    fun verifyForCommit(
        expectedApprovalId: String,
        expectedPayloadSha256: String,
        requestedDecision: String,
        approvalExpiresAtUnixMs: Long? = null,
        approvalCreatedAtUnixMs: Long? = null,
        nowUnixMs: Long = System.currentTimeMillis(),
        maxDecidedAtSkewMs: Long = DEFAULT_MAX_DECIDED_AT_SKEW_MS,
        expectedToctouMode: String? = null
    ): MeshDecideAckEnvelope {
        val canonicalRequested = when (requestedDecision.trim().lowercase(Locale.US)) {
            "once", "approve_once" -> "once"
            "deny", "reject" -> "deny"
            else -> throw IllegalArgumentException("Unsupported remote approval decision '$requestedDecision'")
        }
        if (approvalExpiresAtUnixMs != null && approvalExpiresAtUnixMs <= nowUnixMs) {
            throw IllegalStateException(
                "Approval card '$expectedApprovalId' expired ($approvalExpiresAtUnixMs <= $nowUnixMs); keeping approval pending"
            )
        }
        if (status != "decided") {
            throw IllegalStateException("Desktop decision not committed: expected 'decided', got '$status'")
        }
        if (approvalId != expectedApprovalId) {
            throw IllegalStateException("Desktop decision ack approval_id '$approvalId' != '$expectedApprovalId'")
        }
        val cleanDecision = decision.trim().lowercase(Locale.US)
        val cleanPermissionAnswer = permissionAnswer.trim().lowercase(Locale.US)
        if (cleanDecision != canonicalRequested || cleanPermissionAnswer != canonicalRequested) {
            throw IllegalStateException(
                "Desktop decision ack '$cleanDecision/$cleanPermissionAnswer' != requested '$canonicalRequested'"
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
        if (previewSandbox) {
            throw SecurityException(
                "approval_preview_sandbox_rejected: Desktop decide ack isolated in preview_sandbox mode cannot authorize live execution"
            )
        }
        if (!biometricVerified || !hardwareAttestationVerified || !biometricKeySignatureValid) {
            throw SecurityException(
                "Desktop hub did not confirm biometric_verified == true && hardware_attestation_verified == true for '$canonicalRequested' decision; keeping approval pending"
            )
        }
        val cleanMode = MeshWireValidator.validateCanonicalToctouModeOrThrow(toctouMode)
        if (cleanMode == "none") {
            throw SecurityException(
                "Desktop decide ack reported unverified toctou_mode 'none'; keeping approval pending"
            )
        }
        if (!expectedToctouMode.isNullOrBlank()) {
            val cleanExpectedMode = MeshWireValidator.validateCanonicalToctouModeOrThrow(expectedToctouMode)
            if (cleanExpectedMode != "none" && cleanMode != cleanExpectedMode) {
                throw SecurityException(
                    "Desktop decide ack toctou_mode '$cleanMode' mismatches verified approval card toctou_mode '$cleanExpectedMode'"
                )
            }
        }
        if (!toctouVerified) {
            throw IllegalStateException(
                "Desktop hub reported toctou_verified == false; keeping approval pending"
            )
        }
        when (cleanMode) {
            "workspace_files" -> {
                if (!workspaceToctouVerified) {
                    throw SecurityException(
                        "Desktop decide ack toctou_mode 'workspace_files' requires workspace_toctou_verified == true"
                    )
                }
            }
            "closure" -> {
                if (workspaceToctouVerified) {
                    throw SecurityException(
                        "Dishonest desktop decide ack: toctou_mode 'closure' must not claim workspace_toctou_verified == true"
                    )
                }
                if (!closureToctouVerified) {
                    throw SecurityException(
                        "Desktop decide ack toctou_mode 'closure' requires closure_toctou_verified == true"
                    )
                }
            }
        }
        if (expiresAtUnixMs != null && expiresAtUnixMs <= nowUnixMs) {
            throw IllegalStateException(
                "Desktop decide ack expired ($expiresAtUnixMs <= $nowUnixMs); keeping approval pending"
            )
        }
        if (decidedAtUnixMs != null) {
            if (decidedAtUnixMs <= 0L) {
                throw IllegalStateException("Desktop decide ack contained invalid decided_at_unix_ms ($decidedAtUnixMs)")
            }
            val skew = kotlin.math.abs(decidedAtUnixMs - nowUnixMs)
            if (skew > maxDecidedAtSkewMs) {
                throw IllegalStateException(
                    "Desktop decide ack decided_at_unix_ms ($decidedAtUnixMs) exceeded max clock skew ($skew ms > $maxDecidedAtSkewMs ms)"
                )
            }
            if (approvalCreatedAtUnixMs != null &&
                approvalCreatedAtUnixMs > 0L &&
                decidedAtUnixMs < approvalCreatedAtUnixMs - maxDecidedAtSkewMs
            ) {
                throw IllegalStateException(
                    "Desktop decide ack decided_at_unix_ms ($decidedAtUnixMs) predates approval creation ($approvalCreatedAtUnixMs)"
                )
            }
        }
        return this
    }

    companion object {
        const val DEFAULT_MAX_DECIDED_AT_SKEW_MS: Long = 300_000L
    }
}

typealias MeshDecisionServerAck = MeshDecideAckEnvelope

/** Measured socket outcome recorded via `sw_mobile_record_network_outcome` (`P0 #1` & `P1 #4`). */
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
    val measuredBodyTxBytes: Long = (txBytes - estimatedHeaderTxBytes).coerceAtLeast(0L),
    val txAccountingBasis: String = if (estimatedHeaderTxBytes > 0L) {
        TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
    } else {
        TX_ACCOUNTING_BASIS_UNMEASURED
    },
    val decideResponseJson: String? = null,
    val expectedApprovalId: String? = null,
    val expectedDecision: String? = null,
    val expectedPayloadSha256: String? = null,
    val approvalCardsJson: String? = null,
    val osSocketMeasuredZero: Boolean? = null,
    val osSocketMeasured: Boolean? = null
) {
    val effectiveTxBytes: Long
        get() = if (txBytes == 0L && (estimatedHeaderTxBytes > 0L || measuredBodyTxBytes > 0L)) {
            estimatedHeaderTxBytes + measuredBodyTxBytes
        } else {
            txBytes
        }

    fun validateForRecordOrThrow() {
        val cleanBasis = txAccountingBasis.trim()
        if (cleanBasis !in CANONICAL_TX_ACCOUNTING_BASES) {
            throw PrivacyLedgerOutcomeException(
                errorCode = "invalid_tx_accounting_basis",
                message = "Invalid tx_accounting_basis '$txAccountingBasis' (expected one of $CANONICAL_TX_ACCOUNTING_BASES)"
            )
        }
        if (txBytes < 0L || rxBytes < 0L || estimatedHeaderTxBytes < 0L || measuredBodyTxBytes < 0L) {
            throw PrivacyLedgerOutcomeException(
                errorCode = "negative_socket_bytes",
                message = "Negative byte counter in NetworkSocketOutcome (tx=$txBytes, rx=$rxBytes, estHeader=$estimatedHeaderTxBytes, measBody=$measuredBodyTxBytes)"
            )
        }
        if ((cleanBasis == TX_ACCOUNTING_BASIS_MEASURED || osSocketMeasured == true) && estimatedHeaderTxBytes > 0L) {
            throw PrivacyLedgerOutcomeException(
                errorCode = "contradictory_measured_basis",
                message = "Contradictory network outcome: tx_accounting_basis='measured' / os_socket_measured=true cannot carry estimated_header_tx_bytes=$estimatedHeaderTxBytes"
            )
        }
        val splitSum = estimatedHeaderTxBytes + measuredBodyTxBytes
        if (txBytes > 0L && (estimatedHeaderTxBytes > 0L || measuredBodyTxBytes > 0L) && txBytes != splitSum) {
            throw PrivacyLedgerOutcomeException(
                errorCode = "inconsistent_split_tx_bytes",
                message = "Inconsistent tx_bytes ($txBytes) vs estimated_header_tx_bytes + measured_body_tx_bytes ($splitSum)"
            )
        }
        if (!decideResponseJson.isNullOrBlank()) {
            try {
                JSONObject(decideResponseJson)
            } catch (err: Exception) {
                throw PrivacyLedgerOutcomeException(
                    errorCode = "invalid_decide_response_json",
                    message = "Malformed decide_response_json in NetworkSocketOutcome: ${err.message}",
                    cause = err
                )
            }
        }
    }

    fun toJsonString(): String = JSONObject().apply {
        val resolvedTx = effectiveTxBytes
        put("purpose", purpose)
        put("endpoint", url)
        put("url", url)
        put("method", method)
        put("tx_bytes", resolvedTx)
        put("rx_bytes", rxBytes)
        put("lan_bytes_sent", resolvedTx)
        put("lan_bytes_received", rxBytes)
        put("estimated_header_tx_bytes", estimatedHeaderTxBytes)
        put("measured_body_tx_bytes", measuredBodyTxBytes)
        put("tx_accounting_basis", txAccountingBasis)
        put("blocked", blocked)
        put("egress_blocked", blocked)
        put("hard_locked", hardLocked)
        if (osSocketMeasured != null) {
            put("os_socket_measured", osSocketMeasured)
        } else if (osSocketMeasuredZero == true && resolvedTx == 0L && rxBytes == 0L) {
            put("os_socket_measured", true)
        }
        if (osSocketMeasuredZero != null) {
            put("os_socket_measured_zero", osSocketMeasuredZero)
        }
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
            put("decide_response_json", decideResponseJson)
        }
        if (!expectedApprovalId.isNullOrBlank()) put("expected_approval_id", expectedApprovalId)
        if (!expectedDecision.isNullOrBlank()) put("expected_decision", expectedDecision)
        if (!expectedPayloadSha256.isNullOrBlank()) put("expected_payload_sha256", expectedPayloadSha256)
        if (!approvalCardsJson.isNullOrBlank()) {
            val parsedArr = runCatching { JSONArray(approvalCardsJson) }.getOrNull()
            put("approval_cards_json", parsedArr ?: approvalCardsJson)
        }
    }.toString()

    companion object {
        const val TX_ACCOUNTING_BASIS_UNMEASURED: String = "unmeasured"
        const val TX_ACCOUNTING_BASIS_MEASURED: String = "measured"
        const val TX_ACCOUNTING_BASIS_ESTIMATED: String = "estimated"
        const val TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY: String =
            "estimated_headers_measured_body"
        const val TX_ACCOUNTING_BASIS_ZERO_BLOCKED: String = TX_ACCOUNTING_BASIS_UNMEASURED

        val CANONICAL_TX_ACCOUNTING_BASES: Set<String> = setOf(
            TX_ACCOUNTING_BASIS_UNMEASURED,
            TX_ACCOUNTING_BASIS_MEASURED,
            TX_ACCOUNTING_BASIS_ESTIMATED,
            TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
        )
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
            val root = throwIfNativePanicOrMutexPoisoned(trimmed)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
            includeTime = obj.firstNullableBool("include_time", "includeTime"),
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        ) ?: "unmeasured"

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
        val obj = throwIfNativePanicOrMutexPoisoned(json)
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

        val decision = obj.firstNonBlankString("decision")
        val requiresUserApproval = obj.optBoolean(
            "requires_user_approval",
            obj.optBoolean("requiresUserApproval", false)
        ) || decision.equals("requires_user_approval", ignoreCase = true)
        val opGeneration = obj.firstNullableLong("op_generation", "opGeneration")
        val errorCode = obj.firstNonBlankString("error_code", "errorCode", "rejection_code", "rejectionCode")
        val approvalObj = obj.optJSONObject("approval_descriptor") ?: obj.optJSONObject("approvalDescriptor")
        val approvalId = obj.firstNonBlankString("approval_id", "approvalId")
        val approvalBindingSha = obj.firstNonBlankString("approval_binding_sha256", "approvalBindingSha256")
            ?: approvalObj?.firstNonBlankString("approval_binding_sha256", "approvalBindingSha256")
        val boundedApproval = if (requiresUserApproval && !approvalId.isNullOrBlank() && !approvalBindingSha.isNullOrBlank()) {
            val canonicalAction = approvalObj?.firstNonBlankString("canonical_action", "canonicalAction")
                ?: obj.firstNonBlankString("canonical_action", "canonicalAction")
                ?: effectiveTool
            val targetScope = approvalObj?.firstNonBlankString("target_scope", "targetScope")
                ?: obj.firstNonBlankString("target_scope", "targetScope")
                ?: "local_runtime:$canonicalAction"
            val riskClass = approvalObj?.firstNonBlankString("risk_class", "riskClass") ?: "high"
            val title = approvalObj?.firstNonBlankString("title")
                ?: "Confirm $canonicalAction"
            val approvalText = approvalObj?.firstNonBlankString("approval_text", "approvalText")
                ?: "Review and confirm $canonicalAction on $targetScope before anything changes."
            val desc = BoundedVoiceApprovalDescriptor(
                canonicalAction = canonicalAction,
                targetScope = targetScope,
                riskClass = riskClass,
                approvalBindingSha256 = approvalBindingSha,
                title = title,
                approvalText = approvalText,
                modelAuthoredProseExcluded = approvalObj?.optBoolean(
                    "model_authored_prose_excluded",
                    approvalObj.optBoolean("modelAuthoredProseExcluded", true)
                ) ?: true
            )
            BoundedVoiceApprovalPrompt(
                approvalId = approvalId,
                approvalBindingSha256 = approvalBindingSha,
                canonicalAction = canonicalAction,
                targetScope = targetScope,
                opGeneration = opGeneration ?: 1L,
                descriptor = desc,
                appId = obj.firstNonBlankString("app_id", "appId"),
                targetVersion = obj.firstNullableLong("target_version", "targetVersion")
            )
        } else {
            null
        }
        val okVal = obj.optBoolean("ok", false)
        val executedVal = obj.firstNullableBool("executed") ?: (okVal && !requiresUserApproval)

        return VoiceCommandResult(
            ok = okVal,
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
            chainResult = chainResult,
            executed = executedVal,
            decision = decision,
            requiresUserApproval = requiresUserApproval,
            boundedApproval = boundedApproval,
            opGeneration = opGeneration,
            errorCode = errorCode
        )
    }

    fun parseEnergyThermalSnapshot(obj: JSONObject): EnergyThermalSnapshot {
        val batteryPct = obj.firstNullableInt("battery_percent", "batteryPercent")?.takeIf { it >= 0 }
        return EnergyThermalSnapshot(
            batteryPercent = batteryPct,
            isCharging = obj.firstNullableBool("is_charging", "isCharging"),
            batteryTempC = obj.firstNullableDouble("battery_temp_c", "battery_temperature_c", "batteryTempC"),
            thermalStatus = obj.firstNonBlankString("thermal_status", "thermalStatus") ?: "unknown",
            thermalMeasured = obj.firstNullableBool("thermal_measured", "thermalMeasured"),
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val obj = throwIfNativePanicOrMutexPoisoned(json)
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

    /**
     * M6: Branches distinctly on `"ffi_panic_caught"` (throwing [NativeFfiPanicException]) vs
     * `"mutex_poisoned"` (throwing [NativeMutexPoisonedException]).
     */
    fun throwIfNativePanicOrMutexPoisoned(rawJson: String): JSONObject {
        val root = JSONObject(rawJson)
        throwIfNativePanicOrMutexPoisoned(root)
        return root
    }

    fun throwIfNativePanicOrMutexPoisoned(root: JSONObject) {
        val errorCode = root.firstNonBlankString("error_code", "errorCode")
            ?.trim()
            ?.lowercase(Locale.US)
        val rawErrorField = root.firstNonBlankString("error")
        val rawDetailField = root.firstNonBlankString("detail", "panic_detail", "message")
        val panicFlag = root.optBoolean("panic_caught", false)
        val mutexFlag = root.optBoolean("mutex_poisoned", false)
        val normalizedError = rawErrorField?.trim()?.lowercase(Locale.US)

        val isPanic = panicFlag ||
            errorCode == NativeFfiPanicException.ERROR_CODE_FFI_PANIC_CAUGHT ||
            normalizedError == NativeFfiPanicException.ERROR_CODE_FFI_PANIC_CAUGHT ||
            (errorCode == null && rawErrorField?.startsWith("ffi_panic_caught:") == true)
        val isMutexPoisoned = mutexFlag ||
            errorCode == NativeMutexPoisonedException.ERROR_CODE_MUTEX_POISONED ||
            normalizedError == NativeMutexPoisonedException.ERROR_CODE_MUTEX_POISONED ||
            (errorCode == null && (
                rawErrorField?.startsWith("mutex_poisoned:") == true ||
                    rawDetailField?.startsWith("mutex_poisoned:") == true
                ))

        val effectiveDetail = when {
            !rawDetailField.isNullOrBlank() && !rawErrorField.isNullOrBlank() &&
                normalizedError != NativeFfiPanicException.ERROR_CODE_FFI_PANIC_CAUGHT &&
                normalizedError != NativeMutexPoisonedException.ERROR_CODE_MUTEX_POISONED &&
                rawDetailField != rawErrorField ->
                "$rawErrorField: $rawDetailField"
            !rawDetailField.isNullOrBlank() -> rawDetailField
            !rawErrorField.isNullOrBlank() -> rawErrorField
            else -> null
        }

        when {
            isPanic -> {
                throw NativeFfiPanicException(
                    message = effectiveDetail ?: "Native Rust FFI panic caught at C ABI boundary",
                    detail = effectiveDetail
                )
            }
            isMutexPoisoned -> {
                throw NativeMutexPoisonedException(
                    message = effectiveDetail ?: "Native Rust runtime state mutex is poisoned",
                    detail = effectiveDetail
                )
            }
        }
    }

    fun parsePrivacyLedger(json: String): PrivacyLedger {
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val strictSnapshot = root.optJSONObject("strict_snapshot")
        val ledgerDegraded = obj.firstNullableBool("ledger_degraded", "ledgerDegraded")
            ?: root.firstNullableBool("ledger_degraded", "ledgerDegraded")
            ?: strictSnapshot?.firstNullableBool("ledger_degraded", "ledgerDegraded")
            ?: (root.has("ok") && !root.optBoolean("ok", true))
        val rawPosture = obj.firstNonBlankString("os_socket_posture", "osSocketPosture")
            ?: strictSnapshot?.firstNonBlankString("os_socket_posture", "osSocketPosture")
            ?: root.firstNonBlankString("os_socket_posture", "osSocketPosture")
        val osSocketPosture = rawPosture?.trim()?.lowercase(Locale.US)
            ?.takeIf { it.isNotEmpty() }
            ?: PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
        val rawBasis = root.firstNonBlankString("tx_accounting_basis", "txAccountingBasis")
            ?: obj.firstNonBlankString("tx_accounting_basis", "txAccountingBasis")
            ?: strictSnapshot?.firstNonBlankString("tx_accounting_basis", "txAccountingBasis")
        val txAccountingBasis = rawBasis?.trim()?.lowercase(Locale.US)
            ?.takeIf { it in NetworkSocketOutcome.CANONICAL_TX_ACCOUNTING_BASES }
            ?: NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED

        val allSecurityFieldsValid = strictMode != null && strictCloudBytes != null && strictLanBytes != null &&
            !(root.has("ok") && !root.optBoolean("ok", true))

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
                lanBytesMeasured = false,
                egressBlocks = egressBlocks,
                consentBlocks = consentBlocks,
                securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED,
                txAccountingBasis = txAccountingBasis,
                osSocketPosture = osSocketPosture,
                ledgerDegraded = true
            )
        }

        val resolvedMode = strictMode!!
        val airGapLocked = root.firstNullableBool("airgapped")
            ?: obj.firstNullableBool("air_gap_locked", "airGapLocked")
            ?: (resolvedMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
        val cloudBytesMeasured = !ledgerDegraded &&
            osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO &&
            txAccountingBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED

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
            cloudBytesMeasured = cloudBytesMeasured,
            lanBytesMeasured = !ledgerDegraded,
            egressBlocks = egressBlocks,
            consentBlocks = consentBlocks,
            securityStatus = if (ledgerDegraded) {
                LedgerSecurityStatus.UNKNOWN_BLOCKED
            } else {
                LedgerSecurityStatus.MEASURED
            },
            txAccountingBasis = txAccountingBasis,
            osSocketPosture = osSocketPosture,
            ledgerDegraded = ledgerDegraded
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val obj = throwIfNativePanicOrMutexPoisoned(json)
        val ok = obj.optBoolean("ok", true)
        val errMsg = obj.firstNonBlankString("error", "detail")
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
        val gpuBackend = obj.firstNonBlankString("gpu_backend", "gpuBackend")
            ?: hardware?.firstNonBlankString("gpu_backend", "gpuBackend")
            ?: plan?.firstNonBlankString("backend")
            ?: "unmeasured"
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
            ramMeasurementSource = hardware?.firstNonBlankString("ram_measurement_source", "ramMeasurementSource") ?: "unknown",
            ok = ok,
            error = errMsg
        )
    }

    fun parseCapabilityPromptBudget(json: String): CapabilityPromptBudget {
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
            computeBackend = src.firstNonBlankString("compute_backend", "computeBackend") ?: "unmeasured",
            routerSystemPrompt = src.optString("router_system_prompt", ""),
            builderSystemPrompt = src.optString("builder_system_prompt", ""),
            clinicalSystemPrompt = src.firstNonBlankString("clinical_system_prompt", "clinicalSystemPrompt"),
            promptTokenEstimateRouter = src.firstInt("prompt_token_estimate_router", defaultValue = 0),
            promptTokenEstimateBuilder = src.firstInt("prompt_token_estimate_builder", defaultValue = 0),
            cloudEgressBytes = src.firstLong("cloud_egress_bytes", "cloudEgressBytes", defaultValue = 0L)
        )
    }

    fun parseSetKvPrecisionResponse(json: String): SetKvPrecisionResponse {
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
            timestampMs = root.firstLong("timestamp_ms", "timestampMs", defaultValue = 0L),
            tlsCertFingerprintSha256Hex = root.firstNonBlankString(
                "tls_fp",
                "tls_fingerprint",
                "tls_cert_fingerprint_sha256_hex",
                "tlsCertFingerprintSha256Hex"
            )?.lowercase(Locale.US)
        )
    }

    fun parseMeshPairHandshakeBundle(json: String): MeshPairHandshakeBundle {
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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
        val root = throwIfNativePanicOrMutexPoisoned(json)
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

    fun parseMeshHealthEnvelope(json: String): MeshHealthEnvelope {
        val obj = JSONObject(json)
        return MeshHealthEnvelope(
            ok = obj.optBoolean("ok", false),
            hubId = obj.optString("hub_id", "").trim(),
            tlsPinned = obj.optBoolean("tls_pinned", false),
            tlsCertSha256Hex = obj.optString("tls_cert_sha256_hex", "").trim()
                .takeIf { it.isNotEmpty() && !obj.isNull("tls_cert_sha256_hex") },
            desktopPublicKeyHex = obj.optString("desktop_public_key_hex", "").trim().lowercase(Locale.US),
            timestampMs = obj.optLong("timestamp_ms", 0L),
            desktopSignatureHex = obj.optString("desktop_signature_hex", "").trim().lowercase(Locale.US),
            cloudBytesSent = obj.optLong("cloud_bytes_sent", -1L)
        )
    }

    fun parseMeshOffloadResponseEnvelope(json: String): MeshOffloadResponseEnvelope {
        val obj = JSONObject(json)
        return MeshOffloadResponseEnvelope(
            status = obj.optString("status", "").trim(),
            requestId = obj.optString("request_id", "").trim(),
            model = obj.optString("model", "").trim(),
            content = obj.optString("content", ""),
            contentSha256 = obj.optString("content_sha256", "").trim().lowercase(Locale.US),
            promptTokens = obj.optInt("prompt_tokens", 0),
            completionTokens = obj.optInt("completion_tokens", 0),
            privacyTier = obj.optString("privacy_tier", "").trim().lowercase(Locale.US),
            cloudBytesSent = obj.optLong("cloud_bytes_sent", -1L),
            desktopSignatureHex = obj.optString("desktop_signature_hex", "").trim().lowercase(Locale.US)
        )
    }

    fun parseMeshVaultSyncAckEnvelope(json: String): MeshVaultSyncAckEnvelope {
        val obj = JSONObject(json)
        return MeshVaultSyncAckEnvelope(
            status = obj.optString("status", "").trim(),
            deviceId = obj.optString("device_id", "").trim(),
            appId = obj.optString("app_id", "").trim(),
            artifactKind = obj.optString("artifact_kind", "").trim(),
            version = obj.optLong("version", -1L),
            stateVersion = obj.optLong("state_version", 0L),
            storedBytes = obj.optInt("stored_bytes", -1),
            blobSha256 = obj.optString("blob_sha256", "").trim().lowercase(Locale.US),
            cloudBytesSent = obj.optLong("cloud_bytes_sent", -1L),
            desktopSignatureHex = obj.optString("desktop_signature_hex", "").trim().lowercase(Locale.US)
        )
    }

    fun parseMeshPollApprovalsEnvelope(
        json: String,
        expectedDesktopPubkeyHex: String? = null,
        expectedDeviceId: String? = null,
        expectedRequestTimestampMs: Long? = null,
        requireDesktopSignatures: Boolean = true
    ): MeshPollApprovalsEnvelope {
        val root = throwIfNativePanicOrMutexPoisoned(json)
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

        val expectedDesktopPkBytes = expectedDesktopPubkeyHex?.trim()?.takeIf { it.isNotEmpty() }?.let { hex ->
            MeshWireValidator.decodeHexOrNull(hex, 32)
                ?: throw SecurityException("Malformed pinned expectedDesktopPubkeyHex")
        }
        val envelopeHubId = root.firstNonBlankString("hub_id", "hubId")?.trim().orEmpty()
        val envelopeDesktopPkHex = root.firstNonBlankString("desktop_public_key_hex", "desktopPublicKeyHex")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()
        val envelopeTxSha = root.firstNonBlankString("approvals_transcript_sha256", "approvalsTranscriptSha256")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()
        val envelopeSigHex = root.firstNonBlankString("desktop_signature_hex", "desktopSignatureHex")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()

        val computedCardTxShaList = ArrayList<String>(arr.length())
        val cards = List(arr.length()) { idx ->
            val c = arr.optJSONObject(idx)
                ?: throw IllegalArgumentException("Malformed approval card at index $idx")
            if (c.optBoolean("is_local_preview", false) ||
                c.optBoolean("isLocalPreview", false) ||
                c.optBoolean("is_preview_fixture", false) ||
                c.optBoolean("isPreviewFixture", false)
            ) {
                throw SecurityException("Approval card at index $idx attempted to smuggle preview fixture flag")
            }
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
            val riskLabel = (c.firstNonBlankString("risk_label", "riskLabel") ?: "[review]").trim()
            val summary = if (c.has("summary") && !c.isNull("summary")) c.optString("summary", "") else ""
            val diffOrPreview = when {
                c.has("diff_or_preview") && !c.isNull("diff_or_preview") -> c.optString("diff_or_preview", "")
                c.has("diffOrPreview") && !c.isNull("diffOrPreview") -> c.optString("diffOrPreview", "")
                else -> ""
            }
            val rawToctouMode = c.firstNonBlankString("toctou_mode", "toctouMode") ?: "none"
            val toctouMode = MeshWireValidator.validateCanonicalToctouModeOrThrow(rawToctouMode)
            val createdAtMs = c.firstLong("created_at_ms", "createdAtMs", defaultValue = 0L)
            val expiresAtMs = c.firstLong("expires_at_ms", "expiresAtMs", defaultValue = 0L)
            val cardHubId = (c.firstNonBlankString("hub_id", "hubId") ?: envelopeHubId).trim()
            val cardDesktopPkHex = (
                c.firstNonBlankString("desktop_public_key_hex", "desktopPublicKeyHex")
                    ?: envelopeDesktopPkHex
                ).trim().lowercase(Locale.US)
            val cardTxSha = c.firstNonBlankString("card_transcript_sha256", "cardTranscriptSha256")
                ?.trim()
                ?.lowercase(Locale.US)
                .orEmpty()
            val cardSigHex = c.firstNonBlankString("desktop_signature_hex", "desktopSignatureHex")
                ?.trim()
                ?.lowercase(Locale.US)
                .orEmpty()

            val shouldVerifyCardSig = requireDesktopSignatures ||
                expectedDesktopPkBytes != null ||
                cardSigHex.isNotEmpty() ||
                cardDesktopPkHex.isNotEmpty() ||
                cardTxSha.isNotEmpty()

            if (shouldVerifyCardSig && toctouMode == "none") {
                throw SecurityException(
                    "Approval card '$approvalId' missing verified toctou_mode ('workspace_files' or 'closure' required)"
                )
            }

            // P2-1: Require explicit JSON boolean "preview_sandbox" BEFORE transcript verification or sandbox gate!
            val rawPreviewSandbox = if (c.has("preview_sandbox") && !c.isNull("preview_sandbox")) {
                c.opt("preview_sandbox")
            } else {
                null
            }
            val previewSandbox = rawPreviewSandbox as? Boolean
                ?: throw SecurityException(
                    "Approval card '$approvalId' missing required signed preview_sandbox boolean (legacy v1 cards rejected)"
                )

            val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
                hubId = cardHubId,
                approvalId = approvalId,
                toolName = toolName,
                riskLabel = riskLabel,
                summary = summary,
                diffOrPreview = diffOrPreview,
                payloadSha256 = payloadSha256,
                biometricChallengeNonce = challengeNonce,
                toctouMode = toctouMode,
                createdAtMs = createdAtMs,
                expiresAtMs = expiresAtMs,
                previewSandbox = previewSandbox
            )
            val expectedCardTxSha = MeshWireValidator.sha256Hex(cardTx.toByteArray(StandardCharsets.UTF_8))
            computedCardTxShaList.add(expectedCardTxSha)

            if (shouldVerifyCardSig) {
                if (cardHubId.isEmpty()) {
                    throw SecurityException("Approval card '$approvalId' missing hub_id for desktop v2 signature verification")
                }
                val cardPkBytes = MeshWireValidator.decodeHexOrNull(cardDesktopPkHex, 32)
                    ?: throw SecurityException("Approval card '$approvalId' missing or malformed 32-byte desktop_public_key_hex")
                if (expectedDesktopPkBytes != null &&
                    !MeshWireValidator.constantTimeEquals(cardPkBytes, expectedDesktopPkBytes)
                ) {
                    throw SecurityException("Approval card '$approvalId' desktop_public_key_hex diverged from enrolled desktop key")
                }
                val verifyKey = expectedDesktopPkBytes ?: cardPkBytes
                if (cardTxSha.isNotEmpty() &&
                    !MeshWireValidator.constantTimeHexEquals(cardTxSha, expectedCardTxSha)
                ) {
                    throw SecurityException("Approval card '$approvalId' card_transcript_sha256 mismatch against canonical desktop v2 transcript")
                }
                val sigBytes = MeshWireValidator.decodeHexOrNull(cardSigHex, 64)
                    ?: throw SecurityException("Approval card '$approvalId' missing or malformed 64-byte desktop_signature_hex")
                if (!MeshWireValidator.verifyEd25519Signature(
                        publicKey32 = verifyKey,
                        messageUtf8 = cardTx.toByteArray(StandardCharsets.UTF_8),
                        signature64 = sigBytes
                    )
                ) {
                    throw SecurityException("Approval card '$approvalId' failed desktop Ed25519 v2 signature verification")
                }
            }
            if (previewSandbox) {
                throw SecurityException(
                    "approval_preview_sandbox_rejected: Approval card '$approvalId' isolated in preview_sandbox mode cannot authorize live execution"
                )
            }

            MeshRemoteApprovalCard(
                approvalId = approvalId,
                toolName = toolName,
                riskLabel = riskLabel,
                summary = summary,
                diffOrPreview = diffOrPreview,
                payloadSha256 = payloadSha256,
                biometricChallengeNonce = challengeNonce,
                createdAtMs = createdAtMs,
                expiresAtMs = expiresAtMs,
                hubId = cardHubId,
                toctouMode = toctouMode,
                desktopPublicKeyHex = cardDesktopPkHex,
                cardTranscriptSha256 = expectedCardTxSha,
                desktopSignatureHex = cardSigHex,
                isPreviewFixture = false,
                previewSandbox = false
            )
        }

        val shouldVerifyEnvelopeSig = requireDesktopSignatures ||
            expectedDesktopPkBytes != null ||
            envelopeSigHex.isNotEmpty() ||
            envelopeDesktopPkHex.isNotEmpty() ||
            envelopeTxSha.isNotEmpty()

        if (shouldVerifyEnvelopeSig) {
            if (envelopeHubId.isEmpty()) {
                throw SecurityException("Poll approvals envelope missing hub_id for desktop v1 signature verification")
            }
            val envPkBytes = MeshWireValidator.decodeHexOrNull(envelopeDesktopPkHex, 32)
                ?: throw SecurityException("Poll approvals envelope missing or malformed 32-byte desktop_public_key_hex")
            if (expectedDesktopPkBytes != null &&
                !MeshWireValidator.constantTimeEquals(envPkBytes, expectedDesktopPkBytes)
            ) {
                throw SecurityException("Poll approvals envelope desktop_public_key_hex diverged from enrolled desktop key")
            }
            val devId = expectedDeviceId?.trim()?.takeIf { it.isNotEmpty() }
                ?: root.firstNonBlankString("device_id", "deviceId")?.trim()
                ?: throw SecurityException("Poll approvals envelope verification requires device_id")
            val reqTsMs = expectedRequestTimestampMs
                ?: root.firstNullableLong("request_timestamp_ms", "requestTimestampMs", "timestamp_ms")
                ?: throw SecurityException("Poll approvals envelope verification requires requestTimestampMs")
            val cardsDigestLower = MeshWireValidator.computeApprovalCardsDigestSha256(computedCardTxShaList)
            val listTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
                hubId = envelopeHubId,
                deviceId = devId,
                requestTimestampMs = reqTsMs,
                cardsDigestSha256 = cardsDigestLower
            )
            val expectedListTxSha = MeshWireValidator.sha256Hex(listTx.toByteArray(StandardCharsets.UTF_8))
            if (envelopeTxSha.isNotEmpty() &&
                !MeshWireValidator.constantTimeHexEquals(envelopeTxSha, expectedListTxSha)
            ) {
                throw SecurityException("Poll approvals envelope approvals_transcript_sha256 mismatch against canonical desktop v1 transcript")
            }
            val envSigBytes = MeshWireValidator.decodeHexOrNull(envelopeSigHex, 64)
                ?: throw SecurityException("Poll approvals envelope missing or malformed 64-byte desktop_signature_hex")
            val verifyKey = expectedDesktopPkBytes ?: envPkBytes
            if (!MeshWireValidator.verifyEd25519Signature(
                    publicKey32 = verifyKey,
                    messageUtf8 = listTx.toByteArray(StandardCharsets.UTF_8),
                    signature64 = envSigBytes
                )
            ) {
                throw SecurityException("Poll approvals envelope failed desktop Ed25519 v1 signature verification")
            }
        }

        return MeshPollApprovalsEnvelope(
            approvals = cards,
            count = declaredCount,
            cloudBytesSent = cloudBytes,
            hubId = envelopeHubId,
            desktopPublicKeyHex = envelopeDesktopPkHex,
            approvalsTranscriptSha256 = envelopeTxSha,
            desktopSignatureHex = envelopeSigHex
        )
    }

    fun parseAndVerifyMeshPairServerAck(
        json: String,
        expectedHandshake: MeshPairHandshakeBundle,
        requireJcaSignatureIfNoNative: Boolean = true
    ): MeshPairServerAck {
        val root = throwIfNativePanicOrMutexPoisoned(json)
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

    fun parseAndVerifyMeshDecideAckEnvelope(
        json: String,
        expectedApprovalId: String,
        expectedPayloadSha256: String,
        requestedDecision: String,
        approvalExpiresAtUnixMs: Long? = null,
        approvalCreatedAtUnixMs: Long? = null,
        nowUnixMs: Long = System.currentTimeMillis(),
        maxDecidedAtSkewMs: Long = MeshDecideAckEnvelope.DEFAULT_MAX_DECIDED_AT_SKEW_MS,
        expectedDesktopPubkeyHex: String? = null,
        expectedDeviceId: String? = null,
        expectedChallengeNonce: String? = null,
        requireDesktopSignature: Boolean = true,
        expectedToctouMode: String? = null
    ): MeshDecideAckEnvelope = parseAndVerifyMeshDecisionServerAck(
        json = json,
        expectedApprovalId = expectedApprovalId,
        expectedPayloadSha256 = expectedPayloadSha256,
        requestedDecision = requestedDecision,
        approvalExpiresAtUnixMs = approvalExpiresAtUnixMs,
        approvalCreatedAtUnixMs = approvalCreatedAtUnixMs,
        nowUnixMs = nowUnixMs,
        maxDecidedAtSkewMs = maxDecidedAtSkewMs,
        expectedDesktopPubkeyHex = expectedDesktopPubkeyHex,
        expectedDeviceId = expectedDeviceId,
        expectedChallengeNonce = expectedChallengeNonce,
        requireDesktopSignature = requireDesktopSignature,
        expectedToctouMode = expectedToctouMode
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
        expectedDesktopPubkeyHex: String? = null,
        expectedDeviceId: String? = null,
        expectedChallengeNonce: String? = null,
        requireDesktopSignature: Boolean = true,
        expectedToctouMode: String? = null
    ): MeshDecisionServerAck {
        val canonicalRequested = MeshWireValidator.normalizeCanonicalApprovalDecision(requestedDecision)
        val root = throwIfNativePanicOrMutexPoisoned(json)
        val status = root.firstNonBlankString("status")
            ?: throw IllegalStateException("Desktop decision response missing 'status'")
        if (status != "decided") {
            val detail = root.firstNonBlankString("detail", "error") ?: status
            throw IllegalStateException("Desktop decision not committed: expected 'decided', got '$detail'")
        }
        val approvalId = root.firstNonBlankString("approval_id", "approvalId")
            ?: throw IllegalStateException("Desktop decision ack missing approval_id")
        val rawDecision = root.firstNonBlankString("decision")
            ?: throw IllegalStateException("Desktop decision ack missing decision")
        val decision = MeshWireValidator.normalizeCanonicalApprovalDecision(rawDecision)
        val permissionAnswer = root.firstNonBlankString("permission_answer", "permissionAnswer")
            ?.let { MeshWireValidator.normalizeCanonicalApprovalDecision(it) }
            ?: decision
        val payloadSha = root.firstNonBlankString("payload_sha256", "payloadSha256")?.lowercase(Locale.US)
            ?: throw IllegalStateException("Desktop decision ack missing payload_sha256")
        val cloudBytes = if (root.has("cloud_bytes_sent") && !root.isNull("cloud_bytes_sent")) {
            root.firstNullableLong("cloud_bytes_sent")
                ?: throw IllegalStateException("Malformed cloud_bytes_sent in desktop decision ack")
        } else {
            0L
        }
        val hwAttested = root.firstNullableBool("hardware_attestation_verified", "hardwareAttestationVerified") ?: false
        val bioVerified = root.firstNullableBool("biometric_verified", "biometricVerified") ?: false
        val bioSigValid = root.firstNullableBool("biometric_key_signature_valid", "biometricKeySignatureValid")
            ?: (bioVerified && hwAttested)
        val toctouVerified = root.firstNullableBool("toctou_verified", "toctouVerified") ?: false
        val rawToctouMode = root.firstNonBlankString("toctou_mode", "toctouMode") ?: "none"
        val toctouMode = MeshWireValidator.validateCanonicalToctouModeOrThrow(rawToctouMode)
        val workspaceToctouVerified =
            root.firstNullableBool("workspace_toctou_verified", "workspaceToctouVerified") ?: false
        val closureToctouVerified =
            root.firstNullableBool("closure_toctou_verified", "closureToctouVerified") ?: false
        val commitTimestampMs = root.firstNullableLong("server_commit_timestamp_ms", "serverCommitTimestampMs")
        val decidedAtUnixMs = root.firstNullableLong(
            "decided_at_unix_ms",
            "decided_at_ms",
            "decidedAtUnixMs",
            "decidedAtMs",
            "server_commit_timestamp_ms",
            "serverCommitTimestampMs"
        )
        val expiresAtUnixMs = root.firstNullableLong("expires_at_unix_ms", "expires_at_ms", "expiresAtUnixMs", "expiresAtMs")
        val receipt = root.firstNonBlankString("receipt")

        val expectedDesktopPkBytes = expectedDesktopPubkeyHex?.trim()?.takeIf { it.isNotEmpty() }?.let { hex ->
            MeshWireValidator.decodeHexOrNull(hex, 32)
                ?: throw SecurityException("Malformed pinned expectedDesktopPubkeyHex")
        }
        val ackHubId = root.firstNonBlankString("hub_id", "hubId")?.trim().orEmpty()
        val ackDesktopPkHex = root.firstNonBlankString("desktop_public_key_hex", "desktopPublicKeyHex")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()
        val ackDeviceId = root.firstNonBlankString("decided_by_device_id", "decidedByDeviceId", "device_id", "deviceId")
            ?.trim()
            .orEmpty()
        val ackNonce = root.firstNonBlankString("biometric_challenge_nonce", "biometricChallengeNonce", "server_nonce", "challenge_nonce")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()
        val ackTxSha = root.firstNonBlankString("ack_transcript_sha256", "ackTranscriptSha256")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()
        val ackSigHex = root.firstNonBlankString("desktop_signature_hex", "desktopSignatureHex")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()
        val ackToctouSigHex = root.firstNonBlankString("desktop_toctou_signature_hex", "desktopToctouSignatureHex")
            ?.trim()
            ?.lowercase(Locale.US)
            .orEmpty()

        val shouldVerifySig = requireDesktopSignature ||
            expectedDesktopPkBytes != null ||
            ackSigHex.isNotEmpty() ||
            ackToctouSigHex.isNotEmpty() ||
            ackDesktopPkHex.isNotEmpty() ||
            ackTxSha.isNotEmpty() ||
            bioVerified ||
            hwAttested

        // P2-1: Require explicit JSON boolean "preview_sandbox" BEFORE transcript verification or sandbox gate!
        val rawPreviewSandbox = if (root.has("preview_sandbox") && !root.isNull("preview_sandbox")) {
            root.opt("preview_sandbox")
        } else {
            null
        }
        val previewSandbox = rawPreviewSandbox as? Boolean
            ?: throw SecurityException(
                "Desktop decide ack missing required signed preview_sandbox boolean (legacy v1 acks rejected)"
            )

        if (shouldVerifySig) {
            if (ackHubId.isEmpty() || ackHubId.contains(':')) {
                throw SecurityException("Desktop decide ack missing or colon-tainted hub_id for v2 signature verification")
            }
            val ackPkBytes = MeshWireValidator.decodeHexOrNull(ackDesktopPkHex, 32)
                ?: expectedDesktopPkBytes
                ?: throw SecurityException("Desktop decide ack missing or malformed 32-byte desktop_public_key_hex")
            if (ackDesktopPkHex.isNotEmpty() && expectedDesktopPkBytes != null &&
                !MeshWireValidator.constantTimeEquals(ackPkBytes, expectedDesktopPkBytes)
            ) {
                throw SecurityException("Desktop decide ack desktop_public_key_hex diverged from enrolled desktop key")
            }
            if (ackDeviceId.isEmpty() || ackDeviceId.contains(':')) {
                throw SecurityException("Desktop decide ack missing or colon-tainted decided_by_device_id for v2 signature verification")
            }
            if (!expectedDeviceId.isNullOrBlank() && ackDeviceId != expectedDeviceId.trim()) {
                throw SecurityException("Desktop decide ack decided_by_device_id '$ackDeviceId' != expected '${expectedDeviceId.trim()}'")
            }
            if (ackNonce.length !in 8..128 || ackNonce.contains(':')) {
                throw SecurityException("Desktop decide ack missing or invalid biometric_challenge_nonce for v2 signature verification")
            }
            if (!expectedChallengeNonce.isNullOrBlank() &&
                !MeshWireValidator.constantTimeHexEquals(ackNonce, expectedChallengeNonce)
            ) {
                throw SecurityException("Desktop decide ack biometric_challenge_nonce diverged from approval card nonce")
            }
            val serverCommitTs = commitTimestampMs ?: decidedAtUnixMs
                ?: throw SecurityException("Desktop decide ack missing server_commit_timestamp_ms for v2 signature verification")
            if (serverCommitTs <= 0L) {
                throw SecurityException("Desktop decide ack contained invalid server_commit_timestamp_ms ($serverCommitTs)")
            }
            val ackTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
                hubId = ackHubId,
                approvalId = approvalId,
                deviceId = ackDeviceId,
                decision = decision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = ackNonce,
                serverCommitTimestampMs = serverCommitTs,
                previewSandbox = previewSandbox
            )
            val expectedAckTxSha = MeshWireValidator.sha256Hex(ackTx.toByteArray(StandardCharsets.UTF_8))
            if (ackTxSha.isNotEmpty() &&
                !MeshWireValidator.constantTimeHexEquals(ackTxSha, expectedAckTxSha)
            ) {
                throw SecurityException("Desktop decide ack ack_transcript_sha256 mismatch against canonical desktop v2 transcript")
            }
            val sigBytes = MeshWireValidator.decodeHexOrNull(ackSigHex, 64)
                ?: throw SecurityException("Desktop decide ack missing or malformed 64-byte desktop_signature_hex")
            val verifyKey = expectedDesktopPkBytes ?: ackPkBytes
            if (!MeshWireValidator.verifyEd25519Signature(
                    publicKey32 = verifyKey,
                    messageUtf8 = ackTx.toByteArray(StandardCharsets.UTF_8),
                    signature64 = sigBytes
                )
            ) {
                throw SecurityException("Desktop decide ack failed desktop Ed25519 v2 signature verification")
            }

            // M3 + P2-1: Require desktop_toctou_signature_hex binding toctou_mode + all 5 verification booleans + preview_sandbox!
            val toctouSigBytes = MeshWireValidator.decodeHexOrNull(ackToctouSigHex, 64)
                ?: throw SecurityException(
                    "Desktop decide ack missing or malformed required 64-byte desktop_toctou_signature_hex"
                )
            val toctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
                hubId = ackHubId,
                approvalId = approvalId,
                deviceId = ackDeviceId,
                decision = decision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = ackNonce,
                toctouMode = toctouMode,
                toctouVerified = toctouVerified,
                workspaceToctouVerified = workspaceToctouVerified,
                closureToctouVerified = closureToctouVerified,
                biometricVerified = bioVerified,
                hardwareAttestationVerified = hwAttested,
                serverCommitTimestampMs = serverCommitTs,
                previewSandbox = previewSandbox
            )
            if (!MeshWireValidator.verifyEd25519Signature(
                    publicKey32 = verifyKey,
                    messageUtf8 = toctouTx.toByteArray(StandardCharsets.UTF_8),
                    signature64 = toctouSigBytes
                )
            ) {
                throw SecurityException(
                    "Desktop decide ack failed Ed25519 desktop_toctou_signature_hex verification over canonical v2 TOCTOU transcript"
                )
            }
        }
        if (previewSandbox) {
            throw SecurityException(
                "approval_preview_sandbox_rejected: Desktop decide ack isolated in preview_sandbox mode cannot authorize live execution"
            )
        }

        val effectiveHwAttested = if (shouldVerifySig) hwAttested else false
        val effectiveBioVerified = if (shouldVerifySig) bioVerified else false
        val effectiveBioSigValid = if (shouldVerifySig) bioSigValid else false

        val envelope = MeshDecideAckEnvelope(
            status = status,
            approvalId = approvalId,
            decision = decision,
            permissionAnswer = permissionAnswer,
            payloadSha256 = payloadSha,
            toctouVerified = toctouVerified,
            biometricKeySignatureValid = effectiveBioSigValid,
            hardwareAttestationVerified = effectiveHwAttested,
            biometricVerified = effectiveBioVerified,
            cloudBytesSent = cloudBytes,
            decidedAtUnixMs = decidedAtUnixMs,
            expiresAtUnixMs = expiresAtUnixMs,
            receipt = receipt,
            toctouMode = toctouMode,
            workspaceToctouVerified = workspaceToctouVerified,
            closureToctouVerified = closureToctouVerified,
            desktopSignatureHex = ackSigHex,
            desktopToctouSignatureHex = ackToctouSigHex,
            previewSandbox = previewSandbox
        )
        return envelope.verifyForCommit(
            expectedApprovalId = expectedApprovalId,
            expectedPayloadSha256 = expectedPayloadSha256,
            requestedDecision = canonicalRequested,
            approvalExpiresAtUnixMs = approvalExpiresAtUnixMs,
            approvalCreatedAtUnixMs = approvalCreatedAtUnixMs,
            nowUnixMs = nowUnixMs,
            maxDecidedAtSkewMs = maxDecidedAtSkewMs,
            expectedToctouMode = expectedToctouMode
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
            SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        } catch (fatal: NativeBridgeFatalException) {
            throw fatal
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

        val parsedLanBytes = parseStrictNonNegativeLong(obj, "lan_bytes_sent", "lanBytesSent")
        if (parsedLanBytes == null) {
            invalidFields.add("lan_bytes_sent")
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

        if (invalidFields.isNotEmpty() || parsedMode == null || parsedCloudBytes == null || parsedLanBytes == null || parsedAirGapLocked == null) {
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

        val strictSnapshot = root.optJSONObject("strict_snapshot")
        val ledgerDegraded = parseStrictBoolean(obj, "ledger_degraded", "ledgerDegraded")
            ?: parseStrictBoolean(root, "ledger_degraded", "ledgerDegraded")
            ?: (strictSnapshot?.let { parseStrictBoolean(it, "ledger_degraded", "ledgerDegraded") })
            ?: false
        val osSocketPosture = ((obj.opt("os_socket_posture") as? String)
            ?: (obj.opt("osSocketPosture") as? String)
            ?: (strictSnapshot?.opt("os_socket_posture") as? String)
            ?: (root.opt("os_socket_posture") as? String))
            ?.trim()
            ?.lowercase(Locale.US)
            ?.takeIf { it.isNotEmpty() }
            ?: PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
        val txAccountingBasis = ((root.opt("tx_accounting_basis") as? String)
            ?: (obj.opt("tx_accounting_basis") as? String)
            ?: (strictSnapshot?.opt("tx_accounting_basis") as? String))
            ?.trim()
            ?.lowercase(Locale.US)
            ?.takeIf { it in NetworkSocketOutcome.CANONICAL_TX_ACCOUNTING_BASES }
            ?: NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
        val cloudBytesMeasured = !ledgerDegraded &&
            osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO &&
            txAccountingBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED

        return PrivacyDecodeState.Verified(
            ledger = PrivacyLedger(
                privacyMode = parsedMode,
                airGapLocked = parsedAirGapLocked,
                cloudBytesSent = parsedCloudBytes,
                lanBytesSent = parsedLanBytes ?: 0L,
                kvPrecision = kvPrecision,
                kvCacheBytes = kvCacheBytes,
                kvCompressionRatio = kvRatio,
                vaultEncrypted = parsedVaultEncrypted ?: false,
                activeModels = models,
                lastAuditTimestamp = auditTs,
                cloudBytesMeasured = cloudBytesMeasured,
                lanBytesMeasured = !ledgerDegraded,
                securityStatus = if (ledgerDegraded) {
                    LedgerSecurityStatus.UNKNOWN_BLOCKED
                } else {
                    LedgerSecurityStatus.MEASURED
                },
                txAccountingBasis = txAccountingBasis,
                osSocketPosture = osSocketPosture,
                ledgerDegraded = ledgerDegraded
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
