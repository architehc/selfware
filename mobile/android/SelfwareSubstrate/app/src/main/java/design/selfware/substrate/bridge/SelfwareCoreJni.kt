package design.selfware.substrate.bridge

import android.content.Context
import android.net.TrafficStats
import android.os.Looper
import android.os.Process
import android.util.Log
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.Socket
import java.net.URI
import java.net.URL
import java.net.URLDecoder
import java.nio.ByteBuffer
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.AlgorithmParameters
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.ProviderException
import java.security.PublicKey
import java.security.Signature
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.util.Base64
import java.util.Locale
import java.util.TreeMap
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.locks.ReentrantLock
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.TrustManager
import javax.net.ssl.X509TrustManager
import java.net.InetSocketAddress
import java.security.SecureRandom
import kotlin.concurrent.withLock
import kotlin.coroutines.Continuation
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/**
 * Callback interface invoked from native Rust `sw_mobile_build_or_edit_micro_app` and
 * `sw_mobile_voice_command` for each streamed UTF-8 token. Return `false` to cancel generation early.
 */
fun interface TokenStreamCallback {
    fun onToken(tokenUtf8: String): Boolean
}

/** Point-in-time Android kernel `TrafficStats` UID socket byte snapshot (`P0 #1` / `U2`). */
data class OsSocketWitnessSnapshot(
    val uidTxBytes: Long,
    val uidRxBytes: Long,
    val rxMeasured: Boolean = uidRxBytes >= 0L,
    val rxSampled: Boolean = true
) {
    /**
     * True when TX was validly measured (`>= 0L`) and either RX was not sampled by a TX-only
     * provider (`!rxSampled && !rxMeasured && uidRxBytes == UNMEASURED_BYTES`) or RX was also
     * validly measured by the kernel (`uidRxBytes >= 0L`).
     */
    val isValidTxWitness: Boolean
        get() = uidTxBytes >= 0L && (!rxSampled || uidRxBytes >= 0L)

    companion object {
        const val UNSUPPORTED_BYTES: Long = -1L // TrafficStats.UNSUPPORTED.toLong()
        const val UNMEASURED_BYTES: Long = UNSUPPORTED_BYTES

        val UNSUPPORTED = OsSocketWitnessSnapshot(
            uidTxBytes = UNSUPPORTED_BYTES,
            uidRxBytes = UNSUPPORTED_BYTES,
            rxMeasured = false,
            rxSampled = true
        )

        /**
         * Constructs an honest TX-only witness snapshot (`U2`) when a caller provides only a
         * TX byte provider: keeps `uidRxBytes = UNMEASURED_BYTES` (`-1L`) and `rxMeasured = false`
         * instead of fabricating an `RX = 0` reading.
         */
        fun txOnly(uidTxBytes: Long): OsSocketWitnessSnapshot = OsSocketWitnessSnapshot(
            uidTxBytes = uidTxBytes,
            uidRxBytes = UNMEASURED_BYTES,
            rxMeasured = false,
            rxSampled = false
        )
    }
}

/**
 * Structured witness downgrade & telemetry fallback logger (`U4`, `AGENTS.md` Rule 3).
 *
 * Emits `Log.w("SelfwareWitness", ...)` on Android devices/emulators (guarded by `runCatching`
 * so pure-JVM unit tests never trip unmocked `android.util.Log` stubs) and retains a bounded
 * ring buffer of recent downgrade events for deterministic diagnostic inspection and testing.
 */
object WitnessDiagnosticLogger {
    const val TAG: String = "SelfwareWitness"
    private const val MAX_RETAINED_EVENTS: Int = 128

    data class DowngradeEvent(
        val site: String,
        val errorClass: String,
        val detail: String,
        val timestampMs: Long = System.currentTimeMillis()
    )

    private val lock = ReentrantLock()
    private val events = ArrayDeque<DowngradeEvent>(MAX_RETAINED_EVENTS)

    fun recordDowngrade(site: String, error: Throwable?, note: String? = null) {
        val errClass = error?.javaClass?.simpleName ?: "UnmeasuredFallback"
        val rawMsg = listOfNotNull(
            note?.trim()?.takeIf { it.isNotEmpty() },
            error?.message?.trim()?.takeIf { it.isNotEmpty() }
        ).joinToString(" — ").ifEmpty { errClass }
        val event = DowngradeEvent(
            site = site,
            errorClass = errClass,
            detail = rawMsg
        )
        lock.withLock {
            if (events.size >= MAX_RETAINED_EVENTS) {
                events.removeFirst()
            }
            events.addLast(event)
        }
        runCatching {
            if (error != null) {
                Log.w(TAG, "Witness downgrade [$site]: $rawMsg", error)
            } else {
                Log.w(TAG, "Witness downgrade [$site]: $rawMsg")
            }
        }
    }

    fun recentEvents(): List<DowngradeEvent> = lock.withLock { events.toList() }

    fun clearForTest() {
        lock.withLock { events.clear() }
    }
}

/**
 * Testable Android kernel `TrafficStats` UID socket witness inspector (`P0 #1`, `AGENTS.md` Rules 3 & 4).
 * Defaults to `TrafficStats.getUidTxBytes(Process.myUid())` / `TrafficStats.getUidRxBytes(Process.myUid())` and
 * catches `RuntimeException` in JVM unit-test Stub environments, returning `TrafficStats.UNSUPPORTED.toLong()` (`-1L`) fail-closed.
 */
fun interface OsSocketTrafficStatsInspector {
    fun inspectUidTrafficStats(): OsSocketWitnessSnapshot

    companion object {
        val DEFAULT: OsSocketTrafficStatsInspector = OsSocketTrafficStatsInspector {
            try {
                val uid = Process.myUid()
                val tx = TrafficStats.getUidTxBytes(uid)
                val rx = TrafficStats.getUidRxBytes(uid)
                OsSocketWitnessSnapshot(uidTxBytes = tx, uidRxBytes = rx)
            } catch (_: RuntimeException) {
                OsSocketWitnessSnapshot.UNSUPPORTED
            }
        }
    }
}

/**
 * Low-level JNI bridge binding directly to `libselfware_mobile.so` (built from `crates/selfware-mobile`).
 * Every method maps 1-to-1 to the C-ABI contract in `crates/selfware-mobile/include/selfware_mobile.h`.
 */
object SelfwareCoreJni {
    @Volatile
    var isLoaded: Boolean = false
        private set

    @Volatile
    var loadError: String? = null
        private set

    const val HOST_JNI_DIR_PROPERTY: String = "selfware.host.jni.dir"
    const val HOST_JNI_DIR_ENV: String = "SELFWARE_HOST_JNI_DIR"
    const val REQUIRE_HOST_JNI_PROPERTY: String = "selfware.require.host.jni"
    const val REQUIRE_HOST_JNI_ENV: String = "SELFWARE_REQUIRE_HOST_JNI"

    fun isHostJniRequired(): Boolean {
        val prop = System.getProperty(REQUIRE_HOST_JNI_PROPERTY)?.trim()?.lowercase(Locale.US)
        if (prop == "true" || prop == "1") return true
        val env = System.getenv(REQUIRE_HOST_JNI_ENV)?.trim()?.lowercase(Locale.US)
        return env == "true" || env == "1"
    }

    init {
        val configuredHostDir = System.getProperty(HOST_JNI_DIR_PROPERTY)?.trim()?.takeIf { it.isNotEmpty() }
            ?: System.getenv(HOST_JNI_DIR_ENV)?.trim()?.takeIf { it.isNotEmpty() }
        if (configuredHostDir != null && tryLoadFromDirectory(File(configuredHostDir))) {
            isLoaded = true
            loadError = null
        } else {
            try {
                System.loadLibrary("selfware_mobile")
                System.loadLibrary("selfware_mobile_jni")
                isLoaded = true
                loadError = null
            } catch (err: UnsatisfiedLinkError) {
                isLoaded = false
                loadError = err.message
                    ?: "libselfware_mobile.so / libselfware_mobile_jni.so not found in jniLibs/arm64-v8a"
            }
        }
    }

    /**
     * Dynamically loads host-compiled `libselfware_mobile.{so,dylib}` and
     * `libselfware_mobile_jni.{so,dylib}` from [dir] for Host-JNI boundary verification (`-Dselfware.host.jni.dir`).
     */
    @Synchronized
    fun tryLoadFromDirectory(dir: File): Boolean {
        if (isLoaded) return true
        if (!dir.isDirectory) return false
        val coreCandidates = listOf(
            File(dir, "libselfware_mobile.so"),
            File(dir, "libselfware_mobile.dylib"),
            File(dir, "selfware_mobile.dll")
        )
        val jniCandidates = listOf(
            File(dir, "libselfware_mobile_jni.so"),
            File(dir, "libselfware_mobile_jni.dylib"),
            File(dir, "selfware_mobile_jni.dll")
        )
        val coreFile = coreCandidates.firstOrNull { it.isFile } ?: return false
        val jniFile = jniCandidates.firstOrNull { it.isFile } ?: return false
        return try {
            System.load(coreFile.absolutePath)
            System.load(jniFile.absolutePath)
            isLoaded = true
            loadError = null
            true
        } catch (err: UnsatisfiedLinkError) {
            loadError = err.message
            false
        }
    }

    @Volatile
    private var witnessMainThreadDetector: () -> Boolean = {
        val mainLooper = runCatching { Looper.getMainLooper() }.getOrNull()
        mainLooper != null && mainLooper.thread === Thread.currentThread()
    }

    internal fun isWitnessRunningOnMainUiThread(): Boolean = witnessMainThreadDetector()

    fun <T> withWitnessMainThreadDetector(
        detector: () -> Boolean,
        block: () -> T
    ): T {
        val previous = witnessMainThreadDetector
        witnessMainThreadDetector = detector
        return try {
            block()
        } finally {
            witnessMainThreadDetector = previous
        }
    }

    /** Maps to `sw_mobile_init(vault_dir_utf8, device_key_32, device_key_len, privacy_mode)`. */
    @JvmStatic
    external fun nativeInit(
        vaultDir: String,
        deviceKey32: ByteArray,
        privacyMode: Byte
    ): Long

    /** Maps to `sw_mobile_probe_device_json(SwMobileHandle* handle)`. */
    @JvmStatic
    external fun nativeProbeDeviceJson(handle: Long): String?

    /** Maps to `sw_mobile_load_models(SwMobileHandle* handle, const char* models_dir_utf8)`. */
    @JvmStatic
    external fun nativeLoadModels(handle: Long, modelsDirUtf8: String): String?

    /** Maps to `sw_mobile_voice_command(handle, transcript_utf8, active_app_id_utf8, on_token, user_data)`. */
    @JvmStatic
    external fun nativeVoiceCommand(
        handle: Long,
        transcriptUtf8: String,
        activeAppIdUtf8: String?,
        callback: TokenStreamCallback?
    ): String?

    /** Maps to `sw_mobile_voice_command_with_context(...)` supporting `[ux=...|vis=...]` state grounding. */
    @JvmStatic
    external fun nativeVoiceCommandWithContext(
        handle: Long,
        transcriptUtf8: String,
        activeAppIdUtf8: String?,
        activeWsIdUtf8: String?,
        uxContextJsonUtf8: String?,
        visionDigestJsonUtf8: String?,
        callback: TokenStreamCallback?
    ): String?

    /** Maps to `sw_mobile_dispatch_action(handle, app_id_utf8, action_payload_json_utf8)`. */
    @JvmStatic
    external fun nativeDispatchAction(
        handle: Long,
        appIdUtf8: String,
        actionPayloadJsonUtf8: String
    ): String?

    /** Maps to `sw_mobile_route_voice_intent(SwMobileHandle* handle, const char* transcript_utf8)`. */
    @JvmStatic
    external fun nativeRouteVoiceIntent(handle: Long, transcriptUtf8: String): String?

    /** Maps to `sw_mobile_build_or_edit_micro_app(handle, prompt_utf8, target_app_id_utf8, neural_bundle_json_utf8, on_token, user_data)`. */
    @JvmStatic
    external fun nativeBuildOrEditMicroApp(
        handle: Long,
        promptUtf8: String,
        targetAppIdUtf8: String?,
        neuralBundleJsonUtf8: String?,
        callback: TokenStreamCallback?
    ): String?

    /** Maps to `sw_mobile_list_micro_apps_json(SwMobileHandle* handle)`. */
    @JvmStatic
    external fun nativeListMicroAppsJson(handle: Long): String?

    /** Maps to `sw_mobile_get_micro_app_json(SwMobileHandle* handle, const char* app_id_utf8)`. */
    @JvmStatic
    external fun nativeGetMicroAppJson(handle: Long, appId: String): String?

    /** Maps to `sw_mobile_rollback_micro_app(SwMobileHandle* handle, const char* app_id_utf8, uint64_t target_version)`. */
    @JvmStatic
    external fun nativeRollbackMicroApp(handle: Long, appId: String, targetVersion: Long): String?

    /** Maps to `sw_mobile_privacy_ledger_json(SwMobileHandle* handle)`. */
    @JvmStatic
    external fun nativePrivacyLedgerJson(handle: Long): String?

    /** Maps to `sw_mobile_on_lifecycle_event(SwMobileHandle* handle, uint32_t event_code)`. */
    @JvmStatic
    external fun nativeOnLifecycleEvent(handle: Long, eventCode: Int): Int

    /** Maps to `sw_mobile_jepa_suggest_next_steps(handle, transcript_utf8, active_app_id_utf8, top_k)`. */
    @JvmStatic
    external fun nativeJepaSuggestNextSteps(
        handle: Long,
        transcriptUtf8: String?,
        activeAppIdUtf8: String?,
        topK: Int
    ): String?

    /** Maps to `sw_mobile_peripherals_update_inventory(handle, inventory_json_utf8)`. */
    @JvmStatic
    external fun nativePeripheralsUpdateInventory(handle: Long, inventoryJsonUtf8: String): String?

    /** Maps to `sw_mobile_peripherals_authorize(handle, grant_json_utf8)`. */
    @JvmStatic
    external fun nativePeripheralsAuthorize(handle: Long, grantJsonUtf8: String): String?

    /** Maps to `sw_mobile_peripherals_authorize_command(...)`. */
    @JvmStatic
    external fun nativePeripheralsAuthorizeCommand(
        handle: Long,
        appIdUtf8: String,
        commandJsonUtf8: String,
        nowMs: Long,
        isForeground: Boolean,
        usbVid: Int
    ): String?

    /** Maps to `sw_mobile_peripherals_revoke(handle, app_id_utf8)`. Pass `null` for kill-switch. */
    @JvmStatic
    external fun nativePeripheralsRevoke(handle: Long, appIdUtf8: String?): String?

    /** Maps to `sw_mobile_peripherals_audit_json(handle)`. */
    @JvmStatic
    external fun nativePeripheralsAuditJson(handle: Long): String?

    /** Maps to `sw_mobile_set_interface_enabled(handle, app_id_utf8, interface_id_utf8, enabled)`. */
    @JvmStatic
    external fun nativeSetInterfaceEnabled(
        handle: Long,
        appIdUtf8: String?,
        interfaceIdUtf8: String,
        enabled: Boolean
    ): String?

    /** Maps to `sw_mobile_get_interface_toggles_json(handle, app_id_utf8)`. */
    @JvmStatic
    external fun nativeGetInterfaceTogglesJson(handle: Long, appIdUtf8: String?): String?

    /** Maps to `sw_mobile_build_device_prompt_json(handle, capability_map_json_or_null, app_id_or_null)`. */
    @JvmStatic
    external fun nativeBuildDevicePromptJson(
        handle: Long,
        capabilityMapJsonUtf8: String?,
        appIdUtf8: String?
    ): String?

    /** Maps to `sw_mobile_peripherals_recommend_json(prompt_utf8)`. */
    @JvmStatic
    external fun nativePeripheralsRecommendJson(promptUtf8: String): String?

    /** Maps to `sw_mobile_peripherals_decode_ble_json(char_uuid_utf8, payload_hex_utf8)`. */
    @JvmStatic
    external fun nativePeripheralsDecodeBleJson(charUuidUtf8: String, payloadHexUtf8: String): String?

    /** Maps to `sw_mobile_peripherals_decode_ndef_json(payload_hex_utf8)`. */
    @JvmStatic
    external fun nativePeripheralsDecodeNdefJson(payloadHexUtf8: String): String?

    /** Maps to `sw_mobile_peripherals_benchmark_json(iterations)`. */
    @JvmStatic
    external fun nativePeripheralsBenchmarkJson(iterations: Int): String?

    /** Maps to `sw_mobile_list_personas_json()`. */
    @JvmStatic
    external fun nativeListPersonasJson(): String?

    /** Maps to `sw_mobile_set_persona(handle, persona_id_utf8)`. */
    @JvmStatic
    external fun nativeSetPersona(handle: Long, personaIdUtf8: String): String?

    /** Maps to `sw_mobile_render_persona_copy_json(handle, context_json_utf8)`. */
    @JvmStatic
    external fun nativeRenderPersonaCopyJson(handle: Long, contextJsonUtf8: String): String?

    /** Maps to `sw_mobile_record_energy_snapshot(handle, snapshot_json_utf8)`. */
    @JvmStatic
    external fun nativeRecordEnergySnapshot(handle: Long, snapshotJsonUtf8: String): String?

    /** Maps to `sw_mobile_benchmark_model_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeBenchmarkModelJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_health_capability_json(handle)`. */
    @JvmStatic
    external fun nativeHealthCapabilityJson(handle: Long): String?

    /** Maps to `sw_mobile_health_interact_json(handle, request_json)`. */
    @JvmStatic
    external fun nativeHealthInteractJson(handle: Long, requestJsonUtf8: String?): String?

    /** Maps to `sw_mobile_health_burn_ephemeral_json(handle)`. */
    @JvmStatic
    external fun nativeHealthBurnEphemeralJson(handle: Long): String?

    /** Maps to `sw_mobile_health_list_records_json(handle)`. */
    @JvmStatic
    external fun nativeHealthListRecordsJson(handle: Long): String?

    /** Maps to `sw_mobile_health_delete_record_json(handle, record_id)`. */
    @JvmStatic
    external fun nativeHealthDeleteRecordJson(handle: Long, recordIdUtf8: String?): String?

    /** Maps to `sw_mobile_health_regenerate_overview_json(handle)`. */
    @JvmStatic
    external fun nativeHealthRegenerateOverviewJson(handle: Long): String?

    /** Maps to `sw_mobile_health_wipe_all_json(handle)`. */
    @JvmStatic
    external fun nativeHealthWipeAllJson(handle: Long): String?

    /** Maps to `sw_mobile_health_export_snapshot_json(handle, recovery_key_hex)`. */
    @JvmStatic
    external fun nativeHealthExportSnapshotJson(handle: Long, recoveryKeyHexUtf8: String?): String?

    /** Maps to `sw_mobile_health_restore_snapshot_json(handle, snapshot_json, recovery_key_hex)`. */
    @JvmStatic
    external fun nativeHealthRestoreSnapshotJson(
        handle: Long,
        snapshotJsonUtf8: String?,
        recoveryKeyHexUtf8: String?
    ): String?

    /** Maps to `sw_mobile_workspace_create(handle, workspace_id, description_or_null)`. */
    @JvmStatic
    external fun nativeWorkspaceCreate(
        handle: Long,
        workspaceIdUtf8: String,
        descriptionUtf8: String?
    ): String?

    /** Maps to `sw_mobile_workspace_list_json(handle)`. */
    @JvmStatic
    external fun nativeWorkspaceListJson(handle: Long): String?

    /** Maps to `sw_mobile_workspace_switch(handle, workspace_id)`. */
    @JvmStatic
    external fun nativeWorkspaceSwitch(handle: Long, workspaceIdUtf8: String): String?

    /** Maps to `sw_mobile_workspace_write_file(handle, workspace_id, rel_path, content_utf8)`. */
    @JvmStatic
    external fun nativeWorkspaceWriteFile(
        handle: Long,
        workspaceIdUtf8: String,
        relPathUtf8: String,
        contentUtf8: String
    ): String?

    /** Maps to `sw_mobile_workspace_read_file(handle, workspace_id, rel_path)`. */
    @JvmStatic
    external fun nativeWorkspaceReadFile(
        handle: Long,
        workspaceIdUtf8: String,
        relPathUtf8: String
    ): String?

    /** Maps to `sw_mobile_workspace_list_files_json(handle, workspace_id)`. */
    @JvmStatic
    external fun nativeWorkspaceListFilesJson(handle: Long, workspaceIdUtf8: String): String?

    /** Maps to `sw_mobile_workspace_commit(handle, workspace_id, message)`. */
    @JvmStatic
    external fun nativeWorkspaceCommit(
        handle: Long,
        workspaceIdUtf8: String,
        messageUtf8: String
    ): String?

    /** Maps to `sw_mobile_workspace_branch_create(handle, workspace_id, branch_name)`. */
    @JvmStatic
    external fun nativeWorkspaceBranchCreate(
        handle: Long,
        workspaceIdUtf8: String,
        branchNameUtf8: String
    ): String?

    /** Maps to `sw_mobile_workspace_branch_switch(handle, workspace_id, branch_name)`. */
    @JvmStatic
    external fun nativeWorkspaceBranchSwitch(
        handle: Long,
        workspaceIdUtf8: String,
        branchNameUtf8: String
    ): String?

    /** Maps to `sw_mobile_workspace_rollback(handle, workspace_id, target_commit_or_branch)`. */
    @JvmStatic
    external fun nativeWorkspaceRollback(
        handle: Long,
        workspaceIdUtf8: String,
        targetRefUtf8: String
    ): String?

    /** Maps to `sw_mobile_recover_pending_rollbacks_json(handle)`. */
    @JvmStatic
    external fun nativeRecoverPendingRollbacksJson(handle: Long): String?

    /** Maps to `sw_mobile_workspace_log_json(handle, workspace_id)`. */
    @JvmStatic
    external fun nativeWorkspaceLogJson(handle: Long, workspaceIdUtf8: String): String?

    /** Maps to `sw_mobile_evaluate_model_compatibility_json(handle, probe_override_json_or_null, models_dir_or_null, context_len)`. */
    @JvmStatic
    external fun nativeEvaluateModelCompatibilityJson(
        handle: Long,
        probeOverrideJsonUtf8: String?,
        modelsDirUtf8: String?,
        contextLen: Int
    ): String?

    /** Maps to `sw_mobile_list_medical_templates_json(handle)`. */
    @JvmStatic
    external fun nativeListMedicalTemplatesJson(handle: Long): String?

    /** Maps to `sw_mobile_clinical_math_json(handle, request_json)`. */
    @JvmStatic
    external fun nativeClinicalMathJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_select_clinical_model_tier_json(handle, probe_json_or_null)`. */
    @JvmStatic
    external fun nativeSelectClinicalModelTierJson(handle: Long, probeJsonUtf8: String?): String?

    /** Maps to `sw_mobile_detect_clarification_json(instruction, app_id, locale_currency)`. */
    @JvmStatic
    external fun nativeDetectClarificationJson(
        instructionUtf8: String,
        appIdUtf8: String,
        localeCurrencyUtf8: String?
    ): String?

    /** Maps to `sw_mobile_apply_clarification_json(handle, app_id, domain, choice_id)`. */
    @JvmStatic
    external fun nativeApplyClarificationJson(
        handle: Long,
        appIdUtf8: String,
        domainUtf8: String,
        choiceIdUtf8: String
    ): String?

    /** Maps to `sw_mobile_compute_ambient_curve_json(values_json, subject, window_label)`. */
    @JvmStatic
    external fun nativeComputeAmbientCurveJson(
        valuesJsonUtf8: String,
        subjectUtf8: String?,
        windowLabelUtf8: String?
    ): String?

    /** Maps to `sw_mobile_social_prepare_share_json(handle, payload_json)`. */
    @JvmStatic
    external fun nativeSocialPrepareShareJson(handle: Long, payloadJsonUtf8: String): String?

    /** Maps to `sw_mobile_social_strip_image_metadata(bytes, len, &out, &out_len)`. */
    @JvmStatic
    external fun nativeSocialStripImageMetadata(imageBytes: ByteArray): ByteArray?

    /** Maps to `sw_mobile_social_grant_readonly_json(handle, grant_json)`. */
    @JvmStatic
    external fun nativeSocialGrantReadOnlyJson(handle: Long, grantJsonUtf8: String): String?

    /** Maps to `sw_mobile_social_authorize_fetch_json(handle, request_json)`. */
    @JvmStatic
    external fun nativeSocialAuthorizeFetchJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_social_ingest_and_build_digest_prompt_json(handle, channel, raw_body)`. */
    @JvmStatic
    external fun nativeSocialIngestDigestPromptJson(
        handle: Long,
        channelUtf8: String,
        rawBodyUtf8: String
    ): String?

    /** Maps to `sw_mobile_social_panic_wipe(handle)`. */
    @JvmStatic
    external fun nativeSocialPanicWipeJson(handle: Long): String?

    /** Maps to `sw_mobile_pq_identity_get_or_create_json(handle)`. */
    @JvmStatic
    external fun nativePqIdentityGetOrCreateJson(handle: Long): String?

    /** Maps to `sw_mobile_pq_export_recovery_key_json(handle)`. */
    @JvmStatic
    external fun nativePqExportRecoveryKeyJson(handle: Long): String?

    /** Maps to `sw_mobile_pq_verify_recovery_key_json(swpq_key)`. */
    @JvmStatic
    external fun nativePqVerifyRecoveryKeyJson(swpqKeyUtf8: String): String?

    /** Maps to `sw_mobile_pq_recover_identity_json(handle, swpq_key)`. */
    @JvmStatic
    external fun nativePqRecoverIdentityJson(handle: Long, swpqKeyUtf8: String): String?

    /** Maps to `sw_mobile_pq_sign_challenge_json(handle, message, context)`. */
    @JvmStatic
    external fun nativePqSignChallengeJson(
        handle: Long,
        messageUtf8: String,
        contextUtf8: String?
    ): String?

    /** Maps to `sw_mobile_pq_verify_signature_json(vk_hex, message, context, sig_hex)`. */
    @JvmStatic
    external fun nativePqVerifySignatureJson(
        verifyingKeyHexUtf8: String,
        messageUtf8: String,
        contextUtf8: String?,
        signatureHexUtf8: String
    ): String?

    /** Maps to `sw_mobile_pq_seal_backup_json(handle, plaintext, aad_label)`. */
    @JvmStatic
    external fun nativePqSealBackupJson(
        handle: Long,
        plaintextUtf8: String,
        aadLabelUtf8: String?
    ): String?

    /** Maps to `sw_mobile_pq_open_backup_json(handle, envelope_json)`. */
    @JvmStatic
    external fun nativePqOpenBackupJson(handle: Long, envelopeJsonUtf8: String): String?

    /** Maps to `sw_mobile_pq_shred_identity_json(handle)`. */
    @JvmStatic
    external fun nativePqShredIdentityJson(handle: Long): String?

    /** Maps to `sw_mobile_build_capability_prompt_json(...)`. */
    @JvmStatic
    external fun nativeBuildCapabilityPromptJson(
        handle: Long,
        deviceServiceMapJsonOrNull: String?,
        appIdOrNull: String?
    ): String?

    /** Maps to `sw_mobile_set_kv_precision_json(...)`. */
    @JvmStatic
    external fun nativeSetKvPrecisionJson(handle: Long, precisionStrUtf8: String): String?

    /** Maps to `sw_mobile_list_default_app_scaffolds_json(...)`. */
    @JvmStatic
    external fun nativeListDefaultAppScaffoldsJson(handle: Long): String?

    /** Live POSIX dlopen + ARM64 HWCAP + Vulkan + NNAPI runtime capability probe. */
    @JvmStatic
    external fun nativeProbeRuntimeLibrariesJson(): String?

    /** Maps to `sw_mobile_benchmark_live_inference_json(...)`. */
    @JvmStatic
    external fun nativeBenchmarkLiveInferenceJson(
        handle: Long,
        kvPrecisionUtf8: String?,
        numTokens: Int
    ): String?

    /** Maps to `sw_mobile_run_verified_device_probe_json(handle, host_sensor_json_or_null)`. */
    @JvmStatic
    external fun nativeRunVerifiedDeviceProbeJson(
        handle: Long,
        hostSensorJsonOrNull: String?
    ): String?

    /** Maps to `sw_mobile_query_vault_records_json`. */
    @JvmStatic
    external fun nativeQueryVaultRecordsJson(handle: Long, requestJson: String): String?

    /** Maps to `sw_mobile_local_triggers_json`. */
    @JvmStatic
    external fun nativeLocalTriggersJson(handle: Long, requestJson: String): String?

    /** Maps to `sw_mobile_confirm_export_encrypted_backup_json`. */
    @JvmStatic
    external fun nativeConfirmExportEncryptedBackupJson(
        handle: Long,
        requestJson: String,
        proofJson: String
    ): String?

    /** Maps to `sw_mobile_user_prefs_json`. */
    @JvmStatic
    external fun nativeUserPrefsJson(handle: Long, requestJson: String): String?

    /** Maps to `sw_mobile_pq_split_shamir_json`. */
    @JvmStatic
    external fun nativePqSplitShamirJson(handle: Long, thresholdM: Int, totalN: Int): String?

    /** Maps to `sw_mobile_pq_decode_shamir_share_json`. */
    @JvmStatic
    external fun nativePqDecodeShamirShareJson(shareUtf8: String): String?

    /** Maps to `sw_mobile_pq_reconstruct_shamir_json`. */
    @JvmStatic
    external fun nativePqReconstructShamirJson(
        handle: Long,
        sharesJsonArray: String,
        persistToVault: Boolean
    ): String?

    /** Maps to `sw_mobile_workspace_verify_pq_chain_json`. */
    @JvmStatic
    external fun nativeWorkspaceVerifyPqChainJson(handle: Long, workspaceId: String): String?

    /** Maps to `sw_mobile_confirm_biometric_intent_json`. */
    @JvmStatic
    external fun nativeConfirmBiometricIntentJson(
        handle: Long,
        nonceUtf8: String,
        selectedOptionUtf8: String?,
        proofJsonUtf8: String
    ): String?

    /** Maps to `sw_mobile_rollback_chain_snapshot_json`. */
    @JvmStatic
    external fun nativeRollbackChainSnapshotJson(handle: Long, snapshotIdUtf8: String): String?

    /** Live OpenCL 1024f vector-add GPU compute smoke via dlopen (`libOpenCL.so` / `libOpenCL-pixel.so`). */
    @JvmStatic
    external fun nativeRunOpenClComputeSmokeJson(): String?

    /** Maps to `sw_mobile_install_default_app_scaffold_json(...)`. */
    @JvmStatic
    external fun nativeInstallDefaultAppScaffoldJson(
        handle: Long,
        scaffoldIdUtf8: String,
        seedDemoData: Boolean
    ): String?

    /** Maps to `sw_mobile_evolve_default_app_pathway_json(...)`. */
    @JvmStatic
    external fun nativeEvolveDefaultAppPathwayJson(
        handle: Long,
        scaffoldIdUtf8: String,
        pathwayIdUtf8: String
    ): String?

    /** Maps to `sw_mobile_edit_micro_app_direct_json(handle, app_id, patch_json)`. */
    @JvmStatic
    external fun nativeEditMicroAppDirectJson(
        handle: Long,
        appIdUtf8: String,
        patchJsonUtf8: String
    ): String?

    /** Maps to `sw_mobile_invisible_forces_scan_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeInvisibleForcesScanJson(
        handle: Long,
        requestJsonUtf8: String
    ): String?

    /** Maps to `sw_mobile_smart_coach_turn_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeSmartCoachTurnJson(
        handle: Long,
        requestJsonUtf8: String
    ): String?

    /** Maps to `sw_mobile_smart_coach_undo_json(handle, action_id_utf8)`. */
    @JvmStatic
    external fun nativeSmartCoachUndoJson(
        handle: Long,
        actionIdUtf8: String?
    ): String?

    /** Maps to `sw_mobile_cancel_active(SwMobileHandle* handle)` (`P1 #5` lock-free cancellation). */
    @JvmStatic
    external fun nativeCancelActive(handle: Long): Boolean

    /**
     * Maps to `sw_mobile_notify_lifecycle_urgent(SwMobileHandle* handle, uint8_t lifecycle_code, uint8_t thermal_code)`
     * (`P1 #5` lock-free urgent lifecycle/thermal signal).
     */
    @JvmStatic
    external fun nativeNotifyLifecycleUrgent(
        handle: Long,
        lifecycleCode: Int,
        thermalCode: Int
    ): Boolean

    /** Maps to `sw_mobile_destroy(SwMobileHandle* handle)`. */
    @JvmStatic
    external fun nativeDestroy(handle: Long)

    /** Maps to `sw_mobile_voice_command_v2(handle, transcript_utf8, active_app_id_utf8, on_token_v2, user_data)`. */
    @JvmStatic
    external fun nativeVoiceCommandV2(
        handle: Long,
        transcriptUtf8: String,
        activeAppIdUtf8: String?,
        callback: TokenStreamCallback?
    ): String?

    /** Maps to `sw_mobile_build_widget_action_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeBuildWidgetActionJson(requestJson: String): String?

    /** Maps to `sw_mobile_build_or_edit_micro_app_v2(handle, prompt_utf8, target_app_id_utf8, neural_bundle_json_utf8, on_token_v2, user_data)`. */
    @JvmStatic
    external fun nativeBuildOrEditMicroAppV2(
        handle: Long,
        promptUtf8: String,
        targetAppIdUtf8: String?,
        neuralBundleJsonUtf8: String?,
        callback: TokenStreamCallback?
    ): String?

    /** Maps to `sw_mobile_cancel_operation(SwMobileHandle* handle, uint64_t operation_id)`. */
    @JvmStatic
    external fun nativeCancelOperation(handle: Long, operationId: Long): Int

    /** Maps to `sw_mobile_record_network_outcome(SwMobileHandle* handle, const char* outcome_json_utf8)`. */
    @JvmStatic
    external fun nativeRecordNetworkOutcome(handle: Long, outcomeJson: String): String?

    /** Maps to `sw_mobile_set_debug_test_seams_json(SwMobileHandle* handle, bool allow_debug_seams)`. */
    @JvmStatic
    external fun nativeSetDebugTestSeamsJson(handle: Long, allow: Boolean): String?

    /**
     * Reads `TrafficStats.getUidTxBytes(Process.myUid())` and `getUidRxBytes(Process.myUid())`
     * directly inside C JNI (`from_os_kernel_reader = true`) and forwards to
     * `sw_mobile_poll_os_uid_socket_witness_json`.
     */
    @JvmStatic
    external fun nativePollOsUidSocketWitnessFromKernelJson(
        handle: Long,
        airGapHardLock: Boolean
    ): String?

    /**
     * Debug/test-only injected UID counter witness (`from_os_kernel_reader = false`) forwarding to
     * `sw_mobile_poll_os_uid_socket_witness_json` when `allow_debug_seams` is enabled.
     */
    @JvmStatic
    external fun nativePollOsUidSocketWitnessInjectedDebugJson(
        handle: Long,
        airGapHardLock: Boolean,
        uidTx: Long,
        uidRx: Long
    ): String?

    /**
     * Maps to `sw_mobile_evaluate_bounded_functiongemma_proposal_json`.
     * Evaluates a raw FunctionGemma proposal strictly outside the mobile trust boundary
     * (`max_calls = 1`, hard deny-list, zero side effects, deterministic approval descriptor).
     */
    @JvmStatic
    external fun nativeEvaluateBoundedFunctionGemmaProposalJson(
        handle: Long,
        rawModelOutputUtf8: String,
        userTranscriptUtf8: String?,
        activeAppPresent: Boolean
    ): String?

    /** Maps to `sw_mobile_commit_guarded_mutation_json` (Omni partial-mutation & stale-completion fence). */
    @JvmStatic
    external fun nativeCommitGuardedMutationJson(handle: Long, reqJsonUtf8: String): String?

    /** Maps to `sw_mobile_reconcile_mutation_checkpoints_json` (startup & on-demand crash reconciliation). */
    @JvmStatic
    external fun nativeReconcileMutationCheckpointsJson(handle: Long): String?

    /** Maps to `sw_mobile_propose_model_fallback_json` (explicit consent + role-specific fallback policy). */
    @JvmStatic
    external fun nativeProposeModelFallbackJson(handle: Long, reqJsonUtf8: String): String?

    /** Maps to `sw_mobile_notify_connectivity_transition_json` (preserve model & pending task offline/online). */
    @JvmStatic
    external fun nativeNotifyConnectivityTransitionJson(handle: Long, reqJsonUtf8: String): String?

    /** Maps to `sw_mobile_model_role_policy_json` (canonical P1 role-specific model policy). */
    @JvmStatic
    external fun nativeModelRolePolicyJson(handle: Long): String?

    /** Maps to `sw_mobile_airlock_sanitize_outbound_share(request_json_utf8)`. */
    @JvmStatic
    external fun nativeAirlockSanitizeOutboundShare(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_seeker_tx_preflight(request_json_utf8)`. */
    @JvmStatic
    external fun nativeSeekerTxPreflight(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_mesh_parse_pairing_uri(uri_utf8, unix_ms)`. */
    @JvmStatic
    external fun nativeMeshParsePairingUri(uriUtf8: String, unixMs: Long): String?

    /** Maps to `sw_mobile_pair_lan_node(handle, pairing_request_json_utf8)`. */
    @JvmStatic
    external fun nativePairLanNode(handle: Long, pairingRequestJsonUtf8: String): String?

    /** Maps to `sw_mobile_sign_mesh_poll_headers(handle, poll_request_json_utf8)`. */
    @JvmStatic
    external fun nativeSignMeshPollHeaders(handle: Long, pollRequestJson: String): String?

    /** Maps to `sw_mobile_decide_remote_approval(handle, decision_request_json_utf8)`. */
    @JvmStatic
    external fun nativeDecideRemoteApproval(handle: Long, decisionRequestJsonUtf8: String): String?

    /** Safe lock-free Kotlin wrapper cancelling any active native operation on [handle] (`P1 #5`). */
    fun cancelActiveOperation(handle: Long): Boolean {
        if (!isLoaded || handle == 0L) return false
        return try {
            nativeCancelActive(handle)
        } catch (_: UnsatisfiedLinkError) {
            false
        } catch (_: Throwable) {
            false
        }
    }

    /** Alias matching `SelfwareCoreJni.cancelActive(handle)` (`P0 #2` / `P1 #5`). */
    fun cancelActive(handle: Long): Boolean = cancelActiveOperation(handle)

    /**
     * Safe lock-free Kotlin wrapper signalling urgent lifecycle / thermal pressure directly to the
     * Rust handle without acquiring the client mutex (`P1 #5`).
     */
    const val URGENT_THERMAL_CODE_UNMEASURED: Int = 255

    /** Normalize an Android thermal code so `< 0` (`UNMEASURED = -1`) or `> 3` maps to `255` (`UNMEASURED`), never `0` (`NOMINAL`). */
    internal fun normalizeUrgentThermalWireCode(thermalCode: Int): Int =
        if (thermalCode in 0..3) thermalCode else URGENT_THERMAL_CODE_UNMEASURED

    /** Normalize a [MobileThermalLevel] for urgent FFI transport (`UNMEASURED` -> `255`, never `0`). */
    internal fun normalizeUrgentThermalWireCode(thermalLevel: MobileThermalLevel): Int =
        if (thermalLevel == MobileThermalLevel.UNMEASURED) {
            URGENT_THERMAL_CODE_UNMEASURED
        } else {
            normalizeUrgentThermalWireCode(thermalLevel.wireValue.toInt())
        }

    const val URGENT_LIFECYCLE_CODE_KEEP: Int = 255

    fun notifyLifecycleUrgent(
        handle: Long,
        lifecycleCode: Int,
        thermalCode: Int
    ): Boolean {
        if (!isLoaded || handle == 0L) return false
        val clampedLifecycle = if (lifecycleCode == URGENT_LIFECYCLE_CODE_KEEP) {
            URGENT_LIFECYCLE_CODE_KEEP
        } else {
            lifecycleCode.coerceIn(0, 3)
        }
        val wireThermal = normalizeUrgentThermalWireCode(thermalCode)
        return try {
            nativeNotifyLifecycleUrgent(handle, clampedLifecycle, wireThermal)
        } catch (_: UnsatisfiedLinkError) {
            false
        } catch (_: Throwable) {
            false
        }
    }

    fun notifyLifecycleUrgent(
        handle: Long,
        event: MobileLifecycleEvent,
        thermalLevel: MobileThermalLevel
    ): Boolean {
        if (!isLoaded || handle == 0L) return false
        val wireThermal = normalizeUrgentThermalWireCode(thermalLevel)
        return when (event) {
            MobileLifecycleEvent.FOREGROUND ->
                notifyLifecycleUrgent(handle = handle, lifecycleCode = 0, thermalCode = wireThermal)
            MobileLifecycleEvent.BACKGROUND ->
                notifyLifecycleUrgent(handle = handle, lifecycleCode = 2, thermalCode = wireThermal)
            MobileLifecycleEvent.MEMORY_WARNING -> {
                // Memory warning occurs while foregrounded or backgrounded: preempt active ops lock-free
                // and forward the live thermal wire code without clobbering foreground/background state.
                cancelActiveOperation(handle)
                runCatching { nativeCancelOperation(handle, 0L) }
                notifyLifecycleUrgent(
                    handle = handle,
                    lifecycleCode = URGENT_LIFECYCLE_CODE_KEEP,
                    thermalCode = wireThermal
                )
            }
            MobileLifecycleEvent.THERMAL_CHANGE -> {
                if (wireThermal == 3) {
                    cancelActiveOperation(handle)
                    runCatching { nativeCancelOperation(handle, 0L) }
                }
                notifyLifecycleUrgent(
                    handle = handle,
                    lifecycleCode = URGENT_LIFECYCLE_CODE_KEEP,
                    thermalCode = wireThermal
                )
            }
        }
    }

    const val MAX_AIRLOCK_PAYLOAD_BYTES: Int = 16 * 1024 * 1024

    private val TRACKING_QUERY_KEYS = setOf(
        "igsh", "igshid", "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid",
        "yclid", "twclid", "ttclid", "si", "s", "t", "ref_src", "ref_url"
    )

    private val SECRET_TOKEN_REGEX = Regex(
        """(sk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|swpq1[A-Za-z0-9]{24,}|(?i)(?:api[_-]?key|secret|token|password|authorization)\s*[:=]\s*['"]?[A-Za-z0-9._\-/+=]{12,}['"]?)"""
    )
    private val PEM_BLOCK_REGEX = Regex(
        """-----BEGIN [A-Z0-9 ]+-----[\s\S]*?-----END [A-Z0-9 ]+-----"""
    )
    private val EMAIL_REGEX = Regex(
        """\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b"""
    )
    private val SSN_REGEX = Regex(
        """\b\d{3}-\d{2}-\d{4}\b"""
    )
    private val PHONE_REGEX = Regex(
        """(?<!\d)(?:\+\d{1,3}[\s.-]?)?\(?\d{3}\)?[\s.-]\d{3}[\s.-]\d{4}(?!\d)"""
    )
    private val GPS_TEXT_REGEX = Regex(
        """(?i)(?:gps|coords?|coordinates?|lat(?:itude)?\s*[:=]?\s*)?\b-?\d{1,2}\.\d{4,}\s*,\s*-?\d{1,3}\.\d{4,}\b"""
    )
    private val URL_TOKEN_REGEX = Regex("""https?://[^\s<>"]+""")

    /**
     * Sanitizes an outbound or inbound share payload through `sw_mobile_airlock_sanitize_outbound_share`
     * when JNI is loaded, with a deterministic pure-Kotlin fallback for JVM unit tests.
     */
    fun sanitizeOutboundShare(
        text: String,
        stripExif: Boolean = true,
        stripUrlTrackers: Boolean = true,
        scrubPii: Boolean = true,
        blockOnSecrets: Boolean = true,
        attachmentBase64: String? = null
    ): AirlockShareReport {
        val utf8Len = text.toByteArray(StandardCharsets.UTF_8).size
        if (utf8Len > MAX_AIRLOCK_PAYLOAD_BYTES) {
            throw IllegalArgumentException("Airlock text exceeds 16 MiB cap ($utf8Len bytes)")
        }
        val cleanedAttachmentB64 = attachmentBase64?.trim()?.takeIf { it.isNotEmpty() }
        if (isLoaded) {
            val payload = JSONObject().apply {
                put("text", text)
                put("strip_exif", stripExif)
                put("strip_url_trackers", stripUrlTrackers)
                put("scrub_pii", scrubPii)
                put("block_on_secrets", blockOnSecrets)
                if (cleanedAttachmentB64 != null) {
                    put("attachment_base64", cleanedAttachmentB64)
                }
            }.toString()
            val raw = nativeAirlockSanitizeOutboundShare(payload)
                ?: error("sw_mobile_airlock_sanitize_outbound_share returned null")
            return SelfwareJsonParser.parseAirlockShareReport(raw)
        }
        return sanitizeOutboundSharePureKotlin(
            text = text,
            stripExif = stripExif,
            stripUrlTrackers = stripUrlTrackers,
            scrubPii = scrubPii,
            blockOnSecrets = blockOnSecrets,
            attachmentBase64 = cleanedAttachmentB64
        )
    }

    private fun sanitizeOutboundSharePureKotlin(
        text: String,
        stripExif: Boolean,
        stripUrlTrackers: Boolean,
        scrubPii: Boolean,
        blockOnSecrets: Boolean,
        attachmentBase64: String?
    ): AirlockShareReport {
        var working = text
        var secretsCount = 0
        var piiCount = 0
        var trackersCount = 0
        var exifCount = 0
        var attachmentStripFailed = false
        var sanitizedAttachmentB64: String? = null

        if (attachmentBase64 != null) {
            val rawBytes = try {
                Base64.getMimeDecoder().decode(attachmentBase64)
            } catch (err: IllegalArgumentException) {
                throw IllegalArgumentException("Invalid base64 attachment payload", err)
            }
            if (rawBytes.size > MAX_AIRLOCK_PAYLOAD_BYTES) {
                throw IllegalArgumentException("Airlock attachment exceeds 16 MiB cap (${rawBytes.size} bytes)")
            }
            if (stripExif && rawBytes.isNotEmpty()) {
                val stripped = stripJpegAppSegmentsPureKotlin(rawBytes)
                if (stripped != null) {
                    exifCount += stripped.second
                    sanitizedAttachmentB64 = Base64.getEncoder().encodeToString(stripped.first)
                } else {
                    attachmentStripFailed = true
                }
            } else {
                sanitizedAttachmentB64 = Base64.getEncoder().encodeToString(rawBytes)
            }
        }

        val pemMatches = PEM_BLOCK_REGEX.findAll(working).count()
        if (pemMatches > 0) {
            secretsCount += pemMatches
            working = PEM_BLOCK_REGEX.replace(working, "[REDACTED_PEM_KEY]")
        }

        if (stripUrlTrackers) {
            working = URL_TOKEN_REGEX.replace(working) { match ->
                val rawUrl = match.value
                val qIdx = rawUrl.indexOf('?')
                if (qIdx < 0) return@replace rawUrl
                val fragmentIdx = rawUrl.indexOf('#', qIdx)
                val base = rawUrl.substring(0, qIdx)
                val query = if (fragmentIdx >= 0) rawUrl.substring(qIdx + 1, fragmentIdx) else rawUrl.substring(qIdx + 1)
                val fragment = if (fragmentIdx >= 0) rawUrl.substring(fragmentIdx) else ""
                val kept = mutableListOf<String>()
                for (part in query.split('&')) {
                    if (part.isEmpty()) continue
                    val key = part.substringBefore('=').lowercase(Locale.US)
                    if (key.startsWith("utm_") || key in TRACKING_QUERY_KEYS) {
                        trackersCount += 1
                    } else {
                        kept.add(part)
                    }
                }
                if (kept.isEmpty()) "$base$fragment" else "$base?${kept.joinToString("&")}$fragment"
            }
        }

        if (stripExif) {
            val gpsMatches = GPS_TEXT_REGEX.findAll(working).count()
            if (gpsMatches > 0) {
                exifCount += gpsMatches
                working = GPS_TEXT_REGEX.replace(working, "[STRIPPED_GPS]")
            }
        }

        val secMatches = SECRET_TOKEN_REGEX.findAll(working).count()
        if (secMatches > 0) {
            secretsCount += secMatches
            working = SECRET_TOKEN_REGEX.replace(working, "[REDACTED_SECRET]")
        }

        if (scrubPii) {
            val emailHits = EMAIL_REGEX.findAll(working).count()
            if (emailHits > 0) {
                piiCount += emailHits
                working = EMAIL_REGEX.replace(working, "[REDACTED_EMAIL]")
            }
            val ssnHits = SSN_REGEX.findAll(working).count()
            if (ssnHits > 0) {
                piiCount += ssnHits
                working = SSN_REGEX.replace(working, "[REDACTED_SSN]")
            }
            val phoneHits = PHONE_REGEX.findAll(working).count()
            if (phoneHits > 0) {
                piiCount += phoneHits
                working = PHONE_REGEX.replace(working, "[REDACTED_PHONE]")
            }
        }

        val blocked = (blockOnSecrets && secretsCount > 0) || attachmentStripFailed
        val findings = mutableListOf<AirlockFinding>()
        if (attachmentStripFailed) {
            findings.add(AirlockFinding("corrupt_or_unsupported_attachment_container", 1, "Binary attachment could not be EXIF-stripped"))
        }
        if (secretsCount > 0) {
            findings.add(AirlockFinding("secret_or_key_detected", secretsCount, "Redacted $secretsCount secret/API key token(s)"))
        }
        if (exifCount > 0) {
            findings.add(AirlockFinding("exif_or_gps_stripped", exifCount, "Stripped $exifCount EXIF/GPS metadata item(s)"))
        }
        if (trackersCount > 0) {
            findings.add(AirlockFinding("url_trackers_stripped", trackersCount, "Stripped $trackersCount URL tracking query parameter(s)"))
        }
        if (piiCount > 0) {
            findings.add(AirlockFinding("pii_scrubbed", piiCount, "Scrubbed $piiCount inline PII token(s)"))
        }
        val haptic = if (blocked || exifCount > 0) {
            HapticTriggerSpec(pattern = "warning_double", intensity = 0.9, durationMs = 120)
        } else {
            null
        }
        val modified = working != text || (attachmentBase64 != null && sanitizedAttachmentB64 != attachmentBase64)
        return AirlockShareReport(
            sanitizedText = working,
            blocked = blocked,
            modified = modified,
            secretsRedacted = secretsCount,
            piiRedacted = piiCount,
            urlTrackersStripped = trackersCount,
            exifTagsStripped = exifCount,
            gpsTagsRemaining = if (attachmentStripFailed) 1 else 0,
            findings = findings,
            sanitizedAttachmentBase64 = sanitizedAttachmentB64,
            hapticTrigger = haptic
        )
    }

    private fun stripJpegAppSegmentsPureKotlin(bytes: ByteArray): Pair<ByteArray, Int>? {
        if (bytes.size < 4 || bytes[0] != 0xFF.toByte() || bytes[1] != 0xD8.toByte()) {
            return null
        }
        val out = ByteArrayOutputStream(bytes.size)
        out.write(0xFF)
        out.write(0xD8)
        var pos = 2
        var stripped = 0
        while (pos + 1 < bytes.size) {
            if (bytes[pos] != 0xFF.toByte()) return null
            while (pos < bytes.size && bytes[pos] == 0xFF.toByte()) pos++
            if (pos >= bytes.size) break
            val marker = bytes[pos].toInt() and 0xFF
            pos++
            if (marker == 0xD9) {
                out.write(0xFF)
                out.write(0xD9)
                return out.toByteArray() to stripped
            }
            if (marker == 0xDA) {
                out.write(0xFF)
                out.write(0xDA)
                out.write(bytes, pos, bytes.size - pos)
                return out.toByteArray() to stripped
            }
            if (pos + 1 >= bytes.size) return null
            val segLen = ((bytes[pos].toInt() and 0xFF) shl 8) or (bytes[pos + 1].toInt() and 0xFF)
            if (segLen < 2 || pos + segLen > bytes.size) return null
            val isExifOrComment = marker in 0xE1..0xEF || marker == 0xFE
            if (isExifOrComment) {
                stripped++
            } else {
                out.write(0xFF)
                out.write(marker)
                out.write(bytes, pos, segLen)
            }
            pos += segLen
        }
        return null
    }

    /**
     * Runs Solana MWA 2.0 offline transaction preflight via JNI or pure-Kotlin fallback in JVM tests.
     */
    fun seekerTxPreflight(requestJsonUtf8: String): SeekerTxPreflightReport {
        if (isLoaded) {
            val raw = nativeSeekerTxPreflight(requestJsonUtf8)
                ?: error("sw_mobile_seeker_tx_preflight returned null")
            return SelfwareJsonParser.parseSeekerTxPreflightReport(raw)
        }
        val root = JSONObject(requestJsonUtf8)
        val ixArr = root.optJSONArray("instructions") ?: JSONArray()
        val maxSafe = root.optLong("max_safe_allowance", 1_000_000_000_000L)
        val findings = mutableListOf<PreflightFinding>()
        for (i in 0 until ixArr.length()) {
            val ix = ixArr.getJSONObject(i)
            val kind = ix.optString("instruction_kind", "").lowercase(Locale.US)
            val prog = ix.optString("program_id", "")
            val amount = if (ix.has("amount") && !ix.isNull("amount")) ix.optLong("amount", 0L) else 0L
            if (kind == "setauthority" || kind == "set_authority" || kind == "assign") {
                findings.add(
                    PreflightFinding(
                        code = "authority_hijack",
                        severity = "block",
                        instructionIndex = i,
                        programId = prog.ifEmpty { null },
                        summary = "Blocked $kind ownership reassignment instruction"
                    )
                )
            } else if (kind == "approve" && (amount < 0L || amount >= Long.MAX_VALUE)) {
                findings.add(
                    PreflightFinding(
                        code = "unlimited_token_approve",
                        severity = "block",
                        instructionIndex = i,
                        programId = prog.ifEmpty { null },
                        summary = "Blocked unlimited SPL token Approve delegate drainer"
                    )
                )
            } else if (kind == "approve" && amount > maxSafe) {
                findings.add(
                    PreflightFinding(
                        code = "excessive_delegate_allowance",
                        severity = "warn",
                        instructionIndex = i,
                        programId = prog.ifEmpty { null },
                        summary = "Excessive SPL token Approve delegate allowance exceeds safe threshold"
                    )
                )
            }
        }
        val verdict = when {
            findings.any { it.severity == "block" } -> "block"
            findings.isNotEmpty() -> "warn"
            else -> "safe"
        }
        return SeekerTxPreflightReport(
            riskLevel = verdict,
            verdict = verdict,
            requiresExplicitBlock = verdict == "block",
            findings = findings,
            explanation = if (verdict == "safe") "Transaction passed offline Seeker preflight." else findings.joinToString("; ") { it.summary },
            hapticTrigger = if (verdict == "safe") null else HapticTriggerSpec("warning_double", 0.9, 120),
            decodedInstructionCount = ixArr.length(),
            securityVerdict = PreflightSecurityVerdict.fromStrictWire(verdict)
                ?: PreflightSecurityVerdict.UNKNOWN_BLOCKED
        )
    }

    /**
     * Deterministically builds and validates interactive widget `ActionDispatchRequest` JSON
     * via `sw_mobile_build_widget_action_json` when JNI is loaded, with an exact 1:1 pure-Kotlin
     * fallback for JVM unit tests (`P1 #7`).
     */
    fun buildWidgetActionJson(
        appId: String,
        actionId: String,
        expectedVersion: Int = 1,
        opGeneration: Long = 1L,
        widgetKind: String? = null,
        field: String? = null,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null
    ): String {
        val cleanAppId = appId.trim()
        val cleanActionId = actionId.trim()
        require(
            cleanAppId.isNotEmpty() &&
                cleanAppId.length <= 64 &&
                !cleanAppId.contains("..") &&
                !cleanAppId.contains('/') &&
                !cleanAppId.contains('\\')
        ) {
            "Invalid widget action app_id '$appId'"
        }
        require(cleanActionId.isNotEmpty() && cleanActionId.length <= 128) {
            "Invalid empty or oversized widget action_id"
        }
        require(expectedVersion >= 1) {
            "expected_version must be >= 1 (got $expectedVersion)"
        }
        require(opGeneration >= 1L) {
            "op_generation must be >= 1 (got $opGeneration)"
        }
        screenWidgetInputsPureKotlin(inputs)

        val sortedInputs = TreeMap<String, Any?>(inputs)
        val inputsJson = JSONObject()
        for ((k, v) in sortedInputs) {
            inputsJson.put(k, encodeDeterministicJsonValue(v))
        }

        val reqObj = JSONObject().apply {
            put("action_id", cleanActionId)
            put("app_id", cleanAppId)
            put("expected_version", expectedVersion)
            put("inputs", inputsJson)
            put("op_generation", opGeneration)
            if (!widgetKind.isNullOrBlank()) {
                put("widget_kind", widgetKind.trim())
            }
            if (!field.isNullOrBlank()) {
                put("field", field.trim())
            }
            if (searchQuery != null) {
                put("search_query", searchQuery)
            }
            if (activeTab != null) {
                put("active_tab", activeTab)
            }
        }
        val reqJson = toDeterministicSortedJsonString(reqObj)

        if (isLoaded) {
            val raw = nativeBuildWidgetActionJson(reqJson)
                ?: error("sw_mobile_build_widget_action_json returned null")
            val parsed = JSONObject(raw)
            if (parsed.has("ok") && !parsed.optBoolean("ok", true)) {
                throw IllegalStateException(
                    parsed.optString("error", "sw_mobile_build_widget_action_json rejected widget action")
                )
            }
            val payloadStr = when {
                parsed.has("action_payload_json") && !parsed.isNull("action_payload_json") ->
                    parsed.optString("action_payload_json")
                parsed.has("payload_json") && !parsed.isNull("payload_json") ->
                    parsed.optString("payload_json")
                parsed.optJSONObject("payload") != null ->
                    toDeterministicSortedJsonString(parsed.getJSONObject("payload"))
                parsed.optJSONObject("request") != null ->
                    toDeterministicSortedJsonString(parsed.getJSONObject("request"))
                parsed.has("action_id") -> toDeterministicSortedJsonString(parsed)
                else -> raw
            }
            return payloadStr
        }

        return reqJson
    }

    private fun screenWidgetInputsPureKotlin(inputs: Map<String, Any?>) {
        fun checkText(raw: String) {
            val lower = raw.lowercase(Locale.US)
            require(
                !lower.contains("169.254.169.254") &&
                    !lower.contains("100.100.100.200") &&
                    !lower.contains("fd00:ec2::254") &&
                    !lower.contains("metadata.google.internal")
            ) {
                "Blocked SSRF cloud metadata endpoint in widget action input"
            }
            require(!PEM_BLOCK_REGEX.containsMatchIn(raw)) {
                "Blocked raw PEM key block in widget action input"
            }
        }

        fun walk(value: Any?) {
            when (value) {
                null, JSONObject.NULL -> Unit
                is String -> checkText(value)
                is Map<*, *> -> {
                    for ((k, v) in value) {
                        if (k != null) checkText(k.toString())
                        walk(v)
                    }
                }
                is Iterable<*> -> value.forEach(::walk)
                is Array<*> -> value.forEach(::walk)
                else -> Unit
            }
        }

        for ((k, v) in inputs) {
            checkText(k)
            walk(v)
        }
    }

    private fun encodeDeterministicJsonValue(value: Any?): Any = when (value) {
        null, JSONObject.NULL -> JSONObject.NULL
        is Boolean, is Int, is Long, is Double, is Float, is String -> value
        is Map<*, *> -> {
            val sorted = TreeMap<String, Any?>()
            for ((k, v) in value) {
                if (k != null) sorted[k.toString()] = v
            }
            JSONObject().apply {
                for ((k, v) in sorted) {
                    put(k, encodeDeterministicJsonValue(v))
                }
            }
        }
        is Iterable<*> -> JSONArray().apply {
            for (item in value) put(encodeDeterministicJsonValue(item))
        }
        is Array<*> -> JSONArray().apply {
            for (item in value) put(encodeDeterministicJsonValue(item))
        }
        else -> value.toString()
    }

    private fun toDeterministicSortedJsonString(obj: JSONObject): String {
        val keys = obj.keys().asSequence().toList().sorted()
        val sb = StringBuilder()
        sb.append('{')
        keys.forEachIndexed { idx, key ->
            if (idx > 0) sb.append(',')
            sb.append(JSONObject.quote(key))
            sb.append(':')
            sb.append(formatDeterministicJsonElement(obj.opt(key)))
        }
        sb.append('}')
        return sb.toString()
    }

    private fun formatDeterministicJsonElement(value: Any?): String = when (value) {
        null, JSONObject.NULL -> "null"
        is JSONObject -> toDeterministicSortedJsonString(value)
        is JSONArray -> {
            val sb = StringBuilder()
            sb.append('[')
            for (i in 0 until value.length()) {
                if (i > 0) sb.append(',')
                sb.append(formatDeterministicJsonElement(value.opt(i)))
            }
            sb.append(']')
            sb.toString()
        }
        is String -> JSONObject.quote(value)
        is Boolean -> if (value) "true" else "false"
        is Number -> JSONObject.numberToString(value)
        else -> JSONObject.quote(value.toString())
    }

    /**
     * Parses and validates a `selfware://mesh/pair?...` URI via JNI or pure-Kotlin RFC 6238 fallback.
     * Enforces Strict LAN Only mode ([allowTailnet] = `false`) by default, rejecting `100.64.0.0/10`
     * Tailscale CGNAT and `*.ts.net` MagicDNS endpoints unless explicitly opted in.
     */
    fun meshParsePairingUri(
        uri: String,
        unixMs: Long = 0L,
        allowTailnet: Boolean = false
    ): MeshParsedPairingUri {
        if (isLoaded) {
            val raw = nativeMeshParsePairingUri(uri, unixMs)
                ?: error("sw_mobile_mesh_parse_pairing_uri returned null")
            val parsed = SelfwareJsonParser.parseMeshPairingUriReport(raw)
            if (!allowTailnet && DeviceMeshHubClient.isTailscaleEndpointHost(parsed.endpoint)) {
                throw IllegalStateException(
                    "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
                )
            }
            return parsed
        }
        val trimmed = uri.trim()
        val prefix = "selfware://mesh/pair?"
        require(trimmed.startsWith(prefix) && !trimmed.contains('#')) {
            "URI must start with $prefix and contain no fragments"
        }
        val params = mutableMapOf<String, String>()
        for (pair in trimmed.removePrefix(prefix).split('&')) {
            if (pair.isEmpty()) continue
            val idx = pair.indexOf('=')
            require(idx > 0) { "Malformed pairing URI query parameter" }
            val k = pair.substring(0, idx)
            require(!params.containsKey(k)) { "Duplicate pairing URI query parameter '$k'" }
            params[k] = pair.substring(idx + 1)
        }
        require(params["v"] == "1") { "Unsupported mesh pairing URI version" }
        val ep = URLDecoder.decode(params["ep"] ?: error("Missing 'ep'"), StandardCharsets.UTF_8.name())
            .trimEnd('/')
        val parsedUrl = URI(ep)
        val scheme = parsedUrl.scheme?.lowercase(Locale.US)
        require(scheme == "http" || scheme == "https") { "Mesh endpoint must use http or https" }
        require(parsedUrl.userInfo == null) { "Mesh endpoint must not embed credentials" }
        val host = (parsedUrl.host ?: error("Missing host")).trim('[', ']').lowercase(Locale.US)
        val isLoopback = host == "127.0.0.1" || host == "::1" || host == "localhost"
        val isPrivateLan = isPrivateIpv4Lan(host) ||
            ((host.endsWith(".ts.net") || host.endsWith(".local") || host.endsWith(".lan")) &&
                !host.startsWith(".") && !host.contains(".."))
        require(isLoopback || isPrivateLan) { "Mesh pairing endpoint '$host' is outside sovereign loopback/LAN boundary" }
        if (!allowTailnet && DeviceMeshHubClient.isTailscaleEndpointHost(ep)) {
            throw IllegalStateException(
                "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
            )
        }

        val pkHex = (params["pk"] ?: error("Missing 'pk'")).lowercase(Locale.US)
        val secHex = params["sec"] ?: error("Missing 'sec'")
        val fpHex = (params["fp"] ?: error("Missing 'fp'")).lowercase(Locale.US)
        val pkBytes = decodeHexExact(pkHex, 32)
        val secBytes = decodeHex(secHex)
        require(secBytes.size in 16..64 && secBytes.any { it.toInt() != 0 }) { "Invalid pairing secret" }
        val fullFp = sha256Hex(pkBytes)
        require(fpHex.length in 16..64 && fullFp.startsWith(fpHex)) { "Public key SHA-256 fingerprint mismatch" }
        val tlsFpHex = if (params.containsKey("tls_fp")) {
            PinnedTlsSocketFactory.normalizeSha256PinHexOrThrow(
                URLDecoder.decode(params["tls_fp"].orEmpty(), StandardCharsets.UTF_8.name())
            )
        } else {
            null
        }

        val effectiveMs = if (unixMs > 0L) unixMs else System.currentTimeMillis()
        val counter = (effectiveMs / 1000L) / 30L
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(secBytes, "HmacSHA256"))
        val digest = mac.doFinal(ByteBuffer.allocate(8).putLong(counter).array())
        val offset = digest[31].toInt() and 0x0f
        val binary = ((digest[offset].toInt() and 0x7f) shl 24) or
            ((digest[offset + 1].toInt() and 0xff) shl 16) or
            ((digest[offset + 2].toInt() and 0xff) shl 8) or
            (digest[offset + 3].toInt() and 0xff)
        val totp = String.format(Locale.US, "%06d", binary % 1_000_000)

        return MeshParsedPairingUri(
            version = 1,
            endpoint = ep,
            desktopPublicKeyHex = pkHex,
            fingerprint = fpHex,
            fingerprintVerified = true,
            privacyTier = if (isLoopback) "sovereign_loopback" else "private_lan_compute",
            totpCode = totp,
            timestampMs = effectiveMs,
            tlsCertFingerprintSha256Hex = tlsFpHex
        )
    }

    /**
     * Measured encoder-only JEPA next-step fallback (`0` decode tokens) used when native JNI is unavailable in JVM tests.
     */
    fun jepaSuggestNextStepsFallback(
        transcript: String,
        activeBundle: MicroAppBundle?,
        topK: Int = 4
    ): JepaPredictionReport {
        val startNs = System.nanoTime()
        val existingKinds = activeBundle?.ui?.distinctKinds().orEmpty()
        val candidates = if (activeBundle == null) {
            listOf(
                JepaNextStepSuggestion(
                    id = "create_migraine_tracker",
                    chipLabel = "Migraine tracker",
                    voicePrompt = "Become a private migraine tracker with pain slider 1 to 10 and 7-day trend chart",
                    rationale = "Start an encrypted symptom tracker on-device.",
                    confidence = 0.91,
                    energyScore = 0.09
                ),
                JepaNextStepSuggestion(
                    id = "create_pomodoro_coach",
                    chipLabel = "Pomodoro focus coach",
                    voicePrompt = "Become a Pomodoro focus coach with a 25 minute timer and daily goal progress",
                    rationale = "Launch an offline focus timer.",
                    confidence = 0.88,
                    energyScore = 0.12
                ),
                JepaNextStepSuggestion(
                    id = "create_budget_tracker",
                    chipLabel = "Private budget tracker",
                    voicePrompt = "Become a private budget and expense tracker with category breakdown bar chart",
                    rationale = "Track expenses privately with zero cloud sync.",
                    confidence = 0.85,
                    energyScore = 0.15
                ),
                JepaNextStepSuggestion(
                    id = "create_hydration_habit",
                    chipLabel = "Hydration streak",
                    voicePrompt = "Become a daily hydration and habit streak tracker with goal progress bar",
                    rationale = "Build a daily habit streak tracker.",
                    confidence = 0.83,
                    energyScore = 0.17
                )
            )
        } else {
            buildList {
                if (UiNodeKind.LineChart !in existingKinds) {
                    add(
                        JepaNextStepSuggestion(
                            id = "add_trend_line_chart",
                            chipLabel = "7-day trend chart",
                            voicePrompt = "Add a 7-day trend line chart to visualize recent patterns",
                            rationale = "Visualize trajectories across recent entries.",
                            confidence = 0.92,
                            energyScore = 0.08
                        )
                    )
                }
                if (UiNodeKind.Checklist !in existingKinds) {
                    add(
                        JepaNextStepSuggestion(
                            id = "add_checklist",
                            chipLabel = "Daily checklist",
                            voicePrompt = "Add a daily checklist to this app",
                            rationale = "Check off recurring items in one tap.",
                            confidence = 0.89,
                            energyScore = 0.11
                        )
                    )
                }
                if (UiNodeKind.Timer !in existingKinds) {
                    add(
                        JepaNextStepSuggestion(
                            id = "add_focus_timer",
                            chipLabel = "Focus timer",
                            voicePrompt = "Add a 15 minute timer to this app",
                            rationale = "Time intervals offline.",
                            confidence = 0.86,
                            energyScore = 0.14
                        )
                    )
                }
                if (UiNodeKind.SearchBar !in existingKinds) {
                    add(
                        JepaNextStepSuggestion(
                            id = "add_search_filter",
                            chipLabel = "Instant filter",
                            voicePrompt = "Add a search bar to filter records",
                            rationale = "Filter local records instantaneously.",
                            confidence = 0.84,
                            energyScore = 0.16
                        )
                    )
                }
                add(
                    JepaNextStepSuggestion(
                        id = "switch_dark_violet",
                        chipLabel = "Nocturnal violet theme",
                        voicePrompt = "Switch theme to dark violet",
                        rationale = "Morph accent palette with zero data loss.",
                        confidence = 0.80,
                        energyScore = 0.20
                    )
                )
            }
        }
        val selected = candidates.take(topK.coerceAtLeast(1))
        val elapsedUs = ((System.nanoTime() - startNs) / 1_000L).coerceAtLeast(1L)
        return JepaPredictionReport(
            suggestions = selected,
            speculativeVoiceAck = JepaNaturalVoicePlan(
                fullText = if (transcript.isBlank()) "Ready on-device." else "Got it, updating locally.",
                planningLatencyUs = elapsedUs
            ),
            encoderLatencyUs = elapsedUs,
            generatedTokens = 0,
            modelFootprintBytes = 0,
            neuralFusionUsed = false,
            latentDim = 128
        )
    }

    private fun isPrivateIpv4Lan(host: String): Boolean {
        val parts = host.split('.')
        if (parts.size != 4) return false
        val octets = parts.map { seg ->
            if (seg.isEmpty() || !seg.all { it in '0'..'9' }) return false
            seg.toIntOrNull() ?: return false
        }
        if (octets.any { it !in 0..255 }) return false
        if (octets[0] == 10) return true
        if (octets[0] == 192 && octets[1] == 168) return true
        if (octets[0] == 172 && octets[1] in 16..31) return true
        if (octets[0] == 100 && octets[1] in 64..127 && !(octets[1] == 100 && octets[2] == 100 && octets[3] == 200)) {
            return true
        }
        return false
    }

    private fun decodeHex(raw: String): ByteArray {
        val s = raw.trim()
        require(s.length % 2 == 0) { "Hex string must have even length" }
        return ByteArray(s.length / 2) { i ->
            val hi = Character.digit(s[i * 2], 16)
            val lo = Character.digit(s[i * 2 + 1], 16)
            require(hi >= 0 && lo >= 0) { "Invalid hex digit" }
            ((hi shl 4) or lo).toByte()
        }
    }

    private fun decodeHexExact(raw: String, expectedBytes: Int): ByteArray {
        val bytes = decodeHex(raw)
        require(bytes.size == expectedBytes) { "Expected $expectedBytes bytes, got ${bytes.size}" }
        return bytes
    }

    private fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        return digest.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xff) }
    }

    fun meshParsePairingUri(
        uri: String,
        unixMs: Long,
        dnsResolver: (String) -> Array<InetAddress>,
        allowTailnet: Boolean = false
    ): MeshParsedPairingUri {
        val parsed = meshParsePairingUri(uri, unixMs, allowTailnet = allowTailnet)
        val pinned = SovereignLanChannelValidator.resolveAndPinEndpoint(parsed.endpoint, dnsResolver)
        if (!allowTailnet && pinned.allResolvedAddresses.any { AirGapNetworkController.isTailscaleCgnatAddress(it) }) {
            throw IllegalStateException(
                "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
            )
        }
        return parsed.copy(
            privacyTier = if (pinned.isLoopback) "sovereign_loopback" else "private_lan_compute"
        )
    }

    /** Safe JNI-or-fallback helper listing all 3 persona profiles without requiring an active handle. */
    fun listPersonasOrFallback(): List<PersonaProfile> {
        if (!isLoaded) return SelfwarePersonaFallback.profiles
        return try {
            val raw = nativeListPersonasJson() ?: return SelfwarePersonaFallback.profiles
            SelfwareJsonParser.parsePersonasList(raw)
        } catch (_: UnsatisfiedLinkError) {
            SelfwarePersonaFallback.profiles
        } catch (_: Throwable) {
            SelfwarePersonaFallback.profiles
        }
    }

    /** Safe JNI-or-fallback helper rendering contextual persona copy even when native `.so` is absent. */
    fun renderPersonaCopyOrFallback(
        handle: Long = 0L,
        context: PersonaCopyContext,
        activePersona: PersonaId = SelfwarePersonaFallback.DEFAULT_PERSONA
    ): PersonaCopyOutput {
        if (!isLoaded) {
            return SelfwarePersonaFallback.renderCopy(context, activePersona)
        }
        val effectiveContext = if (handle == 0L && context.personaId == null) {
            context.copy(personaId = activePersona)
        } else {
            context
        }
        return try {
            val payload = SelfwareJsonParser.encodePersonaCopyContext(effectiveContext)
            val raw = nativeRenderPersonaCopyJson(handle, payload)
                ?: return SelfwarePersonaFallback.renderCopy(effectiveContext, activePersona)
            SelfwareJsonParser.parsePersonaCopyOutput(raw)
        } catch (_: UnsatisfiedLinkError) {
            SelfwarePersonaFallback.renderCopy(effectiveContext, activePersona)
        } catch (_: Throwable) {
            SelfwarePersonaFallback.renderCopy(effectiveContext, activePersona)
        }
    }
}

/**
 * Testable contract for mesh & cancellation FFI operations backed by [SelfwareSubstrateClient] in production
 * and deterministic fakes in JVM unit tests.
 */
interface MeshCoreBridge {
    fun cancelOperation(operationId: Long = 0L): Int

    fun pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware Android",
        platform: String = "android",
        timestampMs: Long = 0L,
        biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial? = null
    ): MeshPairHandshakeBundle

    fun pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware Android",
        platform: String = "android",
        timestampMs: Long = 0L,
        biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial? = null,
        allowTailnet: Boolean,
        trustedAttestationRootSpkiSha256Hex: Set<String>? = null
    ): MeshPairHandshakeBundle {
        val staged = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
            pairingUri = pairingUri,
            deviceId = deviceId,
            stagedAtMs = if (timestampMs > 0L) timestampMs else System.currentTimeMillis(),
            allowTailnet = allowTailnet
        )
        if (!allowTailnet && DeviceMeshHubClient.isTailscaleEndpointHost(staged.endpoint)) {
            throw IllegalStateException(
                "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
            )
        }
        val _ignoredRoots = trustedAttestationRootSpkiSha256Hex
        return pairLanNode(
            pairingUri = pairingUri,
            deviceId = deviceId,
            deviceName = deviceName,
            platform = platform,
            timestampMs = timestampMs,
            biometricKeyMaterial = biometricKeyMaterial
        )
    }

    fun signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: Long = 0L
    ): MeshSignedPollHeaders

    fun signMeshOffloadRequest(
        endpoint: String,
        deviceId: String,
        requestId: String,
        prompt: String,
        systemPrompt: String? = null,
        model: String? = null,
        maxTokens: Int? = null,
        temperature: Float? = null,
        timestampMs: Long = 0L
    ): MeshSignedOffloadRequest {
        throw UnsupportedOperationException("signMeshOffloadRequest not implemented by this MeshCoreBridge")
    }

    fun signMeshVaultSyncRequest(
        endpoint: String,
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: Long,
        encryptedSwmvBlob: ByteArray,
        timestampMs: Long = 0L
    ): MeshSignedVaultSyncRequest {
        throw UnsupportedOperationException("signMeshVaultSyncRequest not implemented by this MeshCoreBridge")
    }

    fun decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String? = null,
        timestampMs: Long = 0L,
        biometricChallengeNonce: String? = null,
        keyProvenance: StrongBoxKeystoreManager.KeyProvenance? = null,
        p256PublicKeyX963Hex: String? = null,
        p256PublicKeyDerHex: String? = null,
        p256SignatureDerHex: String? = null,
        attestationChainDerBase64: List<String> = emptyList(),
        ed25519BiometricPubkeyHex: String? = null,
        ed25519AssertionSigHex: String? = null
    ): MeshApprovalDecisionBundle

    fun decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String? = null,
        timestampMs: Long = 0L,
        biometricChallengeNonce: String? = null,
        keyProvenance: StrongBoxKeystoreManager.KeyProvenance? = null,
        p256PublicKeyX963Hex: String? = null,
        p256PublicKeyDerHex: String? = null,
        p256SignatureDerHex: String? = null,
        attestationChainDerBase64: List<String> = emptyList(),
        ed25519BiometricPubkeyHex: String? = null,
        ed25519AssertionSigHex: String? = null,
        approvalCardJson: String?
    ): MeshApprovalDecisionBundle {
        val _ignoredCardJson = approvalCardJson
        return decideRemoteApproval(
            approvalId = approvalId,
            payloadSha256 = payloadSha256,
            decision = decision,
            biometricModality = biometricModality,
            deviceId = deviceId,
            endpoint = endpoint,
            timestampMs = timestampMs,
            biometricChallengeNonce = biometricChallengeNonce,
            keyProvenance = keyProvenance,
            p256PublicKeyX963Hex = p256PublicKeyX963Hex,
            p256PublicKeyDerHex = p256PublicKeyDerHex,
            p256SignatureDerHex = p256SignatureDerHex,
            attestationChainDerBase64 = attestationChainDerBase64,
            ed25519BiometricPubkeyHex = ed25519BiometricPubkeyHex,
            ed25519AssertionSigHex = ed25519AssertionSigHex
        )
    }

    fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger?

    val ledgerDegraded: Boolean
        get() = false
}

/**
 * Abstracted hardware keystore backend used by [SelfwareSubstrateClient] so production Android
 * delegates 1:1 to [StrongBoxKeystoreManager] while Host-JNI & JVM conformance tests can supply
 * deterministic hardware key backends without Android `Context` mocks.
 */
interface SubstrateKeystoreBackend {
    fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult
    fun deleteVaultKey(): Boolean
    fun deleteSocialByoToken(): Boolean
    fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport
    val hardwareBiometricKeystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider?
        get() = null
}

class AndroidStrongBoxKeystoreBackend(
    private val keystoreManager: StrongBoxKeystoreManager
) : SubstrateKeystoreBackend {
    override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
        keystoreManager.loadOrCreateVaultKey32()

    override fun deleteVaultKey(): Boolean = keystoreManager.deleteVaultKey()

    override fun deleteSocialByoToken(): Boolean = keystoreManager.deleteSocialByoToken()

    override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport =
        keystoreManager.deleteAllHardwareKeysDetailed()

    override val hardwareBiometricKeystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider
        get() = keystoreManager.asHardwareBiometricKeystoreProvider()
}

/**
 * StrongBox-first -> Hardware TEE fallback key provisioner reporting honest key provenance
 * (`"strongbox_hardware"` vs `"tee_hardware"` vs `"software_untrusted_blocked"`, rejecting software
 * keys fail-closed for hardware-gated operations) (`P0 #3`).
 */
object AndroidHardwareBiometricKeyProvisioner {

    data class ProvisionedKeyAttempt<K>(
        val key: K,
        val securityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel,
        val insideSecureHardwareFallback: Boolean = false
    )

    data class VerifiedHardwareKeyResult<K>(
        val key: K,
        val honestProvenance: HonestKeystoreKeyProvenance,
        val fellBackFromStrongBoxToTee: Boolean
    ) {
        val provenanceWireLabel: String
            get() = honestProvenance.wireLabel
    }

    /**
     * Tries StrongBox key generation first when [strongBoxSupported] is true, falls back cleanly
     * to Hardware TEE on StrongBox/KeyMint unavailability, classifies honest provenance
     * (`"strongbox_hardware"` | `"tee_hardware"` | `"software_untrusted_blocked"`), and rejects
     * software keys fail-closed with [SecurityException] when [requireHardwareForGatedOperation] is true.
     */
    fun <K> generateWithStrongBoxFirstAndTeeFallback(
        operationName: String,
        strongBoxSupported: Boolean,
        requireHardwareForGatedOperation: Boolean = true,
        generateAttempt: (useStrongBox: Boolean) -> ProvisionedKeyAttempt<K>,
        onCleanupFailedStrongBoxAttempt: () -> Unit = {}
    ): VerifiedHardwareKeyResult<K> {
        var fellBackToTee = false
        val attempt: ProvisionedKeyAttempt<K> = if (strongBoxSupported) {
            try {
                generateAttempt(true)
            } catch (err: Throwable) {
                if (!StrongBoxKeystoreManager.shouldFallbackFromStrongBoxError(err, initialStrongBox = true)) {
                    throw err
                }
                runCatching { onCleanupFailedStrongBoxAttempt() }
                fellBackToTee = true
                generateAttempt(false)
            }
        } else {
            generateAttempt(false)
        }

        val honest = HonestKeystoreKeyProvenance.fromKeystoreSecurityLevel(
            securityLevel = attempt.securityLevel,
            insideSecureHardwareFallback = attempt.insideSecureHardwareFallback
        )
        if (requireHardwareForGatedOperation) {
            honest.requireTrustedHardwareOrThrow(operationName)
        }
        return VerifiedHardwareKeyResult(
            key = attempt.key,
            honestProvenance = honest,
            fellBackFromStrongBoxToTee = fellBackToTee
        )
    }
}

/**
 * Canonical P-256 (`secp256r1`) hardware ECDSA proof builder and local verifier matching Rust
 * `pq_identity::BiometricApprovalProof` (`selfware-biometric-intent:v2:...`) 1:1 (`P0 #3`).
 */
object HardwareBiometricIntentProofBuilder {
    const val BIOMETRIC_ALG_P256_ECDSA_SHA256: String = "p256_ecdsa_sha256"
    private const val MAX_FUTURE_SKEW_MS: Long = 5_000L
    private const val MAX_RECEIPT_AGE_MS: Long = 300_000L
    private const val UNIX_MS_DISCRIMINATOR: Long = 100_000_000_000L

    fun buildCanonicalIntentTranscript(
        intentKind: String,
        challengeNonce: String,
        payloadSha256: String,
        verifiedAtUnix: Long,
        canonicalHsmPosture: String
    ): String {
        val kind = intentKind.trim()
        val nonce = challengeNonce.trim()
        val digest = payloadSha256.trim().lowercase(Locale.US)
        val posture = canonicalHsmPosture.trim().lowercase(Locale.US)
        return "selfware-biometric-intent:v2:$kind:$nonce:$digest:$verifiedAtUnix:$posture"
    }

    fun signWithP256KeyPair(
        keyPair: KeyPair,
        challenge: BiometricIntentChallenge,
        provenance: HonestKeystoreKeyProvenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE,
        verifiedAtUnix: Long = System.currentTimeMillis()
    ): BiometricApprovalProofModel {
        provenance.requireTrustedOrDebugEnrolledRootOrThrow(challenge.intentKind)
        val ecPub = keyPair.public as? ECPublicKey
            ?: throw SecurityException("Biometric intent signing key must be an EC P-256 key")
        val pubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(ecPub)
        return signWithP256PrivateKey(
            privateKey = keyPair.private,
            publicKeyUncompressedHex = pubHex,
            challenge = challenge,
            provenance = provenance,
            verifiedAtUnix = verifiedAtUnix
        )
    }

    fun signWithP256PrivateKey(
        privateKey: PrivateKey,
        publicKeyUncompressedHex: String,
        challenge: BiometricIntentChallenge,
        provenance: HonestKeystoreKeyProvenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE,
        verifiedAtUnix: Long = System.currentTimeMillis()
    ): BiometricApprovalProofModel {
        provenance.requireTrustedOrDebugEnrolledRootOrThrow(challenge.intentKind)
        val cleanNonce = challenge.challengeNonce.trim()
        val cleanSha = challenge.payloadSha256.trim().lowercase(Locale.US)
        val canonicalPosture = provenance.rustHsmPosture
        val transcript = buildCanonicalIntentTranscript(
            intentKind = challenge.intentKind,
            challengeNonce = cleanNonce,
            payloadSha256 = cleanSha,
            verifiedAtUnix = verifiedAtUnix,
            canonicalHsmPosture = canonicalPosture
        )
        val signer = Signature.getInstance("SHA256withECDSA")
        signer.initSign(privateKey)
        val derSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(signer, transcript)
        val envelopeJson = JSONObject().apply {
            put("v", 2)
            put("algorithm", BIOMETRIC_ALG_P256_ECDSA_SHA256)
            put("public_key_hex", publicKeyUncompressedHex.trim().lowercase(Locale.US))
            put("intent_kind", challenge.intentKind.trim())
            put("signature_hex", derSigHex)
        }.toString()
        return BiometricApprovalProofModel(
            challengeNonce = cleanNonce,
            intentSha256 = cleanSha,
            hsmPosture = canonicalPosture,
            attestationPayload = envelopeJson,
            verifiedAtUnix = verifiedAtUnix
        )
    }

    fun verifyProofLocallyOrThrow(
        proof: BiometricApprovalProofModel,
        expectedIntentKind: String,
        expectedChallengeNonce: String,
        expectedPayloadSha256: String,
        expectedEnrolledPubkeyHex: String? = null,
        nowUnixMs: Long = System.currentTimeMillis()
    ): String {
        val canonicalPosture = HonestKeystoreKeyProvenance.canonicalizeTrustedRustHsmPostureOrNull(proof.hsmPosture)
            ?: throw SecurityException(
                "Rejected untrusted biometric hsm_posture '${proof.hsmPosture}' for '$expectedIntentKind'"
            )
        val cleanNonce = proof.challengeNonce.trim()
        if (cleanNonce.isEmpty() || cleanNonce != expectedChallengeNonce.trim()) {
            throw SecurityException(
                "Biometric proof challenge_nonce '$cleanNonce' mismatches issued challenge '${expectedChallengeNonce.trim()}'"
            )
        }
        val cleanSha = proof.intentSha256.trim().lowercase(Locale.US)
        if (!MeshWireValidator.isValidHex(cleanSha, 32) ||
            !MeshWireValidator.constantTimeHexEquals(cleanSha, expectedPayloadSha256)
        ) {
            throw SecurityException("Biometric proof intent_sha256 mismatches expected payload digest")
        }
        if (proof.verifiedAtUnix <= 0L) {
            throw SecurityException("Biometric proof verified_at_unix must be positive")
        }
        val normalizedTsMs = if (proof.verifiedAtUnix >= UNIX_MS_DISCRIMINATOR) {
            proof.verifiedAtUnix
        } else {
            Math.multiplyExact(proof.verifiedAtUnix, 1_000L)
        }
        if (normalizedTsMs > nowUnixMs + MAX_FUTURE_SKEW_MS) {
            throw SecurityException("Biometric proof timestamp ($normalizedTsMs) is in the future (> $nowUnixMs)")
        }
        if (nowUnixMs - normalizedTsMs > MAX_RECEIPT_AGE_MS) {
            throw SecurityException("Biometric proof timestamp ($normalizedTsMs) expired (now=$nowUnixMs)")
        }

        val env = try {
            JSONObject(proof.attestationPayload)
        } catch (err: Exception) {
            throw SecurityException("Biometric proof attestation_payload must be a signed v2 JSON envelope", err)
        }
        val alg = env.optString("algorithm", "").trim().lowercase(Locale.US)
        if (alg != BIOMETRIC_ALG_P256_ECDSA_SHA256) {
            throw SecurityException("Unsupported biometric proof algorithm '$alg' (expected '$BIOMETRIC_ALG_P256_ECDSA_SHA256')")
        }
        val envIntent = env.optString("intent_kind", "").trim()
        if (envIntent.isNotEmpty() && envIntent != expectedIntentKind.trim()) {
            throw SecurityException("Biometric proof intent_kind '$envIntent' != expected '${expectedIntentKind.trim()}'")
        }
        val pubHex = env.optString("public_key_hex", "").trim().lowercase(Locale.US)
        val pubBytes = MeshWireValidator.decodeHexOrNull(pubHex, 65)
            ?: throw SecurityException("Biometric proof missing valid 65-byte uncompressed P-256 public_key_hex")
        if (pubBytes[0] != 0x04.toByte()) {
            throw SecurityException("Biometric proof P-256 public_key_hex must use uncompressed 0x04 SEC1 encoding")
        }
        if (!expectedEnrolledPubkeyHex.isNullOrBlank() &&
            !MeshWireValidator.constantTimeHexEquals(pubHex, expectedEnrolledPubkeyHex)
        ) {
            throw SecurityException("Biometric proof P-256 public key mismatches enrolled hardware biometric key")
        }
        val sigHex = env.optString("signature_hex", "").trim().lowercase(Locale.US)
        val sigBytes = MeshWireValidator.decodeHexOrNull(sigHex)
            ?: throw SecurityException("Biometric proof missing valid DER hex signature_hex")
        val ecPubKey = decodeUncompressedP256PublicKey(pubBytes)
        val transcript = buildCanonicalIntentTranscript(
            intentKind = expectedIntentKind,
            challengeNonce = cleanNonce,
            payloadSha256 = cleanSha,
            verifiedAtUnix = proof.verifiedAtUnix,
            canonicalHsmPosture = canonicalPosture
        )
        val verified = try {
            val verifier = Signature.getInstance("SHA256withECDSA")
            verifier.initVerify(ecPubKey)
            verifier.update(transcript.toByteArray(StandardCharsets.UTF_8))
            verifier.verify(sigBytes)
        } catch (_: Exception) {
            false
        }
        if (!verified) {
            throw SecurityException("Hardware P-256 ECDSA signature verification failed for '$expectedIntentKind'")
        }
        return pubHex
    }

    fun decodeUncompressedP256PublicKey(uncompressed65: ByteArray): ECPublicKey {
        require(uncompressed65.size == 65 && uncompressed65[0] == 0x04.toByte()) {
            "Expected 65-byte uncompressed P-256 point"
        }
        val x = java.math.BigInteger(1, uncompressed65.copyOfRange(1, 33))
        val y = java.math.BigInteger(1, uncompressed65.copyOfRange(33, 65))
        val params = AlgorithmParameters.getInstance("EC")
        params.init(ECGenParameterSpec("secp256r1"))
        val ecSpec = params.getParameterSpec(ECParameterSpec::class.java)
        val pubSpec = ECPublicKeySpec(ECPoint(x, y), ecSpec)
        return KeyFactory.getInstance("EC").generatePublic(pubSpec) as ECPublicKey
    }
}

/**
 * Exhaustive enrollment & recovery transaction boundary stages (`v0.9.39 P0-1`).
 * Every forward boundary is WAL-protected and compensated atomically back to exact
 * pre-mutation state on fault; compensation failure latches durable repair mode.
 */
enum class AndroidEnrollmentTransactionStage {
    BEFORE_DURABLE_INTENT,
    AFTER_DURABLE_INTENT,
    AFTER_KEY_CREATION,
    AFTER_ATTESTATION,
    AFTER_KEYSTORE_PERSIST,
    DURING_VAULT_ROOT_ENROLL,
    DURING_VAULT_BIOMETRIC_CONFIRM,
    DURING_VAULT_READBACK,
    AFTER_ALIAS_SWITCH,
    DURING_COMPENSATION,
    DURING_FINAL_RECONCILIATION
}

/**
 * Explicit reason why the StrongBox/TEE biometric signing key entered a fail-closed
 * revoked/invalidated locked state (`v0.9.39 P0-2`).
 */
enum class AndroidBiometricRevocationReason(
    val wireCode: String,
    val userSummary: String
) {
    KEY_PERMANENTLY_INVALIDATED(
        wireCode = "key_permanently_invalidated",
        userSummary = "Hardware biometric key was permanently invalidated after an OS biometric change."
    ),
    KEYSTORE_ALIAS_DELETED(
        wireCode = "keystore_alias_deleted",
        userSummary = "Enrolled StrongBox/TEE Keystore alias was deleted or is no longer present."
    ),
    ATTESTATION_ABORTED_NETWORK_LOSS(
        wireCode = "attestation_aborted_network_loss",
        userSummary = "Hardware attestation ceremony aborted due to network or transport loss."
    ),
    BIOMETRIC_POSTURE_CHANGED(
        wireCode = "biometric_posture_changed",
        userSummary = "Hardware Keystore key material or security posture diverged from enrolled vault state."
    )
}

/**
 * Locked revocation state latched when hardware StrongBox/TEE keys are invalidated, deleted,
 * or aborted during attestation (`v0.9.39 P0-2`). Blocks all protected tool effects fail-closed.
 */
data class AndroidBiometricRevocationState(
    val locked: Boolean = false,
    val reason: AndroidBiometricRevocationReason? = null,
    val detail: String = "",
    val opGeneration: Long = 1L,
    val requiresExplicitReEnrollment: Boolean = locked,
    val blockedProtectedEffectsCount: Int = 0,
    val revokedAlias: String? = null,
    val latchedAtMs: Long = 0L
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("schema_version", 1)
        put("locked", locked)
        if (reason != null) put("reason", reason.wireCode)
        put("detail", detail)
        put("op_generation", opGeneration)
        put("requires_explicit_re_enrollment", requiresExplicitReEnrollment)
        put("blocked_protected_effects_count", blockedProtectedEffectsCount)
        if (!revokedAlias.isNullOrBlank()) put("revoked_alias", revokedAlias)
        put("latched_at_ms", latchedAtMs)
    }

    companion object {
        fun fromJsonStrict(obj: JSONObject): AndroidBiometricRevocationState {
            val schemaVersion = obj.optInt("schema_version", -1)
            if (schemaVersion != 1) {
                throw IllegalArgumentException("Unsupported revocation lock schema_version=$schemaVersion")
            }
            if (!obj.has("locked") || obj.isNull("locked")) {
                throw IllegalArgumentException("Missing required 'locked' field in revocation lock")
            }
            val locked = obj.getBoolean("locked")
            val rawReason = if (obj.has("reason") && !obj.isNull("reason")) {
                obj.optString("reason", "").trim().takeIf { it.isNotEmpty() }
            } else {
                null
            }
            val parsedReason = if (rawReason != null) {
                AndroidBiometricRevocationReason.entries.firstOrNull {
                    it.wireCode.equals(rawReason, ignoreCase = true) ||
                        it.name.equals(rawReason, ignoreCase = true)
                } ?: throw IllegalArgumentException("Unknown revocation reason '$rawReason'")
            } else {
                null
            }
            if (locked && parsedReason == null) {
                throw IllegalArgumentException("Locked revocation state missing valid 'reason'")
            }
            val opGen = obj.optLong("op_generation", -1L)
            if (opGen < 1L) {
                throw IllegalArgumentException("Invalid op_generation=$opGen in revocation lock")
            }
            val revokedAlias = if (obj.has("revoked_alias") && !obj.isNull("revoked_alias")) {
                obj.optString("revoked_alias", "").trim().takeIf { it.isNotEmpty() }
            } else {
                null
            }
            return AndroidBiometricRevocationState(
                locked = locked,
                reason = parsedReason,
                detail = obj.optString("detail", ""),
                opGeneration = opGen,
                requiresExplicitReEnrollment = obj.optBoolean("requires_explicit_re_enrollment", locked),
                blockedProtectedEffectsCount = obj.optInt("blocked_protected_effects_count", 0).coerceAtLeast(0),
                revokedAlias = revokedAlias,
                latchedAtMs = obj.optLong("latched_at_ms", 0L).coerceAtLeast(0L)
            )
        }
    }
}

/**
 * Atomic durable active biometric Keystore alias pointer persisted in `<vaultDir>/mesh_biometric_active_alias.json`.
 * Defaults to [StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS] when absent for backward compatibility.
 */
data class AndroidBiometricActiveAliasRecord(
    val schemaVersion: Int = 1,
    val activeAlias: String,
    val publicKeyUncompressedHex: String? = null,
    val opGeneration: Long = 1L,
    val updatedAtMs: Long = System.currentTimeMillis()
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("schema_version", schemaVersion)
        put("active_alias", activeAlias)
        if (!publicKeyUncompressedHex.isNullOrBlank()) {
            put("public_key_uncompressed_hex", publicKeyUncompressedHex.trim().lowercase(Locale.US))
        }
        put("op_generation", opGeneration)
        put("updated_at_ms", updatedAtMs)
    }

    companion object {
        private val VALID_ALIAS_REGEX = Regex("^[A-Za-z0-9._:-]+$")

        fun isValidAlias(alias: String): Boolean =
            alias.isNotBlank() && alias.length <= 256 && VALID_ALIAS_REGEX.matches(alias)

        fun fromJsonStrict(obj: JSONObject): AndroidBiometricActiveAliasRecord {
            val schemaVersion = obj.optInt("schema_version", -1)
            if (schemaVersion != 1) {
                throw IllegalArgumentException("Unsupported active alias pointer schema_version=$schemaVersion")
            }
            val alias = if (obj.has("active_alias") && !obj.isNull("active_alias")) {
                obj.optString("active_alias", "").trim()
            } else {
                ""
            }
            if (!isValidAlias(alias)) {
                throw IllegalArgumentException("Invalid or missing 'active_alias' in active alias pointer")
            }
            val pub = if (obj.has("public_key_uncompressed_hex") && !obj.isNull("public_key_uncompressed_hex")) {
                obj.optString("public_key_uncompressed_hex", "").trim().lowercase(Locale.US).takeIf { it.isNotEmpty() }
            } else {
                null
            }
            val opGen = obj.optLong("op_generation", -1L)
            if (opGen < 1L) {
                throw IllegalArgumentException("Invalid op_generation=$opGen in active alias pointer")
            }
            return AndroidBiometricActiveAliasRecord(
                schemaVersion = schemaVersion,
                activeAlias = alias,
                publicKeyUncompressedHex = pub,
                opGeneration = opGen,
                updatedAtMs = obj.optLong("updated_at_ms", 0L).coerceAtLeast(0L)
            )
        }
    }
}

/** Fail-closed typed read outcome for `android_enrollment_intent_wal.json` (symlinks/non-regular NEVER treated as Absent). */
sealed class AndroidWalReadOutcome {
    data object Absent : AndroidWalReadOutcome()
    data class Present(val record: AndroidEnrollmentWalRecord) : AndroidWalReadOutcome()
    data class UnsafeOrCorrupt(val errorCode: String, val detail: String) : AndroidWalReadOutcome()
}

/** Fail-closed typed read outcome for `mesh_biometric_active_alias.json` (Rule-5 sweep). */
sealed class AndroidActiveAliasReadOutcome {
    data object Absent : AndroidActiveAliasReadOutcome()
    data class Present(val record: AndroidBiometricActiveAliasRecord) : AndroidActiveAliasReadOutcome()
    data class UnsafeOrCorrupt(val errorCode: String, val detail: String) : AndroidActiveAliasReadOutcome()
}

/** Fail-closed typed read outcome for `mesh_biometric_revocation_lock.json` (Rule-5 sweep). */
sealed class AndroidRevocationLockReadOutcome {
    data object Absent : AndroidRevocationLockReadOutcome()
    data class Present(val state: AndroidBiometricRevocationState) : AndroidRevocationLockReadOutcome()
    data class UnsafeOrCorrupt(val errorCode: String, val detail: String) : AndroidRevocationLockReadOutcome()
}

/** Scoped confirmation-gated recovery reset categories (`Reset != Retry`). */
enum class AndroidRecoveryResetScope(val wireValue: String) {
    REVOKED_BIOMETRIC_KEY("revoked_biometric_key"),
    ENROLLMENT_REPAIR_STATE("enrollment_repair_state"),
    PENDING_ROLLBACK_RECOVERY("pending_rollback_recovery"),
    CLEAN_NOOP("clean_noop")
}

/** Structured outcome returned by [SelfwareSubstrateClient.confirmScopedRecoveryReset]. */
data class AndroidScopedRecoveryResetResult(
    val ok: Boolean,
    val scope: AndroidRecoveryResetScope,
    val confirmedByUser: Boolean,
    val opGeneration: Long,
    val protectedStateChanged: Boolean,
    val userWorkspaceDataPreserved: Boolean,
    val quarantinedArtifacts: List<String> = emptyList(),
    val retiredAliases: List<String> = emptyList(),
    val detail: String,
    val errorCode: String? = null
)

/**
 * Durable WAL record persisted to `<vaultDir>/android_enrollment_intent_wal.json` BEFORE
 * mutating AndroidKeyStore or native encrypted vault files (`v0.9.39 P0-1`).
 * Captures exact pre-mutation ciphertext bytes (AES-256-GCM SWMV v1 blobs) and versioned
 * active/staging aliases (`previousActiveAlias = A`, `stagingAlias = B`) — zero plaintext secrets.
 */
data class AndroidEnrollmentWalRecord(
    val schemaVersion: Int = 2,
    val txId: String,
    val enrollmentOpGeneration: Long,
    val stage: AndroidEnrollmentTransactionStage,
    val targetAlias: String,
    val previousActiveAlias: String = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
    val stagingAlias: String = targetAlias,
    val previousActiveAliasPointerExisted: Boolean = false,
    val previousActiveAliasPointerB64: String? = null,
    val previousActiveAliasPointerSha256: String? = null,
    val targetPubkeyHex: String,
    val targetDeviceId: String,
    val previousMeshBiometricExisted: Boolean,
    val previousMeshBiometricB64: String?,
    val previousMeshBiometricSha256: String?,
    val previousTrustedRootsExisted: Boolean,
    val previousTrustedRootsB64: String?,
    val previousTrustedRootsSha256: String?,
    val previousAttestationReceiptJson: String?,
    val previousEnrolledPubkeyHex: String?,
    val previousEnrolledDeviceId: String?,
    val previousEnrolledProvenanceWire: String?,
    val previousGoogleChainVerified: Boolean,
    val keyCreatedOrMutated: Boolean = false,
    val enrollmentRepairRequired: Boolean = false,
    val repairReason: String? = null,
    val createdAtMs: Long = System.currentTimeMillis(),
    val updatedAtMs: Long = createdAtMs
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("schema_version", schemaVersion)
        put("tx_id", txId)
        put("enrollment_op_generation", enrollmentOpGeneration)
        put("stage", stage.name)
        put("target_alias", targetAlias)
        put("previous_active_alias", previousActiveAlias)
        put("staging_alias", stagingAlias)
        put("previous_active_alias_pointer_existed", previousActiveAliasPointerExisted)
        if (previousActiveAliasPointerB64 != null) put("previous_active_alias_pointer_b64", previousActiveAliasPointerB64)
        if (previousActiveAliasPointerSha256 != null) put("previous_active_alias_pointer_sha256", previousActiveAliasPointerSha256)
        put("target_pubkey_hex", targetPubkeyHex)
        put("target_device_id", targetDeviceId)
        put("previous_mesh_biometric_existed", previousMeshBiometricExisted)
        if (previousMeshBiometricB64 != null) put("previous_mesh_biometric_b64", previousMeshBiometricB64)
        if (previousMeshBiometricSha256 != null) put("previous_mesh_biometric_sha256", previousMeshBiometricSha256)
        put("previous_trusted_roots_existed", previousTrustedRootsExisted)
        if (previousTrustedRootsB64 != null) put("previous_trusted_roots_b64", previousTrustedRootsB64)
        if (previousTrustedRootsSha256 != null) put("previous_trusted_roots_sha256", previousTrustedRootsSha256)
        if (previousAttestationReceiptJson != null) put("previous_attestation_receipt_json", previousAttestationReceiptJson)
        if (previousEnrolledPubkeyHex != null) put("previous_enrolled_pubkey_hex", previousEnrolledPubkeyHex)
        if (previousEnrolledDeviceId != null) put("previous_enrolled_device_id", previousEnrolledDeviceId)
        if (previousEnrolledProvenanceWire != null) put("previous_enrolled_provenance_wire", previousEnrolledProvenanceWire)
        put("previous_google_chain_verified", previousGoogleChainVerified)
        put("key_created_or_mutated", keyCreatedOrMutated)
        put("enrollment_repair_required", enrollmentRepairRequired)
        if (repairReason != null) put("repair_reason", repairReason)
        put("created_at_ms", createdAtMs)
        put("updated_at_ms", updatedAtMs)
    }

    companion object {
        fun fromJsonStrict(obj: JSONObject): AndroidEnrollmentWalRecord {
            val schemaVersion = obj.optInt("schema_version", -1)
            if (schemaVersion !in 1..2) {
                throw IllegalArgumentException("Unsupported enrollment WAL schema_version=$schemaVersion")
            }
            val txId = if (obj.has("tx_id") && !obj.isNull("tx_id")) {
                obj.optString("tx_id", "").trim()
            } else {
                ""
            }
            if (txId.isEmpty()) {
                throw IllegalArgumentException("Missing required 'tx_id' in enrollment WAL")
            }
            val opGen = obj.optLong("enrollment_op_generation", -1L)
            if (opGen < 1L) {
                throw IllegalArgumentException("Invalid enrollment_op_generation=$opGen in enrollment WAL")
            }
            val rawStage = if (obj.has("stage") && !obj.isNull("stage")) {
                obj.optString("stage", "").trim()
            } else {
                ""
            }
            if (rawStage.isEmpty()) {
                throw IllegalArgumentException("Missing required 'stage' in enrollment WAL")
            }
            val parsedStage = AndroidEnrollmentTransactionStage.valueOf(rawStage)
            fun optNullableStr(key: String): String? =
                if (obj.has(key) && !obj.isNull(key)) obj.optString(key, "").takeIf { it.isNotEmpty() } else null

            val targetAlias = optNullableStr("target_alias")
                ?: optNullableStr("staging_alias")
                ?: throw IllegalArgumentException("Missing required 'target_alias'/'staging_alias' in enrollment WAL")
            val stagingAlias = optNullableStr("staging_alias") ?: targetAlias
            val previousActiveAlias = optNullableStr("previous_active_alias")
                ?: StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
            val prevBioExisted = obj.optBoolean("previous_mesh_biometric_existed", false)
            val prevBioB64 = optNullableStr("previous_mesh_biometric_b64")
            if (prevBioExisted && prevBioB64 == null) {
                throw IllegalArgumentException("Enrollment WAL missing previous_mesh_biometric_b64")
            }
            val prevRootsExisted = obj.optBoolean("previous_trusted_roots_existed", false)
            val prevRootsB64 = optNullableStr("previous_trusted_roots_b64")
            if (prevRootsExisted && prevRootsB64 == null) {
                throw IllegalArgumentException("Enrollment WAL missing previous_trusted_roots_b64")
            }
            val prevPointerExisted = obj.optBoolean("previous_active_alias_pointer_existed", false)
            val prevPointerB64 = optNullableStr("previous_active_alias_pointer_b64")
            if (prevPointerExisted && prevPointerB64 == null) {
                throw IllegalArgumentException("Enrollment WAL missing previous_active_alias_pointer_b64")
            }
            return AndroidEnrollmentWalRecord(
                schemaVersion = schemaVersion,
                txId = txId,
                enrollmentOpGeneration = opGen,
                stage = parsedStage,
                targetAlias = targetAlias,
                previousActiveAlias = previousActiveAlias,
                stagingAlias = stagingAlias,
                previousActiveAliasPointerExisted = prevPointerExisted,
                previousActiveAliasPointerB64 = prevPointerB64,
                previousActiveAliasPointerSha256 = optNullableStr("previous_active_alias_pointer_sha256"),
                targetPubkeyHex = obj.optString("target_pubkey_hex", ""),
                targetDeviceId = obj.optString("target_device_id", ""),
                previousMeshBiometricExisted = prevBioExisted,
                previousMeshBiometricB64 = prevBioB64,
                previousMeshBiometricSha256 = optNullableStr("previous_mesh_biometric_sha256"),
                previousTrustedRootsExisted = prevRootsExisted,
                previousTrustedRootsB64 = prevRootsB64,
                previousTrustedRootsSha256 = optNullableStr("previous_trusted_roots_sha256"),
                previousAttestationReceiptJson = optNullableStr("previous_attestation_receipt_json"),
                previousEnrolledPubkeyHex = optNullableStr("previous_enrolled_pubkey_hex"),
                previousEnrolledDeviceId = optNullableStr("previous_enrolled_device_id"),
                previousEnrolledProvenanceWire = optNullableStr("previous_enrolled_provenance_wire"),
                previousGoogleChainVerified = obj.optBoolean("previous_google_chain_verified", false),
                keyCreatedOrMutated = obj.optBoolean("key_created_or_mutated", false),
                enrollmentRepairRequired = obj.optBoolean("enrollment_repair_required", false),
                repairReason = optNullableStr("repair_reason"),
                createdAtMs = obj.optLong("created_at_ms", 0L),
                updatedAtMs = obj.optLong("updated_at_ms", 0L)
            )
        }

        fun fromJson(obj: JSONObject): AndroidEnrollmentWalRecord = fromJsonStrict(obj)
    }
}

/**
 * Structured outcome returned by [SelfwareSubstrateClient.repairEnrollmentState] (`v0.9.39 P0-1`).
 */
data class AndroidEnrollmentRepairResult(
    val ok: Boolean,
    val repaired: Boolean,
    val enrollmentRepairRequired: Boolean,
    val restoredPreviousState: Boolean,
    val protectedStateChanged: Boolean,
    val opGeneration: Long,
    val walCleared: Boolean,
    val detail: String,
    val errorCode: String? = null
)

/**
 * Monotonic generation & concurrency ownership audit snapshot (`v0.9.39 P0-2`).
 */
data class AndroidEnrollmentGenerationAudit(
    val currentGeneration: Long,
    val lastCommittedGeneration: Long,
    val activeOwnerGeneration: Long,
    val maxConcurrentOwnersObserved: Int,
    val staleCompletionRejectedCount: Int,
    val generationHistory: List<Long>,
    val singleOwnerInvariantHeld: Boolean
)

/**
 * Durable WAL + exclusive transaction gate coordinating Android hardware biometric enrollment,
 * compensation, crash-relaunch WAL convergence, repair-latch fencing, monotonic generation
 * ownership, and revocation locking (`v0.9.39 P0-1` & `P0-2`).
 */
class AndroidEnrollmentTransactionCoordinator(
    private val vaultDir: File,
    private val currentObservedOpGeneration: () -> Long = { 1L },
    private val onGenerationObserved: (Long) -> Unit = {}
) {
    private val txLock = ReentrantLock()
    private val generationSeq = AtomicLong(1L)
    private val activeOwnerGeneration = AtomicLong(0L)
    private val lastCommittedGeneration = AtomicLong(0L)
    private val activeOwnersCount = AtomicInteger(0)
    private val maxConcurrentOwnersObserved = AtomicInteger(0)
    private val staleCompletionRejectedCounter = AtomicInteger(0)
    private val blockedProtectedAttemptsCounter = AtomicInteger(0)
    private val generationHistory = mutableListOf<Long>()

    val walFile: File
        get() = File(vaultDir, WAL_FILENAME)

    val activeAliasFile: File
        get() = File(vaultDir, ACTIVE_BIOMETRIC_ALIAS_FILENAME)

    val revocationLockFile: File
        get() = File(vaultDir, REVOCATION_LOCK_FILENAME)

    @Volatile
    var enrollmentRepairRequired: Boolean = false
        private set

    @Volatile
    var lastRepairReason: String? = null
        private set

    @Volatile
    var lastTransactionStage: AndroidEnrollmentTransactionStage? = null
        internal set

    @Volatile
    var lastFailureDetail: String? = null
        internal set

    @Volatile
    var revocationState: AndroidBiometricRevocationState = AndroidBiometricRevocationState()
        private set

    /** Strictly monotonic generation owned by enrollment / recovery / rollback transactions. */
    val enrollmentOpGeneration: Long
        get() = maxOf(generationSeq.get(), currentObservedOpGeneration()).coerceAtLeast(1L)

    val isBiometricKeyRevokedLocked: Boolean
        get() = revocationState.locked

    val staleCompletionRejectedCount: Int
        get() = staleCompletionRejectedCounter.get()

    val blockedProtectedEffectsCount: Int
        get() = blockedProtectedAttemptsCounter.get()

    fun syncGenerationAtLeast(observed: Long): Long {
        if (observed <= 0L) return enrollmentOpGeneration
        return generationSeq.updateAndGet { prev -> maxOf(prev, observed) }.coerceAtLeast(1L)
    }

    private fun allocateNextOwnerGenerationLocked(): Long {
        val next = maxOf(generationSeq.get(), currentObservedOpGeneration()) + 1L
        generationSeq.set(next)
        generationHistory.add(next)
        onGenerationObserved(next)
        return next
    }

    /** Allocates a monotonic generation under [txLock] for multi-phase suspending staged enrollment. */
    internal fun allocateStagedOperationGeneration(): Long = txLock.withLock {
        allocateNextOwnerGenerationLocked()
    }

    /**
     * Serializes enrollment, double taps, rollback-during-enrollment, and recovery-during-operation
     * under a strict exclusive [ReentrantLock] with exactly one operation owning each monotonic generation.
     */
    fun <T> withExclusiveOperationGeneration(
        operationLabel: String,
        syncObservedOpGeneration: Boolean = false,
        block: (ownerGeneration: Long) -> T
    ): T = txLock.withLock {
        val ownerGen = allocateNextOwnerGenerationLocked()
        val concurrent = activeOwnersCount.incrementAndGet()
        maxConcurrentOwnersObserved.updateAndGet { prev -> maxOf(prev, concurrent) }
        activeOwnerGeneration.set(ownerGen)
        if (syncObservedOpGeneration) {
            onGenerationObserved(ownerGen)
        }
        try {
            block(ownerGen)
        } finally {
            activeOwnerGeneration.compareAndSet(ownerGen, 0L)
            activeOwnersCount.decrementAndGet()
        }
    }

    /**
     * Verifies that [claimedGeneration] is still the sole active, non-stale generation before
     * committing state; throws `SecurityException("stale_completion_rejected: ...")` otherwise.
     */
    fun verifyAndCommitGenerationOwnership(
        claimedGeneration: Long,
        operationLabel: String
    ) {
        txLock.withLock {
            val currentGen = generationSeq.get()
            val activeOwner = activeOwnerGeneration.get()
            val lastCommitted = lastCommittedGeneration.get()
            if (claimedGeneration <= 0L ||
                claimedGeneration < currentGen ||
                claimedGeneration <= lastCommitted ||
                (activeOwner != 0L && activeOwner != claimedGeneration)
            ) {
                staleCompletionRejectedCounter.incrementAndGet()
                throw SecurityException(
                    "stale_completion_rejected: operation '$operationLabel' attempted commit at generation=$claimedGeneration (current=$currentGen, activeOwner=$activeOwner, lastCommitted=$lastCommitted)"
                )
            }
            lastCommittedGeneration.set(claimedGeneration)
        }
    }

    /**
     * Rejects any stale async completion claiming [claimedGeneration] older than the latest
     * monotonic generation or already superseded by a committed generation.
     */
    fun rejectIfStaleCompletion(
        claimedGeneration: Long,
        operationLabel: String
    ) {
        val currentGen = enrollmentOpGeneration
        val lastCommitted = lastCommittedGeneration.get()
        val activeOwner = activeOwnerGeneration.get()
        if (claimedGeneration <= 0L ||
            claimedGeneration < currentGen ||
            claimedGeneration <= lastCommitted ||
            (activeOwner != 0L && activeOwner != claimedGeneration)
        ) {
            staleCompletionRejectedCounter.incrementAndGet()
            throw SecurityException(
                "stale_completion_rejected: stale completion rejected for '$operationLabel' (claimed=$claimedGeneration, current=$currentGen, lastCommitted=$lastCommitted)"
            )
        }
    }

    fun getGenerationAudit(): AndroidEnrollmentGenerationAudit = txLock.withLock {
        val snapshot = generationHistory.toList()
        var strictlyIncreasing = true
        for (i in 1 until snapshot.size) {
            if (snapshot[i] <= snapshot[i - 1]) {
                strictlyIncreasing = false
                break
            }
        }
        AndroidEnrollmentGenerationAudit(
            currentGeneration = enrollmentOpGeneration,
            lastCommittedGeneration = lastCommittedGeneration.get(),
            activeOwnerGeneration = activeOwnerGeneration.get(),
            maxConcurrentOwnersObserved = maxConcurrentOwnersObserved.get(),
            staleCompletionRejectedCount = staleCompletionRejectedCounter.get(),
            generationHistory = snapshot,
            singleOwnerInvariantHeld = maxConcurrentOwnersObserved.get() <= 1 && strictlyIncreasing
        )
    }

    fun ensureProtectedOperationAllowed(operationName: String) {
        if (enrollmentRepairRequired) {
            blockedProtectedAttemptsCounter.incrementAndGet()
            throw SecurityException(
                "enrollment_repair_required: '$operationName' blocked until repairEnrollmentState() reconciles interrupted enrollment (${lastRepairReason ?: "compensation failed"})"
            )
        }
        val rev = revocationState
        if (rev.locked) {
            val count = blockedProtectedAttemptsCounter.incrementAndGet()
            val updated = rev.copy(blockedProtectedEffectsCount = count)
            revocationState = updated
            runCatching {
                val p = revocationLockFile.toPath()
                if (!Files.isSymbolicLink(p) && Files.isRegularFile(p, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                    writeRevocationLockAtomically(updated)
                }
            }
            throw SecurityException(
                "biometric_key_revoked_locked: '$operationName' blocked (${rev.reason?.wireCode ?: "revoked"}): ${rev.detail}"
            )
        }
    }

    fun readActiveAliasOutcome(): AndroidActiveAliasReadOutcome = readActiveAliasOutcome(vaultDir)

    /**
     * Resolves the current active biometric Keystore alias from `<vaultDir>/mesh_biometric_active_alias.json`,
     * defaulting to [StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS] when absent for backward compatibility,
     * and failing closed (latching `enrollmentRepairRequired`) if the pointer is a symlink, non-regular file, or corrupt JSON.
     */
    fun resolveActiveBiometricAliasOrThrow(): String {
        return when (val outcome = readActiveAliasOutcome()) {
            is AndroidActiveAliasReadOutcome.Absent -> StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
            is AndroidActiveAliasReadOutcome.Present -> outcome.record.activeAlias
            is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt -> {
                txLock.withLock {
                    enrollmentRepairRequired = true
                    lastRepairReason = "${outcome.errorCode}: ${outcome.detail}"
                    lastFailureDetail = lastRepairReason
                }
                throw SecurityException("${outcome.errorCode}: ${outcome.detail}")
            }
        }
    }

    fun writeActiveAliasAtomically(record: AndroidBiometricActiveAliasRecord) {
        writeActiveAliasAtomically(vaultDir, record)
    }

    fun deleteActiveAliasIfExists(): Boolean {
        val path = activeAliasFile.toPath()
        if (Files.isSymbolicLink(path)) {
            throw SecurityException("Refusing symbolic link at active biometric alias path during delete")
        }
        if (Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS) &&
            !Files.isRegularFile(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)
        ) {
            throw SecurityException("Refusing non-regular file at active biometric alias path during delete")
        }
        return Files.deleteIfExists(path)
    }

    /**
     * Validates `<vaultDir>/mesh_biometric_active_alias.json` on startup (Rule-5 sweep):
     * symlinks, non-regular files, or corrupt JSON fail closed by latching `enrollmentRepairRequired = true`.
     */
    fun reconcileStartupActiveAliasPointerIfUnsafe(): AndroidActiveAliasReadOutcome = txLock.withLock {
        val outcome = readActiveAliasOutcome()
        if (outcome is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt) {
            allocateNextOwnerGenerationLocked()
            enrollmentRepairRequired = true
            lastRepairReason = "${outcome.errorCode}: ${outcome.detail}"
            lastFailureDetail = lastRepairReason
        }
        outcome
    }

    fun readRevocationLockOutcome(): AndroidRevocationLockReadOutcome = readRevocationLockOutcome(vaultDir)

    fun writeRevocationLockAtomically(state: AndroidBiometricRevocationState) {
        writeJsonAtomicallyNoFollow(
            targetFile = revocationLockFile,
            jsonText = state.toJson().toString(),
            label = "biometric revocation lock"
        )
    }

    /**
     * Restores the durable `<vaultDir>/mesh_biometric_revocation_lock.json` on startup so force-close /
     * cold-reopen CANNOT bypass the required confirmed-reset acknowledgement after key invalidation.
     * Symlinks, non-regular files, or corrupt JSON fail closed by latching revocation + repair lock.
     */
    fun restoreDurableRevocationLockOnStartup(): AndroidRevocationLockReadOutcome = txLock.withLock {
        when (val outcome = readRevocationLockOutcome()) {
            is AndroidRevocationLockReadOutcome.Absent -> {
                outcome
            }
            is AndroidRevocationLockReadOutcome.Present -> {
                val persisted = outcome.state
                syncGenerationAtLeast(persisted.opGeneration)
                if (persisted.locked) {
                    revocationState = persisted
                    blockedProtectedAttemptsCounter.updateAndGet { prev ->
                        maxOf(prev, persisted.blockedProtectedEffectsCount)
                    }
                    lastFailureDetail = persisted.detail
                }
                outcome
            }
            is AndroidRevocationLockReadOutcome.UnsafeOrCorrupt -> {
                val gen = allocateNextOwnerGenerationLocked()
                val reasonDetail = "${outcome.errorCode}: ${outcome.detail}"
                revocationState = AndroidBiometricRevocationState(
                    locked = true,
                    reason = AndroidBiometricRevocationReason.BIOMETRIC_POSTURE_CHANGED,
                    detail = reasonDetail,
                    opGeneration = gen,
                    requiresExplicitReEnrollment = true,
                    blockedProtectedEffectsCount = blockedProtectedAttemptsCounter.get(),
                    latchedAtMs = System.currentTimeMillis()
                )
                enrollmentRepairRequired = true
                lastRepairReason = reasonDetail
                lastFailureDetail = reasonDetail
                outcome
            }
        }
    }

    fun latchRevocationLock(
        reason: AndroidBiometricRevocationReason,
        detail: String,
        revokedAlias: String? = null
    ): AndroidBiometricRevocationState = txLock.withLock {
        val gen = allocateNextOwnerGenerationLocked()
        val cleanDetail = detail.trim().ifEmpty { reason.userSummary }
        val resolvedRevokedAlias = revokedAlias?.trim()?.takeIf { it.isNotEmpty() }
            ?: when (val activeOutcome = readActiveAliasOutcome()) {
                is AndroidActiveAliasReadOutcome.Present -> activeOutcome.record.activeAlias
                else -> null
            }
        val next = AndroidBiometricRevocationState(
            locked = true,
            reason = reason,
            detail = cleanDetail,
            opGeneration = gen,
            requiresExplicitReEnrollment = true,
            blockedProtectedEffectsCount = blockedProtectedAttemptsCounter.get(),
            revokedAlias = resolvedRevokedAlias,
            latchedAtMs = System.currentTimeMillis()
        )
        revocationState = next
        lastFailureDetail = cleanDetail
        runCatching {
            writeRevocationLockAtomically(next)
        }.onFailure { err ->
            // Fail closed if durable lock file itself was tampered with (e.g. symlink planted).
            enrollmentRepairRequired = true
            lastRepairReason = "revocation_lock_persist_failed: ${err.message ?: err.javaClass.simpleName}"
            lastFailureDetail = lastRepairReason
        }
        next
    }

    fun clearRevocationLockAfterExplicitConfirmation(confirmedByUser: Boolean): Long {
        if (!confirmedByUser) {
            throw SecurityException(
                "revocation_reset_confirmation_required: explicit user confirmation is required before resetting a revoked hardware biometric enrollment."
            )
        }
        return txLock.withLock {
            val gen = allocateNextOwnerGenerationLocked()
            // Unlink or quarantine durable revocation lock ONLY after explicit confirmation (NOFOLLOW_LINKS).
            quarantineOrUnlinkPathNoFollow(revocationLockFile, gen, "revocation_lock")
            val tmpLock = File(vaultDir, ".${revocationLockFile.name}.tmp")
            runCatching {
                if (Files.isSymbolicLink(tmpLock.toPath()) ||
                    Files.isRegularFile(tmpLock.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS)
                ) {
                    Files.deleteIfExists(tmpLock.toPath())
                }
            }
            revocationState = AndroidBiometricRevocationState(
                locked = false,
                reason = null,
                detail = "",
                opGeneration = gen,
                requiresExplicitReEnrollment = false,
                blockedProtectedEffectsCount = blockedProtectedAttemptsCounter.get(),
                revokedAlias = null,
                latchedAtMs = 0L
            )
            // If repair latch was set solely due to an unsafe/corrupt revocation lock file and WAL + active alias are clean, clear it.
            val reasonSnap = lastRepairReason.orEmpty()
            if (enrollmentRepairRequired &&
                reasonSnap.startsWith("revocation_lock_") &&
                readWalOutcome() is AndroidWalReadOutcome.Absent &&
                readActiveAliasOutcome() !is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt
            ) {
                enrollmentRepairRequired = false
                lastRepairReason = null
            }
            lastFailureDetail = null
            gen
        }
    }

    fun capturePreMutationWal(
        txId: String = UUID.randomUUID().toString(),
        ownerGeneration: Long,
        targetAlias: String,
        targetPubkeyHex: String,
        targetDeviceId: String,
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider?,
        currentEnrolledPubkeyHex: String?,
        currentEnrolledDeviceId: String?,
        currentEnrolledProvenance: HonestKeystoreKeyProvenance?,
        currentGoogleChainVerified: Boolean,
        previousActiveAlias: String? = null,
        stagingAlias: String? = null
    ): AndroidEnrollmentWalRecord {
        val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
        val rootsFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
        val aliasFile = activeAliasFile

        val bioBytes = readRegularFileBytesStrictOrNull(bioFile)
        val rootsBytes = readRegularFileBytesStrictOrNull(rootsFile)
        val aliasPointerBytes = readRegularFileBytesStrictOrNull(aliasFile)
        val resolvedPreviousActiveAlias = previousActiveAlias?.trim()?.takeIf { it.isNotEmpty() }
            ?: resolveActiveBiometricAliasOrThrow()
        val resolvedStagingAlias = stagingAlias?.trim()?.takeIf { it.isNotEmpty() }
            ?: targetAlias.trim().ifEmpty { StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS }
        val receiptJson = runCatching {
            keystoreProvider?.loadPersistedAttestationReceiptOrNull()?.toJson()?.toString()
        }.getOrNull()

        val now = System.currentTimeMillis()
        return AndroidEnrollmentWalRecord(
            schemaVersion = 2,
            txId = txId,
            enrollmentOpGeneration = ownerGeneration,
            stage = AndroidEnrollmentTransactionStage.AFTER_DURABLE_INTENT,
            targetAlias = resolvedStagingAlias,
            previousActiveAlias = resolvedPreviousActiveAlias,
            stagingAlias = resolvedStagingAlias,
            previousActiveAliasPointerExisted = aliasPointerBytes != null,
            previousActiveAliasPointerB64 = aliasPointerBytes?.let { Base64.getEncoder().encodeToString(it) },
            previousActiveAliasPointerSha256 = aliasPointerBytes?.let { MeshWireValidator.sha256Hex(it) },
            targetPubkeyHex = targetPubkeyHex.trim().lowercase(Locale.US),
            targetDeviceId = targetDeviceId.trim(),
            previousMeshBiometricExisted = bioBytes != null,
            previousMeshBiometricB64 = bioBytes?.let { Base64.getEncoder().encodeToString(it) },
            previousMeshBiometricSha256 = bioBytes?.let { MeshWireValidator.sha256Hex(it) },
            previousTrustedRootsExisted = rootsBytes != null,
            previousTrustedRootsB64 = rootsBytes?.let { Base64.getEncoder().encodeToString(it) },
            previousTrustedRootsSha256 = rootsBytes?.let { MeshWireValidator.sha256Hex(it) },
            previousAttestationReceiptJson = receiptJson,
            previousEnrolledPubkeyHex = currentEnrolledPubkeyHex,
            previousEnrolledDeviceId = currentEnrolledDeviceId,
            previousEnrolledProvenanceWire = currentEnrolledProvenance?.wireLabel,
            previousGoogleChainVerified = currentGoogleChainVerified,
            keyCreatedOrMutated = false,
            enrollmentRepairRequired = false,
            repairReason = null,
            createdAtMs = now,
            updatedAtMs = now
        )
    }

    /**
     * Strictly typed, fail-closed WAL reader:
     * - Symlinks and non-regular files (directories/FIFOs/etc.) NEVER return [AndroidWalReadOutcome.Absent];
     *   they ALWAYS return [AndroidWalReadOutcome.UnsafeOrCorrupt] with `errorCode = "enrollment_wal_unsafe_path"`.
     * - Corrupt JSON or invalid schema returns [AndroidWalReadOutcome.UnsafeOrCorrupt] with `errorCode = "enrollment_wal_corrupted"`.
     */
    fun readWalOutcome(): AndroidWalReadOutcome {
        val dirPath = vaultDir.toPath()
        if (Files.isSymbolicLink(dirPath)) {
            return AndroidWalReadOutcome.UnsafeOrCorrupt(
                errorCode = "enrollment_wal_unsafe_path",
                detail = "Refusing symbolic link vault directory for enrollment WAL: ${vaultDir.name}"
            )
        }
        val path = walFile.toPath()
        if (Files.isSymbolicLink(path)) {
            return AndroidWalReadOutcome.UnsafeOrCorrupt(
                errorCode = "enrollment_wal_unsafe_path",
                detail = "Refusing symbolic link at enrollment WAL path: ${walFile.name}"
            )
        }
        if (!Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            return AndroidWalReadOutcome.Absent
        }
        if (!Files.isRegularFile(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            return AndroidWalReadOutcome.UnsafeOrCorrupt(
                errorCode = "enrollment_wal_unsafe_path",
                detail = "Enrollment WAL path is not a regular file: ${walFile.name}"
            )
        }
        return try {
            val text = String(Files.readAllBytes(path), StandardCharsets.UTF_8)
            if (text.isBlank()) {
                return AndroidWalReadOutcome.UnsafeOrCorrupt(
                    errorCode = "enrollment_wal_corrupted",
                    detail = "Enrollment WAL file is empty"
                )
            }
            val obj = JSONObject(text)
            AndroidWalReadOutcome.Present(AndroidEnrollmentWalRecord.fromJsonStrict(obj))
        } catch (err: Throwable) {
            AndroidWalReadOutcome.UnsafeOrCorrupt(
                errorCode = "enrollment_wal_corrupted",
                detail = "Enrollment WAL failed JSON/schema validation: ${err.message ?: err.javaClass.simpleName}"
            )
        }
    }

    fun writeWalRecordAtomically(record: AndroidEnrollmentWalRecord) {
        writeJsonAtomicallyNoFollow(
            targetFile = walFile,
            jsonText = record.toJson().toString(),
            label = "enrollment WAL"
        )
    }

    fun deleteWalIfExists(): Boolean {
        val path = walFile.toPath()
        if (Files.isSymbolicLink(path)) {
            throw SecurityException("Refusing symbolic link at enrollment WAL path during delete")
        }
        if (Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS) &&
            !Files.isRegularFile(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)
        ) {
            throw SecurityException("Refusing non-regular file at enrollment WAL path during delete")
        }
        return Files.deleteIfExists(path)
    }

    fun latchRepairRequired(walRecord: AndroidEnrollmentWalRecord, reason: String) {
        val updated = walRecord.copy(
            stage = AndroidEnrollmentTransactionStage.DURING_COMPENSATION,
            enrollmentRepairRequired = true,
            repairReason = reason,
            updatedAtMs = System.currentTimeMillis()
        )
        runCatching { writeWalRecordAtomically(updated) }
        enrollmentRepairRequired = true
        lastRepairReason = reason
        lastFailureDetail = reason
        lastTransactionStage = AndroidEnrollmentTransactionStage.DURING_COMPENSATION
    }

    internal fun clearRepairLatchAfterCompensation() {
        enrollmentRepairRequired = false
        lastRepairReason = null
    }

    fun restoreFilesFromWalRecord(
        wal: AndroidEnrollmentWalRecord,
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider?,
        restoreInMemory: (
            pubkeyHex: String?,
            deviceId: String?,
            provenance: HonestKeystoreKeyProvenance?,
            googleVerified: Boolean,
            restoredActiveAlias: String?
        ) -> Unit
    ) {
        val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
        val rootsFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)

        if (wal.previousMeshBiometricExisted) {
            val b64 = wal.previousMeshBiometricB64
                ?: throw IOException("Enrollment WAL missing previous_mesh_biometric_b64 snapshot")
            val restoredBytes = Base64.getDecoder().decode(b64)
            val expectedSha = wal.previousMeshBiometricSha256
            if (!expectedSha.isNullOrBlank()) {
                val actualSha = MeshWireValidator.sha256Hex(restoredBytes)
                if (!actualSha.equals(expectedSha, ignoreCase = true)) {
                    throw SecurityException(
                        "Enrollment WAL mesh_biometric.enc digest mismatch during compensation ($actualSha != $expectedSha)"
                    )
                }
            }
            writeVaultBlobAtomically(bioFile, restoredBytes)
        } else {
            deleteRegularFileNoFollow(bioFile)
        }

        if (wal.previousTrustedRootsExisted) {
            val b64 = wal.previousTrustedRootsB64
                ?: throw IOException("Enrollment WAL missing previous_trusted_roots_b64 snapshot")
            val restoredBytes = Base64.getDecoder().decode(b64)
            val expectedSha = wal.previousTrustedRootsSha256
            if (!expectedSha.isNullOrBlank()) {
                val actualSha = MeshWireValidator.sha256Hex(restoredBytes)
                if (!actualSha.equals(expectedSha, ignoreCase = true)) {
                    throw SecurityException(
                        "Enrollment WAL trusted_attestation_roots.enc digest mismatch during compensation ($actualSha != $expectedSha)"
                    )
                }
            }
            writeVaultBlobAtomically(rootsFile, restoredBytes)
        } else {
            deleteRegularFileNoFollow(rootsFile)
        }

        // Restore active-alias pointer back to exact pre-mutation state (key A) BEFORE touching Keystore.
        if (wal.previousActiveAliasPointerExisted) {
            val b64 = wal.previousActiveAliasPointerB64
                ?: throw IOException("Enrollment WAL missing previous_active_alias_pointer_b64 snapshot")
            val restoredBytes = Base64.getDecoder().decode(b64)
            val expectedSha = wal.previousActiveAliasPointerSha256
            if (!expectedSha.isNullOrBlank()) {
                val actualSha = MeshWireValidator.sha256Hex(restoredBytes)
                if (!actualSha.equals(expectedSha, ignoreCase = true)) {
                    throw SecurityException(
                        "Enrollment WAL mesh_biometric_active_alias.json digest mismatch during compensation ($actualSha != $expectedSha)"
                    )
                }
            }
            writeVaultBlobAtomically(activeAliasFile, restoredBytes)
        } else {
            deleteRegularFileNoFollow(activeAliasFile)
        }

        if (keystoreProvider != null) {
            if (wal.previousAttestationReceiptJson != null) {
                val parsedReceipt = runCatching {
                    StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt.fromJson(
                        JSONObject(wal.previousAttestationReceiptJson)
                    )
                }.getOrNull()
                if (parsedReceipt != null) {
                    keystoreProvider.savePersistedAttestationReceipt(parsedReceipt)
                } else {
                    keystoreProvider.clearPersistedAttestationReceipt()
                }
            } else {
                keystoreProvider.clearPersistedAttestationReceipt()
            }

            // P0 invariant: delete ONLY the distinct staging alias B! NEVER delete active alias A when B != A
            // or whenever a previous active key A existed.
            val candidateStaging = wal.stagingAlias.trim().ifEmpty { wal.targetAlias.trim() }
            val prevActive = wal.previousActiveAlias.trim()
            val stagingDistinctFromPrevious = candidateStaging.isNotEmpty() && candidateStaging != prevActive
            if (stagingDistinctFromPrevious) {
                keystoreProvider.deleteKeyEntryQuietly(candidateStaging)
            } else if (wal.keyCreatedOrMutated &&
                candidateStaging.isNotEmpty() &&
                wal.previousEnrolledPubkeyHex.isNullOrBlank() &&
                !wal.previousMeshBiometricExisted
            ) {
                keystoreProvider.deleteKeyEntryQuietly(candidateStaging)
            }
        }

        val prevProv = wal.previousEnrolledProvenanceWire?.let { wire ->
            HonestKeystoreKeyProvenance.entries.firstOrNull {
                it.wireLabel.equals(wire, ignoreCase = true) ||
                    it.rustHsmPosture.equals(wire, ignoreCase = true)
            }
        }
        val restoredAlias = if (!wal.previousEnrolledPubkeyHex.isNullOrBlank() || wal.previousMeshBiometricExisted) {
            wal.previousActiveAlias.trim().ifEmpty { StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS }
        } else {
            null
        }
        restoreInMemory(
            wal.previousEnrolledPubkeyHex,
            wal.previousEnrolledDeviceId,
            prevProv,
            wal.previousGoogleChainVerified,
            restoredAlias
        )
    }

    /**
     * Cold-open startup WAL convergence (`v0.9.39 P0-1`, P2 fail-closed):
     * - Unsafe/symlinked/non-regular/corrupt WAL ALWAYS fails closed and latches `enrollmentRepairRequired = true`
     *   (NEVER treated as Absent!).
     * - If an existing WAL already latched `enrollment_repair_required == true`, keeps repair mode
     *   latched across restarts so crash/retry loops NEVER mint new keys automatically.
     * - If an existing WAL reflects an interrupted in-flight transaction (`enrollment_repair_required == false`),
     *   converges vault + receipt + active-alias pointer cleanly back to the exact pre-mutation snapshot,
     *   deletes ONLY orphan staging alias B (retaining active key A), and clears the WAL.
     */
    fun reconcileStartupWalIfPresent(
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider?,
        restoreInMemory: (
            pubkeyHex: String?,
            deviceId: String?,
            provenance: HonestKeystoreKeyProvenance?,
            googleVerified: Boolean,
            restoredActiveAlias: String?
        ) -> Unit
    ): AndroidEnrollmentRepairResult? = txLock.withLock {
        val existingWal = when (val walOutcome = readWalOutcome()) {
            is AndroidWalReadOutcome.Absent -> return@withLock null
            is AndroidWalReadOutcome.UnsafeOrCorrupt -> {
                val gen = allocateNextOwnerGenerationLocked()
                enrollmentRepairRequired = true
                lastRepairReason = "${walOutcome.errorCode}: ${walOutcome.detail}"
                lastFailureDetail = lastRepairReason
                return@withLock AndroidEnrollmentRepairResult(
                    ok = false,
                    repaired = false,
                    enrollmentRepairRequired = true,
                    restoredPreviousState = false,
                    protectedStateChanged = false,
                    opGeneration = gen,
                    walCleared = false,
                    detail = lastRepairReason!!,
                    errorCode = walOutcome.errorCode
                )
            }
            is AndroidWalReadOutcome.Present -> walOutcome.record
        }

        syncGenerationAtLeast(existingWal.enrollmentOpGeneration)
        lastTransactionStage = existingWal.stage
        if (existingWal.enrollmentRepairRequired) {
            val gen = allocateNextOwnerGenerationLocked()
            enrollmentRepairRequired = true
            lastRepairReason = existingWal.repairReason ?: "Interrupted enrollment compensation requires repairEnrollmentState()"
            lastFailureDetail = lastRepairReason
            return@withLock AndroidEnrollmentRepairResult(
                ok = false,
                repaired = false,
                enrollmentRepairRequired = true,
                restoredPreviousState = false,
                protectedStateChanged = false,
                opGeneration = gen,
                walCleared = false,
                detail = lastRepairReason!!,
                errorCode = "enrollment_repair_required"
            )
        }

        val gen = allocateNextOwnerGenerationLocked()
        return@withLock try {
            restoreFilesFromWalRecord(existingWal, keystoreProvider, restoreInMemory)
            deleteWalIfExists()
            enrollmentRepairRequired = false
            lastRepairReason = null
            lastFailureDetail = null
            lastCommittedGeneration.set(gen)
            AndroidEnrollmentRepairResult(
                ok = true,
                repaired = true,
                enrollmentRepairRequired = false,
                restoredPreviousState = true,
                protectedStateChanged = true,
                opGeneration = gen,
                walCleared = true,
                detail = "Startup WAL convergence restored exact pre-mutation enrollment state from stage ${existingWal.stage.name} (gen $gen)."
            )
        } catch (err: Throwable) {
            val reason = "Startup WAL convergence failed: ${err.message}"
            latchRepairRequired(existingWal, reason)
            AndroidEnrollmentRepairResult(
                ok = false,
                repaired = false,
                enrollmentRepairRequired = true,
                restoredPreviousState = false,
                protectedStateChanged = false,
                opGeneration = gen,
                walCleared = false,
                detail = reason,
                errorCode = "enrollment_repair_required"
            )
        }
    }

    /**
     * Explicit non-destructive operator/UI repair path (`v0.9.39 P0-1`, P2 fail-closed) reconciling
     * a repair-latched or pending `android_enrollment_intent_wal.json` back to verified pre-mutation
     * state and unlocking enrollment. Refuses to clear the repair latch if the WAL, active-alias
     * pointer, or revocation lock file is a symlink, non-regular file, or corrupted JSON.
     */
    fun repairEnrollmentState(
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider?,
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null,
        restoreInMemory: (
            pubkeyHex: String?,
            deviceId: String?,
            provenance: HonestKeystoreKeyProvenance?,
            googleVerified: Boolean,
            restoredActiveAlias: String?
        ) -> Unit
    ): AndroidEnrollmentRepairResult = withExclusiveOperationGeneration("repair_enrollment_state") { ownerGen ->
        val existingWal = when (val walOutcome = readWalOutcome()) {
            is AndroidWalReadOutcome.UnsafeOrCorrupt -> {
                enrollmentRepairRequired = true
                lastRepairReason = "${walOutcome.errorCode}: ${walOutcome.detail}"
                lastFailureDetail = lastRepairReason
                return@withExclusiveOperationGeneration AndroidEnrollmentRepairResult(
                    ok = false,
                    repaired = false,
                    enrollmentRepairRequired = true,
                    restoredPreviousState = false,
                    protectedStateChanged = false,
                    opGeneration = ownerGen,
                    walCleared = false,
                    detail = lastRepairReason!!,
                    errorCode = walOutcome.errorCode
                )
            }
            is AndroidWalReadOutcome.Present -> walOutcome.record
            is AndroidWalReadOutcome.Absent -> null
        }

        if (existingWal == null) {
            // Rule-5 sweep: even when WAL is absent, verify active-alias pointer and revocation lock are safe!
            val aliasOutcome = readActiveAliasOutcome()
            if (aliasOutcome is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt) {
                enrollmentRepairRequired = true
                lastRepairReason = "${aliasOutcome.errorCode}: ${aliasOutcome.detail}"
                lastFailureDetail = lastRepairReason
                return@withExclusiveOperationGeneration AndroidEnrollmentRepairResult(
                    ok = false,
                    repaired = false,
                    enrollmentRepairRequired = true,
                    restoredPreviousState = false,
                    protectedStateChanged = false,
                    opGeneration = ownerGen,
                    walCleared = false,
                    detail = lastRepairReason!!,
                    errorCode = aliasOutcome.errorCode
                )
            }
            val revOutcome = readRevocationLockOutcome()
            if (revOutcome is AndroidRevocationLockReadOutcome.UnsafeOrCorrupt) {
                enrollmentRepairRequired = true
                lastRepairReason = "${revOutcome.errorCode}: ${revOutcome.detail}"
                lastFailureDetail = lastRepairReason
                return@withExclusiveOperationGeneration AndroidEnrollmentRepairResult(
                    ok = false,
                    repaired = false,
                    enrollmentRepairRequired = true,
                    restoredPreviousState = false,
                    protectedStateChanged = false,
                    opGeneration = ownerGen,
                    walCleared = false,
                    detail = lastRepairReason!!,
                    errorCode = revOutcome.errorCode
                )
            }
            val wasLatched = enrollmentRepairRequired
            enrollmentRepairRequired = false
            lastRepairReason = null
            lastFailureDetail = null
            verifyAndCommitGenerationOwnership(ownerGen, "repair_enrollment_state_noop")
            return@withExclusiveOperationGeneration AndroidEnrollmentRepairResult(
                ok = true,
                repaired = wasLatched,
                enrollmentRepairRequired = false,
                restoredPreviousState = false,
                protectedStateChanged = false,
                opGeneration = ownerGen,
                walCleared = true,
                detail = if (wasLatched) {
                    "Cleared enrollment repair latch (no pending WAL remained, gen $ownerGen)."
                } else {
                    "Enrollment state already clean; no pending WAL to repair (gen $ownerGen)."
                }
            )
        }

        try {
            lastTransactionStage = AndroidEnrollmentTransactionStage.DURING_COMPENSATION
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_COMPENSATION)
            restoreFilesFromWalRecord(existingWal, keystoreProvider, restoreInMemory)
            lastTransactionStage = AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION)
            verifyAndCommitGenerationOwnership(ownerGen, "repair_enrollment_state")
            deleteWalIfExists()
            enrollmentRepairRequired = false
            lastRepairReason = null
            lastFailureDetail = null
            AndroidEnrollmentRepairResult(
                ok = true,
                repaired = true,
                enrollmentRepairRequired = false,
                restoredPreviousState = true,
                protectedStateChanged = true,
                opGeneration = ownerGen,
                walCleared = true,
                detail = "Repaired interrupted enrollment from stage ${existingWal.stage.name} and restored pre-mutation vault state (gen $ownerGen)."
            )
        } catch (err: Throwable) {
            val reason = "Enrollment repair failed: ${err.message}"
            latchRepairRequired(existingWal, reason)
            AndroidEnrollmentRepairResult(
                ok = false,
                repaired = false,
                enrollmentRepairRequired = true,
                restoredPreviousState = false,
                protectedStateChanged = false,
                opGeneration = ownerGen,
                walCleared = false,
                detail = reason,
                errorCode = "enrollment_repair_required"
            )
        }
    }

    /**
     * Explicit confirmation-gated enrollment-state reset (`P3: Reset != Retry`):
     * Safely unlinks symlinked WAL/pointer (without touching symlink targets) or quarantines corrupt/unrecoverable
     * enrollment WAL & active-alias pointer into `.recovery_quarantine/`, deletes any orphan staging alias while
     * preserving active key A when valid and leaving ALL user workspace files & drafts untouched, clears the
     * enrollment repair latch, and advances `op_generation`.
     */
    fun confirmedResetEnrollmentState(
        confirmedByUser: Boolean,
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider?,
        restoreInMemory: (
            pubkeyHex: String?,
            deviceId: String?,
            provenance: HonestKeystoreKeyProvenance?,
            googleVerified: Boolean,
            restoredActiveAlias: String?
        ) -> Unit
    ): AndroidScopedRecoveryResetResult {
        if (!confirmedByUser) {
            throw SecurityException(
                "confirmed_recovery_reset_required: explicit user confirmation is required before resetting enrollment repair state."
            )
        }
        return withExclusiveOperationGeneration("confirmed_reset_enrollment_state") { ownerGen ->
            val quarantined = mutableListOf<String>()
            val retired = mutableListOf<String>()

            when (val walOutcome = readWalOutcome()) {
                is AndroidWalReadOutcome.Present -> {
                    val wal = walOutcome.record
                    val restoredCleanly = runCatching {
                        restoreFilesFromWalRecord(wal, keystoreProvider, restoreInMemory)
                    }.isSuccess
                    if (!restoredCleanly) {
                        val staging = wal.stagingAlias.trim().ifEmpty { wal.targetAlias.trim() }
                        val prevActive = wal.previousActiveAlias.trim()
                        if (keystoreProvider != null && staging.isNotEmpty() && staging != prevActive) {
                            keystoreProvider.deleteKeyEntryQuietly(staging)
                            retired.add(staging)
                        }
                    } else {
                        val staging = wal.stagingAlias.trim().ifEmpty { wal.targetAlias.trim() }
                        val prevActive = wal.previousActiveAlias.trim()
                        if (staging.isNotEmpty() && staging != prevActive) {
                            retired.add(staging)
                        }
                    }
                    quarantineOrUnlinkPathNoFollow(walFile, ownerGen, "enrollment_wal")?.let {
                        quarantined.add(it)
                    }
                }
                is AndroidWalReadOutcome.UnsafeOrCorrupt -> {
                    quarantineOrUnlinkPathNoFollow(walFile, ownerGen, "enrollment_wal")?.let {
                        quarantined.add(it)
                    }
                }
                is AndroidWalReadOutcome.Absent -> Unit
            }

            if (readActiveAliasOutcome() is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt) {
                quarantineOrUnlinkPathNoFollow(activeAliasFile, ownerGen, "active_alias")?.let {
                    quarantined.add(it)
                }
            }

            // Sweep orphan temporary WAL / active-alias temp files safely without following symlinks.
            for (tmp in listOf(
                File(vaultDir, ".${walFile.name}.tmp"),
                File(vaultDir, ".${activeAliasFile.name}.tmp")
            )) {
                runCatching {
                    val p = tmp.toPath()
                    if (Files.isSymbolicLink(p) || Files.isRegularFile(p, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                        Files.deleteIfExists(p)
                    }
                }
            }

            enrollmentRepairRequired = false
            lastRepairReason = null
            lastFailureDetail = null
            verifyAndCommitGenerationOwnership(ownerGen, "confirmed_reset_enrollment_state")

            AndroidScopedRecoveryResetResult(
                ok = true,
                scope = AndroidRecoveryResetScope.ENROLLMENT_REPAIR_STATE,
                confirmedByUser = true,
                opGeneration = ownerGen,
                protectedStateChanged = quarantined.isNotEmpty() || retired.isNotEmpty(),
                userWorkspaceDataPreserved = true,
                quarantinedArtifacts = quarantined,
                retiredAliases = retired,
                detail = "Completed confirmed enrollment-state reset (gen $ownerGen); quarantined=${quarantined.size}, retired_staging_aliases=${retired.size}, repair latch cleared, workspace files & drafts preserved."
            )
        }
    }

    /**
     * Safely removes a symlink (unlinking ONLY the symlink itself without touching its target) or moves a
     * corrupt regular file / directory into `<vaultDir>/.recovery_quarantine/` without following symlinks.
     */
    internal fun quarantineOrUnlinkPathNoFollow(
        targetFile: File,
        opGeneration: Long,
        label: String
    ): String? {
        val path = targetFile.toPath()
        if (Files.isSymbolicLink(path)) {
            Files.deleteIfExists(path)
            return "unlinked_symlink:${targetFile.name}"
        }
        if (!Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            return null
        }
        val quarantineDir = File(vaultDir, RECOVERY_QUARANTINE_DIRNAME)
        val qDirPath = quarantineDir.toPath()
        if (Files.isSymbolicLink(qDirPath)) {
            Files.deleteIfExists(qDirPath)
        }
        if (!Files.exists(qDirPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            Files.createDirectories(qDirPath)
        }
        val safeName = "${label}_${targetFile.name}.gen${opGeneration}_${System.nanoTime()}.quarantined"
        val destPath = File(quarantineDir, safeName).toPath()
        try {
            Files.move(
                path,
                destPath,
                java.nio.file.StandardCopyOption.REPLACE_EXISTING,
                java.nio.file.StandardCopyOption.ATOMIC_MOVE
            )
        } catch (_: java.nio.file.AtomicMoveNotSupportedException) {
            Files.move(
                path,
                destPath,
                java.nio.file.StandardCopyOption.REPLACE_EXISTING
            )
        }
        return "$RECOVERY_QUARANTINE_DIRNAME/$safeName"
    }

    private fun readRegularFileBytesStrictOrNull(file: File): ByteArray? {
        val path = file.toPath()
        if (Files.isSymbolicLink(path)) {
            throw SecurityException("Refusing symbolic link at vault file: ${file.name}")
        }
        if (!Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            return null
        }
        if (!Files.isRegularFile(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            throw SecurityException("Refusing non-regular vault file: ${file.name}")
        }
        return Files.readAllBytes(path)
    }

    private fun deleteRegularFileNoFollow(file: File) {
        val path = file.toPath()
        if (Files.isSymbolicLink(path)) {
            throw SecurityException("Refusing symbolic link during enrollment compensation: ${file.name}")
        }
        if (Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS) &&
            !Files.isRegularFile(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)
        ) {
            throw SecurityException("Refusing non-regular file during enrollment compensation: ${file.name}")
        }
        Files.deleteIfExists(path)
    }

    private fun writeJsonAtomicallyNoFollow(targetFile: File, jsonText: String, label: String) {
        writeVaultBytesAtomicallyNoFollow(
            vaultDir = vaultDir,
            targetFile = targetFile,
            bytes = jsonText.toByteArray(StandardCharsets.UTF_8),
            tmpPrefix = ".",
            tmpSuffix = ".tmp",
            label = label
        )
    }

    private fun writeVaultBlobAtomically(targetFile: File, bytes: ByteArray) {
        writeVaultBytesAtomicallyNoFollow(
            vaultDir = vaultDir,
            targetFile = targetFile,
            bytes = bytes,
            tmpPrefix = ".",
            tmpSuffix = ".walrestore.tmp",
            label = "enrollment compensation"
        )
    }

    companion object {
        const val WAL_FILENAME: String = "android_enrollment_intent_wal.json"
        const val ACTIVE_BIOMETRIC_ALIAS_FILENAME: String = "mesh_biometric_active_alias.json"
        const val REVOCATION_LOCK_FILENAME: String = "mesh_biometric_revocation_lock.json"
        const val RECOVERY_QUARANTINE_DIRNAME: String = ".recovery_quarantine"

        private val VERSIONED_ALIAS_SUFFIX_REGEX = Regex("_v\\d+_[0-9a-fA-F]{4,}$")

        /**
         * Allocates a globally distinct versioned Keystore staging alias (`B != A`) under `SELFWARE_ALIAS_PREFIX`,
         * e.g. `"design.selfware.substrate.mesh.biometric.p256.v1_v3_a1b2c3d4"`.
         */
        fun allocateVersionedStagingAlias(
            baseAlias: String = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            ownerGeneration: Long,
            txId: String = UUID.randomUUID().toString(),
            avoidAliases: Set<String> = emptySet()
        ): String {
            val cleanBase = baseAlias.trim()
                .ifEmpty { StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS }
                .replace(VERSIONED_ALIAS_SUFFIX_REGEX, "")
            val txPrefix = txId.replace("-", "").lowercase(Locale.US)
                .filter { it in '0'..'9' || it in 'a'..'f' }
                .take(8)
                .ifEmpty { UUID.randomUUID().toString().replace("-", "").take(8) }
            val gen = ownerGeneration.coerceAtLeast(1L)
            var candidate = "${cleanBase}_v${gen}_${txPrefix}"
            var attempt = 0
            while (candidate in avoidAliases) {
                attempt += 1
                val extra = UUID.randomUUID().toString().replace("-", "").take(6)
                candidate = "${cleanBase}_v${gen}_${txPrefix}${attempt}${extra}"
            }
            return candidate
        }

        fun readActiveAliasOutcome(vaultDir: File): AndroidActiveAliasReadOutcome {
            val dirPath = vaultDir.toPath()
            if (Files.isSymbolicLink(dirPath)) {
                return AndroidActiveAliasReadOutcome.UnsafeOrCorrupt(
                    errorCode = "active_alias_unsafe_path",
                    detail = "Refusing symbolic link vault directory for active biometric alias pointer: ${vaultDir.name}"
                )
            }
            val file = File(vaultDir, ACTIVE_BIOMETRIC_ALIAS_FILENAME)
            val path = file.toPath()
            if (Files.isSymbolicLink(path)) {
                return AndroidActiveAliasReadOutcome.UnsafeOrCorrupt(
                    errorCode = "active_alias_unsafe_path",
                    detail = "Refusing symbolic link at active biometric alias pointer: ${file.name}"
                )
            }
            if (!Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                return AndroidActiveAliasReadOutcome.Absent
            }
            if (!Files.isRegularFile(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                return AndroidActiveAliasReadOutcome.UnsafeOrCorrupt(
                    errorCode = "active_alias_unsafe_path",
                    detail = "Active biometric alias pointer is not a regular file: ${file.name}"
                )
            }
            return try {
                val text = String(Files.readAllBytes(path), StandardCharsets.UTF_8)
                if (text.isBlank()) {
                    return AndroidActiveAliasReadOutcome.UnsafeOrCorrupt(
                        errorCode = "active_alias_corrupted",
                        detail = "Active biometric alias pointer file is empty"
                    )
                }
                AndroidActiveAliasReadOutcome.Present(
                    AndroidBiometricActiveAliasRecord.fromJsonStrict(JSONObject(text))
                )
            } catch (err: Throwable) {
                AndroidActiveAliasReadOutcome.UnsafeOrCorrupt(
                    errorCode = "active_alias_corrupted",
                    detail = "Active biometric alias pointer failed JSON/schema validation: ${err.message ?: err.javaClass.simpleName}"
                )
            }
        }

        fun writeActiveAliasAtomically(vaultDir: File, record: AndroidBiometricActiveAliasRecord) {
            require(AndroidBiometricActiveAliasRecord.isValidAlias(record.activeAlias)) {
                "Invalid active biometric alias '${record.activeAlias}'"
            }
            writeVaultBytesAtomicallyNoFollow(
                vaultDir = vaultDir,
                targetFile = File(vaultDir, ACTIVE_BIOMETRIC_ALIAS_FILENAME),
                bytes = record.toJson().toString().toByteArray(StandardCharsets.UTF_8),
                tmpPrefix = ".",
                tmpSuffix = ".tmp",
                label = "active biometric alias pointer"
            )
        }

        fun readRevocationLockOutcome(vaultDir: File): AndroidRevocationLockReadOutcome {
            val dirPath = vaultDir.toPath()
            if (Files.isSymbolicLink(dirPath)) {
                return AndroidRevocationLockReadOutcome.UnsafeOrCorrupt(
                    errorCode = "revocation_lock_unsafe_path",
                    detail = "Refusing symbolic link vault directory for revocation lock: ${vaultDir.name}"
                )
            }
            val file = File(vaultDir, REVOCATION_LOCK_FILENAME)
            val path = file.toPath()
            if (Files.isSymbolicLink(path)) {
                return AndroidRevocationLockReadOutcome.UnsafeOrCorrupt(
                    errorCode = "revocation_lock_unsafe_path",
                    detail = "Refusing symbolic link at revocation lock path: ${file.name}"
                )
            }
            if (!Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                return AndroidRevocationLockReadOutcome.Absent
            }
            if (!Files.isRegularFile(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                return AndroidRevocationLockReadOutcome.UnsafeOrCorrupt(
                    errorCode = "revocation_lock_unsafe_path",
                    detail = "Revocation lock path is not a regular file: ${file.name}"
                )
            }
            return try {
                val text = String(Files.readAllBytes(path), StandardCharsets.UTF_8)
                if (text.isBlank()) {
                    return AndroidRevocationLockReadOutcome.UnsafeOrCorrupt(
                        errorCode = "revocation_lock_corrupted",
                        detail = "Revocation lock file is empty"
                    )
                }
                AndroidRevocationLockReadOutcome.Present(
                    AndroidBiometricRevocationState.fromJsonStrict(JSONObject(text))
                )
            } catch (err: Throwable) {
                AndroidRevocationLockReadOutcome.UnsafeOrCorrupt(
                    errorCode = "revocation_lock_corrupted",
                    detail = "Revocation lock failed JSON/schema validation: ${err.message ?: err.javaClass.simpleName}"
                )
            }
        }

        internal fun writeVaultBytesAtomicallyNoFollow(
            vaultDir: File,
            targetFile: File,
            bytes: ByteArray,
            tmpPrefix: String = ".",
            tmpSuffix: String = ".tmp",
            label: String
        ) {
            val parent = targetFile.parentFile ?: vaultDir
            val parentPath = parent.toPath()
            check(!Files.isSymbolicLink(parentPath)) {
                "Refusing symbolic link directory for $label"
            }
            if (!Files.exists(parentPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                Files.createDirectories(parentPath)
            }
            check(Files.isDirectory(parentPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                "Parent path is not a regular directory for $label"
            }
            val targetPath = targetFile.toPath()
            check(!Files.isSymbolicLink(targetPath)) {
                "Refusing symbolic link at $label path: ${targetFile.name}"
            }
            if (Files.exists(targetPath, java.nio.file.LinkOption.NOFOLLOW_LINKS) &&
                !Files.isRegularFile(targetPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)
            ) {
                throw SecurityException("Refusing non-regular file at $label path: ${targetFile.name}")
            }
            val tmpFile = File(parent, "$tmpPrefix${targetFile.name}$tmpSuffix")
            val tmpPath = tmpFile.toPath()
            check(!Files.isSymbolicLink(tmpPath)) {
                "Refusing symbolic link temporary $label path"
            }
            if (Files.exists(tmpPath, java.nio.file.LinkOption.NOFOLLOW_LINKS) &&
                !Files.isRegularFile(tmpPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)
            ) {
                throw SecurityException("Refusing non-regular temporary $label path: ${tmpFile.name}")
            }
            java.nio.channels.FileChannel.open(
                tmpPath,
                java.nio.file.StandardOpenOption.CREATE,
                java.nio.file.StandardOpenOption.WRITE,
                java.nio.file.StandardOpenOption.TRUNCATE_EXISTING,
                java.nio.file.LinkOption.NOFOLLOW_LINKS
            ).use { ch ->
                val buf = ByteBuffer.wrap(bytes)
                while (buf.hasRemaining()) {
                    ch.write(buf)
                }
                ch.force(true)
            }
            try {
                Files.move(
                    tmpPath,
                    targetPath,
                    java.nio.file.StandardCopyOption.REPLACE_EXISTING,
                    java.nio.file.StandardCopyOption.ATOMIC_MOVE
                )
            } catch (_: java.nio.file.AtomicMoveNotSupportedException) {
                Files.move(
                    tmpPath,
                    targetPath,
                    java.nio.file.StandardCopyOption.REPLACE_EXISTING
                )
            }
        }

        fun isKeyPermanentlyInvalidatedThrowable(err: Throwable?): Boolean {
            var cur = err
            var depth = 0
            while (cur != null && depth < 16) {
                val clsName = cur.javaClass.name
                val simpleName = cur.javaClass.simpleName
                if (clsName == "android.security.keystore.KeyPermanentlyInvalidatedException" ||
                    simpleName == "KeyPermanentlyInvalidatedException"
                ) {
                    return true
                }
                val isRealInvalidated = runCatching {
                    cur is android.security.keystore.KeyPermanentlyInvalidatedException
                }.getOrDefault(false)
                if (isRealInvalidated) return true
                cur = cur.cause
                depth++
            }
            return false
        }
    }
}


/**
 * Thread-safe high-level Kotlin client managing the lifetime of a native `SwMobileHandle*`.
 * Uses non-blocking reader refcounting so lock-free `cancelOperation` / `cancelActiveOperation`
 * and lifecycle background/memory notifications never block the Android UI thread behind active GGUF synthesis (`P1 #5`).
 */
class SelfwareSubstrateClient private constructor(
    val modelsDir: File,
    val vaultDir: File,
    private val keystoreBackend: SubstrateKeystoreBackend,
    val privacyMode: PrivacyMode,
    val maxContext: Int,
    val kvPrecision: KvPrecision,
    private val allowDeterministicJvmFallbackForTest: Boolean,
    private val forceJvmFallbackTwinForTest: Boolean = false,
    initialOsSocketInspector: OsSocketTrafficStatsInspector = OsSocketTrafficStatsInspector.DEFAULT
) : Closeable, MeshCoreBridge {

    constructor(
        modelsDir: File,
        vaultDir: File,
        keystoreManager: StrongBoxKeystoreManager,
        privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
        maxContext: Int = 4096,
        kvPrecision: KvPrecision = KvPrecision.ROTATED_Q4_0
    ) : this(
        modelsDir = modelsDir,
        vaultDir = vaultDir,
        keystoreBackend = AndroidStrongBoxKeystoreBackend(keystoreManager),
        privacyMode = privacyMode,
        maxContext = maxContext,
        kvPrecision = kvPrecision,
        allowDeterministicJvmFallbackForTest = false
    )

    private val lock = ReentrantLock()
    private val handleReleasedCondition = lock.newCondition()
    private var handle: Long = 0L
    private var activeCalls: Int = 0
    private var isDestroying: Boolean = false
    private val usingJvmFallbackCore: Boolean
    internal val isUsingJvmFallbackCore: Boolean
        get() = usingJvmFallbackCore

    @Volatile
    private var urgentRawHandle: Long = 0L

    private val nextOpSeq = AtomicLong(1L)
    private val activeCallbacks = ConcurrentHashMap<Long, AtomicBoolean>()

    private var activePersonaFallback: PersonaId = SelfwarePersonaFallback.DEFAULT_PERSONA
    private var modelsLoadedAttempted: Boolean = false
    private var lastLoadedModelsDir: File = modelsDir

    @Volatile
    var vaultWipedPendingReinit: Boolean = false
        private set

    @Volatile
    override var ledgerDegraded: Boolean = false
        private set

    /** True whenever a standalone `_rollback_wal.enc` or chain rollback journal requires recovery completion. */
    @Volatile
    var isRollbackRecoveryPending: Boolean = false
        private set

    @Volatile
    var biometricIntentSigner: BiometricIntentSigner? = null

    @Volatile
    private var _osSocketInspector: OsSocketTrafficStatsInspector = initialOsSocketInspector

    var osSocketInspector: OsSocketTrafficStatsInspector
        get() = _osSocketInspector
        set(value) {
            if (value !== OsSocketTrafficStatsInspector.DEFAULT) {
                enforceDebugOnlyTestEnrollmentGuard("osSocketInspector_override")
            }
            _osSocketInspector = value
        }

    @Volatile
    private var osWitnessUnmeasuredOverride: Boolean = false

    @Volatile
    private var osWitnessAirGapHardLockOverride: Boolean = (privacyMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)

    // Thread-safe leaf lock guarding the Air-Gap Hard Lock cumulative OS UID TX baseline state machine
    // and known non-cloud (private-LAN + loopback IPC) TX exclusion (`MB1(a)`).
    private val osWitnessBaselineLock = ReentrantLock()
    private var airGapLockBaselineUidTx: Long? = null
    private var lastAccountedPostLockUidTx: Long? = null
    private var lastWitnessedPostLockDeltaTx: Long? = null
    private var currentKnownLanBytesSent: Long = 0L
    private var currentKnownLoopbackBytesSent: Long = 0L
    private var preConnectBlockedLedgerLanBytesSent: Long = 0L
    private var lastAccountedLanAndLoopbackTxBytes: Long = 0L
    private var accumulatedPostLockCloudDeltaTx: Long = 0L
    private var osWitnessNonCloudSubtractionUsedInSession: Boolean = false
    private var osWitnessDiscontinuityInSession: Boolean = false

    @Volatile
    var enrolledBiometricPubkeyHex: String? = null
        private set

    @Volatile
    var enrolledBiometricDeviceId: String? = null
        private set

    @Volatile
    private var enrolledBiometricProvenance: HonestKeystoreKeyProvenance? = null

    @Volatile
    private var enrolledBiometricGoogleChainVerified: Boolean = false

    @Volatile
    internal var enrolledBiometricAlias: String? = null
        private set

    @Volatile
    private var enrolledAliasWasPresentInProvider: Boolean = false

    private val latestKnownAppVersions = java.util.concurrent.ConcurrentHashMap<String, Int>()
    private val cachedMicroApps = java.util.concurrent.ConcurrentHashMap<String, MicroAppBundle>()
    private val latestKnownOpGeneration = java.util.concurrent.atomic.AtomicLong(1L)

    /** Durable WAL + exclusive generation coordinator for enrollment, recovery, and revocation (`v0.9.39 P0-1/P0-2`). */
    val enrollmentCoordinator: AndroidEnrollmentTransactionCoordinator =
        AndroidEnrollmentTransactionCoordinator(
            vaultDir = vaultDir,
            currentObservedOpGeneration = { lastObservedOpGeneration }
        )

    /** True whenever an enrollment compensation failure latched repair mode (`v0.9.39 P0-1`). */
    val isEnrollmentRepairRequired: Boolean
        get() = enrollmentCoordinator.enrollmentRepairRequired

    /** True whenever hardware biometric key invalidation/deletion/abort latched revocation lock (`v0.9.39 P0-2`). */
    val isBiometricKeyRevokedLocked: Boolean
        get() = enrollmentCoordinator.isBiometricKeyRevokedLocked

    /** Live revocation lock posture & blocked-effect counter (`v0.9.39 P0-2`). */
    val biometricRevocationState: AndroidBiometricRevocationState
        get() = enrollmentCoordinator.revocationState

    /** Strictly monotonic generation owned by enrollment, rollback, and recovery transactions (`v0.9.39 P0-2`). */
    val enrollmentOpGeneration: Long
        get() = enrollmentCoordinator.enrollmentOpGeneration

    /** Current active hardware biometric Keystore alias resolved from `<vaultDir>/mesh_biometric_active_alias.json` (defaulting to `MESH_BIOMETRIC_KEY_ALIAS` when absent). */
    val activeBiometricKeyAlias: String
        get() = when (val outcome = enrollmentCoordinator.readActiveAliasOutcome()) {
            is AndroidActiveAliasReadOutcome.Present -> outcome.record.activeAlias
            is AndroidActiveAliasReadOutcome.Absent ->
                enrolledBiometricAlias?.takeIf { it.isNotBlank() }
                    ?: StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
            is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt ->
                enrolledBiometricAlias?.takeIf { it.isNotBlank() }
                    ?: StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
        }

    /** Fail-closed active biometric alias resolver; throws & latches repair if pointer is symlink/non-regular/corrupt. */
    fun resolveActiveBiometricAliasOrThrow(): String =
        enrollmentCoordinator.resolveActiveBiometricAliasOrThrow()

    /** Allocates a distinct versioned staging alias (`B != A`) for biometric key generation/rotation. */
    fun allocateVersionedStagingAlias(
        baseAlias: String = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
        ownerGeneration: Long = enrollmentOpGeneration + 1L,
        txId: String = UUID.randomUUID().toString(),
        extraAvoidAliases: Set<String> = emptySet()
    ): String {
        val currentActive = runCatching { resolveActiveBiometricAliasOrThrow() }
            .getOrDefault(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
        val avoid = linkedSetOf(
            currentActive,
            StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS
        ).apply {
            enrolledBiometricAlias?.takeIf { it.isNotBlank() }?.let { add(it) }
            addAll(extraAvoidAliases)
        }
        return AndroidEnrollmentTransactionCoordinator.allocateVersionedStagingAlias(
            baseAlias = baseAlias,
            ownerGeneration = ownerGeneration,
            txId = txId,
            avoidAliases = avoid
        )
    }

    /** Startup WAL convergence result if `android_enrollment_intent_wal.json` was present at open. */
    @Volatile
    var startupEnrollmentWalConvergence: AndroidEnrollmentRepairResult? = null
        private set

    private data class JvmFallbackAppRecord(
        val bundle: MicroAppBundle,
        val records: MutableList<Map<String, Any?>>,
        val stateValues: LinkedHashMap<String, String>,
        var dataRevision: Long
    )

    private data class JvmFallbackWorkspaceCommitSnapshot(
        val commitId: String,
        val parentCommitId: String?,
        val branch: String,
        val sequence: Long,
        val message: String,
        val files: LinkedHashMap<String, String>,
        val appSnapshots: LinkedHashMap<String, Pair<MicroAppBundle, Pair<List<Map<String, Any?>>, Map<String, String>>>>,
        val createdAtUnix: Long
    )

    private data class JvmFallbackWorkspaceRecord(
        val workspaceId: String,
        val description: String,
        var activeBranch: String = "main",
        val branches: LinkedHashMap<String, String?> = linkedMapOf("main" to null),
        val workingFiles: LinkedHashMap<String, String> = LinkedHashMap(),
        val linkedAppIds: LinkedHashSet<String> = LinkedHashSet(),
        val commitsById: LinkedHashMap<String, JvmFallbackWorkspaceCommitSnapshot> = LinkedHashMap(),
        var nextSeq: Long = 1L
    )

    // Deterministic JVM fallback state used ONLY when `allowDeterministicJvmFallbackForTest && !SelfwareCoreJni.isLoaded`.
    private val jvmFallbackLock = ReentrantLock()
    private fun newInitialJvmFallbackLedger(): PrivacyLedger = PrivacyLedger(
        privacyMode = privacyMode,
        airGapLocked = privacyMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY,
        cloudBytesSent = 0L,
        lanBytesSent = 0L,
        cloudBytesMeasured = false,
        lanBytesMeasured = false,
        securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED,
        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED,
        osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED,
        ledgerDegraded = false
    )
    private var jvmFallbackLedger = newInitialJvmFallbackLedger()
    private var jvmFallbackUidWitnessBaselineTx: Long? = null
    private var jvmFallbackUidWitnessLastTx: Long? = null
    private var jvmFallbackPqRootHex: String? = null
    private val jvmFallbackSealedBackups = LinkedHashMap<String, Pair<String, String>>()
    private val jvmIssuedChallenges = LinkedHashMap<String, BiometricIntentChallenge>()
    private val jvmConsumedNonces = HashSet<String>()
    private val jvmVerifiedGrants = LinkedHashMap<String, BiometricApprovalProofModel>()
    private val jvmFallbackApps = LinkedHashMap<String, JvmFallbackAppRecord>()
    private val jvmFallbackWorkspaces = LinkedHashMap<String, JvmFallbackWorkspaceRecord>()
    private var jvmFallbackActiveWorkspaceId: String? = null
    private var jvmFallbackOpGeneration: Long = 1L

    var strongBoxBacked: Boolean
        private set

    var keyProvenance: StrongBoxKeystoreManager.KeyProvenance
        private set

    var keystoreSecurityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel
        private set

    val honestKeyProvenance: HonestKeystoreKeyProvenance
        get() = HonestKeystoreKeyProvenance.fromKeyProvenance(keyProvenance)

    val honestKeyProvenanceLabel: String
        get() = honestKeyProvenance.wireLabel

    private val effectiveBiometricGateProvenance: HonestKeystoreKeyProvenance
        get() {
            val enrolled = enrolledBiometricProvenance
            if (enrolled != null && (enrolledBiometricGoogleChainVerified || design.selfware.substrate.BuildConfig.DEBUG)) {
                return enrolled
            }
            return honestKeyProvenance
        }

    init {
        if (initialOsSocketInspector !== OsSocketTrafficStatsInspector.DEFAULT) {
            enforceDebugOnlyTestEnrollmentGuard("osSocketInspector_override")
        }
        modelsDir.mkdirs()
        vaultDir.mkdirs()

        val wantsJvmFallback = forceJvmFallbackTwinForTest ||
            (!SelfwareCoreJni.isLoaded && allowDeterministicJvmFallbackForTest)
        enforceJvmFallbackDebugOnlyGuard(
            wantsJvmFallback = wantsJvmFallback,
            isNativeLoaded = SelfwareCoreJni.isLoaded
        )
        if (!forceJvmFallbackTwinForTest &&
            !SelfwareCoreJni.isLoaded &&
            (!allowDeterministicJvmFallbackForTest || SelfwareCoreJni.isHostJniRequired())
        ) {
            error("Native Rust core libselfware_mobile.so is not loaded: ${SelfwareCoreJni.loadError}")
        }
        usingJvmFallbackCore = forceJvmFallbackTwinForTest || !SelfwareCoreJni.isLoaded

        val provisioned = keystoreBackend.loadOrCreateVaultKey32()
        strongBoxBacked = provisioned.strongBoxBacked
        keyProvenance = provisioned.provenance
        keystoreSecurityLevel = provisioned.securityLevel
        try {
            require(provisioned.key32.size == StrongBoxKeystoreManager.VAULT_KEY_BYTES) {
                "Vault key must be 32 bytes."
            }
            if (!usingJvmFallbackCore) {
                handle = SelfwareCoreJni.nativeInit(
                    vaultDir = vaultDir.absolutePath,
                    deviceKey32 = provisioned.key32,
                    privacyMode = privacyMode.wireValue
                )
                check(handle != 0L) { "sw_mobile_init returned null handle (0)." }
                urgentRawHandle = handle
                AirGapTransferPolicyController.global.registerNativeHandle(handle)
                runCatching {
                    val ledgerRaw = SelfwareCoreJni.nativePrivacyLedgerJson(handle)
                    if (ledgerRaw != null) {
                        recordKnownOpGenerationFromRawJson(ledgerRaw)
                    }
                }
            } else {
                handle = -1L
                val persistedPqRoot = File(vaultDir, "pq_root_v2.enc")
                if (persistedPqRoot.isFile) {
                    runCatching {
                        val loaded = persistedPqRoot.readText(StandardCharsets.UTF_8).trim()
                        if (loaded.isNotEmpty()) {
                            jvmFallbackLock.withLock {
                                jvmFallbackPqRootHex = loaded
                            }
                        }
                    }
                }
                val persistedBackups = File(vaultDir, ".jvm_pq_backups.json")
                if (persistedBackups.isFile) {
                    runCatching {
                        val obj = JSONObject(persistedBackups.readText(StandardCharsets.UTF_8))
                        jvmFallbackLock.withLock {
                            for (k in obj.keys()) {
                                val item = obj.optJSONObject(k) ?: continue
                                jvmFallbackSealedBackups[k] =
                                    item.optString("fp", "") to item.optString("pt", "")
                            }
                        }
                    }
                }
            }
            enrollmentCoordinator.restoreDurableRevocationLockOnStartup()
            startupEnrollmentWalConvergence = enrollmentCoordinator.reconcileStartupWalIfPresent(
                keystoreProvider = keystoreBackend.hardwareBiometricKeystoreProvider
            ) { prevPub, prevDev, prevProv, prevGoogle, prevAlias ->
                restoreInMemoryBiometricEnrollmentState(
                    prevPub = prevPub,
                    prevDev = prevDev,
                    prevProv = prevProv,
                    prevGoogle = prevGoogle,
                    prevAlias = prevAlias
                )
            }
            enrollmentCoordinator.reconcileStartupActiveAliasPointerIfUnsafe()
            if (!isEnrollmentRepairRequired && !isBiometricKeyRevokedLocked) {
                tryAutoAdoptPersistedHardwareBiometricKeyAtOpen(provisioned.key32)
            }
        } finally {
            provisioned.zeroize()
        }
        tryAnchorInitialBaselineAtClientBirth()
    }

    private fun tryAnchorInitialBaselineAtClientBirth() {
        if (privacyMode != PrivacyMode.SOVEREIGN_DEVICE_ONLY) return
        val activeInspector = osSocketInspector
        val usingDefaultKernelReader = (activeInspector === OsSocketTrafficStatsInspector.DEFAULT)
        if (!usingDefaultKernelReader) {
            enforceDebugOnlyTestEnrollmentGuard("osSocketInspector_override")
        }
        val snap = try {
            activeInspector.inspectUidTrafficStats()
        } catch (err: RuntimeException) {
            WitnessDiagnosticLogger.recordDowngrade(
                "SelfwareSubstrateClient.tryAnchorInitialBaselineAtClientBirth.inspect",
                err
            )
            OsSocketWitnessSnapshot.UNSUPPORTED
        }
        if (snap.isValidTxWitness) {
            osWitnessBaselineLock.withLock {
                airGapLockBaselineUidTx = snap.uidTxBytes
                lastAccountedPostLockUidTx = snap.uidTxBytes
                lastWitnessedPostLockDeltaTx = 0L
                lastAccountedLanAndLoopbackTxBytes = currentKnownLanBytesSent + currentKnownLoopbackBytesSent
                osWitnessNonCloudSubtractionUsedInSession = false
                osWitnessDiscontinuityInSession = false
            }
            if (usingJvmFallbackCore) {
                jvmFallbackLock.withLock {
                    jvmFallbackUidWitnessBaselineTx = snap.uidTxBytes
                    jvmFallbackUidWitnessLastTx = snap.uidTxBytes
                }
            } else if (handle > 0L) {
                runCatching {
                    if (usingDefaultKernelReader) {
                        SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(handle, false)
                        SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(handle, true)
                    } else {
                        val debugRx = if (snap.rxSampled) snap.uidRxBytes else 0L
                        SelfwareCoreJni.nativeSetDebugTestSeamsJson(handle, true)
                        SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(
                            handle,
                            false,
                            snap.uidTxBytes,
                            debugRx
                        )
                        SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(
                            handle,
                            true,
                            snap.uidTxBytes,
                            debugRx
                        )
                    }
                }
            }
        }
    }

    internal data class PersistedVaultBiometricEnrollment(
        val deviceId: String,
        val platform: String,
        val algorithm: String,
        val keyProvenance: HonestKeystoreKeyProvenance,
        val biometricPubkeyHex: String,
        val rootIdentifierHex: String,
        val enrolledAtMs: Long
    )

    internal data class PersistedVaultPairedMeshSessionRecord(
        val deviceId: String,
        val devicePublicKeyHex: String,
        val desktopEndpoint: String,
        val desktopPublicKeyHex: String,
        val desktopFingerprintHex: String,
        val pairedTimestampMs: Long,
        val desktopAckSignatureHex: String,
        val desktopAckVerified: Boolean,
        val biometricHardwareAttested: Boolean
    )

    internal fun allowedTrustedAttestationRootSpkiSha256Hex(
        customOverride: Set<String>? = null
    ): Set<String> {
        val custom = customOverride ?: keystoreBackend.hardwareBiometricKeystoreProvider?.trustedAttestationRootSpkiSha256Hex
        if (custom != null && custom != StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX) {
            enforceDebugOnlyTestEnrollmentGuard("allowedTrustedAttestationRootSpkiSha256Hex.customRoots")
            return custom.map { it.trim().lowercase(Locale.US) }.toSet()
        }
        return StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
    }

    private fun encryptSwmvV1Bytes(key32: ByteArray, aadUtf8: String, plaintextBytes: ByteArray): ByteArray {
        val nonce12 = ByteArray(12).also { SecureRandom().nextBytes(it) }
        val enc = Cipher.getInstance("AES/GCM/NoPadding")
        enc.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key32, "AES"), GCMParameterSpec(128, nonce12))
        enc.updateAAD(aadUtf8.toByteArray(StandardCharsets.UTF_8))
        val ciphertext = enc.doFinal(plaintextBytes)
        val out = ByteArray(4 + 1 + 12 + ciphertext.size)
        out[0] = 'S'.code.toByte()
        out[1] = 'W'.code.toByte()
        out[2] = 'M'.code.toByte()
        out[3] = 'V'.code.toByte()
        out[4] = 1.toByte()
        System.arraycopy(nonce12, 0, out, 5, 12)
        System.arraycopy(ciphertext, 0, out, 17, ciphertext.size)
        return out
    }

    private fun decryptSwmvV1BytesOrNull(key32: ByteArray, aadUtf8: String, targetFile: File): ByteArray? = runCatching {
        if (!targetFile.isFile || Files.isSymbolicLink(targetFile.toPath())) return@runCatching null
        val blob = targetFile.readBytes()
        if (blob.size < 4 + 1 + 12 + 16) return@runCatching null
        if (blob[0] != 'S'.code.toByte() ||
            blob[1] != 'W'.code.toByte() ||
            blob[2] != 'M'.code.toByte() ||
            blob[3] != 'V'.code.toByte() ||
            blob[4] != 1.toByte()
        ) {
            return@runCatching null
        }
        val iv = blob.copyOfRange(5, 17)
        val ct = blob.copyOfRange(17, blob.size)
        val dec = Cipher.getInstance("AES/GCM/NoPadding")
        dec.init(Cipher.DECRYPT_MODE, SecretKeySpec(key32, "AES"), GCMParameterSpec(128, iv))
        dec.updateAAD(aadUtf8.toByteArray(StandardCharsets.UTF_8))
        dec.doFinal(ct)
    }.getOrNull()

    private fun writeVaultSwmvAtomically(targetFile: File, encryptedSwmvBytes: ByteArray) {
        AndroidEnrollmentTransactionCoordinator.writeVaultBytesAtomicallyNoFollow(
            vaultDir = vaultDir,
            targetFile = targetFile,
            bytes = encryptedSwmvBytes,
            tmpPrefix = ".",
            tmpSuffix = ".tmp",
            label = "SWMV vault blob"
        )
    }

    internal fun readPersistedVaultBiometricEnrollmentOrNull(
        key32Override: ByteArray? = null
    ): PersistedVaultBiometricEnrollment? {
        val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
        val rootsFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
        if (!bioFile.isFile || !rootsFile.isFile) return null
        val provisioned = if (key32Override == null) {
            runCatching { keystoreBackend.loadOrCreateVaultKey32() }.getOrNull() ?: return null
        } else {
            null
        }
        val key32 = key32Override ?: provisioned!!.key32
        var rootsPlain: ByteArray? = null
        var bioPlain: ByteArray? = null
        try {
            val allowedRoots = allowedTrustedAttestationRootSpkiSha256Hex()
            rootsPlain = decryptSwmvV1BytesOrNull(
                key32 = key32,
                aadUtf8 = "selfware-mobile:v1:trusted-attestation-roots",
                targetFile = rootsFile
            ) ?: return null
            val rootsObj = runCatching { JSONObject(String(rootsPlain, StandardCharsets.UTF_8)) }.getOrNull()
                ?: return null
            val spkiArr = rootsObj.optJSONArray("trusted_roots_spki_sha256_hex") ?: JSONArray()
            val vaultedPins = HashSet<String>()
            for (i in 0 until spkiArr.length()) {
                val pin = spkiArr.optString(i, "").trim().lowercase(Locale.US)
                if (pin.isNotEmpty() && pin in allowedRoots) {
                    vaultedPins.add(pin)
                }
            }
            if (vaultedPins.isEmpty()) return null

            bioPlain = decryptSwmvV1BytesOrNull(
                key32 = key32,
                aadUtf8 = "selfware-mobile:v1:_mesh_biometric:p256_enrollment",
                targetFile = bioFile
            ) ?: return null
            val bioObj = runCatching { JSONObject(String(bioPlain, StandardCharsets.UTF_8)) }.getOrNull()
                ?: return null
            val pubHex = bioObj.optString("biometric_pubkey_uncompressed_hex", "").trim().lowercase(Locale.US)
            if (!MeshWireValidator.isValidHex(pubHex, 65) || !pubHex.startsWith("04")) {
                return null
            }
            val canonicalPosture = HonestKeystoreKeyProvenance.canonicalizeTrustedRustHsmPostureOrNull(
                bioObj.optString("key_provenance", "")
            ) ?: return null
            val honestProv = when (canonicalPosture) {
                "strongbox" -> HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
                "hardware_tee" -> HonestKeystoreKeyProvenance.TEE_HARDWARE
                else -> return null
            }
            val rootIdHex = bioObj.optString("attestation_root_pubkey_uncompressed_hex", "").trim().lowercase(Locale.US)
            if (rootIdHex.isEmpty()) return null
            val rootTrusted = if (rootIdHex.length == 64) {
                rootIdHex in vaultedPins
            } else if (MeshWireValidator.isValidHex(rootIdHex, 65) && rootIdHex.startsWith("04")) {
                val ecPub = runCatching {
                    HardwareBiometricIntentProofBuilder.decodeUncompressedP256PublicKey(
                        MeshWireValidator.decodeHexOrNull(rootIdHex, 65)!!
                    )
                }.getOrNull()
                val spkiSha = ecPub?.encoded?.let { MeshWireValidator.sha256Hex(it).lowercase(Locale.US) }
                spkiSha != null && spkiSha in vaultedPins
            } else {
                false
            }
            if (!rootTrusted) return null

            return PersistedVaultBiometricEnrollment(
                deviceId = bioObj.optString("device_id", "").trim(),
                platform = bioObj.optString("platform", "android").trim().lowercase(Locale.US),
                algorithm = bioObj.optString("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256),
                keyProvenance = honestProv,
                biometricPubkeyHex = pubHex,
                rootIdentifierHex = rootIdHex,
                enrolledAtMs = bioObj.optLong("enrolled_at_ms", 0L)
            )
        } finally {
            rootsPlain?.fill(0)
            bioPlain?.fill(0)
            provisioned?.zeroize()
        }
    }

    private fun restoreInMemoryBiometricEnrollmentState(
        prevPub: String?,
        prevDev: String?,
        prevProv: HonestKeystoreKeyProvenance?,
        prevGoogle: Boolean,
        prevAlias: String?
    ) {
        enrolledBiometricPubkeyHex = prevPub
        enrolledBiometricDeviceId = prevDev
        enrolledBiometricProvenance = prevProv
        enrolledBiometricGoogleChainVerified = prevGoogle
        val resolvedAlias = if (!prevPub.isNullOrBlank()) {
            prevAlias?.trim()?.takeIf { it.isNotEmpty() }
                ?: runCatching { enrollmentCoordinator.resolveActiveBiometricAliasOrThrow() }
                    .getOrDefault(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
        } else {
            null
        }
        enrolledBiometricAlias = resolvedAlias
        enrolledAliasWasPresentInProvider = if (resolvedAlias != null) {
            keystoreBackend.hardwareBiometricKeystoreProvider
                ?.let { runCatching { it.containsAlias(resolvedAlias) }.getOrDefault(false) } == true
        } else {
            false
        }
    }

    private fun tryAutoAdoptPersistedHardwareBiometricKeyAtOpen(key32: ByteArray) {
        if (isEnrollmentRepairRequired || isBiometricKeyRevokedLocked) return
        val enrollFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
        val rootsFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
        if (!enrollFile.isFile || !rootsFile.isFile) return
        val persisted = readPersistedVaultBiometricEnrollmentOrNull(key32Override = key32) ?: return
        val provider = keystoreBackend.hardwareBiometricKeystoreProvider ?: return
        val activeAlias = when (val aliasOutcome = enrollmentCoordinator.readActiveAliasOutcome()) {
            is AndroidActiveAliasReadOutcome.Present -> aliasOutcome.record.activeAlias
            is AndroidActiveAliasReadOutcome.Absent -> StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
            is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt -> {
                enrollmentCoordinator.reconcileStartupActiveAliasPointerIfUnsafe()
                return
            }
        }
        val inspected = runCatching {
            StrongBoxKeystoreManager.inspectMatchingHardwareAttestedKeyOrNull(
                provider = provider,
                primaryAlias = activeAlias,
                expectedPubkeyHex = persisted.biometricPubkeyHex
            )
        }.getOrNull() ?: return
        adoptPersistedGoogleAttestedBiometricEnrollment(
            pubkeyHex = inspected.publicKeyUncompressedHex,
            provenance = inspected.honestProvenance,
            deviceId = persisted.deviceId,
            alias = inspected.entry.alias
        )
    }

    internal fun adoptPersistedGoogleAttestedBiometricEnrollment(
        pubkeyHex: String,
        provenance: HonestKeystoreKeyProvenance,
        deviceId: String? = null,
        alias: String? = null
    ) {
        provenance.requireTrustedHardwareOrThrow("adoptPersistedGoogleAttestedBiometricEnrollment")
        enrolledBiometricPubkeyHex = pubkeyHex.trim().lowercase(Locale.US)
        if (!deviceId.isNullOrBlank()) {
            enrolledBiometricDeviceId = deviceId.trim()
        }
        enrolledBiometricGoogleChainVerified = true
        enrolledBiometricProvenance = provenance
        val resolvedAlias = alias?.trim()?.takeIf { it.isNotEmpty() }
            ?: enrolledBiometricAlias
            ?: runCatching { enrollmentCoordinator.resolveActiveBiometricAliasOrThrow() }
                .getOrDefault(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
        enrolledBiometricAlias = resolvedAlias
        enrolledAliasWasPresentInProvider = keystoreBackend.hardwareBiometricKeystoreProvider
            ?.let { runCatching { it.containsAlias(resolvedAlias) }.getOrDefault(false) } == true
    }

    /**
     * Checks that neither an enrollment repair latch nor a hardware biometric key revocation lock
     * blocks protected operations, and verifies StrongBox/TEE alias presence when tracked (`v0.9.39 P0-1/P0-2`).
     */
    internal fun ensureEnrollmentAndKeyNotLockedOrThrow(operationName: String) {
        enrollmentCoordinator.ensureProtectedOperationAllowed(operationName)
        verifyTrackedHardwareBiometricAliasOrLatchRevocation(operationName)
    }

    /**
     * Inspects the tracked StrongBox/TEE Keystore alias when a hardware biometric key is enrolled.
     * If the alias was deleted from AndroidKeyStore or its public key diverged from `enrolledBiometricPubkeyHex`,
     * immediately latches fail-closed durable revocation lock with zero protected tool effects (`v0.9.39 P0-2`).
     */
    fun verifyTrackedHardwareBiometricAliasOrLatchRevocation(
        operationName: String = "verify_hardware_biometric_key"
    ): Boolean {
        if (isBiometricKeyRevokedLocked) {
            enrollmentCoordinator.ensureProtectedOperationAllowed(operationName)
            return false
        }
        val expectedPub = enrolledBiometricPubkeyHex ?: return true
        val provider = keystoreBackend.hardwareBiometricKeystoreProvider ?: return true
        val trackedAlias = enrolledBiometricAlias?.takeIf { it.isNotBlank() }
            ?: runCatching { enrollmentCoordinator.resolveActiveBiometricAliasOrThrow() }.getOrNull()
            ?: return true
        if (!enrolledAliasWasPresentInProvider) return true

        val exists = runCatching { provider.containsAlias(trackedAlias) }.getOrDefault(false)
        if (!exists) {
            enrollmentCoordinator.latchRevocationLock(
                reason = AndroidBiometricRevocationReason.KEYSTORE_ALIAS_DELETED,
                detail = "Hardware biometric alias '$trackedAlias' was deleted from Keystore; protected operation '$operationName' blocked.",
                revokedAlias = trackedAlias
            )
            enrollmentCoordinator.ensureProtectedOperationAllowed(operationName)
            return false
        }
        val loaded = runCatching { provider.loadKeyEntryOrNull(trackedAlias) }.getOrNull()
        if (loaded == null) {
            enrollmentCoordinator.latchRevocationLock(
                reason = AndroidBiometricRevocationReason.KEYSTORE_ALIAS_DELETED,
                detail = "Hardware biometric alias '$trackedAlias' could not be loaded from Keystore; protected operation '$operationName' blocked.",
                revokedAlias = trackedAlias
            )
            enrollmentCoordinator.ensureProtectedOperationAllowed(operationName)
            return false
        }
        val leafEc = loaded.x509Chain.firstOrNull()?.publicKey as? ECPublicKey
        if (leafEc != null) {
            val actualPub = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(leafEc).lowercase(Locale.US)
            if (!actualPub.equals(expectedPub, ignoreCase = true)) {
                enrollmentCoordinator.latchRevocationLock(
                    reason = AndroidBiometricRevocationReason.BIOMETRIC_POSTURE_CHANGED,
                    detail = "Keystore alias '$trackedAlias' public key diverged from enrolled vault biometric key; protected operation '$operationName' blocked.",
                    revokedAlias = trackedAlias
                )
                enrollmentCoordinator.ensureProtectedOperationAllowed(operationName)
                return false
            }
        }
        return true
    }

    /**
     * Latches fail-closed durable revocation lock when hardware attestation aborts due to network/transport loss,
     * biometric invalidation, or alias deletion (`v0.9.39 P0-2`, `P1` durable across restarts).
     */
    fun latchBiometricRevocationLock(
        reason: AndroidBiometricRevocationReason,
        detail: String,
        revokedAlias: String? = null
    ): AndroidBiometricRevocationState = enrollmentCoordinator.latchRevocationLock(
        reason = reason,
        detail = detail,
        revokedAlias = revokedAlias ?: enrolledBiometricAlias
    )

    /**
     * Explicit user-confirmed reset after a hardware biometric key revocation lock (`v0.9.39 P0-2`, `P1`).
     * Refuses fail-closed unless `confirmedByUser == true`.
     * Retires the revoked Keystore alias(es), clears vault biometric binding + active-alias pointer +
     * attestation receipt, and deletes the durable revocation lock file ONLY on explicit confirmation
     * so re-enrollment generates a genuinely fresh hardware key.
     */
    fun resetRevokedBiometricEnrollment(confirmedByUser: Boolean): Long {
        if (!confirmedByUser) {
            throw SecurityException(
                "revocation_reset_confirmation_required: explicit user confirmation is required before resetting a revoked hardware biometric enrollment."
            )
        }
        val provider = keystoreBackend.hardwareBiometricKeystoreProvider
        val aliasesToRetire = linkedSetOf<String>().apply {
            enrollmentCoordinator.revocationState.revokedAlias?.takeIf { it.isNotBlank() }?.let { add(it) }
            enrolledBiometricAlias?.takeIf { it.isNotBlank() }?.let { add(it) }
            when (val activeOut = enrollmentCoordinator.readActiveAliasOutcome()) {
                is AndroidActiveAliasReadOutcome.Present -> add(activeOut.record.activeAlias)
                else -> Unit
            }
            provider?.loadPersistedAttestationReceiptOrNull()?.alias?.takeIf { it.isNotBlank() }?.let { add(it) }
            add(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
            add(StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS)
        }

        val gen = enrollmentCoordinator.clearRevocationLockAfterExplicitConfirmation(confirmedByUser = true)
        observeOpGeneration(gen)

        if (provider != null) {
            for (alias in aliasesToRetire) {
                runCatching { provider.deleteKeyEntryQuietly(alias) }
            }
            runCatching { provider.clearPersistedAttestationReceipt() }
        }
        val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
        runCatching {
            val p = bioFile.toPath()
            if (Files.isSymbolicLink(p) || Files.isRegularFile(p, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                Files.deleteIfExists(p)
            }
        }
        runCatching {
            enrollmentCoordinator.quarantineOrUnlinkPathNoFollow(
                enrollmentCoordinator.activeAliasFile,
                gen,
                "revoked_active_alias"
            )
        }
        enrolledBiometricPubkeyHex = null
        enrolledBiometricDeviceId = null
        enrolledBiometricProvenance = null
        enrolledBiometricGoogleChainVerified = false
        enrolledBiometricAlias = null
        enrolledAliasWasPresentInProvider = false
        return gen
    }

    /**
     * Reconciles a repair-latched or pending `android_enrollment_intent_wal.json` transaction back to
     * verified pre-mutation state and clears `isEnrollmentRepairRequired` (`v0.9.39 P0-1`, `P2` fail-closed).
     */
    fun repairEnrollmentState(
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null
    ): AndroidEnrollmentRepairResult {
        if (faultInjector != null) {
            enforceDebugOnlyTestEnrollmentGuard("repairEnrollmentState.faultInjector")
        }
        return enrollmentCoordinator.repairEnrollmentState(
            keystoreProvider = keystoreBackend.hardwareBiometricKeystoreProvider,
            faultInjector = faultInjector
        ) { prevPub, prevDev, prevProv, prevGoogle, prevAlias ->
            restoreInMemoryBiometricEnrollmentState(
                prevPub = prevPub,
                prevDev = prevDev,
                prevProv = prevProv,
                prevGoogle = prevGoogle,
                prevAlias = prevAlias
            )
        }
    }

    /**
     * Clearly scoped, explicitly confirmation-gated recovery reset (`P3: Reset != Retry`).
     * Refuses fail-closed unless `confirmedByUser == true`, and preserves ALL committed user workspace
     * files and editor drafts across every scope:
     * 1. Revoked hardware biometric key -> retires revoked alias + vault biometric binding + durable revocation lock.
     * 2. Enrollment repair required (or unsafe/corrupt WAL / active-alias pointer) -> safely unlinks/quarantines
     *    unsafe or unrecoverable enrollment metadata, deletes orphan staging alias, clears repair latch, advances `op_generation`.
     * 3. Pending workspace rollback recovery -> reconciles or quarantines unrecoverable `_rollback_wal.enc` with
     *    `confirmedReset = true`, clears rollback fence, advances `op_generation`, preserves user workspace files & drafts.
     */
    fun confirmScopedRecoveryReset(confirmedByUser: Boolean): AndroidScopedRecoveryResetResult {
        if (!confirmedByUser) {
            throw SecurityException(
                "confirmed_recovery_reset_required: explicit user confirmation (confirmedByUser=true) is required before executing scoped recovery reset."
            )
        }

        val revOutcome = enrollmentCoordinator.readRevocationLockOutcome()
        if (isBiometricKeyRevokedLocked ||
            revOutcome is AndroidRevocationLockReadOutcome.Present ||
            revOutcome is AndroidRevocationLockReadOutcome.UnsafeOrCorrupt
        ) {
            val retired = linkedSetOf<String>().apply {
                enrollmentCoordinator.revocationState.revokedAlias?.takeIf { it.isNotBlank() }?.let { add(it) }
                enrolledBiometricAlias?.takeIf { it.isNotBlank() }?.let { add(it) }
                when (val activeOut = enrollmentCoordinator.readActiveAliasOutcome()) {
                    is AndroidActiveAliasReadOutcome.Present -> add(activeOut.record.activeAlias)
                    else -> Unit
                }
            }.toList()
            val gen = resetRevokedBiometricEnrollment(confirmedByUser = true)
            return AndroidScopedRecoveryResetResult(
                ok = true,
                scope = AndroidRecoveryResetScope.REVOKED_BIOMETRIC_KEY,
                confirmedByUser = true,
                opGeneration = gen,
                protectedStateChanged = true,
                userWorkspaceDataPreserved = true,
                retiredAliases = retired,
                detail = "Reset revoked hardware biometric lock after explicit confirmation (gen $gen); retired revoked alias, re-enrollment ready, workspace files & drafts preserved."
            )
        }

        val walOutcome = enrollmentCoordinator.readWalOutcome()
        val aliasOutcome = enrollmentCoordinator.readActiveAliasOutcome()
        if (isEnrollmentRepairRequired ||
            walOutcome !is AndroidWalReadOutcome.Absent ||
            aliasOutcome is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt
        ) {
            val resetRes = enrollmentCoordinator.confirmedResetEnrollmentState(
                confirmedByUser = true,
                keystoreProvider = keystoreBackend.hardwareBiometricKeystoreProvider
            ) { prevPub, prevDev, prevProv, prevGoogle, prevAlias ->
                restoreInMemoryBiometricEnrollmentState(
                    prevPub = prevPub,
                    prevDev = prevDev,
                    prevProv = prevProv,
                    prevGoogle = prevGoogle,
                    prevAlias = prevAlias
                )
            }
            observeOpGeneration(resetRes.opGeneration)
            // Re-adopt any valid persisted hardware biometric key still intact on disk.
            if (!isEnrollmentRepairRequired && !isBiometricKeyRevokedLocked) {
                runCatching {
                    val provisioned = keystoreBackend.loadOrCreateVaultKey32()
                    try {
                        tryAutoAdoptPersistedHardwareBiometricKeyAtOpen(provisioned.key32)
                    } finally {
                        provisioned.zeroize()
                    }
                }
            }
            return resetRes
        }

        val workspacesRoot = File(vaultDir, "workspaces")
        val pendingRollbackWals = collectPendingWorkspaceRollbackWalsNoFollow(workspacesRoot)
        if (isRollbackRecoveryPending || pendingRollbackWals.isNotEmpty()) {
            // First try clean recovery in case the rollback WAL is intact; only quarantine if recovery fails.
            val firstTry = runCatching { recoverPendingRollbacks() }.getOrNull()
            if (firstTry != null && firstTry.ok && !firstTry.recoveryPending) {
                return AndroidScopedRecoveryResetResult(
                    ok = true,
                    scope = AndroidRecoveryResetScope.PENDING_ROLLBACK_RECOVERY,
                    confirmedByUser = true,
                    opGeneration = firstTry.opGeneration,
                    protectedStateChanged = firstTry.recoveredWorkspaces > 0,
                    userWorkspaceDataPreserved = true,
                    detail = "Completed confirmed rollback reconciliation (gen ${firstTry.opGeneration}); workspace files & drafts preserved."
                )
            }

            return enrollmentCoordinator.withExclusiveOperationGeneration("confirmed_reset_pending_rollback") { ownerGen ->
                val quarantined = mutableListOf<String>()
                val currentWals = collectPendingWorkspaceRollbackWalsNoFollow(workspacesRoot)
                for (walFile in currentWals) {
                    val wsId = walFile.parentFile?.name ?: "unknown_ws"
                    enrollmentCoordinator.quarantineOrUnlinkPathNoFollow(
                        targetFile = walFile,
                        opGeneration = ownerGen,
                        label = "rollback_wal_$wsId"
                    )?.let { quarantined.add(it) }
                }

                // Re-verify with native/JVM rollback recovery engine now that unrecoverable WAL(s) are quarantined.
                val verifyRes = ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok && !it.recoveryPending }) { h ->
                    val raw = if (usingJvmFallbackCore) {
                        jvmFallbackLock.withLock {
                            jvmFallbackOpGeneration += 1L
                            JSONObject()
                                .put("ok", true)
                                .put("recovered_workspaces", quarantined.size)
                                .put("recovery_pending", false)
                                .put("op_generation", jvmFallbackOpGeneration)
                                .put("cloud_egress_bytes", 0L)
                                .toString()
                        }
                    } else {
                        SelfwareCoreJni.nativeRecoverPendingRollbacksJson(h)
                            ?: error("sw_mobile_recover_pending_rollbacks_json returned null")
                    }
                    recordKnownOpGenerationFromRawJson(raw)
                    WorkspaceAndCompatibilityJsonParser.parseWorkspaceRollbackRecoveryResult(raw)
                }

                val effectiveGen = maxOf(
                    ownerGen,
                    verifyRes.opGeneration,
                    lastObservedOpGeneration + 1L
                )
                observeOpGeneration(effectiveGen)
                enrollmentCoordinator.syncGenerationAtLeast(effectiveGen)
                isRollbackRecoveryPending = verifyRes.recoveryPending
                invalidateCachedMicroAppState()
                enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "confirmed_reset_pending_rollback")

                AndroidScopedRecoveryResetResult(
                    ok = verifyRes.ok && !verifyRes.recoveryPending,
                    scope = AndroidRecoveryResetScope.PENDING_ROLLBACK_RECOVERY,
                    confirmedByUser = true,
                    opGeneration = effectiveGen,
                    protectedStateChanged = quarantined.isNotEmpty(),
                    userWorkspaceDataPreserved = true,
                    quarantinedArtifacts = quarantined,
                    detail = if (verifyRes.ok && !verifyRes.recoveryPending) {
                        "Completed confirmed rollback-journal reset (gen $effectiveGen); quarantined=${quarantined.size} unrecoverable _rollback_wal.enc while preserving workspace files & drafts."
                    } else {
                        verifyRes.error ?: "Pending rollback state could not be cleared even after confirmed reset."
                    },
                    errorCode = if (verifyRes.ok && !verifyRes.recoveryPending) null else (verifyRes.errorCode ?: "rollback_reset_failed")
                )
            }
        }

        val cleanGen = enrollmentCoordinator.withExclusiveOperationGeneration("confirmed_reset_clean_noop") { ownerGen ->
            enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "confirmed_reset_clean_noop")
            observeOpGeneration(ownerGen)
            ownerGen
        }
        return AndroidScopedRecoveryResetResult(
            ok = true,
            scope = AndroidRecoveryResetScope.CLEAN_NOOP,
            confirmedByUser = true,
            opGeneration = cleanGen,
            protectedStateChanged = false,
            userWorkspaceDataPreserved = true,
            detail = "Recovery state already clean after confirmation (gen $cleanGen); workspace files & drafts preserved."
        )
    }

    private fun collectPendingWorkspaceRollbackWalsNoFollow(workspacesRoot: File): List<File> {
        val rootPath = workspacesRoot.toPath()
        if (Files.isSymbolicLink(rootPath) || !Files.isDirectory(rootPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            return emptyList()
        }
        val out = mutableListOf<File>()
        val children = workspacesRoot.listFiles() ?: return emptyList()
        for (wsDir in children) {
            val wsPath = wsDir.toPath()
            if (Files.isSymbolicLink(wsPath) || !Files.isDirectory(wsPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                continue
            }
            val wal = File(wsDir, "_rollback_wal.enc")
            val walPath = wal.toPath()
            if (Files.isSymbolicLink(walPath) || Files.exists(walPath, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                out.add(wal)
            }
        }
        return out
    }

    fun registerBiometricIntentSigner(signer: BiometricIntentSigner?) {
        this.biometricIntentSigner = signer
    }

    /**
     * Begins a versioned-staging hardware biometric enrollment/rotation transaction BEFORE AndroidKeyStore
     * is touched: allocates monotonic `ownerGen` + distinct `stagingAlias` (`B != A`), persists the
     * pre-mutation WAL (`previousActiveAlias = A`, `stagingAlias = B`), and returns the WAL record so
     * key generation and interactive `BiometricPrompt` can execute without holding `txLock` across suspension.
     */
    internal fun beginPreKeygenStagedEnrollmentWal(
        deviceId: String,
        preferredBaseAlias: String = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider? = keystoreBackend.hardwareBiometricKeystoreProvider,
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null
    ): AndroidEnrollmentWalRecord {
        if (faultInjector != null) {
            enforceDebugOnlyTestEnrollmentGuard("beginPreKeygenStagedEnrollmentWal.faultInjector")
        }
        enrollmentCoordinator.ensureProtectedOperationAllowed("enroll_google_attested_biometric_key")
        val previousActiveAlias = enrollmentCoordinator.resolveActiveBiometricAliasOrThrow()
        val ownerGen = enrollmentCoordinator.allocateStagedOperationGeneration()
        val txId = UUID.randomUUID().toString()
        val avoid = linkedSetOf(
            previousActiveAlias,
            StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS
        ).apply {
            enrolledBiometricAlias?.takeIf { it.isNotBlank() }?.let { add(it) }
        }
        val stagingAlias = AndroidEnrollmentTransactionCoordinator.allocateVersionedStagingAlias(
            baseAlias = preferredBaseAlias,
            ownerGeneration = ownerGen,
            txId = txId,
            avoidAliases = avoid
        )

        enrollmentCoordinator.lastTransactionStage = AndroidEnrollmentTransactionStage.BEFORE_DURABLE_INTENT
        faultInjector?.invoke(AndroidEnrollmentTransactionStage.BEFORE_DURABLE_INTENT)

        val walRecord = enrollmentCoordinator.capturePreMutationWal(
            txId = txId,
            ownerGeneration = ownerGen,
            targetAlias = stagingAlias,
            targetPubkeyHex = "",
            targetDeviceId = deviceId.trim(),
            keystoreProvider = keystoreProvider,
            currentEnrolledPubkeyHex = enrolledBiometricPubkeyHex,
            currentEnrolledDeviceId = enrolledBiometricDeviceId,
            currentEnrolledProvenance = enrolledBiometricProvenance,
            currentGoogleChainVerified = enrolledBiometricGoogleChainVerified,
            previousActiveAlias = previousActiveAlias,
            stagingAlias = stagingAlias
        )
        enrollmentCoordinator.writeWalRecordAtomically(walRecord)
        enrollmentCoordinator.lastTransactionStage = AndroidEnrollmentTransactionStage.AFTER_DURABLE_INTENT
        try {
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_DURABLE_INTENT)
        } catch (err: Throwable) {
            compensateStagedEnrollmentWalOnFailure(walRecord, err, keystoreProvider, faultInjector)
        }
        return walRecord
    }

    internal fun markStagedEnrollmentWalKeyCreated(
        walRecord: AndroidEnrollmentWalRecord,
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider? = keystoreBackend.hardwareBiometricKeystoreProvider,
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null
    ): AndroidEnrollmentWalRecord {
        val updated = walRecord.copy(
            stage = AndroidEnrollmentTransactionStage.AFTER_KEY_CREATION,
            keyCreatedOrMutated = true,
            updatedAtMs = System.currentTimeMillis()
        )
        enrollmentCoordinator.lastTransactionStage = AndroidEnrollmentTransactionStage.AFTER_KEY_CREATION
        enrollmentCoordinator.writeWalRecordAtomically(updated)
        try {
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_KEY_CREATION)
        } catch (err: Throwable) {
            compensateStagedEnrollmentWalOnFailure(updated, err, keystoreProvider, faultInjector)
        }
        return updated
    }

    internal fun compensateStagedEnrollmentWalOnFailure(
        walRecord: AndroidEnrollmentWalRecord,
        forwardErr: Throwable,
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider? = keystoreBackend.hardwareBiometricKeystoreProvider,
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null
    ): Nothing {
        enrollmentCoordinator.lastFailureDetail = forwardErr.message ?: forwardErr.javaClass.simpleName
        try {
            val compWal = walRecord.copy(
                stage = AndroidEnrollmentTransactionStage.DURING_COMPENSATION,
                updatedAtMs = System.currentTimeMillis()
            )
            enrollmentCoordinator.lastTransactionStage = AndroidEnrollmentTransactionStage.DURING_COMPENSATION
            enrollmentCoordinator.writeWalRecordAtomically(compWal)
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_COMPENSATION)
            enrollmentCoordinator.restoreFilesFromWalRecord(
                wal = compWal,
                keystoreProvider = keystoreProvider
            ) { prevPub, prevDev, prevProv, prevGoogle, prevAlias ->
                restoreInMemoryBiometricEnrollmentState(
                    prevPub = prevPub,
                    prevDev = prevDev,
                    prevProv = prevProv,
                    prevGoogle = prevGoogle,
                    prevAlias = prevAlias
                )
            }
            enrollmentCoordinator.deleteWalIfExists()
            enrollmentCoordinator.clearRepairLatchAfterCompensation()
        } catch (compErr: Throwable) {
            val reason = "Enrollment compensation failed after '${forwardErr.message}': ${compErr.message}"
            enrollmentCoordinator.latchRepairRequired(walRecord, reason)
            throw SecurityException("enrollment_repair_required: $reason", compErr)
        }
        if (AndroidEnrollmentTransactionCoordinator.isKeyPermanentlyInvalidatedThrowable(forwardErr)) {
            enrollmentCoordinator.latchRevocationLock(
                reason = AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED,
                detail = forwardErr.message ?: AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED.userSummary,
                revokedAlias = walRecord.previousActiveAlias
            )
        }
        throw forwardErr
    }

    /**
     * Completes a versioned-staging enrollment whose pre-mutation WAL (`previousActiveAlias = A`,
     * `stagingAlias = B`) was persisted BEFORE Keystore mutation. Switches `mesh_biometric_active_alias.json`
     * atomically to `B` (`AFTER_ALIAS_SWITCH`) and deletes old alias `A` ONLY AFTER vault commit + readback +
     * pointer switch + final reconciliation all succeed!
     */
    internal fun commitStagedHardwareBiometricMaterial(
        preMutationWal: AndroidEnrollmentWalRecord,
        material: StrongBoxKeystoreManager.MeshBiometricKeyMaterial,
        validationTime: java.util.Date = java.util.Date(),
        keystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider? = keystoreBackend.hardwareBiometricKeystoreProvider,
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null
    ): JSONObject {
        if (faultInjector != null) {
            enforceDebugOnlyTestEnrollmentGuard("commitStagedHardwareBiometricMaterial.faultInjector")
        }
        var walRecord = preMutationWal
        val ownerGen = preMutationWal.enrollmentOpGeneration
        val stagingAlias = preMutationWal.stagingAlias.trim().ifEmpty {
            material.alias.trim().ifEmpty { StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS }
        }
        val previousActiveAlias = preMutationWal.previousActiveAlias.trim()
            .ifEmpty { StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS }
        val candidateDev = material.deviceId.ifBlank { preMutationWal.targetDeviceId.ifBlank { "android-sovereign-device" } }.trim()

        fun advanceWalStage(
            nextStage: AndroidEnrollmentTransactionStage,
            transform: (AndroidEnrollmentWalRecord) -> AndroidEnrollmentWalRecord = { it }
        ) {
            walRecord = transform(walRecord).copy(
                stage = nextStage,
                updatedAtMs = System.currentTimeMillis()
            )
            enrollmentCoordinator.lastTransactionStage = nextStage
            enrollmentCoordinator.writeWalRecordAtomically(walRecord)
        }

        try {
            enrollmentCoordinator.ensureProtectedOperationAllowed("enroll_google_attested_biometric_key")
            enrollmentCoordinator.rejectIfStaleCompletion(ownerGen, "commit_staged_hardware_biometric_material")
            if (material.biometricEnrollmentSignatureHex.isNullOrBlank()) {
                throw SecurityException(
                    "Missing biometric_enrollment_signature_hex: hardware biometric enrollment requires a live ECDSA signature."
                )
            }

            // Stage 4: AFTER_ATTESTATION
            val allowedRoots = allowedTrustedAttestationRootSpkiSha256Hex(
                customOverride = keystoreProvider?.trustedAttestationRootSpkiSha256Hex
            )
            val verified = StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = material.x509ChainDerHex,
                expectedEnrolledP256UncompressedHex = material.publicKeyUncompressedHex,
                deviceId = candidateDev,
                challengeNonceHex = material.challengeNonceHex,
                biometricEnrollmentSignatureHex = material.biometricEnrollmentSignatureHex,
                requireEnrollmentSignature = true,
                trustedRootSpkiSha256Hex = allowedRoots,
                validationTime = validationTime
            )
            if (verified.biometricEnrollmentSignatureHex.isBlank()) {
                throw SecurityException(
                    "Missing verified biometric_enrollment_signature_hex after Android Key Attestation validation."
                )
            }
            val mappedProvenance = HonestKeystoreKeyProvenance.fromKeyProvenance(verified.provenance)
            mappedProvenance.requireTrustedHardwareOrThrow("enroll_hardware_biometric")
            val cleanBioPub = verified.leafPublicKeyUncompressedHex.trim().lowercase(Locale.US)
            val verifiedGoogleRootSpkiSha256Hex = MeshWireValidator.sha256Hex(
                StrongBoxKeystoreManager.decodeLowerHexStrict(
                    verified.rootSubjectPublicKeySpkiDerHex.trim().lowercase(Locale.US)
                )
            ).lowercase(Locale.US)
            if (verifiedGoogleRootSpkiSha256Hex !in allowedRoots) {
                throw SecurityException(
                    "Android Key Attestation root SPKI SHA-256 '$verifiedGoogleRootSpkiSha256Hex' is not in official pinned Google Hardware Attestation Root CAs."
                )
            }
            advanceWalStage(AndroidEnrollmentTransactionStage.AFTER_ATTESTATION) { rec ->
                rec.copy(targetPubkeyHex = cleanBioPub, targetDeviceId = verified.deviceId)
            }
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_ATTESTATION)

            // Stage 5: AFTER_KEYSTORE_PERSIST
            keystoreProvider?.savePersistedAttestationReceipt(
                StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt.fromMaterial(
                    material.copy(
                        alias = stagingAlias,
                        publicKeyUncompressedHex = cleanBioPub,
                        deviceId = verified.deviceId,
                        provenance = verified.provenance,
                        securityLevel = verified.securityLevel,
                        attestationSecurityLevel = verified.attestationSecurityLevel,
                        biometricEnrollmentSignatureHex = verified.biometricEnrollmentSignatureHex
                    )
                )
            )
            advanceWalStage(AndroidEnrollmentTransactionStage.AFTER_KEYSTORE_PERSIST)
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_KEYSTORE_PERSIST)

            // Stage 6: DURING_VAULT_ROOT_ENROLL
            advanceWalStage(AndroidEnrollmentTransactionStage.DURING_VAULT_ROOT_ENROLL)
            val provisioned = keystoreBackend.loadOrCreateVaultKey32()
            try {
                enrollTrustedRootSpkiPinInSwmvVault(
                    vaultDir = vaultDir,
                    key32 = provisioned.key32,
                    verifiedRootSpkiSha256Hex = verifiedGoogleRootSpkiSha256Hex,
                    allowedRoots = allowedRoots
                )
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_VAULT_ROOT_ENROLL)

                // Stage 7: DURING_VAULT_BIOMETRIC_CONFIRM
                advanceWalStage(AndroidEnrollmentTransactionStage.DURING_VAULT_BIOMETRIC_CONFIRM)
                val resp: JSONObject = if (usingJvmFallbackCore) {
                    val rootIdForRecord = verified.rootPublicKeyUncompressedHex?.takeIf { it.isNotBlank() }
                        ?.lowercase(Locale.US)
                        ?: verifiedGoogleRootSpkiSha256Hex
                    persistEnrolledHardwareBiometricInSwmvVaultIfChanged(
                        key32 = provisioned.key32,
                        deviceId = verified.deviceId,
                        platform = "android",
                        provenance = mappedProvenance,
                        biometricPubkeyHex = cleanBioPub,
                        rootIdentifierHex = rootIdForRecord,
                        enrolledAtMs = validationTime.time
                    )
                    JSONObject()
                        .put("ok", true)
                        .put("enrolled", true)
                        .put("biometric_pubkey_hex", cleanBioPub)
                        .put("root_spki_sha256_hex", verifiedGoogleRootSpkiSha256Hex)
                        .put("biometric_enrollment_signature_hex", verified.biometricEnrollmentSignatureHex)
                        .put("key_provenance", mappedProvenance.rustHsmPosture)
                        .put("honest_key_provenance", mappedProvenance.wireLabel)
                        .put("cloud_egress_bytes", 0)
                } else {
                    val enrollPayload = JSONObject().apply {
                        put("device_id", verified.deviceId)
                        put("platform", "android")
                        put(
                            "hardware_attestation",
                            JSONObject().apply {
                                put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
                                put("biometric_pubkey_hex", cleanBioPub)
                                put("x509_chain_der_hex", JSONArray(verified.x509ChainDerHex))
                                put("attestation_chain_der_base64", JSONArray(verified.attestationChainDerBase64))
                                put("challenge_nonce_hex", verified.challengeNonceHex)
                                put("biometric_enrollment_signature_hex", verified.biometricEnrollmentSignatureHex)
                                put("key_provenance", mappedProvenance.rustHsmPosture)
                                put("hardware_backed", true)
                                put("attestation_format", StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1)
                            }
                        )
                    }.toString()
                    val confirmResp = withHandle { h ->
                        confirmBiometricIntentOnHandleLocked(h, "enroll_hardware_biometric", null, enrollPayload)
                    }
                    if (!confirmResp.optBoolean("ok", false)) {
                        throw SecurityException(
                            "Google-attested hardware biometric enrollment rejected (${confirmResp.optString("error_code")}): ${confirmResp.optString("error")}"
                        )
                    }
                    confirmResp
                }
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_VAULT_BIOMETRIC_CONFIRM)

                // Stage 8: DURING_VAULT_READBACK
                advanceWalStage(AndroidEnrollmentTransactionStage.DURING_VAULT_READBACK)
                val readback = readPersistedVaultBiometricEnrollmentOrNull(key32Override = provisioned.key32)
                    ?: throw SecurityException("vault_readback_failed: persisted mesh_biometric.enc failed decryption or root verification")
                if (!readback.biometricPubkeyHex.equals(cleanBioPub, ignoreCase = true)) {
                    throw SecurityException(
                        "vault_readback_mismatch: expected enrolled pubkey $cleanBioPub, read back ${readback.biometricPubkeyHex}"
                    )
                }
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_VAULT_READBACK)

                // Stage 9: AFTER_ALIAS_SWITCH — atomically switch active-alias pointer to stagingAlias B!
                enrollmentCoordinator.writeActiveAliasAtomically(
                    AndroidBiometricActiveAliasRecord(
                        schemaVersion = 1,
                        activeAlias = stagingAlias,
                        publicKeyUncompressedHex = cleanBioPub,
                        opGeneration = ownerGen,
                        updatedAtMs = System.currentTimeMillis()
                    )
                )
                advanceWalStage(AndroidEnrollmentTransactionStage.AFTER_ALIAS_SWITCH)
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_ALIAS_SWITCH)

                // Stage 10: DURING_FINAL_RECONCILIATION
                advanceWalStage(AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION)
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION)
                enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "enroll_google_attested_biometric_key")

                enrolledBiometricPubkeyHex = cleanBioPub
                enrolledBiometricDeviceId = verified.deviceId
                enrolledBiometricGoogleChainVerified = true
                enrolledBiometricProvenance = mappedProvenance
                enrolledBiometricAlias = stagingAlias
                enrolledAliasWasPresentInProvider = keystoreProvider
                    ?.let { runCatching { it.containsAlias(stagingAlias) }.getOrDefault(false) } == true

                // P0 invariant: delete old alias A ONLY AFTER commit + read-back + pointer switch all succeed!
                if (previousActiveAlias.isNotBlank() && previousActiveAlias != stagingAlias) {
                    runCatching { keystoreProvider?.deleteKeyEntryQuietly(previousActiveAlias) }
                }
                enrollmentCoordinator.deleteWalIfExists()

                resp.put("active_alias", stagingAlias)
                resp.put("root_spki_sha256_hex", verifiedGoogleRootSpkiSha256Hex)
                resp.put("honest_key_provenance", mappedProvenance.wireLabel)
                resp.put("op_generation", ownerGen)
                resp.put("idempotent_replay", false)
                resp.put("key_minted", walRecord.keyCreatedOrMutated)
                return resp
            } finally {
                provisioned.zeroize()
            }
        } catch (forwardErr: Throwable) {
            compensateStagedEnrollmentWalOnFailure(walRecord, forwardErr, keystoreProvider, faultInjector)
        }
    }

    /**
     * Production enrollment path (`P0 #2`, `P1 #11`, `v0.9.39 P0-1/P0-2`, P0 versioned staging aliases):
     * accepts ONLY an Android Key Attestation X.509 certificate chain verified against Google's official
     * pinned Hardware Attestation Root CAs, protected by a durable pre-mutation WAL (`previousActiveAlias = A`,
     * `stagingAlias = B`), atomic active-alias pointer switch (`AFTER_ALIAS_SWITCH`), old-alias deletion ONLY
     * after commit + read-back + pointer switch, exclusive generation ownership, deterministic compensation
     * across every boundary stage, repair-latch fencing, and idempotent retry.
     */
    fun enrollGoogleAttestedHardwareBiometricKey(
        material: StrongBoxKeystoreManager.MeshBiometricKeyMaterial,
        validationTime: java.util.Date = java.util.Date()
    ): JSONObject = enrollGoogleAttestedHardwareBiometricKey(
        material = material,
        validationTime = validationTime,
        faultInjector = null,
        keyCreator = null
    )

    fun enrollGoogleAttestedHardwareBiometricKey(
        material: StrongBoxKeystoreManager.MeshBiometricKeyMaterial,
        validationTime: java.util.Date = java.util.Date(),
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null,
        keyCreator: (() -> Unit)? = null
    ): JSONObject {
        if (faultInjector != null) {
            enforceDebugOnlyTestEnrollmentGuard("enrollGoogleAttestedHardwareBiometricKey.faultInjector")
        }
        return enrollmentCoordinator.withExclusiveOperationGeneration("enroll_google_attested_biometric_key") { ownerGen ->
            enrollmentCoordinator.ensureProtectedOperationAllowed("enroll_google_attested_biometric_key")
            if (material.biometricEnrollmentSignatureHex.isNullOrBlank()) {
                throw SecurityException(
                    "Missing biometric_enrollment_signature_hex: hardware biometric enrollment requires a live ECDSA signature."
                )
            }

            val previousActiveAlias = enrollmentCoordinator.resolveActiveBiometricAliasOrThrow()
            val stagingAlias = material.alias.trim().ifEmpty { StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS }
            val candidatePub = material.publicKeyUncompressedHex.trim().lowercase(Locale.US)
            val candidateDev = material.deviceId.ifBlank { "android-sovereign-device" }.trim()

            // Strictly idempotent retry fast-path: if this exact verified key is already enrolled on
            // disk and in memory (and no fault is being injected), return cleanly with zero duplicate
            // key minting and zero overwrite of mesh_biometric.enc!
            if (faultInjector == null &&
                keyCreator == null &&
                enrolledBiometricGoogleChainVerified &&
                enrolledBiometricPubkeyHex?.equals(candidatePub, ignoreCase = true) == true &&
                (enrolledBiometricDeviceId.isNullOrBlank() || enrolledBiometricDeviceId == candidateDev)
            ) {
                val persisted = readPersistedVaultBiometricEnrollmentOrNull()
                if (persisted != null && persisted.biometricPubkeyHex.equals(candidatePub, ignoreCase = true)) {
                    val allowedRoots = allowedTrustedAttestationRootSpkiSha256Hex()
                    val verifiedIdem = StrongBoxKeystoreManager.validateHexDerCertificateChain(
                        x509ChainDerHex = material.x509ChainDerHex,
                        expectedEnrolledP256UncompressedHex = material.publicKeyUncompressedHex,
                        deviceId = candidateDev,
                        challengeNonceHex = material.challengeNonceHex,
                        biometricEnrollmentSignatureHex = material.biometricEnrollmentSignatureHex,
                        requireEnrollmentSignature = true,
                        trustedRootSpkiSha256Hex = allowedRoots,
                        validationTime = validationTime
                    )
                    val rootSpkiHex = MeshWireValidator.sha256Hex(
                        StrongBoxKeystoreManager.decodeLowerHexStrict(
                            verifiedIdem.rootSubjectPublicKeySpkiDerHex.trim().lowercase(Locale.US)
                        )
                    ).lowercase(Locale.US)
                    val mappedProv = HonestKeystoreKeyProvenance.fromKeyProvenance(verifiedIdem.provenance)
                    enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "enroll_idempotent_replay")
                    return@withExclusiveOperationGeneration JSONObject()
                        .put("ok", true)
                        .put("enrolled", true)
                        .put("idempotent_replay", true)
                        .put("key_minted", false)
                        .put("active_alias", previousActiveAlias)
                        .put("op_generation", ownerGen)
                        .put("biometric_pubkey_hex", candidatePub)
                        .put("root_spki_sha256_hex", rootSpkiHex)
                        .put("biometric_enrollment_signature_hex", verifiedIdem.biometricEnrollmentSignatureHex)
                        .put("key_provenance", mappedProv.rustHsmPosture)
                        .put("honest_key_provenance", mappedProv.wireLabel)
                        .put("cloud_egress_bytes", 0)
                }
            }

            // Stage 1: BEFORE_DURABLE_INTENT (no WAL or files written yet)
            enrollmentCoordinator.lastTransactionStage = AndroidEnrollmentTransactionStage.BEFORE_DURABLE_INTENT
            faultInjector?.invoke(AndroidEnrollmentTransactionStage.BEFORE_DURABLE_INTENT)

            // Persist durable pre-mutation WAL (previousActiveAlias = A, stagingAlias = B) BEFORE touching Keystore receipt or vault files!
            var walRecord = enrollmentCoordinator.capturePreMutationWal(
                ownerGeneration = ownerGen,
                targetAlias = stagingAlias,
                targetPubkeyHex = candidatePub,
                targetDeviceId = candidateDev,
                keystoreProvider = keystoreBackend.hardwareBiometricKeystoreProvider,
                currentEnrolledPubkeyHex = enrolledBiometricPubkeyHex,
                currentEnrolledDeviceId = enrolledBiometricDeviceId,
                currentEnrolledProvenance = enrolledBiometricProvenance,
                currentGoogleChainVerified = enrolledBiometricGoogleChainVerified,
                previousActiveAlias = previousActiveAlias,
                stagingAlias = stagingAlias
            )
            enrollmentCoordinator.writeWalRecordAtomically(walRecord)

            fun advanceWalStage(nextStage: AndroidEnrollmentTransactionStage, transform: (AndroidEnrollmentWalRecord) -> AndroidEnrollmentWalRecord = { it }) {
                walRecord = transform(walRecord).copy(
                    stage = nextStage,
                    updatedAtMs = System.currentTimeMillis()
                )
                enrollmentCoordinator.lastTransactionStage = nextStage
                enrollmentCoordinator.writeWalRecordAtomically(walRecord)
            }

            try {
                // Stage 2: AFTER_DURABLE_INTENT
                enrollmentCoordinator.lastTransactionStage = AndroidEnrollmentTransactionStage.AFTER_DURABLE_INTENT
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_DURABLE_INTENT)

                // Stage 3: AFTER_KEY_CREATION
                var keyMinted = false
                if (keyCreator != null) {
                    keyCreator.invoke()
                    keyMinted = true
                }
                advanceWalStage(AndroidEnrollmentTransactionStage.AFTER_KEY_CREATION) { rec ->
                    rec.copy(keyCreatedOrMutated = rec.keyCreatedOrMutated || keyMinted)
                }
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_KEY_CREATION)

                // Stage 4: AFTER_ATTESTATION (X.509 chain + Google Root CA SPKI pin + signature check)
                val allowedRoots = allowedTrustedAttestationRootSpkiSha256Hex()
                val verified = StrongBoxKeystoreManager.validateHexDerCertificateChain(
                    x509ChainDerHex = material.x509ChainDerHex,
                    expectedEnrolledP256UncompressedHex = material.publicKeyUncompressedHex,
                    deviceId = candidateDev,
                    challengeNonceHex = material.challengeNonceHex,
                    biometricEnrollmentSignatureHex = material.biometricEnrollmentSignatureHex,
                    requireEnrollmentSignature = true,
                    trustedRootSpkiSha256Hex = allowedRoots,
                    validationTime = validationTime
                )
                if (verified.biometricEnrollmentSignatureHex.isBlank()) {
                    throw SecurityException(
                        "Missing verified biometric_enrollment_signature_hex after Android Key Attestation validation."
                    )
                }
                val mappedProvenance = HonestKeystoreKeyProvenance.fromKeyProvenance(verified.provenance)
                mappedProvenance.requireTrustedHardwareOrThrow("enroll_hardware_biometric")
                val cleanBioPub = verified.leafPublicKeyUncompressedHex.trim().lowercase(Locale.US)
                val verifiedGoogleRootSpkiSha256Hex = MeshWireValidator.sha256Hex(
                    StrongBoxKeystoreManager.decodeLowerHexStrict(
                        verified.rootSubjectPublicKeySpkiDerHex.trim().lowercase(Locale.US)
                    )
                ).lowercase(Locale.US)
                if (verifiedGoogleRootSpkiSha256Hex !in allowedRoots) {
                    throw SecurityException(
                        "Android Key Attestation root SPKI SHA-256 '$verifiedGoogleRootSpkiSha256Hex' is not in official pinned Google Hardware Attestation Root CAs."
                    )
                }
                advanceWalStage(AndroidEnrollmentTransactionStage.AFTER_ATTESTATION) { rec ->
                    rec.copy(targetPubkeyHex = cleanBioPub, targetDeviceId = verified.deviceId)
                }
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_ATTESTATION)

                // Stage 5: AFTER_KEYSTORE_PERSIST
                keystoreBackend.hardwareBiometricKeystoreProvider?.savePersistedAttestationReceipt(
                    StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt.fromMaterial(
                        material.copy(
                            alias = stagingAlias,
                            publicKeyUncompressedHex = cleanBioPub,
                            deviceId = verified.deviceId,
                            provenance = verified.provenance,
                            securityLevel = verified.securityLevel,
                            attestationSecurityLevel = verified.attestationSecurityLevel,
                            biometricEnrollmentSignatureHex = verified.biometricEnrollmentSignatureHex
                        )
                    )
                )
                advanceWalStage(AndroidEnrollmentTransactionStage.AFTER_KEYSTORE_PERSIST)
                faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_KEYSTORE_PERSIST)

                // Stage 6: DURING_VAULT_ROOT_ENROLL
                advanceWalStage(AndroidEnrollmentTransactionStage.DURING_VAULT_ROOT_ENROLL)
                val provisioned = keystoreBackend.loadOrCreateVaultKey32()
                try {
                    enrollTrustedRootSpkiPinInSwmvVault(
                        vaultDir = vaultDir,
                        key32 = provisioned.key32,
                        verifiedRootSpkiSha256Hex = verifiedGoogleRootSpkiSha256Hex,
                        allowedRoots = allowedRoots
                    )
                    faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_VAULT_ROOT_ENROLL)

                    // Stage 7: DURING_VAULT_BIOMETRIC_CONFIRM
                    advanceWalStage(AndroidEnrollmentTransactionStage.DURING_VAULT_BIOMETRIC_CONFIRM)
                    val resp: JSONObject = if (usingJvmFallbackCore) {
                        val rootIdForRecord = verified.rootPublicKeyUncompressedHex?.takeIf { it.isNotBlank() }
                            ?.lowercase(Locale.US)
                            ?: verifiedGoogleRootSpkiSha256Hex
                        persistEnrolledHardwareBiometricInSwmvVaultIfChanged(
                            key32 = provisioned.key32,
                            deviceId = verified.deviceId,
                            platform = "android",
                            provenance = mappedProvenance,
                            biometricPubkeyHex = cleanBioPub,
                            rootIdentifierHex = rootIdForRecord,
                            enrolledAtMs = validationTime.time
                        )
                        JSONObject()
                            .put("ok", true)
                            .put("enrolled", true)
                            .put("biometric_pubkey_hex", cleanBioPub)
                            .put("root_spki_sha256_hex", verifiedGoogleRootSpkiSha256Hex)
                            .put("biometric_enrollment_signature_hex", verified.biometricEnrollmentSignatureHex)
                            .put("key_provenance", mappedProvenance.rustHsmPosture)
                            .put("honest_key_provenance", mappedProvenance.wireLabel)
                            .put("cloud_egress_bytes", 0)
                    } else {
                        val enrollPayload = JSONObject().apply {
                            put("device_id", verified.deviceId)
                            put("platform", "android")
                            put(
                                "hardware_attestation",
                                JSONObject().apply {
                                    put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
                                    put("biometric_pubkey_hex", cleanBioPub)
                                    put("x509_chain_der_hex", JSONArray(verified.x509ChainDerHex))
                                    put("attestation_chain_der_base64", JSONArray(verified.attestationChainDerBase64))
                                    put("challenge_nonce_hex", verified.challengeNonceHex)
                                    put("biometric_enrollment_signature_hex", verified.biometricEnrollmentSignatureHex)
                                    put("key_provenance", mappedProvenance.rustHsmPosture)
                                    put("hardware_backed", true)
                                    put("attestation_format", StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1)
                                }
                            )
                        }.toString()
                        val confirmResp = withHandle { h ->
                            confirmBiometricIntentOnHandleLocked(h, "enroll_hardware_biometric", null, enrollPayload)
                        }
                        if (!confirmResp.optBoolean("ok", false)) {
                            throw SecurityException(
                                "Google-attested hardware biometric enrollment rejected (${confirmResp.optString("error_code")}): ${confirmResp.optString("error")}"
                            )
                        }
                        confirmResp
                    }
                    faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_VAULT_BIOMETRIC_CONFIRM)

                    // Stage 8: DURING_VAULT_READBACK
                    advanceWalStage(AndroidEnrollmentTransactionStage.DURING_VAULT_READBACK)
                    val readback = readPersistedVaultBiometricEnrollmentOrNull(key32Override = provisioned.key32)
                        ?: throw SecurityException("vault_readback_failed: persisted mesh_biometric.enc failed decryption or root verification")
                    if (!readback.biometricPubkeyHex.equals(cleanBioPub, ignoreCase = true)) {
                        throw SecurityException(
                            "vault_readback_mismatch: expected enrolled pubkey $cleanBioPub, read back ${readback.biometricPubkeyHex}"
                        )
                    }
                    faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_VAULT_READBACK)

                    // Stage 9: AFTER_ALIAS_SWITCH — atomically switch active-alias pointer to stagingAlias B!
                    enrollmentCoordinator.writeActiveAliasAtomically(
                        AndroidBiometricActiveAliasRecord(
                            schemaVersion = 1,
                            activeAlias = stagingAlias,
                            publicKeyUncompressedHex = cleanBioPub,
                            opGeneration = ownerGen,
                            updatedAtMs = System.currentTimeMillis()
                        )
                    )
                    advanceWalStage(AndroidEnrollmentTransactionStage.AFTER_ALIAS_SWITCH)
                    faultInjector?.invoke(AndroidEnrollmentTransactionStage.AFTER_ALIAS_SWITCH)

                    // Stage 10: DURING_FINAL_RECONCILIATION
                    advanceWalStage(AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION)
                    faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION)
                    enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "enroll_google_attested_biometric_key")

                    enrolledBiometricPubkeyHex = cleanBioPub
                    enrolledBiometricDeviceId = verified.deviceId
                    enrolledBiometricGoogleChainVerified = true
                    enrolledBiometricProvenance = mappedProvenance
                    enrolledBiometricAlias = stagingAlias
                    enrolledAliasWasPresentInProvider = keystoreBackend.hardwareBiometricKeystoreProvider
                        ?.let { runCatching { it.containsAlias(stagingAlias) }.getOrDefault(false) } == true

                    // P0 invariant: delete old alias A ONLY AFTER commit + read-back + pointer switch all succeed!
                    if (previousActiveAlias.isNotBlank() && previousActiveAlias != stagingAlias) {
                        runCatching {
                            keystoreBackend.hardwareBiometricKeystoreProvider?.deleteKeyEntryQuietly(previousActiveAlias)
                        }
                    }
                    enrollmentCoordinator.deleteWalIfExists()

                    resp.put("active_alias", stagingAlias)
                    resp.put("root_spki_sha256_hex", verifiedGoogleRootSpkiSha256Hex)
                    resp.put("honest_key_provenance", mappedProvenance.wireLabel)
                    resp.put("op_generation", ownerGen)
                    resp.put("idempotent_replay", false)
                    resp.put("key_minted", keyMinted)
                    return@withExclusiveOperationGeneration resp
                } finally {
                    provisioned.zeroize()
                }
            } catch (forwardErr: Throwable) {
                enrollmentCoordinator.lastFailureDetail = forwardErr.message ?: forwardErr.javaClass.simpleName
                try {
                    advanceWalStage(AndroidEnrollmentTransactionStage.DURING_COMPENSATION)
                    faultInjector?.invoke(AndroidEnrollmentTransactionStage.DURING_COMPENSATION)
                    enrollmentCoordinator.restoreFilesFromWalRecord(
                        wal = walRecord,
                        keystoreProvider = keystoreBackend.hardwareBiometricKeystoreProvider
                    ) { prevPub, prevDev, prevProv, prevGoogle, prevAlias ->
                        restoreInMemoryBiometricEnrollmentState(
                            prevPub = prevPub,
                            prevDev = prevDev,
                            prevProv = prevProv,
                            prevGoogle = prevGoogle,
                            prevAlias = prevAlias
                        )
                    }
                    enrollmentCoordinator.deleteWalIfExists()
                    enrollmentCoordinator.clearRepairLatchAfterCompensation()
                } catch (compErr: Throwable) {
                    val reason = "Enrollment compensation failed after '${forwardErr.message}': ${compErr.message}"
                    enrollmentCoordinator.latchRepairRequired(walRecord, reason)
                    throw SecurityException("enrollment_repair_required: $reason", compErr)
                }
                if (AndroidEnrollmentTransactionCoordinator.isKeyPermanentlyInvalidatedThrowable(forwardErr)) {
                    enrollmentCoordinator.latchRevocationLock(
                        reason = AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED,
                        detail = forwardErr.message ?: AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED.userSummary,
                        revokedAlias = walRecord.previousActiveAlias
                    )
                }
                throw forwardErr
            }
        }
    }

    private fun persistEnrolledHardwareBiometricInSwmvVaultIfChanged(
        key32: ByteArray,
        deviceId: String,
        platform: String,
        provenance: HonestKeystoreKeyProvenance,
        biometricPubkeyHex: String,
        rootIdentifierHex: String,
        enrolledAtMs: Long
    ) {
        val cleanPub = biometricPubkeyHex.trim().lowercase(Locale.US)
        val cleanDev = deviceId.trim()
        val existing = readPersistedVaultBiometricEnrollmentOrNull(key32Override = key32)
        if (existing != null &&
            existing.biometricPubkeyHex.equals(cleanPub, ignoreCase = true) &&
            existing.deviceId == cleanDev &&
            existing.keyProvenance == provenance
        ) {
            return
        }
        val recJson = JSONObject()
            .put("device_id", cleanDev)
            .put("platform", platform.trim().lowercase(Locale.US))
            .put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
            .put("key_provenance", provenance.rustHsmPosture)
            .put("biometric_pubkey_uncompressed_hex", cleanPub)
            .put("attestation_root_pubkey_uncompressed_hex", rootIdentifierHex.trim().lowercase(Locale.US))
            .put("enrolled_at_ms", if (enrolledAtMs > 0L) enrolledAtMs else System.currentTimeMillis())
            .toString()
            .toByteArray(StandardCharsets.UTF_8)
        try {
            val enc = encryptSwmvV1Bytes(
                key32 = key32,
                aadUtf8 = "selfware-mobile:v1:_mesh_biometric:p256_enrollment",
                plaintextBytes = recJson
            )
            writeVaultSwmvAtomically(
                File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME),
                enc
            )
        } finally {
            recJson.fill(0)
        }
    }

    /**
     * Enrolls a verified official Google Hardware Attestation Root CA SPKI SHA-256 pin into
     * `<vaultDir>/trusted_attestation_roots.enc` (`SWMV` v1 AES-256-GCM).
     *
     * Strictly fail-closed: refuses any pin outside [StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX],
     * so release builds can NEVER self-seed arbitrary or software attestation roots (`P0 #2`).
     */
    internal fun enrollVerifiedOfficialGoogleRootSpkiPinInSwmvVault(
        vaultDir: File,
        key32: ByteArray,
        verifiedGoogleRootSpkiSha256Hex: String
    ) {
        enrollTrustedRootSpkiPinInSwmvVault(
            vaultDir = vaultDir,
            key32 = key32,
            verifiedRootSpkiSha256Hex = verifiedGoogleRootSpkiSha256Hex,
            allowedRoots = StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
        )
    }

    private fun enrollTrustedRootSpkiPinInSwmvVault(
        vaultDir: File,
        key32: ByteArray,
        verifiedRootSpkiSha256Hex: String,
        allowedRoots: Set<String>
    ) {
        if (allowedRoots != StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX) {
            enforceDebugOnlyTestEnrollmentGuard("enrollTrustedRootSpkiPinInSwmvVault.customRoots")
        }
        val cleanPin = verifiedRootSpkiSha256Hex.trim().lowercase(Locale.US)
        if (cleanPin !in allowedRoots) {
            throw SecurityException(
                "Refusing to enroll non-Google attestation root SPKI SHA-256 '$cleanPin' in trusted_attestation_roots.enc"
            )
        }
        val aadUtf8 = "selfware-mobile:v1:trusted-attestation-roots"
        val rootsFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)

        val existingBytes = decryptSwmvV1BytesOrNull(key32 = key32, aadUtf8 = aadUtf8, targetFile = rootsFile)
        val mergedObj = try {
            existingBytes?.let { JSONObject(String(it, StandardCharsets.UTF_8)) } ?: JSONObject()
        } catch (_: Exception) {
            JSONObject()
        } finally {
            existingBytes?.fill(0)
        }

        val p256Arr = mergedObj.optJSONArray("trusted_roots_p256_uncompressed_hex") ?: JSONArray()
        val spkiArr = mergedObj.optJSONArray("trusted_roots_spki_sha256_hex") ?: JSONArray()
        val certsArr = mergedObj.optJSONArray("trusted_root_certs_der_hex") ?: JSONArray()
        val revokedArr = mergedObj.optJSONArray("revoked_serials") ?: JSONArray()

        for (i in 0 until spkiArr.length()) {
            if (spkiArr.optString(i, "").equals(cleanPin, ignoreCase = true) && rootsFile.isFile) {
                return
            }
        }
        spkiArr.put(cleanPin)
        mergedObj.put("trusted_roots_p256_uncompressed_hex", p256Arr)
        mergedObj.put("trusted_roots_spki_sha256_hex", spkiArr)
        mergedObj.put("trusted_root_certs_der_hex", certsArr)
        mergedObj.put("revoked_serials", revokedArr)

        val plainBytes = mergedObj.toString().toByteArray(StandardCharsets.UTF_8)
        try {
            val out = encryptSwmvV1Bytes(key32 = key32, aadUtf8 = aadUtf8, plaintextBytes = plainBytes)
            writeVaultSwmvAtomically(rootsFile, out)
        } finally {
            plainBytes.fill(0)
        }
    }

    /**
     * Debug/test-only synthetic P-256 root seeding & biometric key enrollment (`P0 #2`):
     * - `internal` module visibility AND hard runtime `BuildConfig.DEBUG` guard via
     *   [enforceDebugOnlyTestEnrollmentGuard] so release builds throw [SecurityException] immediately
     *   and can NEVER self-seed software EC keypairs into `trusted_attestation_roots.enc`.
     */
    internal fun enrollHardwareBiometricIntentKey(
        deviceId: String = "android-sovereign-device",
        platform: String = "android",
        biometricPubkeyUncompressedHex: String,
        attestationRootKeyPair: KeyPair,
        provenance: HonestKeystoreKeyProvenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
    ): JSONObject {
        enforceDebugOnlyTestEnrollmentGuard(operation = "enrollHardwareBiometricIntentKey")
        enrollmentCoordinator.ensureProtectedOperationAllowed("enrollHardwareBiometricIntentKey")
        provenance.requireTrustedOrDebugEnrolledRootOrThrow("enroll_hardware_biometric")
        val honestEnrolledProvenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
        val cleanBioPub = biometricPubkeyUncompressedHex.trim().lowercase(Locale.US)
        require(MeshWireValidator.isValidHex(cleanBioPub, 65) && cleanBioPub.startsWith("04")) {
            "Expected 65-byte uncompressed P-256 biometric public key hex"
        }
        val rootEcPub = attestationRootKeyPair.public as? ECPublicKey
            ?: throw SecurityException("Attestation root must be an EC P-256 keypair")
        val rootPubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(rootEcPub)
        require(!cleanBioPub.equals(rootPubHex, ignoreCase = true)) {
            "Self-signed biometric key rejected: attestation root must differ from biometric key"
        }

        if (usingJvmFallbackCore) {
            enrolledBiometricPubkeyHex = cleanBioPub
            enrolledBiometricGoogleChainVerified = false
            enrolledBiometricProvenance = honestEnrolledProvenance
            return JSONObject()
                .put("ok", true)
                .put("enrolled", true)
                .put("biometric_pubkey_hex", cleanBioPub)
                .put("attestation_root_pubkey_hex", rootPubHex)
                .put("key_provenance", honestEnrolledProvenance.rustHsmPosture)
                .put("honest_key_provenance", honestEnrolledProvenance.wireLabel)
                .put("cloud_egress_bytes", 0)
        }

        val provisioned = keystoreBackend.loadOrCreateVaultKey32()
        try {
            seedTrustedP256RootInSwmvVault(vaultDir, provisioned.key32, rootPubHex)
        } finally {
            provisioned.zeroize()
        }

        withHandle { h ->
            SelfwareCoreJni.nativeSetDebugTestSeamsJson(h, true)
        }

        val attestTx =
            "selfware-mesh-hw-attest:v1:${deviceId.trim()}:${platform.trim().lowercase(Locale.US)}:$cleanBioPub:hardware_backed=true"
        val signer = Signature.getInstance("SHA256withECDSA")
        signer.initSign(attestationRootKeyPair.private)
        val attestSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(signer, attestTx)
        val enrollPayload = JSONObject().apply {
            put("device_id", deviceId.trim())
            put("platform", platform.trim().lowercase(Locale.US))
            put(
                "hardware_attestation",
                JSONObject().apply {
                    put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
                    put("biometric_pubkey_hex", cleanBioPub)
                    put("attestation_root_pubkey_hex", rootPubHex)
                    put("attestation_cert_signature_hex", attestSigHex)
                    put("key_provenance", honestEnrolledProvenance.rustHsmPosture)
                    put("hardware_backed", true)
                    put("attestation_format", "p256_root_transcript_v1")
                }
            )
        }.toString()
        val resp = confirmBiometricIntentJson("enroll_hardware_biometric", null, enrollPayload)
        if (!resp.optBoolean("ok", false)) {
            throw SecurityException(
                "Hardware biometric key enrollment rejected (${resp.optString("error_code")}): ${resp.optString("error")}"
            )
        }
        enrolledBiometricPubkeyHex = cleanBioPub
        enrolledBiometricGoogleChainVerified = false
        enrolledBiometricProvenance = honestEnrolledProvenance
        resp.put("key_provenance", honestEnrolledProvenance.rustHsmPosture)
        resp.put("honest_key_provenance", honestEnrolledProvenance.wireLabel)
        return resp
    }

    private fun seedTrustedP256RootInSwmvVault(
        vaultDir: File,
        key32: ByteArray,
        rootPubHex: String
    ) {
        enforceDebugOnlyTestEnrollmentGuard(operation = "seedTrustedP256RootInSwmvVault")
        val rootsJson = JSONObject().apply {
            put("trusted_roots_p256_uncompressed_hex", JSONArray().put(rootPubHex.lowercase(Locale.US)))
            put("trusted_roots_spki_sha256_hex", JSONArray())
            put("trusted_root_certs_der_hex", JSONArray())
            put("revoked_serials", JSONArray())
        }.toString().toByteArray(StandardCharsets.UTF_8)
        val nonce12 = ByteArray(12).also { SecureRandom().nextBytes(it) }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key32, "AES"), GCMParameterSpec(128, nonce12))
        cipher.updateAAD("selfware-mobile:v1:trusted-attestation-roots".toByteArray(StandardCharsets.UTF_8))
        val ciphertext = cipher.doFinal(rootsJson)
        val out = ByteArray(4 + 1 + 12 + ciphertext.size)
        out[0] = 'S'.code.toByte()
        out[1] = 'W'.code.toByte()
        out[2] = 'M'.code.toByte()
        out[3] = 'V'.code.toByte()
        out[4] = 1.toByte()
        System.arraycopy(nonce12, 0, out, 5, 12)
        System.arraycopy(ciphertext, 0, out, 17, ciphertext.size)
        File(vaultDir, "trusted_attestation_roots.enc").writeBytes(out)
    }

    /**
     * Lock-free cancellation of in-flight native V2 synthesis/voice turns (`operationId == 0L` cancels all active operations).
     */
    override fun cancelOperation(operationId: Long): Int {
        if (operationId <= 0L) {
            activeCallbacks.values.forEach { it.set(true) }
        } else {
            activeCallbacks[operationId]?.set(true)
        }
        val urgent = urgentRawHandle
        if (urgent != 0L && operationId <= 0L) {
            SelfwareCoreJni.cancelActiveOperation(urgent)
        }
        val h = tryAcquireHandleOrZero()
        if (h == 0L) return -1
        return try {
            SelfwareCoreJni.nativeCancelOperation(h, operationId.coerceAtLeast(0L))
        } catch (_: UnsatisfiedLinkError) {
            if (SelfwareCoreJni.cancelActiveOperation(h)) 0 else -1
        } finally {
            releaseHandle()
        }
    }

    /** Lock-free cancellation of an active long-running native operation (`P1 #5`). */
    fun cancelActiveOperation(): Boolean {
        activeCallbacks.values.forEach { it.set(true) }
        val h = urgentRawHandle
        if (h == 0L) return false
        val cancelledV1 = SelfwareCoreJni.cancelActiveOperation(h)
        val cancelledV2 = runCatching { SelfwareCoreJni.nativeCancelOperation(h, 0L) == 0 }.getOrDefault(false)
        return cancelledV1 || cancelledV2
    }

    /** Lock-free urgent lifecycle / thermal pressure notification bypassing the client mutex (`P1 #5`). */
    fun notifyLifecycleUrgent(
        event: MobileLifecycleEvent,
        thermalLevel: MobileThermalLevel
    ): Boolean {
        val h = urgentRawHandle
        return if (h != 0L) SelfwareCoreJni.notifyLifecycleUrgent(h, event, thermalLevel) else false
    }

    fun probeDeviceRawJson(): JSONObject = withHandle { h ->
        val json = SelfwareCoreJni.nativeProbeDeviceJson(h)
            ?: error("sw_mobile_probe_device_json returned null")
        recordKnownOpGenerationFromRawJson(json)
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(json)
    }

    fun probeDevice(): DeviceProbeReport = withHandle { h ->
        val json = SelfwareCoreJni.nativeProbeDeviceJson(h)
            ?: error("sw_mobile_probe_device_json returned null")
        recordKnownOpGenerationFromRawJson(json)
        val report = SelfwareJsonParser.parseDeviceProbeReport(json)
        if (!report.ok) {
            throw IllegalStateException(report.error ?: "sw_mobile_probe_device_json reported ok=false")
        }
        report
    }

    /** Discovers, SHA-256 verifies, and loads on-device FunctionGemma 270M + LFM3-1.7B GSQ-RCO weights. */
    fun loadModels(modelsDir: File = this.modelsDir): LoadedModelsReport = withHandle { h ->
        modelsLoadedAttempted = true
        lastLoadedModelsDir = modelsDir
        val json = SelfwareCoreJni.nativeLoadModels(h, modelsDir.absolutePath)
            ?: error("sw_mobile_load_models returned null")
        val report = SelfwareJsonParser.parseLoadedModelsReport(json)
        if (!report.ok && !report.error.isNullOrEmpty()) {
            throw IllegalStateException(report.error)
        }
        report
    }

    /** Runs the full cancellable on-device Voice Morph loop via `sw_mobile_voice_command_v2`. */
    fun voiceCommand(
        transcript: String,
        activeAppId: String? = null,
        onToken: ((String) -> Boolean)? = null
    ): VoiceCommandResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val opToken = nextOpSeq.getAndIncrement()
        val cancelFlag = AtomicBoolean(false)
        activeCallbacks[opToken] = cancelFlag
        try {
            val callback = TokenStreamCallback { token ->
                if (cancelFlag.get()) {
                    false
                } else {
                    val keepGoing = onToken?.invoke(token) ?: true
                    if (!keepGoing) cancelFlag.set(true)
                    keepGoing && !cancelFlag.get()
                }
            }
            val json = SelfwareCoreJni.nativeVoiceCommandV2(
                handle = h,
                transcriptUtf8 = transcript,
                activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
                callback = callback
            ) ?: error("sw_mobile_voice_command_v2 returned null")
            if (cancelFlag.get()) {
                throw CancellationException("Voice command cancelled")
            }
            recordKnownOpGenerationFromRawJson(json)
            val result = SelfwareJsonParser.parseVoiceCommandResult(json)
            if (!result.ok && !result.error.isNullOrEmpty()) {
                if (result.error.contains("cancel", ignoreCase = true)) {
                    throw CancellationException(result.error)
                }
                throw IllegalStateException(result.error)
            }
            recordKnownOpGenerationFromRawJson(json)
            result.bundle?.let { b ->
                if (b.appId.isNotEmpty() && b.version >= 1) {
                    latestKnownAppVersions[b.appId] = b.version
                }
            }
            result
        } finally {
            activeCallbacks.remove(opToken)
        }
    }

    /** Monotonic observed `op_generation` fenced across widget actions and workspace/app rollbacks. */
    val lastObservedOpGeneration: Long
        get() = latestKnownOpGeneration.get().coerceAtLeast(1L)

    /** Advances [lastObservedOpGeneration] monotonically when [opGeneration] is positive. */
    fun observeOpGeneration(opGeneration: Long): Long {
        if (opGeneration <= 0L) return lastObservedOpGeneration
        return latestKnownOpGeneration.updateAndGet { prev -> maxOf(prev, opGeneration) }.coerceAtLeast(1L)
    }

    /** Returns the client-cached [MicroAppBundle] for [appId], or `null` if uncached or invalidated by rollback. */
    fun cachedMicroAppOrNull(appId: String): MicroAppBundle? = cachedMicroApps[appId.trim()]

    /** Invalidates all cached micro-app versions and bundle/data snapshots (e.g. after workspace rollback). */
    fun invalidateCachedMicroAppState() {
        latestKnownAppVersions.clear()
        cachedMicroApps.clear()
    }

    private fun cacheMicroAppSnapshot(bundle: MicroAppBundle) {
        if (bundle.appId.isNotEmpty() && bundle.version >= 1) {
            latestKnownAppVersions[bundle.appId] = bundle.version
            cachedMicroApps[bundle.appId] = bundle
        }
    }

    private fun recordKnownOpGenerationFromRawJson(rawJson: String) {
        val opGen = runCatching {
            val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
            if (obj.has("recovery_pending") || obj.has("recoveryPending")) {
                isRollbackRecoveryPending = obj.optBoolean(
                    "recovery_pending",
                    obj.optBoolean("recoveryPending", false)
                )
            } else if (obj.optString("error_code", "") == "rollback_recovery_pending" ||
                obj.optString("error_code", "") == "rollback_recovery_failed"
            ) {
                isRollbackRecoveryPending = true
            }
            if (obj.optInt("recovered_workspaces", 0) > 0) {
                invalidateCachedMicroAppState()
            }
            val top = obj.optLong("op_generation", 0L)
            when {
                top > 0L -> top
                (obj.optJSONObject("lifecycle")?.optLong("op_generation", 0L) ?: 0L) > 0L ->
                    obj.optJSONObject("lifecycle")?.optLong("op_generation", 0L) ?: 0L
                else -> obj.optJSONObject("bundle")?.optLong("op_generation", 0L) ?: 0L
            }
        }.onFailure { err ->
            if (err is NativeBridgeFatalException) throw err
        }.getOrDefault(0L)
        if (opGen > 0L) {
            observeOpGeneration(opGen)
        }
    }

    private fun recordKnownAppVersionFromRawJson(rawJson: String, fallbackAppId: String? = null) {
        runCatching {
            val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
            val bundleObj = obj.optJSONObject("bundle")
            val renderedObj = obj.optJSONObject("rendered_state")
            val resolvedAppId = listOf(
                bundleObj?.optString("app_id", "")?.trim().orEmpty(),
                obj.optString("app_id", "").trim(),
                renderedObj?.optString("app_id", "")?.trim().orEmpty(),
                fallbackAppId?.trim().orEmpty()
            ).firstOrNull { it.isNotEmpty() }.orEmpty()
            if (resolvedAppId.isEmpty()) return@runCatching
            val candidateVersion = listOf(
                bundleObj?.optInt("version", 0) ?: 0,
                obj.optInt("new_version", 0),
                obj.optInt("active_version", 0),
                obj.optInt("version", 0),
                renderedObj?.optInt("version", 0) ?: 0
            ).firstOrNull { it >= 1 } ?: 0
            if (candidateVersion >= 1) {
                latestKnownAppVersions[resolvedAppId] = candidateVersion
            }
        }
    }

    /** Returns the live core `op_generation` from `SwMobileHandle` (falling back to cached generation when mocked). */
    fun resolveCurrentOpGeneration(): Long {
        if (!usingJvmFallbackCore) {
            runCatching {
                withHandle { h ->
                    val json = SelfwareCoreJni.nativePrivacyLedgerJson(h)
                    if (json != null) {
                        recordKnownOpGenerationFromRawJson(json)
                    }
                }
            }
        }
        return latestKnownOpGeneration.get().coerceAtLeast(1L)
    }

    /** Runs the full on-device Voice Morph loop with live UX state (`ux=...`) and local Vision digest (`vis=...`). */
    fun voiceCommandWithContext(
        transcript: String,
        activeAppId: String? = null,
        activeWorkspaceId: String? = null,
        uxContextJson: String? = null,
        visionDigestJson: String? = null,
        onToken: ((String) -> Boolean)? = null
    ): VoiceCommandResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val opToken = nextOpSeq.getAndIncrement()
        val cancelFlag = AtomicBoolean(false)
        activeCallbacks[opToken] = cancelFlag
        try {
            val callback = TokenStreamCallback { token ->
                if (cancelFlag.get()) {
                    false
                } else {
                    val keepGoing = onToken?.invoke(token) ?: true
                    if (!keepGoing) cancelFlag.set(true)
                    keepGoing && !cancelFlag.get()
                }
            }
            val json = SelfwareCoreJni.nativeVoiceCommandWithContext(
                handle = h,
                transcriptUtf8 = transcript,
                activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
                activeWsIdUtf8 = activeWorkspaceId?.takeIf { it.isNotEmpty() },
                uxContextJsonUtf8 = uxContextJson?.takeIf { it.isNotEmpty() },
                visionDigestJsonUtf8 = visionDigestJson?.takeIf { it.isNotEmpty() },
                callback = callback
            ) ?: error("sw_mobile_voice_command_with_context returned null")
            if (cancelFlag.get()) {
                throw CancellationException("Voice command cancelled")
            }
            recordKnownOpGenerationFromRawJson(json)
            val result = SelfwareJsonParser.parseVoiceCommandResult(json)
            if (!result.ok && !result.error.isNullOrEmpty()) {
                if (result.error.contains("cancel", ignoreCase = true)) {
                    throw CancellationException(result.error)
                }
                throw IllegalStateException(result.error)
            }
            result.bundle?.let { b ->
                if (b.appId.isNotEmpty() && b.version >= 1) {
                    latestKnownAppVersions[b.appId] = b.version
                }
            }
            result
        } finally {
            activeCallbacks.remove(opToken)
        }
    }

    /** Dispatches a fenced interactive widget action via `sw_mobile_build_widget_action_json` + `sw_mobile_dispatch_action`. */
    fun dispatchFencedWidgetAction(
        fence: WidgetOperationFence,
        actionId: String,
        widgetKind: String? = null,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null
    ): ActionDispatchResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val observedGen = lastObservedOpGeneration
        if (fence.opGeneration <= 0L || fence.opGeneration < observedGen) {
            throw IllegalStateException(
                "action_completion_mismatch: stale widget fence op_generation=${fence.opGeneration} < observed op_generation=$observedGen"
            )
        }
        if (usingJvmFallbackCore) {
            return@ensureVaultProvisionedForWriteLocked dispatchFencedWidgetActionJvmFallback(
                fence = fence,
                actionId = actionId,
                inputs = inputs
            )
        }
        val payloadJson = SelfwareCoreJni.buildWidgetActionJson(
            appId = fence.appId,
            actionId = actionId,
            expectedVersion = fence.expectedVersion,
            opGeneration = fence.opGeneration,
            widgetKind = widgetKind,
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        )
        val json = SelfwareCoreJni.nativeDispatchAction(h, fence.appId, payloadJson)
            ?: error("sw_mobile_dispatch_action returned null")
        recordKnownOpGenerationFromRawJson(json)
        recordKnownAppVersionFromRawJson(json, fallbackAppId = fence.appId)
        val result = SelfwareJsonParser.parseActionDispatchResult(json)
        if (!result.ok && !result.error.isNullOrEmpty()) {
            throw IllegalStateException(result.error)
        }
        if (result.appId.isNotEmpty() && result.appId != fence.appId) {
            throw IllegalStateException(
                "Action dispatch app_id mismatch: expected '${fence.appId}', got '${result.appId}'"
            )
        }
        val effectiveAppId = result.appId.ifEmpty { fence.appId }
        val updatedVer = result.expectedVersion?.takeIf { it >= 1 }
        if (effectiveAppId.isNotEmpty() && updatedVer != null) {
            latestKnownAppVersions[effectiveAppId] = maxOf(latestKnownAppVersions[effectiveAppId] ?: 1, updatedVer)
        }
        cachedMicroApps[effectiveAppId]?.let { prevCached ->
            cachedMicroApps[effectiveAppId] = prevCached.copy(renderedState = result.renderedState)
        }
        result.copy(
            expectedVersion = result.expectedVersion ?: fence.expectedVersion,
            opGeneration = result.opGeneration ?: fence.opGeneration
        )
    }

    /** Dispatches an interactive widget action via `sw_mobile_dispatch_action` and returns live `RenderedAppState`. */
    fun dispatchAction(
        appId: String,
        actionId: String,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null,
        expectedVersion: Int = 0,
        opGeneration: Long = latestKnownOpGeneration.get().coerceAtLeast(1L),
        widgetKind: String? = null
    ): ActionDispatchResult {
        val resolvedExpectedVersion = if (expectedVersion > 0) {
            expectedVersion
        } else {
            runCatching { getMicroApp(appId).version }.getOrNull()?.takeIf { it >= 1 }
                ?: latestKnownAppVersions[appId]
                ?: 1
        }
        return dispatchFencedWidgetAction(
            fence = WidgetOperationFence(
                opGeneration = opGeneration.coerceAtLeast(1L),
                appId = appId,
                expectedVersion = resolvedExpectedVersion.coerceAtLeast(1)
            ),
            actionId = actionId,
            widgetKind = widgetKind,
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        )
    }

    fun routeVoiceIntent(transcript: String): VoiceIntentResult = withHandle { h ->
        val json = SelfwareCoreJni.nativeRouteVoiceIntent(h, transcript)
            ?: error("sw_mobile_route_voice_intent returned null")
        SelfwareJsonParser.parseVoiceIntentResult(json)
    }

    fun buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        onToken: (String) -> Boolean
    ): MicroAppBundle = ensureVaultProvisionedForWriteLocked { h ->
        val opToken = nextOpSeq.getAndIncrement()
        val cancelFlag = AtomicBoolean(false)
        activeCallbacks[opToken] = cancelFlag
        try {
            val json = SelfwareCoreJni.nativeBuildOrEditMicroAppV2(
                handle = h,
                promptUtf8 = voiceInstruction,
                targetAppIdUtf8 = appId.ifEmpty { null },
                neuralBundleJsonUtf8 = null,
                callback = TokenStreamCallback { token ->
                    if (cancelFlag.get()) {
                        false
                    } else {
                        val keepGoing = onToken(token)
                        if (!keepGoing) cancelFlag.set(true)
                        keepGoing && !cancelFlag.get()
                    }
                }
            ) ?: error("sw_mobile_build_or_edit_micro_app_v2 returned null")
            if (cancelFlag.get()) {
                throw CancellationException("Micro-app synthesis cancelled")
            }
            recordKnownOpGenerationFromRawJson(json)
            SelfwareJsonParser.parseMicroAppBundle(json).also { bundle ->
                if (bundle.appId.isNotEmpty() && bundle.version >= 1) {
                    latestKnownAppVersions[bundle.appId] = bundle.version
                }
            }
        } finally {
            activeCallbacks.remove(opToken)
        }
    }

    fun listMicroApps(): List<MicroAppBundle> = withHandle { h ->
        if (usingJvmFallbackCore) {
            return@withHandle jvmFallbackLock.withLock {
                jvmFallbackApps.values.map { rec ->
                    val b = buildJvmFallbackMicroAppBundle(rec)
                    cacheMicroAppSnapshot(b)
                    b
                }
            }
        }
        val json = SelfwareCoreJni.nativeListMicroAppsJson(h)
            ?: error("sw_mobile_list_micro_apps_json returned null")
        recordKnownOpGenerationFromRawJson(json)
        val summaries = SelfwareJsonParser.parseMicroAppList(json)
        summaries.map { summary ->
            val resolved = if (summary.ui.id.startsWith("placeholder-")) {
                runCatching {
                    val detailJson = SelfwareCoreJni.nativeGetMicroAppJson(h, summary.appId)
                    if (detailJson != null) SelfwareJsonParser.parseMicroAppBundle(detailJson) else summary
                }.getOrDefault(summary)
            } else {
                summary
            }
            cacheMicroAppSnapshot(resolved)
            resolved
        }
    }

    fun getMicroApp(appId: String): MicroAppBundle = withHandle { h ->
        if (usingJvmFallbackCore) {
            return@withHandle jvmFallbackLock.withLock {
                val rec = jvmFallbackApps[appId.trim()]
                    ?: throw IllegalStateException("Micro-app '$appId' not found in vault")
                buildJvmFallbackMicroAppBundle(rec).also { cacheMicroAppSnapshot(it) }
            }
        }
        val json = SelfwareCoreJni.nativeGetMicroAppJson(h, appId)
            ?: error("sw_mobile_get_micro_app_json returned null")
        recordKnownOpGenerationFromRawJson(json)
        SelfwareJsonParser.parseMicroAppBundle(json).also { bundle ->
            cacheMicroAppSnapshot(bundle)
        }
    }

    fun rollbackMicroApp(appId: String, targetVersion: Long = 0L): MicroAppBundle =
        enrollmentCoordinator.withExclusiveOperationGeneration("rollback_micro_app") { ownerGen ->
            ensureVaultProvisionedForWriteLocked { h ->
                val json = SelfwareCoreJni.nativeRollbackMicroApp(h, appId, targetVersion)
                    ?: error("sw_mobile_rollback_micro_app returned null")
                recordKnownOpGenerationFromRawJson(json)
                enrollmentCoordinator.syncGenerationAtLeast(lastObservedOpGeneration)
                SelfwareJsonParser.parseMicroAppBundle(json).also { bundle ->
                    cacheMicroAppSnapshot(bundle)
                    enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "rollback_micro_app")
                }
            }
        }

    private fun applyClientLedgerPostureOverrides(parsed: PrivacyLedger): PrivacyLedger {
        var adjusted = parsed
        val witnessedPostLockDelta = currentPostLockUidTxDelta()
        if (witnessedPostLockDelta != null && witnessedPostLockDelta > 0L) {
            adjusted = adjusted.copy(
                cloudBytesSent = maxOf(adjusted.cloudBytesSent, witnessedPostLockDelta),
                osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO,
                cloudBytesMeasured = false,
                ledgerDegraded = true,
                securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED
            )
        }
        if (osWitnessUnmeasuredOverride) {
            val downgradedPosture = if (adjusted.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO) {
                PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
            } else {
                adjusted.osSocketPosture
            }
            adjusted = adjusted.copy(
                cloudBytesMeasured = false,
                osSocketPosture = downgradedPosture
            )
        }
        if (!osWitnessAirGapHardLockOverride && adjusted.airGapLocked) {
            adjusted = adjusted.copy(
                airGapLocked = false,
                cloudBytesMeasured = false
            )
        }
        if (ledgerDegraded) {
            adjusted = adjusted.copy(
                ledgerDegraded = true,
                cloudBytesMeasured = false,
                securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED
            )
        }
        return adjusted
    }

    /** Returns the cumulative OS UID TX baseline captured when the current Air-Gap Hard Lock session engaged, or `null` when unlocked/unmeasured. */
    fun currentAirGapLockBaselineUidTx(): Long? = osWitnessBaselineLock.withLock {
        airGapLockBaselineUidTx
    }

    /** Returns the latest witnessed post-lock cloud UID TX delta during the active Hard Lock session, or `null` when unlocked/unmeasured. */
    fun currentPostLockUidTxDelta(): Long? = osWitnessBaselineLock.withLock {
        lastWitnessedPostLockDeltaTx
    }

    /**
     * Private internal accounting of actual recorded `127.0.0.1` / `localhost` / `::1` loopback socket outcomes
     * (`P0 #3`: never exposed publicly to prevent arbitrary caller credit minting / WAN egress masking).
     */
    private fun recordLoopbackIpcTxBytes(bytes: Long): Long {
        if (bytes <= 0L) {
            return osWitnessBaselineLock.withLock { currentKnownLoopbackBytesSent }
        }
        return osWitnessBaselineLock.withLock {
            currentKnownLoopbackBytesSent += bytes
            currentKnownLoopbackBytesSent
        }
    }

    /**
     * Private internal accounting of actual recorded private-LAN socket outcomes
     * (`P0 #3`: never exposed publicly to prevent arbitrary caller credit minting / WAN egress masking).
     */
    private fun recordPrivateLanTxBytes(bytes: Long): Long {
        if (bytes <= 0L) {
            return osWitnessBaselineLock.withLock { currentKnownLanBytesSent }
        }
        return osWitnessBaselineLock.withLock {
            currentKnownLanBytesSent += bytes
            currentKnownLanBytesSent
        }
    }

    /** Returns cumulative known private-LAN + loopback-IPC TX bytes tracked on this client (`MB1(a)`). */
    fun currentKnownLanAndLoopbackTxBytes(): Long = osWitnessBaselineLock.withLock {
        currentKnownLanBytesSent + currentKnownLoopbackBytesSent
    }

    private fun observeLedgerLanBytes(lanBytesSent: Long) {
        if (lanBytesSent < 0L) return
        osWitnessBaselineLock.withLock {
            val flushedLedgerLan = (lanBytesSent - preConnectBlockedLedgerLanBytesSent).coerceAtLeast(0L)
            if (flushedLedgerLan > currentKnownLanBytesSent) {
                currentKnownLanBytesSent = flushedLedgerLan
            }
        }
    }

    private fun extractNormalizedUrlHost(rawUrl: String): String {
        val trimmed = rawUrl.trim()
        if (trimmed.isEmpty()) return ""
        val candidateHost = runCatching { URI(trimmed).host }.getOrNull()
            ?: runCatching { URL(trimmed).host }.getOrNull()
            ?: return ""
        return AirGapNetworkController.stripIpv6Brackets(candidateHost)
            .substringBefore('%')
            .trim()
            .lowercase(Locale.US)
    }

    private fun isLoopbackEndpointUrl(rawUrl: String): Boolean {
        val host = extractNormalizedUrlHost(rawUrl)
        if (host.isEmpty()) return false
        if (host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "0:0:0:0:0:0:0:1") {
            return true
        }
        return AirGapNetworkController.parseStrictIpLiteralOrNull(host)?.isLoopbackAddress == true
    }

    private fun isPrivateLanEndpointUrl(rawUrl: String): Boolean {
        val host = extractNormalizedUrlHost(rawUrl)
        if (host.isEmpty() || isLoopbackEndpointUrl(rawUrl)) return false
        if (AirGapNetworkController.isAllowedSovereignMeshIpLiteral(host)) {
            return true
        }
        return (host.endsWith(".local") || host.endsWith(".lan") || host.endsWith(".ts.net")) &&
            !host.startsWith(".") &&
            !host.contains("..")
    }

    /**
     * Computes the post-lock non-LAN/non-loopback UID TX delta for [rawUidTxBytes] against the active Hard Lock baseline,
     * returning `null` when `!airGapHardLock`, `privacyMode != SOVEREIGN_DEVICE_ONLY`, `rawUidTxBytes < 0L`,
     * or before a Hard Lock baseline has been anchored.
     */
    fun postLockUidTxDeltaFor(rawUidTxBytes: Long): Long? {
        if (rawUidTxBytes < 0L || privacyMode != PrivacyMode.SOVEREIGN_DEVICE_ONLY) {
            return null
        }
        return osWitnessBaselineLock.withLock {
            val baseline = airGapLockBaselineUidTx
            val lastAccounted = lastAccountedPostLockUidTx
            if (baseline == null ||
                lastAccounted == null ||
                osWitnessDiscontinuityInSession ||
                rawUidTxBytes < baseline ||
                rawUidTxBytes < lastAccounted
            ) {
                return@withLock if (accumulatedPostLockCloudDeltaTx > 0L) accumulatedPostLockCloudDeltaTx else null
            }
            val currentLanAndLoopback = currentKnownLanBytesSent + currentKnownLoopbackBytesSent
            val unpolledRawDelta = rawUidTxBytes - lastAccounted
            val unpolledNonCloudDelta = (currentLanAndLoopback - lastAccountedLanAndLoopbackTxBytes).coerceAtLeast(0L)
            val unpolledCloudDelta = (unpolledRawDelta - unpolledNonCloudDelta).coerceAtLeast(0L)
            val totalCloudDelta = accumulatedPostLockCloudDeltaTx + unpolledCloudDelta
            when {
                totalCloudDelta > 0L -> totalCloudDelta
                (rawUidTxBytes - baseline) > 0L || osWitnessNonCloudSubtractionUsedInSession -> null
                else -> 0L
            }
        }
    }

    /**
     * Clears the Hard Lock UID TX baseline state (on unlock, unsupported counter, non-sovereign mode, or vault wipe/reinit).
     * Monotonic [accumulatedPostLockCloudDeltaTx] is preserved across unlock/relock cycles and reset ONLY on `reinitializeAfterWipe()` (`P1 #8`).
     */
    fun clearAirGapHardLockBaseline(
        resetKnownLanAndLoopbackCounters: Boolean = false,
        resetMonotonicPostLockCloudDelta: Boolean = false
    ) {
        osWitnessBaselineLock.withLock {
            airGapLockBaselineUidTx = null
            lastAccountedPostLockUidTx = null
            if (resetMonotonicPostLockCloudDelta) {
                accumulatedPostLockCloudDeltaTx = 0L
            }
            lastWitnessedPostLockDeltaTx = if (accumulatedPostLockCloudDeltaTx > 0L) {
                accumulatedPostLockCloudDeltaTx
            } else {
                null
            }
            osWitnessNonCloudSubtractionUsedInSession = false
            osWitnessDiscontinuityInSession = false
            if (resetKnownLanAndLoopbackCounters) {
                currentKnownLanBytesSent = 0L
                currentKnownLoopbackBytesSent = 0L
                preConnectBlockedLedgerLanBytesSent = 0L
            }
            lastAccountedLanAndLoopbackTxBytes = currentKnownLanBytesSent + currentKnownLoopbackBytesSent
        }
    }

    /**
     * Explicitly captures the cumulative OS `TrafficStats` UID TX baseline at Air-Gap Hard Lock engagement (`P2 #4` off-main-thread).
     * Returns the anchored baseline byte count (`>= 0L`), or [OsSocketWitnessSnapshot.UNSUPPORTED_BYTES] (`-1L`)
     * when `privacyMode != SOVEREIGN_DEVICE_ONLY` or `TrafficStats` is unsupported (`< 0L`).
     */
    fun engageAirGapHardLockBaseline(
        inspector: OsSocketTrafficStatsInspector = osSocketInspector
    ): Long {
        check(!SelfwareCoreJni.isWitnessRunningOnMainUiThread()) {
            "ANR guard (Y2/P2): engageAirGapHardLockBaseline must execute off the Android UI main thread on Dispatchers.IO"
        }
        val usingDefaultKernelReader = (inspector === OsSocketTrafficStatsInspector.DEFAULT)
        if (!usingDefaultKernelReader) {
            enforceDebugOnlyTestEnrollmentGuard("osSocketInspector_override")
        }
        val snapshot = try {
            inspector.inspectUidTrafficStats()
        } catch (err: RuntimeException) {
            WitnessDiagnosticLogger.recordDowngrade(
                "SelfwareSubstrateClient.engageAirGapHardLockBaseline.inspect",
                err
            )
            OsSocketWitnessSnapshot.UNSUPPORTED
        }
        val uidTxBytes = snapshot.uidTxBytes
        val anchoredTx = osWitnessBaselineLock.withLock {
            val currentLanAndLoopback = currentKnownLanBytesSent + currentKnownLoopbackBytesSent
            if (privacyMode != PrivacyMode.SOVEREIGN_DEVICE_ONLY || !snapshot.isValidTxWitness) {
                airGapLockBaselineUidTx = null
                lastAccountedPostLockUidTx = null
                lastWitnessedPostLockDeltaTx = if (accumulatedPostLockCloudDeltaTx > 0L) accumulatedPostLockCloudDeltaTx else null
                osWitnessNonCloudSubtractionUsedInSession = false
                osWitnessDiscontinuityInSession = false
                lastAccountedLanAndLoopbackTxBytes = currentLanAndLoopback
                OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
            } else {
                airGapLockBaselineUidTx = uidTxBytes
                lastAccountedPostLockUidTx = uidTxBytes
                lastWitnessedPostLockDeltaTx = if (accumulatedPostLockCloudDeltaTx > 0L) accumulatedPostLockCloudDeltaTx else 0L
                osWitnessNonCloudSubtractionUsedInSession = false
                osWitnessDiscontinuityInSession = false
                lastAccountedLanAndLoopbackTxBytes = currentLanAndLoopback
                uidTxBytes
            }
        }
        if (usingJvmFallbackCore) {
            jvmFallbackLock.withLock {
                if (anchoredTx >= 0L) {
                    jvmFallbackUidWitnessBaselineTx = anchoredTx
                    jvmFallbackUidWitnessLastTx = anchoredTx
                } else {
                    jvmFallbackUidWitnessBaselineTx = null
                    jvmFallbackUidWitnessLastTx = null
                }
            }
        } else {
            runCatching {
                withHandle { h ->
                    if (anchoredTx < 0L) {
                        if (usingDefaultKernelReader) {
                            SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(h, false)
                        } else {
                            SelfwareCoreJni.nativeSetDebugTestSeamsJson(h, true)
                            SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, false, -1L, -1L)
                        }
                    } else {
                        if (usingDefaultKernelReader) {
                            SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(h, false)
                            SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(h, true)
                        } else {
                            val debugRx = if (snapshot.rxSampled) snapshot.uidRxBytes else 0L
                            SelfwareCoreJni.nativeSetDebugTestSeamsJson(h, true)
                            SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, false, anchoredTx, debugRx)
                            SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, true, anchoredTx, debugRx)
                        }
                    }
                }
            }
        }
        return anchoredTx
    }

    /**
     * Inspects live Android kernel `TrafficStats` UID TX/RX counters via [inspector] and records an
     * authoritative lock-engaged post-lock delta witness into the Rust privacy ledger (`P0/P1`, `AGENTS.md` Rules 3, 4 & 5):
     * - `TrafficStats.getUidTxBytes(uid)` is cumulative since device boot / UID creation; pre-lock traffic
     *   incurred before Air-Gap Hard Lock engages is anchored into [airGapLockBaselineUidTx] and NEVER
     *   mis-attributed to post-lock cloud egress.
     * - Positive witness (`airGapHardLock && privacyMode == SOVEREIGN_DEVICE_ONLY && uidTxBytes >= 0L && uidRxBytes >= 0L`
     *   with `postLockTotalDelta == 0L`): records `os_socket_measured = true`, `os_socket_measured_zero = true`,
     *   `tx_accounting_basis = "measured"`, advancing `osSocketPosture` to `"measured_zero"` (unless `ledgerDegraded`
     *   was already latched by an earlier post-lock cloud egress violation prior to `reinitializeAfterWipe`).
     * - Post-lock UID TX delta (`postLockTotalDelta > 0L` while locked): records incremental post-lock delta
     *   (`uidTxBytes - lastAccountedPostLockUidTx`) into the ledger so `cloudBytesSent > 0L`,
     *   `osSocketPosture == "measured_cloud_non_zero"`, `ledgerDegraded == true`, and zero-egress gates fail closed.
     * - Unsupported `TrafficStats` (`< 0L`), `!airGapHardLock`, or `privacyMode != SOVEREIGN_DEVICE_ONLY`:
     *   clears the lock baseline and records an unmeasured outcome (`os_socket_measured = false`,
     *   `os_socket_measured_zero = false`, `tx_accounting_basis = "unmeasured"`), downgrading sticky `"measured_zero"` fail-closed.
     */
    fun recordOsTrafficStatsWitness(
        airGapHardLock: Boolean,
        inspector: OsSocketTrafficStatsInspector = osSocketInspector
    ): PrivacyLedger {
        check(!SelfwareCoreJni.isWitnessRunningOnMainUiThread()) {
            "ANR guard (Y2): recordOsTrafficStatsWitness writes the ledger synchronously under the handle lock and must execute off the Android UI main thread on Dispatchers.IO"
        }
        val usingDefaultKernelReader = (inspector === OsSocketTrafficStatsInspector.DEFAULT)
        if (!usingDefaultKernelReader) {
            enforceDebugOnlyTestEnrollmentGuard("osSocketInspector_override")
        }
        val snapshot = try {
            inspector.inspectUidTrafficStats()
        } catch (err: RuntimeException) {
            WitnessDiagnosticLogger.recordDowngrade(
                "SelfwareSubstrateClient.recordOsTrafficStatsWitness.inspect",
                err
            )
            OsSocketWitnessSnapshot.UNSUPPORTED
        }
        val uidTxBytes = snapshot.uidTxBytes

        if (!airGapHardLock ||
            privacyMode != PrivacyMode.SOVEREIGN_DEVICE_ONLY ||
            !snapshot.isValidTxWitness
        ) {
            val hardLockedFlag = airGapHardLock && (privacyMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
            osWitnessBaselineLock.withLock {
                airGapLockBaselineUidTx = null
                lastAccountedPostLockUidTx = null
                lastWitnessedPostLockDeltaTx = if (accumulatedPostLockCloudDeltaTx > 0L) accumulatedPostLockCloudDeltaTx else null
                osWitnessNonCloudSubtractionUsedInSession = false
                osWitnessDiscontinuityInSession = false
                lastAccountedLanAndLoopbackTxBytes = currentKnownLanBytesSent + currentKnownLoopbackBytesSent
                osWitnessUnmeasuredOverride = true
                osWitnessAirGapHardLockOverride = hardLockedFlag
            }
            if (usingJvmFallbackCore) {
                return withHandle {
                    pollOsUidSocketWitnessJvmFallback(
                        airGapHardLock = hardLockedFlag,
                        uidTx = -1L,
                        uidRx = -1L
                    )
                }
            }
            return withHandle { h ->
                val raw = if (usingDefaultKernelReader) {
                    SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(h, hardLockedFlag)
                } else {
                    SelfwareCoreJni.nativeSetDebugTestSeamsJson(h, true)
                    SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, hardLockedFlag, -1L, -1L)
                }
                parseRustOsUidWitnessPollJson(raw)
            } ?: privacyLedger()
        }

        data class WitnessEvaluation(
            val failClosedUnmeasured: Boolean,
            val isFirstSampleAnchor: Boolean,
            val subtractionUsedInSession: Boolean,
            val postLockTotalCloudDelta: Long,
            val postLockIncrementalCloudDelta: Long
        )

        val evaluation = osWitnessBaselineLock.withLock {
            val currentBaseline = airGapLockBaselineUidTx
            val currentLastAccounted = lastAccountedPostLockUidTx
            val currentLanAndLoopback = currentKnownLanBytesSent + currentKnownLoopbackBytesSent

            // P1 #8: Unanchored first poll (baseline not previously anchored via engageAirGapHardLockBaseline() / client birth)
            // anchors baseline for subsequent polls AND fails closed to UNMEASURED on this unanchored single-sample poll.
            if (currentBaseline == null || currentLastAccounted == null) {
                airGapLockBaselineUidTx = uidTxBytes
                lastAccountedPostLockUidTx = uidTxBytes
                lastAccountedLanAndLoopbackTxBytes = currentLanAndLoopback
                osWitnessNonCloudSubtractionUsedInSession = false
                osWitnessDiscontinuityInSession = false
                lastWitnessedPostLockDeltaTx = if (accumulatedPostLockCloudDeltaTx > 0L) accumulatedPostLockCloudDeltaTx else null
                osWitnessUnmeasuredOverride = true
                osWitnessAirGapHardLockOverride = true
                return@withLock WitnessEvaluation(
                    failClosedUnmeasured = true,
                    isFirstSampleAnchor = true,
                    subtractionUsedInSession = false,
                    postLockTotalCloudDelta = accumulatedPostLockCloudDeltaTx,
                    postLockIncrementalCloudDelta = 0L
                )
            }

            // P1 #8: Kernel counter wrap/reset discontinuity (`uidTxBytes < currentBaseline || uidTxBytes < currentLastAccounted`)
            // fails closed to UNMEASURED (NEVER measured_zero) and preserves accumulatedPostLockCloudDeltaTx monotonically!
            if (osWitnessDiscontinuityInSession || uidTxBytes < currentBaseline || uidTxBytes < currentLastAccounted) {
                osWitnessDiscontinuityInSession = true
                lastWitnessedPostLockDeltaTx = if (accumulatedPostLockCloudDeltaTx > 0L) accumulatedPostLockCloudDeltaTx else null
                osWitnessUnmeasuredOverride = true
                osWitnessAirGapHardLockOverride = true
                return@withLock WitnessEvaluation(
                    failClosedUnmeasured = true,
                    isFirstSampleAnchor = false,
                    subtractionUsedInSession = osWitnessNonCloudSubtractionUsedInSession,
                    postLockTotalCloudDelta = accumulatedPostLockCloudDeltaTx,
                    postLockIncrementalCloudDelta = 0L
                )
            }

            val rawPostLockTotalDelta = uidTxBytes - currentBaseline
            val rawIncrementalTx = uidTxBytes - currentLastAccounted
            val nonCloudKnownDelta = (currentLanAndLoopback - lastAccountedLanAndLoopbackTxBytes).coerceAtLeast(0L)
            if (rawIncrementalTx > 0L && nonCloudKnownDelta > 0L) {
                osWitnessNonCloudSubtractionUsedInSession = true
            }
            val incrementalCloudDelta = (rawIncrementalTx - nonCloudKnownDelta).coerceAtLeast(0L)
            lastAccountedPostLockUidTx = uidTxBytes
            lastAccountedLanAndLoopbackTxBytes = currentLanAndLoopback
            accumulatedPostLockCloudDeltaTx += incrementalCloudDelta
            val totalCloudDelta = accumulatedPostLockCloudDeltaTx

            // P0 #3 CRITICAL FAIL-CLOSED RULE: Whenever ANY non-cloud subtraction was required to explain a non-zero
            // raw post-lock UID TX delta (`rawPostLockTotalDelta > 0L` while `totalCloudDelta == 0L`), fail closed
            // to UNMEASURED — `"measured_zero"` is earned ONLY when raw kernel post-lock `uidTxBytes - baseline == 0L`!
            val requiresSubtractionDisqualification =
                totalCloudDelta == 0L && (rawPostLockTotalDelta > 0L || osWitnessNonCloudSubtractionUsedInSession)
            if (requiresSubtractionDisqualification) {
                lastWitnessedPostLockDeltaTx = null
                osWitnessUnmeasuredOverride = true
                osWitnessAirGapHardLockOverride = true
                return@withLock WitnessEvaluation(
                    failClosedUnmeasured = true,
                    isFirstSampleAnchor = false,
                    subtractionUsedInSession = true,
                    postLockTotalCloudDelta = 0L,
                    postLockIncrementalCloudDelta = 0L
                )
            }

            lastWitnessedPostLockDeltaTx = totalCloudDelta
            osWitnessUnmeasuredOverride = false
            osWitnessAirGapHardLockOverride = true
            WitnessEvaluation(
                failClosedUnmeasured = false,
                isFirstSampleAnchor = false,
                subtractionUsedInSession = osWitnessNonCloudSubtractionUsedInSession,
                postLockTotalCloudDelta = totalCloudDelta,
                postLockIncrementalCloudDelta = incrementalCloudDelta
            )
        }

        val debugRx = if (snapshot.rxSampled) snapshot.uidRxBytes else 0L

        if (evaluation.failClosedUnmeasured) {
            if (evaluation.isFirstSampleAnchor) {
                if (usingJvmFallbackCore) {
                    return withHandle {
                        pollOsUidSocketWitnessJvmFallback(
                            airGapHardLock = true,
                            uidTx = uidTxBytes,
                            uidRx = debugRx
                        )
                    }
                }
                return withHandle { h ->
                    val raw = if (usingDefaultKernelReader) {
                        SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(h, true)
                    } else {
                        SelfwareCoreJni.nativeSetDebugTestSeamsJson(h, true)
                        SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, true, uidTxBytes, debugRx)
                    }
                    parseRustOsUidWitnessPollJson(raw)
                } ?: privacyLedger()
            }

            // Discontinuity or non-cloud LAN/loopback subtraction anti-masking: pass `-1L, -1L` (or unlock baseline)
            // to downgrade Rust's UID baseline fail-closed!
            if (usingJvmFallbackCore) {
                return withHandle {
                    pollOsUidSocketWitnessJvmFallback(
                        airGapHardLock = true,
                        uidTx = -1L,
                        uidRx = -1L
                    )
                }
            }
            return withHandle { h ->
                val raw = if (usingDefaultKernelReader) {
                    SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(h, false)
                } else {
                    SelfwareCoreJni.nativeSetDebugTestSeamsJson(h, true)
                    SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, true, -1L, -1L)
                }
                parseRustOsUidWitnessPollJson(raw)
            } ?: privacyLedger()
        }

        if (evaluation.postLockIncrementalCloudDelta > 0L) {
            ledgerDegraded = true
        }
        if (usingJvmFallbackCore) {
            return withHandle {
                pollOsUidSocketWitnessJvmFallback(
                    airGapHardLock = true,
                    uidTx = uidTxBytes,
                    uidRx = debugRx,
                    postLockIncrementalCloudDeltaOverride = evaluation.postLockIncrementalCloudDelta
                )
            }
        }
        return withHandle { h ->
            val raw = if (usingDefaultKernelReader) {
                SelfwareCoreJni.nativePollOsUidSocketWitnessFromKernelJson(h, true)
            } else {
                SelfwareCoreJni.nativeSetDebugTestSeamsJson(h, true)
                if (evaluation.subtractionUsedInSession && evaluation.postLockIncrementalCloudDelta > 0L) {
                    val syntheticAnchor = (uidTxBytes - evaluation.postLockIncrementalCloudDelta).coerceAtLeast(0L)
                    SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, true, syntheticAnchor, debugRx)
                }
                SelfwareCoreJni.nativePollOsUidSocketWitnessInjectedDebugJson(h, true, uidTxBytes, debugRx)
            }
            parseRustOsUidWitnessPollJson(raw)
        } ?: privacyLedger()
    }

    fun evaluateBoundedFunctionGemmaProposalJson(
        rawModelOutput: String,
        userTranscript: String? = null,
        activeAppPresent: Boolean = false
    ): String {
        if (usingJvmFallbackCore) {
            return JSONObject()
                .put("ok", false)
                .put("decision", "rejected")
                .put("rejection_code", "jvm_fallback_unverified")
                .put("side_effects_executed", false)
                .put("trust_boundary_enforced", true)
                .toString()
        }
        return withHandle { h ->
            SelfwareCoreJni.nativeEvaluateBoundedFunctionGemmaProposalJson(
                h,
                rawModelOutput,
                userTranscript,
                activeAppPresent
            )
        } ?: JSONObject()
            .put("ok", false)
            .put("decision", "rejected")
            .put("rejection_code", "null_ffi_response")
            .put("side_effects_executed", false)
            .put("trust_boundary_enforced", true)
            .toString()
    }

    fun commitGuardedMutationJson(requestJson: String): String {
        if (usingJvmFallbackCore) {
            return JSONObject().put("ok", false).put("error_code", "jvm_fallback_unverified").toString()
        }
        return withHandle { h ->
            SelfwareCoreJni.nativeCommitGuardedMutationJson(h, requestJson)
        } ?: JSONObject().put("ok", false).put("error_code", "null_ffi_response").toString()
    }

    fun reconcileMutationCheckpointsJson(): String {
        if (usingJvmFallbackCore) {
            return JSONObject().put("ok", false).put("error_code", "jvm_fallback_unverified").toString()
        }
        return withHandle { h ->
            SelfwareCoreJni.nativeReconcileMutationCheckpointsJson(h)
        } ?: JSONObject().put("ok", false).put("error_code", "null_ffi_response").toString()
    }

    fun proposeModelFallbackJson(requestJson: String): String {
        if (usingJvmFallbackCore) {
            return JSONObject().put("ok", false).put("error_code", "jvm_fallback_unverified").toString()
        }
        return withHandle { h ->
            SelfwareCoreJni.nativeProposeModelFallbackJson(h, requestJson)
        } ?: JSONObject().put("ok", false).put("error_code", "null_ffi_response").toString()
    }

    fun notifyConnectivityTransitionJson(requestJson: String): String {
        if (usingJvmFallbackCore) {
            return JSONObject().put("ok", false).put("error_code", "jvm_fallback_unverified").toString()
        }
        return withHandle { h ->
            SelfwareCoreJni.nativeNotifyConnectivityTransitionJson(h, requestJson)
        } ?: JSONObject().put("ok", false).put("error_code", "null_ffi_response").toString()
    }

    fun modelRolePolicyJson(): String {
        if (usingJvmFallbackCore) {
            return JSONObject().put("ok", false).put("error_code", "jvm_fallback_unverified").toString()
        }
        return withHandle { h ->
            SelfwareCoreJni.nativeModelRolePolicyJson(h)
        } ?: JSONObject().put("ok", false).put("error_code", "null_ffi_response").toString()
    }

    fun getMicroAppRawJson(appId: String): String = withHandle { h ->
        val json = SelfwareCoreJni.nativeGetMicroAppJson(h, appId)
            ?: error("sw_mobile_get_micro_app_json returned null")
        recordKnownOpGenerationFromRawJson(json)
        json
    }

    fun voiceCommandWithContextRawJson(
        transcript: String,
        activeAppId: String? = null,
        uxContextJson: String? = null
    ): String = withHandle { h ->
        val json = SelfwareCoreJni.nativeVoiceCommandWithContext(
            handle = h,
            transcriptUtf8 = transcript,
            activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
            activeWsIdUtf8 = null,
            uxContextJsonUtf8 = uxContextJson?.takeIf { it.isNotEmpty() },
            visionDigestJsonUtf8 = null,
            callback = TokenStreamCallback { true }
        ) ?: error("sw_mobile_voice_command_with_context returned null")
        recordKnownOpGenerationFromRawJson(json)
        json
    }

    private fun parseRustOsUidWitnessPollJson(json: String?): PrivacyLedger? {
        if (json == null) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "null_ffi_response",
                message = "sw_mobile_poll_os_uid_socket_witness_json returned null"
            )
        }
        val root = try {
            SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(json)
        } catch (fatal: NativeBridgeFatalException) {
            ledgerDegraded = true
            throw fatal
        } catch (err: Exception) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "invalid_ffi_json",
                message = "sw_mobile_poll_os_uid_socket_witness_json returned invalid JSON: ${err.message}",
                cause = err
            )
        }
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val code = root.optString("error_code", "")
            ledgerDegraded = true
            if (code == "unexpected_cloud_egress") {
                return if (root.has("ledger") || root.has("privacy_mode") || root.has("cloud_bytes_sent")) {
                    val parsed = SelfwareJsonParser.parsePrivacyLedger(json)
                    observeLedgerLanBytes(parsed.lanBytesSent)
                    applyClientLedgerPostureOverrides(parsed)
                } else {
                    null
                }
            }
            throw PrivacyLedgerOutcomeException(
                errorCode = code.ifBlank { "uid_witness_poll_failed" },
                message = root.optString("error", "sw_mobile_poll_os_uid_socket_witness_json failed")
            )
        }
        return if (root.has("ledger") || root.has("privacy_mode") || root.has("cloud_bytes_sent")) {
            val parsed = SelfwareJsonParser.parsePrivacyLedger(json)
            observeLedgerLanBytes(parsed.lanBytesSent)
            applyClientLedgerPostureOverrides(parsed)
        } else {
            null
        }
    }

    private fun pollOsUidSocketWitnessJvmFallback(
        airGapHardLock: Boolean,
        uidTx: Long,
        uidRx: Long,
        postLockIncrementalCloudDeltaOverride: Long? = null
    ): PrivacyLedger = jvmFallbackLock.withLock {
        if (!airGapHardLock || privacyMode != PrivacyMode.SOVEREIGN_DEVICE_ONLY || uidTx < 0L || uidRx < 0L) {
            jvmFallbackUidWitnessBaselineTx = null
            jvmFallbackUidWitnessLastTx = null
            val downgradedPosture = if (jvmFallbackLedger.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO) {
                PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
            } else {
                jvmFallbackLedger.osSocketPosture
            }
            jvmFallbackLedger = jvmFallbackLedger.copy(
                airGapLocked = airGapHardLock && (privacyMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY),
                osSocketPosture = downgradedPosture,
                cloudBytesMeasured = false,
                ledgerDegraded = ledgerDegraded,
                securityStatus = if (ledgerDegraded || !jvmFallbackLedger.lanBytesMeasured) {
                    LedgerSecurityStatus.UNKNOWN_BLOCKED
                } else {
                    jvmFallbackLedger.securityStatus
                }
            )
            return@withLock applyClientLedgerPostureOverrides(jvmFallbackLedger)
        }

        val baseline = jvmFallbackUidWitnessBaselineTx
        val lastTx = jvmFallbackUidWitnessLastTx
        if (baseline == null || lastTx == null) {
            jvmFallbackUidWitnessBaselineTx = uidTx
            jvmFallbackUidWitnessLastTx = uidTx
            val downgradedPosture = if (jvmFallbackLedger.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO) {
                PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
            } else {
                jvmFallbackLedger.osSocketPosture
            }
            jvmFallbackLedger = jvmFallbackLedger.copy(
                airGapLocked = true,
                osSocketPosture = downgradedPosture,
                cloudBytesMeasured = false,
                ledgerDegraded = ledgerDegraded
            )
            return@withLock applyClientLedgerPostureOverrides(jvmFallbackLedger)
        }

        if (uidTx < baseline || uidTx < lastTx) {
            jvmFallbackUidWitnessBaselineTx = null
            jvmFallbackUidWitnessLastTx = null
            val downgradedPosture = if (jvmFallbackLedger.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO) {
                PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
            } else {
                jvmFallbackLedger.osSocketPosture
            }
            jvmFallbackLedger = jvmFallbackLedger.copy(
                airGapLocked = true,
                osSocketPosture = downgradedPosture,
                cloudBytesMeasured = false,
                ledgerDegraded = ledgerDegraded
            )
            return@withLock applyClientLedgerPostureOverrides(jvmFallbackLedger)
        }

        val incrementalDelta = postLockIncrementalCloudDeltaOverride ?: (uidTx - lastTx)
        jvmFallbackUidWitnessLastTx = uidTx
        if (incrementalDelta > 0L || jvmFallbackLedger.cloudBytesSent > 0L) {
            val nextCloud = jvmFallbackLedger.cloudBytesSent + incrementalDelta.coerceAtLeast(0L)
            val nextBlocks = if (incrementalDelta > 0L) jvmFallbackLedger.egressBlocks + 1L else jvmFallbackLedger.egressBlocks
            ledgerDegraded = true
            jvmFallbackLedger = jvmFallbackLedger.copy(
                airGapLocked = true,
                cloudBytesSent = nextCloud,
                egressBlocks = nextBlocks,
                txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
                osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO,
                cloudBytesMeasured = false,
                ledgerDegraded = true,
                securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED
            )
            return@withLock applyClientLedgerPostureOverrides(jvmFallbackLedger)
        }

        val nextBasis = when (jvmFallbackLedger.txAccountingBasis) {
            NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED,
            NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY ->
                jvmFallbackLedger.txAccountingBasis
            else -> NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED
        }
        val nextLanMeasured = !ledgerDegraded
        val nextCloudMeasured = !ledgerDegraded &&
            nextLanMeasured &&
            nextBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED
        jvmFallbackLedger = jvmFallbackLedger.copy(
            airGapLocked = true,
            txAccountingBasis = nextBasis,
            osSocketPosture = if (ledgerDegraded) {
                PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
            } else {
                PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO
            },
            cloudBytesMeasured = nextCloudMeasured,
            lanBytesMeasured = nextLanMeasured,
            ledgerDegraded = ledgerDegraded,
            securityStatus = if (ledgerDegraded || !nextLanMeasured) {
                LedgerSecurityStatus.UNKNOWN_BLOCKED
            } else {
                LedgerSecurityStatus.MEASURED
            }
        )
        applyClientLedgerPostureOverrides(jvmFallbackLedger)
    }

    fun privacyLedger(): PrivacyLedger = withHandle { h ->
        if (usingJvmFallbackCore) {
            val snap = jvmFallbackLock.withLock { jvmFallbackLedger }
            observeLedgerLanBytes(snap.lanBytesSent)
            return@withHandle applyClientLedgerPostureOverrides(snap)
        }
        val json = SelfwareCoreJni.nativePrivacyLedgerJson(h)
            ?: error("sw_mobile_privacy_ledger_json returned null")
        val parsed = SelfwareJsonParser.parsePrivacyLedger(json)
        observeLedgerLanBytes(parsed.lanBytesSent)
        applyClientLedgerPostureOverrides(parsed)
    }

    /** Fail-closed privacy ledger snapshot decode (`P1 #8`): missing mandatory fields yield `UnknownBlocked`. */
    fun privacyLedgerFailClosed(): PrivacyDecodeState = withHandle { h ->
        if (ledgerDegraded) {
            return@withHandle PrivacyDecodeState.UnknownBlocked(
                reason = "Privacy ledger marked degraded after failed network outcome recording.",
                missingOrInvalidFields = listOf("ledger_degraded")
            )
        }
        if (usingJvmFallbackCore) {
            val snap = jvmFallbackLock.withLock { jvmFallbackLedger }
            observeLedgerLanBytes(snap.lanBytesSent)
            return@withHandle PrivacyDecodeState.Verified(
                ledger = applyClientLedgerPostureOverrides(snap)
            )
        }
        val json = SelfwareCoreJni.nativePrivacyLedgerJson(h)
        when (val decoded = StrictPrivacySnapshotParser.parseFailClosed(json)) {
            is PrivacyDecodeState.Verified -> {
                observeLedgerLanBytes(decoded.ledger.lanBytesSent)
                PrivacyDecodeState.Verified(ledger = applyClientLedgerPostureOverrides(decoded.ledger))
            }
            else -> decoded
        }
    }

    /**
     * Records actual socket TX/RX/blocked/paired-ack telemetry via `sw_mobile_record_network_outcome` (`P0 #1` & `P0 #2`).
     * Never swallows errors: marks [ledgerDegraded] `true` fail-closed and throws [PrivacyLedgerOutcomeException]
     * (or [NativeFfiPanicException] / [NativeMutexPoisonedException]).
     */
    override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? {
        try {
            outcome.validateForRecordOrThrow()
        } catch (err: PrivacyLedgerOutcomeException) {
            ledgerDegraded = true
            throw err
        }
        return recordNetworkOutcomeRawJson(outcome.toJsonString(), validatedOutcome = outcome)
    }

    fun recordNetworkOutcomeRawJson(
        outcomeJson: String,
        validatedOutcome: NetworkSocketOutcome? = null
    ): PrivacyLedger? = withHandle { h ->
        val parsedMeta = runCatching { JSONObject(outcomeJson) }.getOrNull()
        val outcomeUrl = validatedOutcome?.url?.trim()?.ifEmpty { null }
            ?: parsedMeta?.optString("url", parsedMeta.optString("endpoint", ""))?.trim().orEmpty()
        val estHdr = validatedOutcome?.estimatedHeaderTxBytes ?: parsedMeta?.optLong("estimated_header_tx_bytes", 0L) ?: 0L
        val measBody = validatedOutcome?.measuredBodyTxBytes ?: parsedMeta?.optLong("measured_body_tx_bytes", 0L) ?: 0L
        val outcomeTx = (validatedOutcome?.txBytes ?: parsedMeta?.optLong("tx_bytes", estHdr + measBody) ?: 0L)
            .coerceAtLeast(estHdr + measBody)
        val outcomeBlocked = validatedOutcome?.blocked
            ?: ((parsedMeta?.optBoolean("blocked", false) == true) || (parsedMeta?.optBoolean("egress_blocked", false) == true))
        val outcomeBlockReason = validatedOutcome?.blockReason ?: parsedMeta?.optString("block_reason", "").orEmpty()
        // P0 #3: Pre-connect blocked outcomes mint 0 subtraction credit (only unblocked sockets or mid-stream cancelled_by_hard_lock flushed wire bytes).
        val socketFlushedBeforeBlock = !outcomeBlocked ||
            outcomeBlockReason == "cancelled_by_hard_lock"
        val isLoopback = isLoopbackEndpointUrl(outcomeUrl)
        val isPrivateLan = !isLoopback && isPrivateLanEndpointUrl(outcomeUrl)
        if (!socketFlushedBeforeBlock && outcomeTx > 0L && (isLoopback || isPrivateLan)) {
            osWitnessBaselineLock.withLock {
                preConnectBlockedLedgerLanBytesSent += outcomeTx
            }
        }
        val prevKnownLan = osWitnessBaselineLock.withLock { currentKnownLanBytesSent }

        var recordedLedger: PrivacyLedger? = null
        try {
            recordedLedger = if (usingJvmFallbackCore) {
                recordNetworkOutcomeJvmFallback(outcomeJson, validatedOutcome)
            } else {
                val json = SelfwareCoreJni.nativeRecordNetworkOutcome(h, outcomeJson)
                processRecordNetworkOutcomeFfiResponseJson(json)
            }
            return@withHandle recordedLedger
        } finally {
            recordedLedger?.let { observeLedgerLanBytes(it.lanBytesSent) }
            if (socketFlushedBeforeBlock && outcomeTx > 0L) {
                if (isLoopback || isPrivateLan) {
                    osWitnessBaselineLock.withLock {
                        val lanAdvance = (currentKnownLanBytesSent - prevKnownLan).coerceAtLeast(0L)
                        val remainingNonCloudTx = (outcomeTx - lanAdvance).coerceAtLeast(0L)
                        if (remainingNonCloudTx > 0L) {
                            if (isLoopback) {
                                currentKnownLoopbackBytesSent += remainingNonCloudTx
                            } else {
                                currentKnownLanBytesSent += remainingNonCloudTx
                            }
                        }
                    }
                }
            }
        }
    }

    internal fun processRecordNetworkOutcomeFfiResponseJson(json: String?): PrivacyLedger? {
        if (json == null) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "null_ffi_response",
                message = "sw_mobile_record_network_outcome returned null"
            )
        }
        val root = try {
            SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(json)
        } catch (fatal: NativeBridgeFatalException) {
            ledgerDegraded = true
            throw fatal
        } catch (err: Exception) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "invalid_ffi_json",
                message = "sw_mobile_record_network_outcome returned invalid JSON: ${err.message}",
                cause = err
            )
        }
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            ledgerDegraded = true
            val code = root.optString("error_code", "").ifBlank {
                root.optString("error", "ledger_outcome_failed")
            }
            val err = root.optString("error", "sw_mobile_record_network_outcome failed")
            val detail = root.optString("detail", "")
            throw PrivacyLedgerOutcomeException(
                errorCode = code,
                message = if (detail.isNotBlank() && detail != err) "$err: $detail" else err
            )
        }
        return if (root.has("ledger") || root.has("privacy_mode") || root.has("cloud_bytes_sent")) {
            val parsed = SelfwareJsonParser.parsePrivacyLedger(json)
            observeLedgerLanBytes(parsed.lanBytesSent)
            applyClientLedgerPostureOverrides(parsed)
        } else {
            null
        }
    }

    private fun recordNetworkOutcomeJvmFallback(
        outcomeJson: String,
        validatedOutcome: NetworkSocketOutcome?
    ): PrivacyLedger = jvmFallbackLock.withLock {
        val parsed = try {
            JSONObject(outcomeJson)
        } catch (err: Exception) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "invalid_network_outcome_json",
                message = "Invalid network outcome JSON: ${err.message}",
                cause = err
            )
        }
        try {
            SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(parsed)
        } catch (fatal: NativeBridgeFatalException) {
            ledgerDegraded = true
            throw fatal
        }
        val basis = parsed.optString("tx_accounting_basis", "").trim()
        if (basis.isEmpty() || basis !in NetworkSocketOutcome.CANONICAL_TX_ACCOUNTING_BASES) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "invalid_tx_accounting_basis",
                message = "Invalid tx_accounting_basis '$basis'"
            )
        }
        val estHdr = parsed.optLong("estimated_header_tx_bytes", 0L)
        val measBody = parsed.optLong("measured_body_tx_bytes", 0L)
        val tx = parsed.optLong("tx_bytes", estHdr + measBody)
        val rx = parsed.optLong("rx_bytes", 0L)
        if (tx < 0L || rx < 0L || estHdr < 0L || measBody < 0L) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "negative_socket_bytes",
                message = "Negative socket bytes rejected"
            )
        }
        if (basis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED && estHdr > 0L) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "contradictory_measured_basis",
                message = "tx_accounting_basis='measured' cannot carry estimated_header_tx_bytes=$estHdr"
            )
        }
        if (tx > 0L && (estHdr > 0L || measBody > 0L) && tx != estHdr + measBody) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "inconsistent_split_tx_bytes",
                message = "Inconsistent tx_bytes ($tx) vs split sum (${estHdr + measBody})"
            )
        }
        if (parsed.has("decide_response_json") && !parsed.isNull("decide_response_json")) {
            val rawDecide = parsed.opt("decide_response_json")?.toString().orEmpty()
            val expId = parsed.optString("expected_approval_id", validatedOutcome?.expectedApprovalId.orEmpty())
            val expDec = parsed.optString("expected_decision", validatedOutcome?.expectedDecision.orEmpty())
            val expSha = parsed.optString("expected_payload_sha256", validatedOutcome?.expectedPayloadSha256.orEmpty())
            val expPk = parsed.optString("desktop_public_key_hex", validatedOutcome?.desktopPublicKeyHex.orEmpty())
            val expDev = parsed.optString("device_id", validatedOutcome?.deviceId.orEmpty())
            try {
                val fallbackEvalNowMs = parsed.optLong("timestamp_ms", 0L).takeIf { it > 0L }
                    ?: runCatching { JSONObject(rawDecide).optLong("server_commit_timestamp_ms", 0L) }
                        .getOrDefault(0L)
                        .takeIf { it > 0L }
                    ?: System.currentTimeMillis()
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = rawDecide,
                    expectedApprovalId = expId,
                    expectedPayloadSha256 = expSha,
                    requestedDecision = expDec,
                    nowUnixMs = fallbackEvalNowMs,
                    expectedDesktopPubkeyHex = expPk.ifBlank { null },
                    expectedDeviceId = expDev.ifBlank { null },
                    requireDesktopSignature = true
                )
            } catch (err: Throwable) {
                ledgerDegraded = true
                throw PrivacyLedgerOutcomeException(
                    errorCode = "approval_decide_response_unverified",
                    message = err.message ?: "decide_response_json failed desktop signature/TOCTOU verification",
                    cause = err
                )
            }
        }
        val blocked = parsed.optBoolean("blocked", false) || parsed.optBoolean("egress_blocked", false)
        val hardLocked = parsed.optBoolean("hard_locked", false)
        val measuredZero = parsed.optBoolean("os_socket_measured_zero", false)
        val osSocketMeasuredOpt = if (parsed.has("os_socket_measured") && !parsed.isNull("os_socket_measured")) {
            parsed.optBoolean("os_socket_measured")
        } else {
            null
        }
        if ((basis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED || osSocketMeasuredOpt == true) && estHdr > 0L) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "contradictory_measured_basis",
                message = "tx_accounting_basis='measured' / os_socket_measured=true cannot carry estimated_header_tx_bytes=$estHdr"
            )
        }
        val url = parsed.optString("url", parsed.optString("endpoint", "")).trim()
        val purpose = parsed.optString("purpose", "").lowercase(Locale.US)
        val isPinnedDownload = purpose.contains("download") || purpose.contains("model") || purpose.contains("gguf")
        val isCloudOrTelemetryPurpose = purpose.contains("inference") ||
            purpose.contains("cloud") ||
            purpose.contains("telemetry") ||
            purpose.contains("micro_app") ||
            purpose.contains("bundle_fetch")
        val isLanOrMesh = !isPinnedDownload && !isCloudOrTelemetryPurpose && (
            purpose.contains("mesh") ||
                purpose.contains("lan") ||
                purpose.contains("pair") ||
                purpose.contains("approval") ||
                isLoopbackEndpointUrl(url) ||
                isPrivateLanEndpointUrl(url) ||
                (url.isEmpty() && tx == 0L && rx == 0L)
            )

        val hasOsSocketMeasuredWitness = false
        val zeroSocketBytes = tx == 0L && rx == 0L && estHdr == 0L && measBody == 0L

        val sampleBasis = when (basis) {
            NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED ->
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED
            NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY ->
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
            NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED -> when {
                (blocked || zeroSocketBytes) && !hasOsSocketMeasuredWitness ->
                    if (estHdr > 0L) {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    } else {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
                    }
                osSocketMeasuredOpt == false ->
                    if (estHdr > 0L) {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    } else {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED
                    }
                else -> NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED
            }
            else -> when {
                estHdr > 0L -> NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                !blocked && (tx > 0L || rx > 0L) ->
                    if (osSocketMeasuredOpt == false) {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED
                    } else {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED
                    }
                else -> NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
            }
        }

        val prevBasis = jvmFallbackLedger.txAccountingBasis
        val nextBasis = when {
            prevBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED -> sampleBasis
            sampleBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED -> prevBasis
            prevBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED ||
                sampleBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED ->
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED
            prevBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY ||
                sampleBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY ->
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
            else -> NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED
        }

        val isUnexpectedCloudEgress = !blocked && (tx > 0L || rx > 0L) && !isLanOrMesh && !isPinnedDownload
        if (isUnexpectedCloudEgress) {
            val nextCloud = jvmFallbackLedger.cloudBytesSent + tx
            val nextBlocks = jvmFallbackLedger.egressBlocks + 1L
            ledgerDegraded = true
            jvmFallbackLedger = jvmFallbackLedger.copy(
                airGapLocked = if (hardLocked) true else jvmFallbackLedger.airGapLocked,
                cloudBytesSent = nextCloud,
                egressBlocks = nextBlocks,
                txAccountingBasis = nextBasis,
                osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO,
                cloudBytesMeasured = false,
                lanBytesMeasured = jvmFallbackLedger.lanBytesMeasured,
                ledgerDegraded = true,
                securityStatus = LedgerSecurityStatus.UNKNOWN_BLOCKED
            )
            throw PrivacyLedgerOutcomeException(
                errorCode = "unexpected_cloud_egress",
                message = "socket policy violation [unexpected_cloud_egress]: OS socket layer reported external/unclassified network bytes"
            )
        }

        val nextLan = if (!blocked && isLanOrMesh) jvmFallbackLedger.lanBytesSent + tx else jvmFallbackLedger.lanBytesSent
        val nextCloud = jvmFallbackLedger.cloudBytesSent
        val nextBlocks = if (blocked) jvmFallbackLedger.egressBlocks + 1L else jvmFallbackLedger.egressBlocks
        val nextPosture = when {
            nextCloud > 0L -> PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO
            !blocked && (tx > 0L || rx > 0L) && (isLanOrMesh || isPinnedDownload) ->
                PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_LAN_OR_PINNED_ONLY
            hasOsSocketMeasuredWitness && tx == 0L && rx == 0L && nextBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED ->
                PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO
            osSocketMeasuredOpt == false && jvmFallbackLedger.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO ->
                PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
            else -> jvmFallbackLedger.osSocketPosture
        }
        val hasAuthoritativeMeasurement = jvmFallbackLedger.lanBytesMeasured ||
            hasOsSocketMeasuredWitness ||
            (!blocked && (tx > 0L || rx > 0L) && (isLanOrMesh || isPinnedDownload))
        val nextLanMeasured = !ledgerDegraded && hasAuthoritativeMeasurement
        val nextCloudMeasured = !ledgerDegraded &&
            nextLanMeasured &&
            nextPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO &&
            nextBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED

        jvmFallbackLedger = jvmFallbackLedger.copy(
            airGapLocked = if (hardLocked) true else jvmFallbackLedger.airGapLocked,
            cloudBytesSent = nextCloud,
            lanBytesSent = nextLan,
            egressBlocks = nextBlocks,
            txAccountingBasis = nextBasis,
            osSocketPosture = nextPosture,
            cloudBytesMeasured = nextCloudMeasured,
            lanBytesMeasured = nextLanMeasured,
            ledgerDegraded = ledgerDegraded,
            securityStatus = if (ledgerDegraded || !nextLanMeasured) {
                LedgerSecurityStatus.UNKNOWN_BLOCKED
            } else {
                LedgerSecurityStatus.MEASURED
            }
        )
        if (!blocked && purpose == "mesh_pair_ack_verified") {
            promotePersistedPairedMeshSessionOnVerifiedAckLocked(parsed, validatedOutcome)
        }
        applyClientLedgerPostureOverrides(jvmFallbackLedger)
    }

    /** Predicts `<100 µs` (`0` decode tokens) next-step Micro-App chips via `sw_mobile_jepa_suggest_next_steps`. */
    fun jepaSuggestNextSteps(
        transcript: String = "",
        activeAppId: String? = null,
        topK: Int = 4
    ): JepaPredictionReport = withHandle { h ->
        val json = SelfwareCoreJni.nativeJepaSuggestNextSteps(
            handle = h,
            transcriptUtf8 = transcript,
            activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
            topK = topK
        ) ?: error("sw_mobile_jepa_suggest_next_steps returned null")
        SelfwareJsonParser.parseJepaPredictionReport(json)
    }

    /** Sanitizes an outbound or inbound share payload via `sw_mobile_airlock_sanitize_outbound_share`. */
    fun airlockSanitizeOutboundShare(
        text: String,
        stripExif: Boolean = true,
        stripUrlTrackers: Boolean = true,
        scrubPii: Boolean = true,
        blockOnSecrets: Boolean = true,
        attachmentBase64: String? = null
    ): AirlockShareReport = SelfwareCoreJni.sanitizeOutboundShare(
        text = text,
        stripExif = stripExif,
        stripUrlTrackers = stripUrlTrackers,
        scrubPii = scrubPii,
        blockOnSecrets = blockOnSecrets,
        attachmentBase64 = attachmentBase64
    )

    /** Runs offline Solana MWA 2.0 preflight via `sw_mobile_seeker_tx_preflight`. */
    fun seekerTxPreflight(requestJsonUtf8: String): SeekerTxPreflightReport =
        SelfwareCoreJni.seekerTxPreflight(requestJsonUtf8)

    /** Builds and signs a Sovereign Device Mesh pairing handshake via `sw_mobile_pair_lan_node`. */
    override fun pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: Long,
        biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
    ): MeshPairHandshakeBundle = pairLanNode(
        pairingUri = pairingUri,
        deviceId = deviceId,
        deviceName = deviceName,
        platform = platform,
        timestampMs = timestampMs,
        biometricKeyMaterial = biometricKeyMaterial,
        allowTailnet = false
    )

    override fun pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: Long,
        biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?,
        allowTailnet: Boolean,
        trustedAttestationRootSpkiSha256Hex: Set<String>?
    ): MeshPairHandshakeBundle = withHandle { h ->
        ensureEnrollmentAndKeyNotLockedOrThrow("pair_lan_node")
        val preflight = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
            pairingUri = pairingUri,
            deviceId = deviceId,
            stagedAtMs = if (timestampMs > 0L) timestampMs else System.currentTimeMillis(),
            allowTailnet = allowTailnet
        )
        if (!allowTailnet && DeviceMeshHubClient.isTailscaleEndpointHost(preflight.endpoint)) {
            throw IllegalStateException(
                "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
            )
        }
        if (biometricKeyMaterial != null) {
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(biometricKeyMaterial.provenance)
            if (biometricKeyMaterial.biometricEnrollmentSignatureHex.isNullOrBlank()) {
                throw SecurityException(
                    "Missing biometric_enrollment_signature_hex: LAN pairing with hardware biometric key material requires a live ECDSA signature."
                )
            }
            if (biometricKeyMaterial.x509ChainDerHex.isNotEmpty()) {
                val allowedRoots = allowedTrustedAttestationRootSpkiSha256Hex(trustedAttestationRootSpkiSha256Hex)
                val effectiveNonce = biometricKeyMaterial.challengeNonceHex.trim().lowercase(Locale.US)
                val verified = StrongBoxKeystoreManager.validateHexDerCertificateChain(
                    x509ChainDerHex = biometricKeyMaterial.x509ChainDerHex,
                    expectedEnrolledP256UncompressedHex = biometricKeyMaterial.publicKeySec1UncompressedHex,
                    deviceId = deviceId.trim(),
                    challengeNonceHex = effectiveNonce,
                    biometricEnrollmentSignatureHex = biometricKeyMaterial.biometricEnrollmentSignatureHex,
                    requireEnrollmentSignature = true,
                    trustedRootSpkiSha256Hex = allowedRoots
                )
                val rootSpkiSha256Hex = MeshWireValidator.sha256Hex(
                    StrongBoxKeystoreManager.decodeLowerHexStrict(
                        verified.rootSubjectPublicKeySpkiDerHex.trim().lowercase(Locale.US)
                    )
                ).lowercase(Locale.US)
                val provisioned = keystoreBackend.loadOrCreateVaultKey32()
                try {
                    enrollTrustedRootSpkiPinInSwmvVault(
                        vaultDir = vaultDir,
                        key32 = provisioned.key32,
                        verifiedRootSpkiSha256Hex = rootSpkiSha256Hex,
                        allowedRoots = allowedRoots
                    )
                } finally {
                    provisioned.zeroize()
                }
            }
        }
        if (usingJvmFallbackCore) {
            return@withHandle pairLanNodeJvmFallback(
                preflight = preflight,
                pairingUri = pairingUri,
                deviceId = deviceId,
                deviceName = deviceName,
                platform = platform,
                timestampMs = timestampMs,
                biometricKeyMaterial = biometricKeyMaterial
            )
        }
        val payload = JSONObject().apply {
            put("pairing_uri", pairingUri)
            put("device_id", deviceId)
            put("device_name", deviceName)
            put("platform", platform)
            put("allow_tailnet", allowTailnet)
            if (timestampMs > 0L) put("timestamp_ms", timestampMs)
            if (biometricKeyMaterial != null) {
                val mappedHonestProv = HonestKeystoreKeyProvenance.fromKeyProvenance(biometricKeyMaterial.provenance)
                val cleanPub = biometricKeyMaterial.publicKeySec1UncompressedHex.trim().lowercase(Locale.US)
                put("biometric_key_algorithm", "p256_ecdsa_sha256")
                put("biometric_p256_pubkey_hex", cleanPub)
                put("biometric_p256_spki_hex", biometricKeyMaterial.publicKeySpkiDerHex)
                put("attestation_format", StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1)
                put("hardware_attestation_format", StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1)
                put("key_provenance", biometricKeyMaterial.provenance.wireValue)
                put("hardware_backed", biometricKeyMaterial.provenance.allowedForRemoteApprovalRelease)
                put("biometric_modality", biometricKeyMaterial.biometricModality)
                if (biometricKeyMaterial.challengeNonceHex.isNotBlank()) {
                    put("challenge_nonce_hex", biometricKeyMaterial.challengeNonceHex)
                }
                if (biometricKeyMaterial.attestationChallengeSha256Hex.isNotBlank()) {
                    put("attestation_challenge_sha256_hex", biometricKeyMaterial.attestationChallengeSha256Hex)
                }
                val cleanEnrollSig = biometricKeyMaterial.biometricEnrollmentSignatureHex!!.trim().lowercase(Locale.US)
                put("biometric_enrollment_signature_hex", cleanEnrollSig)
                if (biometricKeyMaterial.attestationSecurityLevel != null) {
                    put("attestation_security_level", biometricKeyMaterial.attestationSecurityLevel)
                }
                biometricKeyMaterial.attestationRootPubkeyHex?.takeIf { it.isNotBlank() }?.let {
                    put("attestation_root_pubkey_hex", it)
                }
                biometricKeyMaterial.attestationCertSignatureHex?.takeIf { it.isNotBlank() }?.let {
                    put("attestation_cert_signature_hex", it)
                }
                val hexChainArr = JSONArray()
                biometricKeyMaterial.x509ChainDerHex.forEach { hexChainArr.put(it) }
                put("x509_chain_der_hex", hexChainArr)
                val chainArr = JSONArray()
                biometricKeyMaterial.attestationChainDerBase64.forEach { chainArr.put(it) }
                put("attestation_chain_der_base64", chainArr)
                biometricKeyMaterial.x509ChainDerHex.firstOrNull()?.let { leafHex ->
                    put("hardware_attestation_proof_hex", leafHex)
                } ?: biometricKeyMaterial.attestationChainDerBase64.firstOrNull()?.let { leafB64 ->
                    val leafBytes = Base64.getDecoder().decode(leafB64)
                    val leafHex = MeshWireValidator.encodeHex(leafBytes)
                    put("hardware_attestation_proof_hex", leafHex)
                }
                put(
                    "hardware_attestation",
                    JSONObject().apply {
                        put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
                        put("biometric_pubkey_hex", cleanPub)
                        put("x509_chain_der_hex", hexChainArr)
                        put("attestation_chain_der_base64", chainArr)
                        if (biometricKeyMaterial.challengeNonceHex.isNotBlank()) {
                            put("challenge_nonce_hex", biometricKeyMaterial.challengeNonceHex.trim().lowercase(Locale.US))
                        }
                        put("biometric_enrollment_signature_hex", cleanEnrollSig)
                        put("key_provenance", mappedHonestProv.rustHsmPosture)
                        put("hardware_backed", biometricKeyMaterial.provenance.allowedForRemoteApprovalRelease)
                        put("attestation_format", StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1)
                    }
                )
            }
        }.toString()
        val json = SelfwareCoreJni.nativePairLanNode(h, payload)
            ?: error("sw_mobile_pair_lan_node returned null")
        val parsed = SelfwareJsonParser.parseMeshPairHandshakeBundle(json)
        if (biometricKeyMaterial != null) {
            val mappedHonestProv = HonestKeystoreKeyProvenance.fromKeyProvenance(biometricKeyMaterial.provenance)
            if (mappedHonestProv.isTrustedHardware) {
                val prevActive = runCatching { enrollmentCoordinator.resolveActiveBiometricAliasOrThrow() }
                    .getOrDefault(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
                val committedAlias = biometricKeyMaterial.alias.trim().ifEmpty { prevActive }
                if (committedAlias.isNotBlank()) {
                    enrollmentCoordinator.writeActiveAliasAtomically(
                        AndroidBiometricActiveAliasRecord(
                            schemaVersion = 1,
                            activeAlias = committedAlias,
                            publicKeyUncompressedHex = biometricKeyMaterial.publicKeySec1UncompressedHex.trim().lowercase(Locale.US),
                            opGeneration = enrollmentOpGeneration,
                            updatedAtMs = System.currentTimeMillis()
                        )
                    )
                    if (biometricKeyMaterial.x509ChainDerHex.isNotEmpty() &&
                        !biometricKeyMaterial.biometricEnrollmentSignatureHex.isNullOrBlank()
                    ) {
                        keystoreBackend.hardwareBiometricKeystoreProvider?.savePersistedAttestationReceipt(
                            StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt.fromMaterial(
                                biometricKeyMaterial.copy(
                                    alias = committedAlias,
                                    deviceId = deviceId.trim(),
                                    challengeNonceHex = biometricKeyMaterial.challengeNonceHex.trim().lowercase(Locale.US)
                                )
                            )
                        )
                    }
                    if (prevActive.isNotBlank() && prevActive != committedAlias) {
                        runCatching {
                            keystoreBackend.hardwareBiometricKeystoreProvider?.deleteKeyEntryQuietly(prevActive)
                        }
                    }
                }
                adoptPersistedGoogleAttestedBiometricEnrollment(
                    pubkeyHex = biometricKeyMaterial.publicKeySec1UncompressedHex,
                    provenance = mappedHonestProv,
                    deviceId = deviceId.trim(),
                    alias = committedAlias
                )
            }
        }
        parsed
    }

    /** Signs authenticated `GET /api/mesh/approvals` headers via `sw_mobile_sign_mesh_poll_headers`. */
    override fun signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: Long
    ): MeshSignedPollHeaders = withHandle { h ->
        val ts = if (timestampMs > 0L) timestampMs else System.currentTimeMillis()
        if (usingJvmFallbackCore) {
            return@withHandle signMeshPollHeadersJvmFallback(endpoint, deviceId, ts)
        }
        val payload = JSONObject().apply {
            put("endpoint", endpoint.trim().trimEnd('/'))
            put("device_id", deviceId.trim())
            put("timestamp_ms", ts)
        }.toString()
        val json = SelfwareCoreJni.nativeSignMeshPollHeaders(h, payload)
            ?: error("sw_mobile_sign_mesh_poll_headers returned null")
        SelfwareJsonParser.parseMeshSignedPollHeaders(json)
    }

    /** Signs a `POST /api/mesh/offload` request via `sw_mobile_sign_mesh_poll_headers` (`transcript_kind = "offload"`). */
    override fun signMeshOffloadRequest(
        endpoint: String,
        deviceId: String,
        requestId: String,
        prompt: String,
        systemPrompt: String?,
        model: String?,
        maxTokens: Int?,
        temperature: Float?,
        timestampMs: Long
    ): MeshSignedOffloadRequest = withHandle { h ->
        val cleanDev = deviceId.trim()
        val cleanReqId = requestId.trim()
        require(MeshWireValidator.isValidMeshSlug(cleanReqId, 8, 64)) {
            "Invalid offload request_id slug '$cleanReqId'"
        }
        require(prompt.isNotBlank() && prompt.toByteArray(StandardCharsets.UTF_8).size <= 65_536) {
            "Offload prompt must be non-empty and <= 65536 bytes"
        }
        val ts = if (timestampMs > 0L) timestampMs else System.currentTimeMillis()
        val promptSha = MeshWireValidator.computeOffloadPromptSha256(systemPrompt, prompt)
        val signPayload = JSONObject().apply {
            put("transcript_kind", "offload")
            put("endpoint", endpoint.trim().trimEnd('/'))
            put("device_id", cleanDev)
            put("request_id", cleanReqId)
            put("prompt_sha256", promptSha)
            put("timestamp_ms", ts)
        }.toString()
        val raw = SelfwareCoreJni.nativeSignMeshPollHeaders(h, signPayload)
            ?: error("sw_mobile_sign_mesh_poll_headers(offload) returned null")
        val obj = JSONObject(raw)
        if (!obj.optBoolean("ok", false)) {
            val detail = obj.optString("detail").ifBlank { obj.optString("error", "offload signing failed") }
            error(detail)
        }
        if (obj.optString("transcript_kind", "") != "offload") {
            error("Native core did not confirm transcript_kind=offload; rebuild libselfware_mobile.so")
        }
        val sigHex = obj.optString("signature_hex", "").trim().lowercase(Locale.US)
        require(MeshWireValidator.isValidHex(sigHex, 64)) { "Malformed offload signature_hex" }
        val signedTs = obj.optLong("timestamp_ms", ts)
        val bodyJson = JSONObject().apply {
            put("device_id", cleanDev)
            put("request_id", cleanReqId)
            put("timestamp_ms", signedTs)
            if (!model.isNullOrBlank()) put("model", model.trim())
            if (systemPrompt != null) put("system_prompt", systemPrompt)
            put("prompt", prompt)
            if (maxTokens != null) put("max_tokens", maxTokens)
            if (temperature != null) put("temperature", temperature.toDouble())
            put("signature_hex", sigHex)
        }.toString()
        MeshSignedOffloadRequest(
            deviceId = cleanDev,
            requestId = cleanReqId,
            timestampMs = signedTs,
            promptSha256 = promptSha,
            signatureHex = sigHex,
            requestBodyJson = bodyJson
        )
    }

    /** Signs an opaque `SWMV\x01` encrypted vault delta for `POST /api/mesh/vault/sync`. */
    override fun signMeshVaultSyncRequest(
        endpoint: String,
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: Long,
        encryptedSwmvBlob: ByteArray,
        timestampMs: Long
    ): MeshSignedVaultSyncRequest = withHandle { h ->
        val cleanDev = deviceId.trim()
        val cleanApp = appId.trim()
        val cleanKind = artifactKind.trim()
        require(MeshWireValidator.isValidVaultAppSlug(cleanApp)) { "Invalid vault app_id '$cleanApp'" }
        require(MeshWireValidator.isValidVaultArtifactKind(cleanKind)) { "Invalid vault artifact_kind '$cleanKind'" }
        require(version >= 0L) { "Vault version must be non-negative" }
        require(MeshWireValidator.isValidEncryptedSwmvBlob(encryptedSwmvBlob)) {
            "Vault delta must be a non-zero encrypted SWMV\\x01 blob (33 B .. 4 MiB; zero-byte placeholder ciphertext rejected)"
        }
        val ts = if (timestampMs > 0L) timestampMs else System.currentTimeMillis()
        val blobSha = MeshWireValidator.sha256Hex(encryptedSwmvBlob)
        val blobHex = MeshWireValidator.encodeHex(encryptedSwmvBlob)
        val signPayload = JSONObject().apply {
            put("transcript_kind", "vault_sync")
            put("endpoint", endpoint.trim().trimEnd('/'))
            put("device_id", cleanDev)
            put("app_id", cleanApp)
            put("artifact_kind", cleanKind)
            put("version", version)
            put("blob_sha256", blobSha)
            put("timestamp_ms", ts)
        }.toString()
        val raw = SelfwareCoreJni.nativeSignMeshPollHeaders(h, signPayload)
            ?: error("sw_mobile_sign_mesh_poll_headers(vault_sync) returned null")
        val obj = JSONObject(raw)
        if (!obj.optBoolean("ok", false)) {
            val detail = obj.optString("detail").ifBlank { obj.optString("error", "vault_sync signing failed") }
            error(detail)
        }
        if (obj.optString("transcript_kind", "") != "vault_sync") {
            error("Native core did not confirm transcript_kind=vault_sync; rebuild libselfware_mobile.so")
        }
        val sigHex = obj.optString("signature_hex", "").trim().lowercase(Locale.US)
        require(MeshWireValidator.isValidHex(sigHex, 64)) { "Malformed vault_sync signature_hex" }
        val signedTs = obj.optLong("timestamp_ms", ts)
        val bodyJson = JSONObject().apply {
            put("device_id", cleanDev)
            put("app_id", cleanApp)
            put("artifact_kind", cleanKind)
            put("version", version)
            put("blob_hex", blobHex)
            put("blob_sha256", blobSha)
            put("timestamp_ms", signedTs)
            put("signature_hex", sigHex)
        }.toString()
        MeshSignedVaultSyncRequest(
            deviceId = cleanDev,
            appId = cleanApp,
            artifactKind = cleanKind,
            version = version,
            blobHex = blobHex,
            blobSha256 = blobSha,
            timestampMs = signedTs,
            signatureHex = sigHex,
            requestBodyJson = bodyJson
        )
    }

    /** Signs a TOCTOU-checked remote approval decision (`deny` | `once`) via `sw_mobile_decide_remote_approval`. */
    override fun decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String?,
        timestampMs: Long,
        biometricChallengeNonce: String?,
        keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
        p256PublicKeyX963Hex: String?,
        p256PublicKeyDerHex: String?,
        p256SignatureDerHex: String?,
        attestationChainDerBase64: List<String>,
        ed25519BiometricPubkeyHex: String?,
        ed25519AssertionSigHex: String?
    ): MeshApprovalDecisionBundle = decideRemoteApproval(
        approvalId = approvalId,
        payloadSha256 = payloadSha256,
        decision = decision,
        biometricModality = biometricModality,
        deviceId = deviceId,
        endpoint = endpoint,
        timestampMs = timestampMs,
        biometricChallengeNonce = biometricChallengeNonce,
        keyProvenance = keyProvenance,
        p256PublicKeyX963Hex = p256PublicKeyX963Hex,
        p256PublicKeyDerHex = p256PublicKeyDerHex,
        p256SignatureDerHex = p256SignatureDerHex,
        attestationChainDerBase64 = attestationChainDerBase64,
        ed25519BiometricPubkeyHex = ed25519BiometricPubkeyHex,
        ed25519AssertionSigHex = ed25519AssertionSigHex,
        approvalCardJson = null
    )

    override fun decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String?,
        timestampMs: Long,
        biometricChallengeNonce: String?,
        keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
        p256PublicKeyX963Hex: String?,
        p256PublicKeyDerHex: String?,
        p256SignatureDerHex: String?,
        attestationChainDerBase64: List<String>,
        ed25519BiometricPubkeyHex: String?,
        ed25519AssertionSigHex: String?,
        approvalCardJson: String?
    ): MeshApprovalDecisionBundle = withHandle { h ->
        ensureEnrollmentAndKeyNotLockedOrThrow("decide_remote_approval")
        if (keyProvenance != null) {
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(keyProvenance)
        }
        if (usingJvmFallbackCore) {
            return@withHandle decideRemoteApprovalJvmFallback(
                approvalId = approvalId,
                payloadSha256 = payloadSha256,
                decision = decision,
                biometricModality = biometricModality,
                deviceId = deviceId,
                timestampMs = timestampMs,
                biometricChallengeNonce = biometricChallengeNonce,
                keyProvenance = keyProvenance,
                p256PublicKeyX963Hex = p256PublicKeyX963Hex,
                p256PublicKeyDerHex = p256PublicKeyDerHex,
                p256SignatureDerHex = p256SignatureDerHex,
                attestationChainDerBase64 = attestationChainDerBase64
            )
        }
        val payload = JSONObject().apply {
            put("approval_id", approvalId)
            put("payload_sha256", payloadSha256)
            put("decision", decision)
            put("biometric_modality", biometricModality)
            put("device_id", deviceId)
            if (!endpoint.isNullOrBlank()) put("endpoint", endpoint)
            if (timestampMs > 0L) put("timestamp_ms", timestampMs)
            if (!biometricChallengeNonce.isNullOrBlank()) {
                put("biometric_challenge_nonce", biometricChallengeNonce.trim().lowercase(Locale.US))
            }
            if (keyProvenance != null) {
                put("key_provenance", keyProvenance.wireValue)
                put("hardware_backed", keyProvenance.allowedForRemoteApprovalRelease)
            }
            if (!p256PublicKeyX963Hex.isNullOrBlank()) {
                put("biometric_key_algorithm", "p256_ecdsa_sha256")
                put("biometric_p256_pubkey_hex", p256PublicKeyX963Hex)
            }
            if (!p256PublicKeyDerHex.isNullOrBlank()) {
                put("biometric_p256_spki_hex", p256PublicKeyDerHex)
            }
            if (!p256SignatureDerHex.isNullOrBlank()) {
                put("biometric_p256_sig_der_hex", p256SignatureDerHex)
                put("biometric_assertion_p256_sig_hex", p256SignatureDerHex)
            }
            if (attestationChainDerBase64.isNotEmpty()) {
                val arr = JSONArray()
                attestationChainDerBase64.forEach { arr.put(it) }
                put("attestation_chain_der_base64", arr)
            }
            if (!ed25519BiometricPubkeyHex.isNullOrBlank()) {
                put("biometric_pubkey_hex", ed25519BiometricPubkeyHex)
            }
            if (!ed25519AssertionSigHex.isNullOrBlank()) {
                put("biometric_assertion_sig_hex", ed25519AssertionSigHex)
            }
            if (!approvalCardJson.isNullOrBlank()) {
                put("approval_card_json", approvalCardJson)
            }
        }.toString()
        val json = SelfwareCoreJni.nativeDecideRemoteApproval(h, payload)
            ?: error("sw_mobile_decide_remote_approval returned null")
        SelfwareJsonParser.parseMeshApprovalDecisionBundle(json)
    }

    fun onLifecycleEvent(event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        notifyLifecycleUrgent(event, thermalLevel)
        if (event == MobileLifecycleEvent.BACKGROUND || event == MobileLifecycleEvent.MEMORY_WARNING) {
            cancelOperation(0L)
        }
        val h = tryAcquireHandleOrZero()
        if (h == 0L) return
        try {
            SelfwareCoreJni.nativeOnLifecycleEvent(h, event.wireValue.toInt())
        } finally {
            releaseHandle()
        }
    }

    /**
     * Non-blocking UI-thread-safe lifecycle hook (`P1 #5`): triggers lock-free cancellation
     * immediately when backgrounding or trimming memory, then dispatches `nativeOnLifecycleEvent`
     * onto a bounded single-thread background worker without ever blocking `onPause`/`onStop`/`onTrimMemory`.
     */
    fun onLifecycleEventNonBlocking(event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        notifyLifecycleUrgent(event, thermalLevel)
        if (event == MobileLifecycleEvent.BACKGROUND || event == MobileLifecycleEvent.MEMORY_WARNING) {
            cancelOperation(0L)
        }
        LIFECYCLE_EXECUTOR.execute {
            runCatching {
                val h = tryAcquireHandleOrZero()
                if (h != 0L) {
                    try {
                        SelfwareCoreJni.nativeOnLifecycleEvent(h, event.wireValue.toInt())
                    } finally {
                        releaseHandle()
                    }
                }
            }
        }
    }

    // --- P1 #5: Off-Main-Thread Suspend Orchestration Helpers ---

    suspend fun <T> runOffMainThread(
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        block: () -> T
    ): T = SelfwareOffMainThreadOrchestrator.executeOffMainThread(ioDispatcher, block)

    suspend fun loadModelsAsync(
        modelsDir: File = this.modelsDir,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): LoadedModelsReport = runOffMainThread(ioDispatcher) {
        loadModels(modelsDir)
    }

    suspend fun voiceCommandAsync(
        transcript: String,
        activeAppId: String? = null,
        onToken: ((String) -> Boolean)? = null,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): VoiceCommandResult = runOffMainThread(ioDispatcher) {
        voiceCommand(transcript = transcript, activeAppId = activeAppId, onToken = onToken)
    }

    suspend fun dispatchActionAsync(
        appId: String,
        actionId: String,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): ActionDispatchResult = runOffMainThread(ioDispatcher) {
        dispatchAction(
            appId = appId,
            actionId = actionId,
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        )
    }

    suspend fun privacyLedgerFailClosedAsync(
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): PrivacyDecodeState = runOffMainThread(ioDispatcher) {
        privacyLedgerFailClosed()
    }

    /** Probes live Android hardware capabilities and synchronizes them into Rust policy state. */
    fun syncPeripheralInventory(context: Context): JSONObject = withHandle { h ->
        val inventory = AndroidPeripheralBridge.probeInventory(context)
        val raw = SelfwareCoreJni.nativePeripheralsUpdateInventory(h, inventory.toString())
            ?: error("sw_mobile_peripherals_update_inventory returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Registers a user-confirmed peripheral grant in Rust's zero-trust `PeripheralPolicyEngine`. */
    fun authorizePeripheralGrant(grantJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePeripheralsAuthorize(h, grantJson)
            ?: error("sw_mobile_peripherals_authorize returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Evaluates a typed `PeripheralCommand` JSON against Rust's policy gate without invoking OS hardware. */
    fun authorizePeripheralCommand(
        appId: String,
        commandJson: String,
        isForeground: Boolean = true,
        usbVid: Int = -1
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePeripheralsAuthorizeCommand(
            handle = h,
            appIdUtf8 = appId,
            commandJsonUtf8 = commandJson,
            nowMs = System.currentTimeMillis(),
            isForeground = isForeground,
            usbVid = usbVid
        ) ?: error("sw_mobile_peripherals_authorize_command returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /**
     * Evaluates a typed `PeripheralCommand` JSON against Rust's deny-by-default policy gate and,
     * ONLY when explicitly allowed, executes it via `AndroidPeripheralBridge.dispatchCommandJson`.
     */
    fun executeAuthorizedPeripheralCommand(
        context: Context,
        appId: String,
        commandJson: String,
        isForeground: Boolean = true,
        usbVid: Int = -1
    ): JSONObject {
        val gate = authorizePeripheralCommand(appId, commandJson, isForeground, usbVid)
        if (!gate.optBoolean("ok", false) || !gate.optBoolean("allowed", false)) {
            return AndroidPeripheralBridge.buildPeripheralResultJson(
                ok = false,
                iface = gate.optString("interface", "unknown"),
                latencyUs = 0L,
                error = gate.optString("reason", gate.optString("error", "policy_denied"))
            )
        }
        return AndroidPeripheralBridge.dispatchCommandJson(context, commandJson)
    }

    /** Revokes peripheral grants for `appId`, or triggers the global panic kill-switch when `null`. */
    fun revokePeripherals(appId: String? = null): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePeripheralsRevoke(h, appId)
            ?: error("sw_mobile_peripherals_revoke returned null")
        if (appId.isNullOrBlank() || appId == "*") {
            keystoreBackend.deleteSocialByoToken()
        }
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Revokes a single peripheral interface grant (`"$appId:$interfaceId"`) for a Micro-App. */
    fun revokePeripheralInterface(appId: String, interfaceId: String): JSONObject = withHandle { h ->
        val selector = "$appId:$interfaceId"
        val raw = SelfwareCoreJni.nativePeripheralsRevoke(h, selector)
            ?: error("sw_mobile_peripherals_revoke returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Enables or disables a peripheral interface globally (`appId == null` or `"*"`) or for a Micro-App. */
    fun setInterfaceEnabled(
        appId: String? = null,
        interfaceId: String,
        enabled: Boolean
    ): InterfaceToggleUpdateResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSetInterfaceEnabled(
            handle = h,
            appIdUtf8 = appId?.takeIf { it.isNotBlank() && it != "*" },
            interfaceIdUtf8 = interfaceId,
            enabled = enabled
        ) ?: error("sw_mobile_set_interface_enabled returned null")
        WorkspaceAndCompatibilityJsonParser.parseInterfaceToggleUpdateResult(raw)
    }

    /** Inspects all 12 peripheral interface user toggles, grants, and mapped tools. */
    fun getInterfaceToggles(appId: String? = null): InterfaceTogglesReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeGetInterfaceTogglesJson(
            handle = h,
            appIdUtf8 = appId?.takeIf { it.isNotBlank() && it != "*" }
        ) ?: error("sw_mobile_get_interface_toggles_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseInterfaceTogglesReport(raw)
    }

    /** Builds a device-specific, policy-aware phone-tooling prompt from `capabilityMapJson` or cached inventory. */
    fun buildDevicePrompt(
        capabilityMapJson: String? = null,
        appId: String? = null
    ): DevicePromptPreview = withHandle { h ->
        val raw = SelfwareCoreJni.nativeBuildDevicePromptJson(
            handle = h,
            capabilityMapJsonUtf8 = capabilityMapJson?.takeIf { it.isNotBlank() },
            appIdUtf8 = appId?.takeIf { it.isNotBlank() && it != "*" }
        ) ?: error("sw_mobile_build_device_prompt_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseDevicePromptPreview(raw)
    }

    /** Probes live Android `DeviceServiceMap` + Solana Seeker capabilities and builds a live device prompt. */
    fun buildDevicePromptForContext(
        context: Context,
        appId: String? = null
    ): DevicePromptPreview {
        val serviceMapJson = AndroidPeripheralBridge.probeDeviceServiceMap(context).toString()
        return buildDevicePrompt(capabilityMapJson = serviceMapJson, appId = appId)
    }

    /** Returns active grants, cached hardware inventory, and zero-PII audit trail as JSON. */
    fun peripheralAuditJson(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePeripheralsAuditJson(h)
            ?: error("sw_mobile_peripherals_audit_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Recommends least-privilege peripheral interfaces for a user voice/text prompt. */
    fun recommendPeripherals(prompt: String): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsRecommendJson(prompt)
            ?: error("sw_mobile_peripherals_recommend_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Decodes a Bluetooth SIG GATT characteristic payload (`0x2A37`/`0x2A19`/`0x2A9D`/`0x2A1C`). */
    fun decodeBleCharacteristic(charUuid: String, payloadHex: String): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsDecodeBleJson(charUuid, payloadHex)
            ?: error("sw_mobile_peripherals_decode_ble_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Decodes an NFC Forum NDEF 1.0 binary message from hex into typed JSON records. */
    fun decodeNdef(payloadHex: String): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsDecodeNdefJson(payloadHex)
            ?: error("sw_mobile_peripherals_decode_ndef_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Executes the pure-Rust peripheral HAL micro-benchmark suite and returns nanosecond latencies. */
    fun benchmarkPeripherals(iterations: Int = 1000): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsBenchmarkJson(iterations)
            ?: error("sw_mobile_peripherals_benchmark_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Lists all 3 built-in on-device persona profiles via `sw_mobile_list_personas_json` with safe fallback. */
    fun listPersonas(): List<PersonaProfile> = SelfwareCoreJni.listPersonasOrFallback()

    /** Sets the active mascot persona on the underlying Rust handle via `sw_mobile_set_persona`. */
    fun setPersona(personaId: PersonaId): PersonaProfile = withHandle { h ->
        activePersonaFallback = personaId
        if (!SelfwareCoreJni.isLoaded) {
            return@withHandle SelfwarePersonaFallback.profile(personaId)
        }
        try {
            val raw = SelfwareCoreJni.nativeSetPersona(h, personaId.wireValue)
                ?: return@withHandle SelfwarePersonaFallback.profile(personaId)
            SelfwareJsonParser.parseSetPersonaResponse(raw)
        } catch (_: UnsatisfiedLinkError) {
            SelfwarePersonaFallback.profile(personaId)
        }
    }

    /** Renders context-aware under-mascot micro-copy via `sw_mobile_render_persona_copy_json`. */
    fun renderPersonaCopy(context: PersonaCopyContext): PersonaCopyOutput = withHandle { h ->
        SelfwareCoreJni.renderPersonaCopyOrFallback(
            handle = h,
            context = context,
            activePersona = activePersonaFallback
        )
    }

    /** Records an `EnergyThermalSnapshot` JSON into Rust runtime state (`0 B` cloud egress invariant). */
    fun recordEnergySnapshot(snapshotJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeRecordEnergySnapshot(h, snapshotJson)
            ?: error("sw_mobile_record_energy_snapshot returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Evaluates preflight feasibility and benchmarks a local GGUF model via Rust `sw_mobile_benchmark_model_json`. */
    fun benchmarkModel(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeBenchmarkModelJson(h, requestJson)
            ?: error("sw_mobile_benchmark_model_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Probes MedGemma 2 4B (E4B) RAM/thermal capability and `0 B` cloud egress invariant. */
    fun healthCapability(): HealthCapabilityReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthCapabilityJson(h)
            ?: error("sw_mobile_health_capability_json returned null")
        HealthJsonParser.parseCapabilityReport(raw)
    }

    /** Executes an on-device MedGemma 2 4B (E4B) health interaction (`ephemeral_burn` or `encrypted_local_timeline`). */
    fun healthInteract(request: HealthInteractRequest): HealthInteractResult {
        if (request.persistenceMode == HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE) {
            return ensureVaultProvisionedForWriteLocked(
                shouldProvision = true,
                isSuccess = { it.ok }
            ) { h ->
                val payload = request.toJsonString()
                val raw = SelfwareCoreJni.nativeHealthInteractJson(h, payload)
                    ?: error("sw_mobile_health_interact_json returned null")
                HealthJsonParser.parseInteractResult(raw)
            }
        }
        return withHandle { h ->
            val payload = request.toJsonString()
            if (!usingJvmFallbackCore && vaultWipedPendingReinit) {
                // Keep StrongBox key-less after wipe (`vaultWipedPendingReinit == true`) while allowing
                // isolated in-memory/ephemeral_burn interactions matching iOS `SelfwareCore.healthInteract`.
                val tempEphDir = java.nio.file.Files.createTempDirectory("sw-ephemeral-postwipe-").toFile()
                val transientKey = ByteArray(StrongBoxKeystoreManager.VAULT_KEY_BYTES).also { buf ->
                    java.security.SecureRandom().nextBytes(buf)
                    if (buf.all { it == 0.toByte() }) {
                        buf[0] = 0xA5.toByte()
                    }
                }
                var tempHandle = 0L
                try {
                    tempHandle = SelfwareCoreJni.nativeInit(
                        vaultDir = tempEphDir.absolutePath,
                        deviceKey32 = transientKey,
                        privacyMode = privacyMode.wireValue
                    )
                    check(tempHandle != 0L) { "Transient ephemeral post-wipe sw_mobile_init returned 0" }
                    val raw = SelfwareCoreJni.nativeHealthInteractJson(tempHandle, payload)
                        ?: error("sw_mobile_health_interact_json returned null")
                    HealthJsonParser.parseInteractResult(raw)
                } finally {
                    transientKey.fill(0)
                    if (tempHandle != 0L) {
                        runCatching { SelfwareCoreJni.nativeHealthWipeAllJson(tempHandle) }
                        runCatching { SelfwareCoreJni.nativeDestroy(tempHandle) }
                    }
                    runCatching { tempEphDir.deleteRecursively() }
                }
            } else {
                val raw = SelfwareCoreJni.nativeHealthInteractJson(h, payload)
                    ?: error("sw_mobile_health_interact_json returned null")
                HealthJsonParser.parseInteractResult(raw)
            }
        }
    }

    /** Explicitly burns any active ephemeral health session, calibration profile, and engine KV/scratch buffers. */
    fun burnEphemeralHealth(): HealthBurnResult = withHandle { h ->
        if (!usingJvmFallbackCore && vaultWipedPendingReinit) {
            runCatching { SelfwareCoreJni.nativeOnLifecycleEvent(h, 2) }
            HealthBurnResult(
                ok = true,
                burned = true,
                kvZeroized = true,
                vaultEntriesRemaining = 0L,
                egressCloudBytes = 0L
            )
        } else {
            val raw = SelfwareCoreJni.nativeHealthBurnEphemeralJson(h)
                ?: error("sw_mobile_health_burn_ephemeral_json returned null")
            HealthJsonParser.parseBurnResult(raw)
        }
    }

    /** Lists non-destroyed encrypted local health timeline records sorted canonically. */
    fun listHealthRecords(): HealthTimelineListResult = withHandle { h ->
        if (!usingJvmFallbackCore && vaultWipedPendingReinit) {
            HealthTimelineListResult(
                ok = true,
                records = emptyList(),
                egressCloudBytes = 0L
            )
        } else {
            val raw = SelfwareCoreJni.nativeHealthListRecordsJson(h)
                ?: error("sw_mobile_health_list_records_json returned null")
            HealthJsonParser.parseTimelineListResult(raw)
        }
    }

    /** Selectively deletes one encrypted health timeline record by `recordId`. */
    fun deleteHealthRecord(recordId: String): HealthDeleteResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthDeleteRecordJson(h, recordId)
            ?: error("sw_mobile_health_delete_record_json returned null")
        HealthJsonParser.parseDeleteResult(raw)
    }

    /** Deterministically regenerates a boring historical health overview across remaining timeline entries. */
    fun regenerateHealthOverview(): HealthOverviewResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthRegenerateOverviewJson(h)
            ?: error("sw_mobile_health_regenerate_overview_json returned null")
        HealthJsonParser.parseOverviewResult(raw)
    }

    /**
     * Executes a single decisive fail-closed cryptographic panic-wipe across Rust vault files,
     * KV/ephemeral buffers, Android StrongBox/Keystore (all managed + `design.selfware.substrate.*`
     * aliases including `BIOMETRIC_GATE_KEY_ALIAS`), wrapped `noBackupFilesDir` key/receipt blobs,
     * and residual vault/cache files.
     *
     * Never preserves `ok = true` if ANY keystore alias remains or ANY non-lockfile vault/wrapped/cache
     * artifact survives deletion (`AGENTS.md` Rule 3).
     */
    fun wipeAllHealthRecords(
        biometricVerified: Boolean = false,
        requireBiometricVerification: Boolean = true
    ): HealthWipeResult {
        if (requireBiometricVerification && !biometricVerified) {
            throw SecurityException("Wipe Blocked: Class 3 Biometric Authentication Required")
        }
        return withHandle { h ->
            val parsed = if (usingJvmFallbackCore) {
                HealthWipeResult(
                    ok = true,
                    filesWiped = vaultDir.listFiles()?.count { it.name !in PERMITTED_VAULT_LOCK_FILENAMES } ?: 0,
                    keyZeroized = true,
                    kvZeroized = true,
                    requiresPlatformKeyDelete = true,
                    offlinePqKeyNotice = "Offline PQ snapshots require user recovery key.",
                    egressCloudBytes = 0L
                )
            } else {
                val raw = SelfwareCoreJni.nativeHealthWipeAllJson(h)
                    ?: error("sw_mobile_health_wipe_all_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
                HealthJsonParser.parseWipeResult(raw)
            }
            val keystoreReport = keystoreBackend.deleteAllHardwareKeysDetailed()
            val residualVaultOrCacheCount = sweepAndCountResidualVaultAndCacheArtifacts(vaultDir)
            val reconciled = reconcileWholeVaultCryptographicWipe(
                nativeResult = parsed,
                keystoreReport = keystoreReport,
                residualVaultOrCacheArtifacts = residualVaultOrCacheCount,
                biometricVerified = biometricVerified || !requireBiometricVerification,
                requireBiometricVerification = requireBiometricVerification
            )
            if (parsed.keyZeroized || keystoreReport.keystoreVerifiedEmpty || keystoreReport.remainingWrappedFiles.isEmpty()) {
                vaultWipedPendingReinit = true
                enrolledBiometricPubkeyHex = null
                enrolledBiometricDeviceId = null
                enrolledBiometricProvenance = null
                enrolledBiometricGoogleChainVerified = false
                clearAirGapHardLockBaseline(
                resetKnownLanAndLoopbackCounters = true,
                resetMonotonicPostLockCloudDelta = true
            )
            tryAnchorInitialBaselineAtClientBirth()
                invalidateCachedMicroAppState()
                latestKnownOpGeneration.set(1L)
            }
            reconciled
        }
    }

    /**
     * Atomically re-provisions a persisted Android StrongBox/TEE vault key and recreates the
     * native `SwMobileHandle` bound to that exact 32-byte key after a cryptographic panic-wipe.
     */
    fun reinitializeAfterWipe(
        vaultDir: File = this.vaultDir,
        modelsDir: File = this.modelsDir
    ): Boolean = withExclusiveHandleLock {
        reinitializeAfterWipeLocked(vaultDir = vaultDir, modelsDir = modelsDir)
    }

    private fun reinitializeAfterWipeLocked(
        vaultDir: File = this.vaultDir,
        modelsDir: File = this.modelsDir
    ): Boolean {
        modelsDir.mkdirs()
        vaultDir.mkdirs()

        val provisioned = keystoreBackend.loadOrCreateVaultKey32()
        try {
            require(provisioned.key32.size == StrongBoxKeystoreManager.VAULT_KEY_BYTES) {
                "Vault key must be 32 bytes."
            }
            if (!usingJvmFallbackCore) {
                val nextHandle = SelfwareCoreJni.nativeInit(
                    vaultDir = vaultDir.absolutePath,
                    deviceKey32 = provisioned.key32,
                    privacyMode = privacyMode.wireValue
                )
                check(nextHandle != 0L) { "sw_mobile_init returned null handle (0)." }
                val previousHandle = handle
                if (previousHandle != 0L) {
                    AirGapTransferPolicyController.global.unregisterNativeHandle(previousHandle)
                    urgentRawHandle = 0L
                    SelfwareCoreJni.nativeDestroy(previousHandle)
                }
                handle = nextHandle
                urgentRawHandle = nextHandle
                AirGapTransferPolicyController.global.registerNativeHandle(nextHandle)
            } else {
                handle = -1L
            }
            strongBoxBacked = provisioned.strongBoxBacked
            keyProvenance = provisioned.provenance
            keystoreSecurityLevel = provisioned.securityLevel
            vaultWipedPendingReinit = false
            enrolledBiometricPubkeyHex = null
            enrolledBiometricDeviceId = null
            enrolledBiometricProvenance = null
            enrolledBiometricGoogleChainVerified = false
            enrolledBiometricAlias = null
            enrolledAliasWasPresentInProvider = false
            invalidateCachedMicroAppState()
            latestKnownOpGeneration.set(1L)
            ledgerDegraded = false
            osWitnessUnmeasuredOverride = false
            osWitnessAirGapHardLockOverride = (privacyMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
            clearAirGapHardLockBaseline(
                resetKnownLanAndLoopbackCounters = true,
                resetMonotonicPostLockCloudDelta = true
            )
            tryAnchorInitialBaselineAtClientBirth()
            if (usingJvmFallbackCore) {
                jvmFallbackLock.withLock {
                    jvmFallbackLedger = newInitialJvmFallbackLedger()
                    jvmFallbackUidWitnessBaselineTx = airGapLockBaselineUidTx
                    jvmFallbackUidWitnessLastTx = airGapLockBaselineUidTx
                    jvmFallbackApps.clear()
                    jvmFallbackWorkspaces.clear()
                    jvmFallbackActiveWorkspaceId = null
                    jvmFallbackOpGeneration = 1L
                }
            }
            enrollmentCoordinator.restoreDurableRevocationLockOnStartup()
            startupEnrollmentWalConvergence = enrollmentCoordinator.reconcileStartupWalIfPresent(
                keystoreProvider = keystoreBackend.hardwareBiometricKeystoreProvider
            ) { prevPub, prevDev, prevProv, prevGoogle, prevAlias ->
                restoreInMemoryBiometricEnrollmentState(
                    prevPub = prevPub,
                    prevDev = prevDev,
                    prevProv = prevProv,
                    prevGoogle = prevGoogle,
                    prevAlias = prevAlias
                )
            }
            enrollmentCoordinator.reconcileStartupActiveAliasPointerIfUnsafe()
            if (!isEnrollmentRepairRequired && !isBiometricKeyRevokedLocked) {
                tryAutoAdoptPersistedHardwareBiometricKeyAtOpen(provisioned.key32)
            }
            if (!usingJvmFallbackCore) {
                runCatching {
                    SelfwareCoreJni.nativeSetPersona(handle, activePersonaFallback.wireValue)
                }
                if (modelsLoadedAttempted) {
                    val targetModelsDir = if (modelsDir != this.modelsDir) modelsDir else lastLoadedModelsDir
                    lastLoadedModelsDir = targetModelsDir
                    runCatching {
                        SelfwareCoreJni.nativeLoadModels(handle, targetModelsDir.absolutePath)
                    }
                }
            }
            return true
        } catch (err: Throwable) {
            rollbackWipedReinitLocked()
            throw err
        } finally {
            provisioned.zeroize()
        }
    }

    private fun rollbackWipedReinitLocked() {
        if (!usingJvmFallbackCore && handle != 0L) {
            runCatching { SelfwareCoreJni.nativeHealthWipeAllJson(handle) }
        }
        runCatching { keystoreBackend.deleteVaultKey() }
        vaultWipedPendingReinit = true
    }

    /** Exports an offline Post-Quantum encrypted timeline snapshot (`0 B` cloud egress, zero cloud escrow). */
    fun exportHealthSnapshot(recoveryKeyHex: String): HealthSnapshotExportResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthExportSnapshotJson(h, recoveryKeyHex)
            ?: error("sw_mobile_health_export_snapshot_json returned null")
        HealthJsonParser.parseSnapshotExportResult(raw)
    }

    /** Verifies and restores an offline Post-Quantum encrypted timeline snapshot (`0 B` cloud egress). */
    fun restoreHealthSnapshot(
        snapshotJson: String,
        recoveryKeyHex: String
    ): HealthSnapshotRestoreResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val raw = SelfwareCoreJni.nativeHealthRestoreSnapshotJson(h, snapshotJson, recoveryKeyHex)
            ?: error("sw_mobile_health_restore_snapshot_json returned null")
        HealthJsonParser.parseSnapshotRestoreResult(raw)
    }

    // --- M2: Encrypted Virtual Workspace FS & Lightweight SCM ---

    fun createWorkspace(
        workspaceId: String,
        description: String? = null
    ): WorkspaceMutationResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        if (usingJvmFallbackCore) {
            return@ensureVaultProvisionedForWriteLocked createWorkspaceJvmFallback(workspaceId, description)
        }
        val raw = SelfwareCoreJni.nativeWorkspaceCreate(h, workspaceId, description)
            ?: error("sw_mobile_workspace_create returned null")
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceMutationResult(raw)
    }

    /** Test/debug helper linking a vault micro-app to a workspace checkpoint in pure-JVM fallback mode. */
    internal fun linkWorkspaceAppForTest(workspaceId: String, appId: String) {
        enforceDebugOnlyTestEnrollmentGuard("linkWorkspaceAppForTest")
        if (usingJvmFallbackCore) {
            jvmFallbackLock.withLock {
                val ws = jvmFallbackWorkspaces[workspaceId.trim()]
                    ?: error("Workspace '$workspaceId' not found")
                ws.linkedAppIds.add(appId.trim())
            }
        }
    }

    fun listWorkspaces(): WorkspaceListReport = withHandle { h ->
        if (usingJvmFallbackCore) {
            return@withHandle listWorkspacesJvmFallback()
        }
        val raw = SelfwareCoreJni.nativeWorkspaceListJson(h)
            ?: error("sw_mobile_workspace_list_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceListReport(raw)
    }

    fun switchWorkspace(workspaceId: String): WorkspaceMutationResult =
        ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
            if (usingJvmFallbackCore) {
                return@ensureVaultProvisionedForWriteLocked switchWorkspaceJvmFallback(workspaceId)
            }
            val raw = SelfwareCoreJni.nativeWorkspaceSwitch(h, workspaceId)
                ?: error("sw_mobile_workspace_switch returned null")
            recordKnownOpGenerationFromRawJson(raw)
            WorkspaceAndCompatibilityJsonParser.parseWorkspaceMutationResult(raw)
        }

    fun writeWorkspaceFile(
        workspaceId: String,
        relPath: String,
        contentUtf8: String
    ): WorkspaceFileWriteResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        if (usingJvmFallbackCore) {
            return@ensureVaultProvisionedForWriteLocked writeWorkspaceFileJvmFallback(workspaceId, relPath, contentUtf8)
        }
        val raw = SelfwareCoreJni.nativeWorkspaceWriteFile(h, workspaceId, relPath, contentUtf8)
            ?: error("sw_mobile_workspace_write_file returned null")
        recordKnownOpGenerationFromRawJson(raw)
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceFileWriteResult(raw)
    }

    fun readWorkspaceFile(workspaceId: String, relPath: String): WorkspaceFileContent = withHandle { h ->
        if (usingJvmFallbackCore) {
            return@withHandle readWorkspaceFileJvmFallback(workspaceId, relPath)
        }
        val raw = SelfwareCoreJni.nativeWorkspaceReadFile(h, workspaceId, relPath)
            ?: error("sw_mobile_workspace_read_file returned null")
        recordKnownOpGenerationFromRawJson(raw)
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceFileContent(raw)
    }

    fun listWorkspaceFiles(workspaceId: String): WorkspaceFileListReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceListFilesJson(h, workspaceId)
            ?: error("sw_mobile_workspace_list_files_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceFileListReport(raw)
    }

    fun commitWorkspace(workspaceId: String, message: String): WorkspaceCommitResult =
        ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
            if (usingJvmFallbackCore) {
                return@ensureVaultProvisionedForWriteLocked commitWorkspaceJvmFallback(workspaceId, message)
            }
            val raw = SelfwareCoreJni.nativeWorkspaceCommit(h, workspaceId, message)
                ?: error("sw_mobile_workspace_commit returned null")
            WorkspaceAndCompatibilityJsonParser.parseWorkspaceCommitResult(raw)
        }

    fun createWorkspaceBranch(workspaceId: String, branchName: String): WorkspaceBranchResult =
        ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
            val raw = SelfwareCoreJni.nativeWorkspaceBranchCreate(h, workspaceId, branchName)
                ?: error("sw_mobile_workspace_branch_create returned null")
            WorkspaceAndCompatibilityJsonParser.parseWorkspaceBranchResult(raw)
        }

    fun switchWorkspaceBranch(workspaceId: String, branchName: String): WorkspaceBranchResult =
        ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
            val raw = SelfwareCoreJni.nativeWorkspaceBranchSwitch(h, workspaceId, branchName)
                ?: error("sw_mobile_workspace_branch_switch returned null")
            recordKnownOpGenerationFromRawJson(raw)
            WorkspaceAndCompatibilityJsonParser.parseWorkspaceBranchResult(raw).also { res ->
                if (res.opGeneration > 0L) {
                    observeOpGeneration(res.opGeneration)
                }
                if (res.ok) {
                    invalidateCachedMicroAppState()
                }
            }
        }

    fun workspaceRollback(workspaceId: String, targetRef: String): WorkspaceRollbackResult =
        rollbackWorkspace(workspaceId, targetRef)

    fun rollbackWorkspace(workspaceId: String, targetRef: String): WorkspaceRollbackResult =
        enrollmentCoordinator.withExclusiveOperationGeneration("rollback_workspace") { ownerGen ->
            ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
                val raw = if (usingJvmFallbackCore) {
                    rollbackWorkspaceJvmFallbackRawJson(workspaceId, targetRef)
                } else {
                    SelfwareCoreJni.nativeWorkspaceRollback(h, workspaceId, targetRef)
                        ?: error("sw_mobile_workspace_rollback returned null")
                }
                recordKnownOpGenerationFromRawJson(raw)
                WorkspaceAndCompatibilityJsonParser.parseWorkspaceRollbackResult(raw).also { res ->
                    isRollbackRecoveryPending = res.recoveryPending
                    if (res.opGeneration > 0L) {
                        observeOpGeneration(res.opGeneration)
                        enrollmentCoordinator.syncGenerationAtLeast(res.opGeneration)
                    }
                    if (res.ok || res.opGeneration > 0L || res.recoveryPending) {
                        invalidateCachedMicroAppState()
                    }
                    if (res.ok) {
                        enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "rollback_workspace")
                    }
                }
            }
        }

    fun workspaceRecoverPendingRollbacks(): WorkspaceRollbackRecoveryResult =
        recoverPendingRollbacks()

    fun recoverPendingRollbacks(): WorkspaceRollbackRecoveryResult =
        enrollmentCoordinator.withExclusiveOperationGeneration("recover_pending_rollbacks") { ownerGen ->
            val prevObserved = lastObservedOpGeneration
            try {
                ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok && !it.recoveryPending }) { h ->
                    val raw = if (usingJvmFallbackCore) {
                        jvmFallbackLock.withLock {
                            val tornWal = File(vaultDir, "workspaces")
                                .walkTopDown()
                                .firstOrNull { it.isFile && it.name == "_rollback_wal.enc" }
                            if (tornWal != null) {
                                val walBytes = runCatching { tornWal.readBytes() }.getOrDefault(ByteArray(0))
                                val validPrefix = walBytes.size >= 5 &&
                                    walBytes[0] == 'S'.code.toByte() &&
                                    walBytes[1] == 'W'.code.toByte() &&
                                    walBytes[2] == 'M'.code.toByte() &&
                                    walBytes[3] == 'V'.code.toByte()
                                jvmFallbackOpGeneration += 1L
                                val nextGen = jvmFallbackOpGeneration
                                if (validPrefix) {
                                    tornWal.delete()
                                    JSONObject()
                                        .put("ok", true)
                                        .put("recovered_workspaces", 1)
                                        .put("recovery_pending", false)
                                        .put("op_generation", nextGen)
                                        .put("cloud_egress_bytes", 0L)
                                        .toString()
                                } else {
                                    JSONObject()
                                        .put("ok", false)
                                        .put("recovered_workspaces", 0)
                                        .put("recovery_pending", true)
                                        .put("op_generation", nextGen)
                                        .put("error_code", "rollback_recovery_failed")
                                        .put("error", "Interrupted rollback WAL failed verification; retry recovery required.")
                                        .put("cloud_egress_bytes", 0L)
                                        .toString()
                                }
                            } else {
                                JSONObject()
                                    .put("ok", true)
                                    .put("recovered_workspaces", 0)
                                    .put("recovery_pending", false)
                                    .put("op_generation", jvmFallbackOpGeneration)
                                    .put("cloud_egress_bytes", 0L)
                                    .toString()
                            }
                        }
                    } else {
                        SelfwareCoreJni.nativeRecoverPendingRollbacksJson(h)
                            ?: error("sw_mobile_recover_pending_rollbacks_json returned null")
                    }
                    recordKnownOpGenerationFromRawJson(raw)
                    val parsed = WorkspaceAndCompatibilityJsonParser.parseWorkspaceRollbackRecoveryResult(raw)
                    // v0.9.39 P0-1/P0-2: failed rollback recovery MUST always advance op_generation cleanly!
                    val effectiveGen = if ((!parsed.ok || parsed.recoveryPending) && parsed.opGeneration <= prevObserved) {
                        prevObserved + 1L
                    } else if (parsed.opGeneration > 0L) {
                        parsed.opGeneration
                    } else {
                        lastObservedOpGeneration
                    }
                    if (effectiveGen > 0L) {
                        observeOpGeneration(effectiveGen)
                        enrollmentCoordinator.syncGenerationAtLeast(effectiveGen)
                    }
                    isRollbackRecoveryPending = parsed.recoveryPending
                    if (parsed.ok || effectiveGen > prevObserved || parsed.recoveredWorkspaces > 0) {
                        invalidateCachedMicroAppState()
                    }
                    if (parsed.ok && !parsed.recoveryPending) {
                        enrollmentCoordinator.verifyAndCommitGenerationOwnership(ownerGen, "recover_pending_rollbacks")
                    }
                    parsed.copy(opGeneration = effectiveGen)
                }
            } catch (err: Throwable) {
                isRollbackRecoveryPending = true
                val bumped = observeOpGeneration(prevObserved + 1L)
                enrollmentCoordinator.syncGenerationAtLeast(bumped)
                throw err
            }
        }

    fun workspaceLog(workspaceId: String): WorkspaceLogReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceLogJson(h, workspaceId)
            ?: error("sw_mobile_workspace_log_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceLogReport(raw)
    }

    // --- M3: Live Device Model-Compatibility Checker ---

    fun evaluateModelCompatibility(
        context: Context? = null,
        modelsDir: File = this.modelsDir,
        contextLen: Int = this.maxContext,
        probeOverrideJson: String? = null
    ): ModelCompatibilityReport = withHandle { h ->
        val effectiveOverride = probeOverrideJson?.takeIf { it.isNotBlank() }
            ?: context?.let { ctx ->
                runCatching {
                    val telemetry = AndroidPeripheralBridge.readSystemTelemetry(ctx)
                    val payload = telemetry.optJSONObject("payload")
                    if (payload != null) {
                        val pm = runCatching {
                            ctx.getSystemService(Context.POWER_SERVICE) as? android.os.PowerManager
                        }.getOrNull()
                        val rawThermalStatus = if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
                            runCatching { pm?.currentThermalStatus ?: -1 }.getOrDefault(-1)
                        } else {
                            -1
                        }
                        if (rawThermalStatus >= 0) {
                            payload.put("thermal_measured", true)
                        }
                        SelfwareCoreJni.nativeRecordEnergySnapshot(h, payload.toString())
                    }
                    AndroidPeripheralBridge.buildCompatibilityProbeOverrideJson(ctx, modelsDir).toString()
                }.getOrNull()
            }
        val raw = SelfwareCoreJni.nativeEvaluateModelCompatibilityJson(
            handle = h,
            probeOverrideJsonUtf8 = effectiveOverride,
            modelsDirUtf8 = modelsDir.absolutePath,
            contextLen = contextLen
        ) ?: error("sw_mobile_evaluate_model_compatibility_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseModelCompatibilityReport(raw)
    }

    // --- M4: Medical Mini-App Templates, Deterministic Clinical Math & Tier Routing ---

    fun listMedicalTemplates(): MedicalTemplateListReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeListMedicalTemplatesJson(h)
            ?: error("sw_mobile_list_medical_templates_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseMedicalTemplateListReport(raw)
    }

    fun calculateClinicalMath(requestJson: String): ClinicalMathResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeClinicalMathJson(h, requestJson)
            ?: error("sw_mobile_clinical_math_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseClinicalMathResult(raw)
    }

    fun selectClinicalModelTier(probeJson: String? = null): ClinicalModelRoutingResult = withHandle { h ->
        val sanitizedProbe = probeJson?.takeIf { it.isNotBlank() }?.let { rawProbe ->
            runCatching {
                val obj = JSONObject(rawProbe)
                if (obj.has("platform") && obj.optString("platform", "").isBlank()) {
                    obj.remove("platform")
                }
                obj.toString()
            }.getOrDefault(rawProbe)
        }
        val raw = SelfwareCoreJni.nativeSelectClinicalModelTierJson(h, sanitizedProbe)
            ?: error("sw_mobile_select_clinical_model_tier_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseClinicalModelRoutingResult(raw)
    }

    fun detectClarification(
        instruction: String,
        appId: String,
        localeCurrency: String? = null
    ): ClarificationPromptModel? {
        if (!SelfwareCoreJni.isLoaded) return null
        return try {
            val raw = SelfwareCoreJni.nativeDetectClarificationJson(instruction, appId, localeCurrency)
                ?: return null
            SelfwareJsonParser.parseClarificationPrompt(raw)
        } catch (fatal: NativeBridgeFatalException) {
            throw fatal
        } catch (_: Throwable) {
            null
        }
    }

    fun applyClarification(
        appId: String,
        domain: String,
        choiceId: String
    ): MicroAppBundle = ensureVaultProvisionedForWriteLocked { h ->
        val raw = SelfwareCoreJni.nativeApplyClarificationJson(h, appId, domain, choiceId)
            ?: error("sw_mobile_apply_clarification_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        SelfwareJsonParser.parseMicroAppBundle(raw).also { bundle ->
            if (bundle.appId.isNotEmpty() && bundle.version >= 1) {
                latestKnownAppVersions[bundle.appId] = bundle.version
            }
        }
    }

    fun calculatePediatricFeverGuidance(
        weightKg: Double,
        ageMonths: Int,
        medication: String,
        lastDoseEpochS: Long? = null,
        alternatingLastDoseEpochS: Long? = null,
        nowEpochS: Long? = null,
        minutesSinceLastSameDrug: Long? = null
    ): ClinicalMathResult {
        val req = JSONObject()
            .put("op", "pediatric_fever_guidance")
            .put("weight_kg", weightKg)
            .put("age_months", ageMonths)
            .put("medication", medication)
        lastDoseEpochS?.let { req.put("last_dose_epoch_s", it) }
        alternatingLastDoseEpochS?.let { req.put("alternating_last_dose_epoch_s", it) }
        nowEpochS?.let { req.put("now_epoch_s", it) }
        minutesSinceLastSameDrug?.let { req.put("minutes_since_last_same_drug", it) }
        return calculateClinicalMath(req.toString())
    }

    fun calculatePolypharmacyLockout(
        regimenEvents: List<Pair<String, Long>>,
        candidateMed: String,
        nowEpochS: Long
    ): ClinicalMathResult {
        val eventsArr = JSONArray()
        regimenEvents.forEach { (med, epochS) ->
            eventsArr.put(
                JSONObject()
                    .put("medication", med)
                    .put("taken_epoch_s", epochS)
            )
        }
        val req = JSONObject()
            .put("op", "polypharmacy_lockout")
            .put("regimen_events", eventsArr)
            .put("candidate_med", candidateMed)
            .put("now_epoch_s", nowEpochS)
        return calculateClinicalMath(req.toString())
    }

    fun normalizeCardiometabolicUnit(
        analyte: String,
        value: Double,
        fromUnit: String,
        toUnit: String? = null
    ): ClinicalMathResult {
        val req = JSONObject()
            .put("op", "cardiometabolic_unit_normalize")
            .put("analyte", analyte)
            .put("value", value)
            .put("from_unit", fromUnit)
        toUnit?.let { req.put("to_unit", it) }
        return calculateClinicalMath(req.toString())
    }

    fun assessElderEobShield(
        ocrText: String? = null,
        transcriptText: String? = null,
        audioSampleRateHz: Int? = null,
        audioDurationMs: Int? = null,
        actionOrUri: String? = null
    ): ClinicalMathResult {
        val req = JSONObject().put("op", "elder_shield_assess")
        ocrText?.let { req.put("ocr_text", it) }
        transcriptText?.let { req.put("transcript_text", it) }
        audioSampleRateHz?.let { req.put("audio_sample_rate_hz", it) }
        audioDurationMs?.let { req.put("audio_duration_ms", it) }
        actionOrUri?.let { req.put("action_or_uri", it) }
        return calculateClinicalMath(req.toString())
    }

    fun burnConfidantSession(
        burnNow: Boolean = true,
        ttlSeconds: Long? = null,
        nowEpochS: Long? = null
    ): ClinicalMathResult {
        val req = JSONObject()
            .put("op", "burn_confidant_session")
            .put("burn_now", burnNow)
        ttlSeconds?.let { req.put("ttl_seconds", it) }
        nowEpochS?.let { req.put("now_epoch_s", it) }
        return calculateClinicalMath(req.toString())
    }

    /** Tier 1 (`0 B` egress): Scrub outbound text/image before OS Share Sheet handoff. */
    fun prepareSocialShare(payloadJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSocialPrepareShareJson(h, payloadJson)
            ?: error("sw_mobile_social_prepare_share_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Tier 1 (`0 B` egress): Pure-Rust EXIF/GPS/PNG text metadata stripper. */
    fun stripImageMetadata(imageBytes: ByteArray): ByteArray {
        return SelfwareCoreJni.nativeSocialStripImageMetadata(imageBytes)
            ?: error("sw_mobile_social_strip_image_metadata rejected image payload")
    }

    /** Tier 2: Register an explicit opt-in bounded read-only Social Airlock grant. */
    fun registerSocialReadOnlyGrant(grantJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSocialGrantReadOnlyJson(h, grantJson)
            ?: error("sw_mobile_social_grant_readonly_json returned null")
        val parsed = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
        require(parsed.optBoolean("ok", false)) {
            parsed.optString("error", "Social grant rejected")
        }
        parsed
    }

    /** Tier 2: Authorize a strict `GET`-only social fetch before executing HTTP transport. */
    fun authorizeSocialFetch(
        grantId: String,
        method: String = "GET",
        url: String,
        nowEpochSecs: Long? = null
    ): JSONObject = withHandle { h ->
        val req = JSONObject()
            .put("grant_id", grantId)
            .put("method", method)
            .put("url", url)
        nowEpochSecs?.let { req.put("now_epoch_secs", it) }
        val raw = SelfwareCoreJni.nativeSocialAuthorizeFetchJson(h, req.toString())
            ?: error("sw_mobile_social_authorize_fetch_json returned null")
        val parsed = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
        require(parsed.optBoolean("ok", false)) {
            parsed.optString("error", "Social fetch denied")
        }
        parsed
    }

    /** Tier 2: Ingest untrusted feed bytes into RAM quarantine & build `tools = []` calm digest. */
    fun ingestSocialDigestPrompt(channel: String, rawBody: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSocialIngestDigestPromptJson(h, channel, rawBody)
            ?: error("sw_mobile_social_ingest_and_build_digest_prompt_json returned null")
        val parsed = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
        require(parsed.optBoolean("ok", false)) {
            parsed.optString("error", "Social digest ingest failed")
        }
        parsed
    }

    /** Instant Panic Kill-Switch & Shred for the Social Airlock (`0 B` egress). */
    fun panicWipeSocialAirlock(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSocialPanicWipeJson(h)
            ?: error("sw_mobile_social_panic_wipe returned null")
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
        val byoDeleted = runCatching { keystoreBackend.deleteSocialByoToken() }.getOrDefault(false)
        obj.put("platform_byo_token_deleted", byoDeleted)
        if (!byoDeleted) {
            obj.put("ok", false)
            if (obj.optString("error").isBlank()) {
                obj.put("error", "Wipe Incomplete: Hardware Keystore Social BYO Token Deletion Failed")
            }
        }
        obj
    }

    private fun executeBiometricChallengeConfirmLoopLocked(
        h: Long,
        defaultIntentKind: String,
        signerOverride: BiometricIntentSigner? = null,
        callOperation: () -> JSONObject
    ): JSONObject {
        ensureEnrollmentAndKeyNotLockedOrThrow(defaultIntentKind)
        effectiveBiometricGateProvenance.requireTrustedOrDebugEnrolledRootOrThrow(defaultIntentKind)
        val first = callOperation()
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(first)
        if (first.optBoolean("ok", false)) {
            return first
        }
        val errorCode = first.optString("error_code", "").trim()
        if (errorCode != "biometric_receipt_required" && errorCode != "biometric_confirmation_required") {
            val msg = first.optString("error", "Biometric-gated operation '$defaultIntentKind' failed")
            throw SecurityException("${errorCode.ifBlank { "pq_operation_denied" }}: $msg")
        }
        val nonce = first.optString("challenge_nonce", "").ifBlank {
            first.optString("confirmation_nonce", "")
        }.trim()
        val payloadSha = first.optString("payload_sha256", "").ifBlank {
            first.optString("intent_sha256", "")
        }.trim().lowercase(Locale.US)
        val intentKind = first.optString("intent_kind", "").ifBlank { defaultIntentKind }.trim()
        if (nonce.isEmpty() || !MeshWireValidator.isValidHex(payloadSha, 32)) {
            throw SecurityException("Core issued malformed biometric challenge for '$intentKind'")
        }
        val signer = signerOverride ?: biometricIntentSigner
            ?: throw SecurityException(
                "biometric_confirmation_required (biometric_receipt_required): no hardware P-256 BiometricIntentSigner registered for '$intentKind'"
            )
        val challenge = BiometricIntentChallenge(
            intentKind = intentKind,
            challengeNonce = nonce,
            payloadSha256 = payloadSha,
            issuedAtMs = first.optLong("issued_at_ms", 0L),
            expiresAtMs = first.optLong("expires_at_ms", 0L)
        )
        val proof = try {
            signer.signBiometricIntent(challenge)
        } catch (signErr: Throwable) {
            if (AndroidEnrollmentTransactionCoordinator.isKeyPermanentlyInvalidatedThrowable(signErr)) {
                enrollmentCoordinator.latchRevocationLock(
                    reason = AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED,
                    detail = signErr.message ?: AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED.userSummary,
                    revokedAlias = enrolledBiometricAlias
                )
                throw SecurityException(
                    "biometric_key_revoked_locked: hardware biometric key permanently invalidated during '$intentKind'; zero protected tool effects executed.",
                    signErr
                )
            }
            throw signErr
        } ?: throw SecurityException(
            "biometric_confirmation_required (biometric_receipt_required): hardware P-256 BiometricIntentSigner returned null proof for '$intentKind'"
        )
        HardwareBiometricIntentProofBuilder.verifyProofLocallyOrThrow(
            proof = proof,
            expectedIntentKind = intentKind,
            expectedChallengeNonce = nonce,
            expectedPayloadSha256 = payloadSha,
            expectedEnrolledPubkeyHex = enrolledBiometricPubkeyHex
        )
        val confirmObj = confirmBiometricIntentOnHandleLocked(h, nonce, null, proof.toJsonString())
        if (!confirmObj.optBoolean("ok", false)) {
            throw SecurityException(
                "${confirmObj.optString("error_code", "biometric_signature_invalid")}: ${confirmObj.optString("error", "Biometric proof confirmation rejected")}"
            )
        }
        val second = callOperation()
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(second)
        if (!second.optBoolean("ok", false)) {
            throw SecurityException(
                "${second.optString("error_code", "pq_operation_denied")}: ${second.optString("error", "Operation rejected after biometric confirmation")}"
            )
        }
        return second
    }

    private fun confirmBiometricIntentOnHandleLocked(
        h: Long,
        nonce: String,
        selectedOption: String?,
        proofJson: String
    ): JSONObject {
        if (usingJvmFallbackCore) {
            return confirmBiometricIntentJvmFallback(nonce, proofJson)
        }
        val raw = SelfwareCoreJni.nativeConfirmBiometricIntentJson(h, nonce, selectedOption, proofJson)
            ?: error("sw_mobile_confirm_biometric_intent_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    private data class JvmGrantAttempt(
        val deniedJson: JSONObject?,
        val consumedProof: BiometricApprovalProofModel?
    )

    private fun issueOrConsumeJvmGrantWithProofLocked(
        intentKind: String,
        payloadSha256: String
    ): JvmGrantAttempt = jvmFallbackLock.withLock {
        val enrolled = enrolledBiometricPubkeyHex
        val grantKey = "$intentKind:$payloadSha256"
        val grant = jvmVerifiedGrants.remove(grantKey)
        if (grant != null) {
            if (enrolled.isNullOrBlank()) {
                return@withLock JvmGrantAttempt(
                    deniedJson = JSONObject()
                        .put("ok", false)
                        .put("error_code", "biometric_key_not_enrolled")
                        .put("error", "No hardware biometric key enrolled in vault"),
                    consumedProof = null
                )
            }
            return@withLock JvmGrantAttempt(deniedJson = null, consumedProof = grant)
        }
        val randomBytes = ByteArray(16).also { SecureRandom().nextBytes(it) }
        val issuedNonce = "swbio_${MeshWireValidator.encodeHex(randomBytes)}"
        val nowMs = System.currentTimeMillis()
        val ch = BiometricIntentChallenge(
            intentKind = intentKind,
            challengeNonce = issuedNonce,
            payloadSha256 = payloadSha256,
            issuedAtMs = nowMs,
            expiresAtMs = nowMs + 120_000L
        )
        jvmIssuedChallenges[issuedNonce] = ch
        val challengeJson = JSONObject()
            .put("ok", false)
            .put("error_code", "biometric_confirmation_required")
            .put("error", "Hardware P-256 biometric confirmation required for '$intentKind'")
            .put("intent_kind", intentKind)
            .put("challenge_nonce", issuedNonce)
            .put("confirmation_nonce", issuedNonce)
            .put("payload_sha256", payloadSha256)
            .put("intent_sha256", payloadSha256)
            .put("issued_at_ms", ch.issuedAtMs)
            .put("expires_at_ms", ch.expiresAtMs)
            .put("biometric_key_enrolled", !enrolled.isNullOrBlank())
        JvmGrantAttempt(deniedJson = challengeJson, consumedProof = null)
    }

    private fun issueOrConsumeJvmGrantLocked(
        intentKind: String,
        payloadSha256: String
    ): JSONObject? = issueOrConsumeJvmGrantWithProofLocked(intentKind, payloadSha256).deniedJson

    private fun buildJvmVerifiedBiometricReceiptJson(
        proof: BiometricApprovalProofModel,
        intentKind: String
    ): JSONObject {
        val envObj = runCatching { JSONObject(proof.attestationPayload) }.getOrNull()
        val pubHex = envObj?.optString("public_key_hex", "")?.trim()?.lowercase(Locale.US)
            ?.ifBlank { enrolledBiometricPubkeyHex.orEmpty() }
            ?: enrolledBiometricPubkeyHex.orEmpty()
        val keyAlg = envObj?.optString("algorithm", "")?.trim()?.lowercase(Locale.US)
            ?.ifBlank { "p256_ecdsa_sha256" }
            ?: "p256_ecdsa_sha256"
        return proof.toJson()
            .put("intent_kind", intentKind)
            .put("payload_sha256", proof.intentSha256)
            .put("key_algorithm", keyAlg)
            .put("public_key_hex", pubHex)
            .put("verified_at_ms", proof.verifiedAtUnix)
    }

    private fun requireVerifiedBiometricReceiptObjectOrThrow(
        response: JSONObject,
        operation: String
    ): JSONObject {
        val receipt = response.optJSONObject("biometric_receipt")
            ?: throw SecurityException("Missing mandatory verified biometric_receipt JSON object on '$operation'")
        if (receipt.length() == 0) {
            throw SecurityException("Empty biometric_receipt JSON object on '$operation'")
        }
        return response
    }

    private fun confirmBiometricIntentJvmFallback(nonce: String, proofJson: String): JSONObject =
        jvmFallbackLock.withLock {
            val cleanNonce = nonce.trim()
            if (cleanNonce in jvmConsumedNonces) {
                return@withLock JSONObject()
                    .put("ok", false)
                    .put("error_code", "biometric_receipt_replayed")
                    .put("error", "Biometric challenge nonce '$cleanNonce' was already consumed")
            }
            val enrolled = enrolledBiometricPubkeyHex
                ?: return@withLock JSONObject()
                    .put("ok", false)
                    .put("error_code", "biometric_key_not_enrolled")
                    .put("error", "No hardware biometric key enrolled in vault")
            val issued = jvmIssuedChallenges[cleanNonce]
                ?: return@withLock JSONObject()
                    .put("ok", false)
                    .put("error_code", "biometric_nonce_not_issued")
                    .put("error", "Biometric challenge nonce '$cleanNonce' was not issued by core")
            val proofObj = try {
                JSONObject(proofJson)
            } catch (err: Exception) {
                return@withLock JSONObject()
                    .put("ok", false)
                    .put("error_code", "biometric_signature_invalid")
                    .put("error", "Malformed BiometricApprovalProof JSON: ${err.message}")
            }
            val model = BiometricApprovalProofModel(
                challengeNonce = proofObj.optString("challenge_nonce", ""),
                intentSha256 = proofObj.optString("intent_sha256", proofObj.optString("payload_sha256", "")),
                hsmPosture = proofObj.optString("hsm_posture", ""),
                attestationPayload = proofObj.optString("attestation_payload", ""),
                verifiedAtUnix = proofObj.optLong("verified_at_unix", 0L)
            )
            try {
                HardwareBiometricIntentProofBuilder.verifyProofLocallyOrThrow(
                    proof = model,
                    expectedIntentKind = issued.intentKind,
                    expectedChallengeNonce = issued.challengeNonce,
                    expectedPayloadSha256 = issued.payloadSha256,
                    expectedEnrolledPubkeyHex = enrolled
                )
                val enrolledProv = enrolledBiometricProvenance
                val canonicalProofPosture =
                    HonestKeystoreKeyProvenance.canonicalizeTrustedRustHsmPostureOrNull(model.hsmPosture)
                if (enrolledProv != null && canonicalProofPosture != enrolledProv.rustHsmPosture) {
                    return@withLock JSONObject()
                        .put("ok", false)
                        .put("error_code", "biometric_posture_invalid")
                        .put(
                            "error",
                            "biometric proof hsm_posture '$canonicalProofPosture' does not match enrolled key provenance '${enrolledProv.rustHsmPosture}'"
                        )
                }
            } catch (err: SecurityException) {
                return@withLock JSONObject()
                    .put("ok", false)
                    .put("error_code", "biometric_signature_invalid")
                    .put("error", err.message ?: "Biometric proof verification failed")
            }
            jvmIssuedChallenges.remove(cleanNonce)
            jvmConsumedNonces.add(cleanNonce)
            jvmVerifiedGrants["${issued.intentKind}:${issued.payloadSha256}"] = model
            JSONObject()
                .put("ok", true)
                .put("confirmed", true)
                .put("intent_kind", issued.intentKind)
                .put("challenge_nonce", cleanNonce)
                .put("cloud_egress_bytes", 0)
        }

    /** Load or provision persistent NIST FIPS 203 (`ML-KEM-768`) + FIPS 204 (`ML-DSA-65`) identity. */
    fun getOrCreatePqIdentity(): JSONObject = withHandle { h ->
        if (usingJvmFallbackCore) {
            return@withHandle jvmFallbackLock.withLock {
                val rootHex = jvmFallbackPqRootHex ?: run {
                    val fresh = ByteArray(32).also { SecureRandom().nextBytes(it) }
                    MeshWireValidator.encodeHex(fresh).also {
                        jvmFallbackPqRootHex = it
                        File(vaultDir, "pq_root_v2.enc").writeText(it, StandardCharsets.UTF_8)
                    }
                }
                val fp = MeshWireValidator.sha256Hex(rootHex.toByteArray(StandardCharsets.UTF_8))
                JSONObject()
                    .put("ok", true)
                    .put(
                        "identity",
                        JSONObject()
                            .put("version", 2)
                            .put("kem_algorithm", "ML-KEM-768")
                            .put("sig_algorithm", "ML-DSA-65")
                            .put("aead_algorithm", "AES-256-GCM")
                            .put("recovery_fingerprint_hex", fp)
                            .put("kem_public_key_sha256", fp)
                            .put("dsa_public_key_sha256", fp)
                    )
            }
        }
        val raw = SelfwareCoreJni.nativePqIdentityGetOrCreateJson(h)
            ?: error("sw_mobile_pq_identity_get_or_create_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /**
     * Export offline user-held BIP-350 Bech32m recovery key (`swpq1...`, `0 B` cloud escrow)
     * wired through `challenge -> P-256 hardware ECDSA sign -> sw_mobile_confirm_biometric_intent_json -> export` (`P0 #3`).
     */
    fun exportPqRecoveryKey(
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        executeBiometricChallengeConfirmLoopLocked(
            h = h,
            defaultIntentKind = "pq_export_recovery_key",
            signerOverride = signerOverride
        ) {
            if (usingJvmFallbackCore) {
                val rootHex = jvmFallbackLock.withLock { jvmFallbackPqRootHex }
                val fpTag = rootHex?.let { MeshWireValidator.sha256Hex(it.toByteArray(StandardCharsets.UTF_8)) }
                    ?: "unprovisioned"
                val payloadSha = MeshWireValidator.sha256Hex(
                    "pq_export_recovery_key:$fpTag".toByteArray(StandardCharsets.UTF_8)
                )
                val denied = issueOrConsumeJvmGrantLocked("pq_export_recovery_key", payloadSha)
                if (denied != null) {
                    denied
                } else {
                    val ensuredHex = jvmFallbackLock.withLock {
                        jvmFallbackPqRootHex ?: run {
                            val fresh = ByteArray(32).also { SecureRandom().nextBytes(it) }
                            MeshWireValidator.encodeHex(fresh).also {
                                jvmFallbackPqRootHex = it
                                File(vaultDir, "pq_root_v2.enc").writeText(it, StandardCharsets.UTF_8)
                            }
                        }
                    }
                    val fp = MeshWireValidator.sha256Hex(ensuredHex.toByteArray(StandardCharsets.UTF_8))
                    JSONObject()
                        .put("ok", true)
                        .put("recovery_key_swpq1", "swpq1$ensuredHex")
                        .put("recovery_fingerprint_hex", fp)
                        .put("kem_public_key_sha256", fp)
                        .put("dsa_public_key_sha256", fp)
                        .put("cloud_egress_bytes", 0)
                        .put("egress_cloud_bytes", 0)
                }
            } else {
                val raw = SelfwareCoreJni.nativePqExportRecoveryKeyJson(h)
                    ?: error("sw_mobile_pq_export_recovery_key_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            }
        }
    }

    /** Statelessly verify an offline `swpq1...` recovery key checksum and fingerprint. */
    fun verifyPqRecoveryKey(swpqKey: String): JSONObject {
        val raw = SelfwareCoreJni.nativePqVerifyRecoveryKeyJson(swpqKey)
            ?: error("sw_mobile_pq_verify_recovery_key_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Deterministically recover a FIPS 203/204 device identity from an offline `swpq1...` key (`P0 #3`). */
    fun recoverPqIdentity(
        swpqKey: String,
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        ensureEnrollmentAndKeyNotLockedOrThrow("pq_recover_identity")
        effectiveBiometricGateProvenance.requireTrustedOrDebugEnrolledRootOrThrow("pq_recover_identity")
        val firstRaw = SelfwareCoreJni.nativePqRecoverIdentityJson(h, swpqKey)
            ?: error("sw_mobile_pq_recover_identity_json returned null")
        val first = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(firstRaw)
        if (first.optBoolean("ok", false)) return@withHandle first
        val firstErrCode = first.optString("error_code")
        if (firstErrCode != "biometric_receipt_required" && firstErrCode != "biometric_confirmation_required") {
            throw SecurityException(
                "${first.optString("error_code", "pq_recover_denied")}: ${first.optString("error", "PQ recovery denied")}"
            )
        }
        val nonce = first.optString("challenge_nonce", "").trim()
        val payloadSha = first.optString("payload_sha256", "").trim().lowercase(Locale.US)
        val signer = signerOverride ?: biometricIntentSigner
            ?: throw SecurityException("biometric_confirmation_required (biometric_receipt_required): no hardware P-256 BiometricIntentSigner registered for 'pq_recover_identity'")
        val proof = signer.signBiometricIntent(
            BiometricIntentChallenge(
                intentKind = "pq_recover_identity",
                challengeNonce = nonce,
                payloadSha256 = payloadSha,
                issuedAtMs = first.optLong("issued_at_ms", 0L),
                expiresAtMs = first.optLong("expires_at_ms", 0L)
            )
        ) ?: throw SecurityException("biometric_receipt_required: BiometricIntentSigner returned null proof for 'pq_recover_identity'")
        HardwareBiometricIntentProofBuilder.verifyProofLocallyOrThrow(
            proof = proof,
            expectedIntentKind = "pq_recover_identity",
            expectedChallengeNonce = nonce,
            expectedPayloadSha256 = payloadSha,
            expectedEnrolledPubkeyHex = enrolledBiometricPubkeyHex
        )
        val inlineEnvelope = JSONObject()
            .put("swpq_key", swpqKey.trim())
            .put("biometric_proof", proof.toJson())
            .toString()
        val secondRaw = SelfwareCoreJni.nativePqRecoverIdentityJson(h, inlineEnvelope)
            ?: error("sw_mobile_pq_recover_identity_json returned null")
        val second = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(secondRaw)
        if (!second.optBoolean("ok", false)) {
            throw SecurityException(
                "${second.optString("error_code", "pq_recover_denied")}: ${second.optString("error", "PQ recovery rejected")}"
            )
        }
        second
    }

    /**
     * Sign a challenge with NIST FIPS 204 `ML-DSA-65` (`3,309 B` signature), gated by
     * 2-step `challenge -> P-256 hardware ECDSA sign -> sw_mobile_confirm_biometric_intent_json -> retry` (`[Crit-2]`).
     */
    fun signPqChallenge(
        message: String,
        context: String = "selfware-pq-challenge-v2",
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        val result = executeBiometricChallengeConfirmLoopLocked(
            h = h,
            defaultIntentKind = "pq_sign_challenge",
            signerOverride = signerOverride
        ) {
            if (usingJvmFallbackCore) {
                val msgSha = MeshWireValidator.sha256Hex(message.toByteArray(StandardCharsets.UTF_8))
                val payloadSha = MeshWireValidator.sha256Hex(
                    "pq_sign_challenge:$context:$msgSha".toByteArray(StandardCharsets.UTF_8)
                )
                val grantAttempt = issueOrConsumeJvmGrantWithProofLocked("pq_sign_challenge", payloadSha)
                if (grantAttempt.deniedJson != null) {
                    grantAttempt.deniedJson
                } else {
                    val ensuredHex = jvmFallbackLock.withLock {
                        jvmFallbackPqRootHex ?: run {
                            val fresh = ByteArray(32).also { SecureRandom().nextBytes(it) }
                            MeshWireValidator.encodeHex(fresh).also {
                                jvmFallbackPqRootHex = it
                                File(vaultDir, "pq_root_v2.enc").writeText(it, StandardCharsets.UTF_8)
                            }
                        }
                    }
                    val vkSha = MeshWireValidator.sha256Hex(ensuredHex.toByteArray(StandardCharsets.UTF_8))
                    val sigSeed = MeshWireValidator.sha256Hex("$ensuredHex:$context:$message".toByteArray(StandardCharsets.UTF_8))
                    JSONObject()
                        .put("ok", true)
                        .put(
                            "proof",
                            JSONObject()
                                .put("algorithm", "ML-DSA-65")
                                .put("context", context)
                                .put("signature_bytes", 3309)
                                .put("verifying_key_hex", vkSha)
                                .put("signature_hex", sigSeed)
                        )
                        .put("biometric_receipt", buildJvmVerifiedBiometricReceiptJson(grantAttempt.consumedProof!!, "pq_sign_challenge"))
                        .put("egress_cloud_bytes", 0)
                }
            } else {
                val raw = SelfwareCoreJni.nativePqSignChallengeJson(h, message, context)
                    ?: error("sw_mobile_pq_sign_challenge_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            }
        }
        requireVerifiedBiometricReceiptObjectOrThrow(result, "pq_sign_challenge")
    }

    /** Statelessly verify a NIST FIPS 204 `ML-DSA-65` signature (`0 B` cloud egress). */
    fun verifyPqSignature(
        verifyingKeyHex: String,
        message: String,
        context: String = "selfware-pq-challenge-v2",
        signatureHex: String
    ): JSONObject {
        val raw = SelfwareCoreJni.nativePqVerifySignatureJson(
            verifyingKeyHex,
            message,
            context,
            signatureHex
        ) ?: error("sw_mobile_pq_verify_signature_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /**
     * Seal a UTF-8 backup payload into a portable `SWMV` v2 (`ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65`) envelope,
     * routed through the 2-step `challenge -> P-256 hardware ECDSA sign -> sw_mobile_confirm_biometric_intent_json -> retry`
     * ceremony (`[Crit-2]`).
     */
    fun sealPqPortableBackup(
        plaintext: String,
        aadLabel: String = "vault-snapshot",
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        val result = executeBiometricChallengeConfirmLoopLocked(
            h = h,
            defaultIntentKind = "pq_seal_portable_backup",
            signerOverride = signerOverride
        ) {
            if (usingJvmFallbackCore) {
                val plainSha = MeshWireValidator.sha256Hex(plaintext.toByteArray(StandardCharsets.UTF_8))
                val payloadSha = MeshWireValidator.sha256Hex(
                    "pq_seal_portable_backup:$aadLabel:$plainSha".toByteArray(StandardCharsets.UTF_8)
                )
                val grantAttempt = issueOrConsumeJvmGrantWithProofLocked("pq_seal_portable_backup", payloadSha)
                if (grantAttempt.deniedJson != null) {
                    grantAttempt.deniedJson
                } else {
                    val ensuredHex = jvmFallbackLock.withLock {
                        jvmFallbackPqRootHex ?: run {
                            val fresh = ByteArray(32).also { SecureRandom().nextBytes(it) }
                            MeshWireValidator.encodeHex(fresh).also {
                                jvmFallbackPqRootHex = it
                                File(vaultDir, "pq_root_v2.enc").writeText(it, StandardCharsets.UTF_8)
                            }
                        }
                    }
                    val rootFp = MeshWireValidator.sha256Hex(ensuredHex.toByteArray(StandardCharsets.UTF_8))
                    val nonceHex = MeshWireValidator.encodeHex(ByteArray(12).also { SecureRandom().nextBytes(it) })
                    val cipherSha = MeshWireValidator.sha256Hex("$nonceHex:$plainSha".toByteArray(StandardCharsets.UTF_8))
                    val envObj = JSONObject()
                        .put("magic", "SWMV")
                        .put("version", 2)
                        .put("aad_label", aadLabel)
                        .put("ciphertext_sha256", cipherSha)
                        .put("cloud_bytes_sent", 0)
                    jvmFallbackLock.withLock {
                        jvmFallbackSealedBackups[cipherSha] = rootFp to plaintext
                        runCatching {
                            val persistedObj = JSONObject()
                            for ((k, v) in jvmFallbackSealedBackups) {
                                persistedObj.put(k, JSONObject().put("fp", v.first).put("pt", v.second))
                            }
                            File(vaultDir, ".jvm_pq_backups.json")
                                .writeText(persistedObj.toString(), StandardCharsets.UTF_8)
                        }
                    }
                    JSONObject()
                        .put("ok", true)
                        .put("envelope", envObj)
                        .put("biometric_receipt", buildJvmVerifiedBiometricReceiptJson(grantAttempt.consumedProof!!, "pq_seal_backup"))
                        .put("egress_cloud_bytes", 0)
                }
            } else {
                val raw = SelfwareCoreJni.nativePqSealBackupJson(h, plaintext, aadLabel)
                    ?: error("sw_mobile_pq_seal_backup_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            }
        }
        requireVerifiedBiometricReceiptObjectOrThrow(result, "pq_seal_portable_backup")
    }

    /**
     * Verify and decrypt a portable `SWMV` v2 backup envelope using this device's PQ identity,
     * routed through the 2-step `challenge -> P-256 hardware ECDSA sign -> sw_mobile_confirm_biometric_intent_json -> retry`
     * ceremony (`[Crit-2]`).
     */
    fun openPqPortableBackup(
        envelopeJson: String,
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        val result = executeBiometricChallengeConfirmLoopLocked(
            h = h,
            defaultIntentKind = "pq_open_portable_backup",
            signerOverride = signerOverride
        ) {
            if (usingJvmFallbackCore) {
                val envSha = MeshWireValidator.sha256Hex(envelopeJson.trim().toByteArray(StandardCharsets.UTF_8))
                val payloadSha = MeshWireValidator.sha256Hex(
                    "pq_open_portable_backup:$envSha".toByteArray(StandardCharsets.UTF_8)
                )
                val grantAttempt = issueOrConsumeJvmGrantWithProofLocked("pq_open_portable_backup", payloadSha)
                if (grantAttempt.deniedJson != null) {
                    grantAttempt.deniedJson
                } else {
                    val parsedEnv = runCatching { JSONObject(envelopeJson) }.getOrNull()
                        ?: throw SecurityException("invalid_backup_envelope: malformed SWMV v2 backup envelope JSON")
                    val cipherSha = parsedEnv.optString("ciphertext_sha256", "")
                    val (expectedRootFp, storedPlaintext) = jvmFallbackLock.withLock {
                        val activeRoot = jvmFallbackPqRootHex
                            ?: throw SecurityException("pq_identity_not_provisioned: no PQ identity provisioned in vault")
                        val activeFp = MeshWireValidator.sha256Hex(activeRoot.toByteArray(StandardCharsets.UTF_8))
                        val entry = jvmFallbackSealedBackups[cipherSha]
                            ?: throw SecurityException("pq_open_denied: SWMV v2 backup ciphertext authentication failed")
                        if (!entry.first.equals(activeFp, ignoreCase = true)) {
                            throw SecurityException("pq_open_denied: SWMV v2 backup encrypted to a different ML-KEM-768 key")
                        }
                        entry
                    }
                    check(expectedRootFp.isNotEmpty())
                    JSONObject()
                        .put("ok", true)
                        .put("plaintext_utf8", storedPlaintext)
                        .put("biometric_receipt", buildJvmVerifiedBiometricReceiptJson(grantAttempt.consumedProof!!, "pq_open_backup"))
                        .put("egress_cloud_bytes", 0)
                }
            } else {
                val raw = SelfwareCoreJni.nativePqOpenBackupJson(h, envelopeJson)
                    ?: error("sw_mobile_pq_open_backup_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            }
        }
        requireVerifiedBiometricReceiptObjectOrThrow(result, "pq_open_portable_backup")
    }

    /**
     * 1-tap cryptographic key shred of local PQ identity, Social Airlock, and optional AndroidKeyStore keys,
     * gated by `challenge -> P-256 hardware ECDSA sign -> sw_mobile_confirm_biometric_intent_json -> shred` (`P0 #3`).
     */
    fun shredPqIdentity(
        alsoDeleteHardwareKeys: Boolean = false,
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        val obj = executeBiometricChallengeConfirmLoopLocked(
            h = h,
            defaultIntentKind = "pq_shred_identity",
            signerOverride = signerOverride
        ) {
            if (usingJvmFallbackCore) {
                val prevTag = jvmFallbackLock.withLock {
                    jvmFallbackPqRootHex?.let { MeshWireValidator.sha256Hex(it.toByteArray(StandardCharsets.UTF_8)) }
                } ?: "none"
                val payloadSha = MeshWireValidator.sha256Hex(
                    "pq_shred_identity:$prevTag".toByteArray(StandardCharsets.UTF_8)
                )
                val denied = issueOrConsumeJvmGrantLocked("pq_shred_identity", payloadSha)
                if (denied != null) {
                    denied
                } else {
                    jvmFallbackLock.withLock {
                        jvmFallbackPqRootHex = null
                        val f = File(vaultDir, "pq_root_v2.enc")
                        val existed = if (f.exists() && f.delete()) 1 else 0
                        JSONObject()
                            .put("ok", true)
                            .put(
                                "receipt",
                                JSONObject()
                                    .put("ok", true)
                                    .put("identity_files_shredded", existed)
                                    .put("ram_zeroized", true)
                                    .put("requires_platform_key_delete", true)
                                    .put("cloud_bytes_sent", 0)
                                    .put("dual_custody_notice", "Shredded local PQ identity root")
                            )
                            .put("cloud_egress_bytes", 0)
                            .put("egress_cloud_bytes", 0)
                    }
                }
            } else {
                val raw = SelfwareCoreJni.nativePqShredIdentityJson(h)
                    ?: error("sw_mobile_pq_shred_identity_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            }
        }
        if (alsoDeleteHardwareKeys) {
            val ksReport = keystoreBackend.deleteAllHardwareKeysDetailed()
            obj.put("platform_hardware_keys_deleted", ksReport.ok)
            obj.put("keystore_verified_empty", ksReport.keystoreVerifiedEmpty)
            if (ksReport.ok || ksReport.keystoreVerifiedEmpty) {
                vaultWipedPendingReinit = true
            }
            if (!ksReport.ok) {
                obj.put("ok", false)
                obj.put(
                    "error",
                    "Wipe Incomplete: ${ksReport.failureReason ?: "Hardware Keystore Deletion Failed"}"
                )
            }
        }
        obj
    }

    /** Build capability-tiered Router/Builder/Clinical prompts tailored to the live device profile. */
    fun buildCapabilityPromptJson(
        deviceServiceMapJson: String? = null,
        appId: String? = null
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeBuildCapabilityPromptJson(h, deviceServiceMapJson, appId)
            ?: error("sw_mobile_build_capability_prompt_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Typed capability-tiered prompt budget tailored to live OS-measured RAM, thermal, and GPU tier. */
    fun buildCapabilityPrompt(
        deviceServiceMapJson: String? = null,
        appId: String? = null
    ): CapabilityPromptBudget =
        SelfwareJsonParser.parseCapabilityPromptBudget(
            buildCapabilityPromptJson(deviceServiceMapJson, appId).toString()
        )

    /** Set or reset the active mobile builder KV-cache quantization precision (`"auto"`, `"turboquant_k3v2"`, `"rotated_q4_0"`, etc.). */
    fun setKvPrecisionJson(precision: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSetKvPrecisionJson(h, precision)
            ?: error("sw_mobile_set_kv_precision_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Typed runtime KV-cache precision override (`Auto`, `TurboQuantK3V2`, `RotatedQ4_0`, etc.). */
    fun setKvPrecision(precision: String): SetKvPrecisionResponse =
        SelfwareJsonParser.parseSetKvPrecisionResponse(setKvPrecisionJson(precision).toString())

    /** List all 10 built-in default iOS/Android replacement Micro-App scaffolds and 30 pathways. */
    fun listDefaultAppScaffoldsJson(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeListDefaultAppScaffoldsJson(h)
            ?: error("sw_mobile_list_default_app_scaffolds_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Install a built-in v1 default phone app scaffold into the encrypted vault. */
    fun installDefaultAppScaffoldJson(
        scaffoldId: String,
        seedDemoData: Boolean = true
    ): JSONObject = withHandle { h ->
        if (usingJvmFallbackCore) {
            return@withHandle installDefaultAppScaffoldJvmFallback(scaffoldId, seedDemoData)
        }
        val raw = SelfwareCoreJni.nativeInstallDefaultAppScaffoldJson(h, scaffoldId, seedDemoData)
            ?: error("sw_mobile_install_default_app_scaffold_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        recordKnownAppVersionFromRawJson(raw, fallbackAppId = scaffoldId)
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Evolve an installed default phone app scaffold along one of its composable pathways. */
    fun evolveDefaultAppPathwayJson(
        scaffoldId: String,
        pathwayId: String
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeEvolveDefaultAppPathwayJson(h, scaffoldId, pathwayId)
            ?: error("sw_mobile_evolve_default_app_pathway_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        recordKnownAppVersionFromRawJson(raw, fallbackAppId = scaffoldId)
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Apply a structured direct in-place user edit patch (`DirectAppEditPatch` JSON) to any installed micro-app. */
    fun editMicroAppDirectJson(
        appId: String,
        patchJson: String
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeEditMicroAppDirectJson(h, appId, patchJson)
            ?: error("sw_mobile_edit_micro_app_direct_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        recordKnownAppVersionFromRawJson(raw, fallbackAppId = appId)
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Run live on-device Vulkan 10-kernel parity, SME2 parity, Q4_0 matvec & KV-cache endurance benchmark. */
    fun benchmarkLiveInferenceJson(
        kvPrecision: String = "turboquant_k3v2",
        numTokens: Int = 512
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeBenchmarkLiveInferenceJson(h, kvPrecision, numTokens)
            ?: error("sw_mobile_benchmark_live_inference_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Execute the complete `selfware-device-probe-v2` verification suite (`0 B` cloud egress). */
    fun runVerifiedDeviceProbeJson(hostSensorJson: String? = null): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeRunVerifiedDeviceProbeJson(h, hostSensorJson)
            ?: error("sw_mobile_run_verified_device_probe_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Query local encrypted vault records read-only across installed apps (`0 B` egress). */
    fun queryVaultRecordsJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeQueryVaultRecordsJson(h, requestJson)
            ?: error("sw_mobile_query_vault_records_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Manage or evaluate offline local trigger rules (`0 B` egress). */
    fun localTriggersJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeLocalTriggersJson(h, requestJson)
            ?: error("sw_mobile_local_triggers_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /**
     * Confirm and seal a biometric-gated PQ-wrapped `swbk1` offline backup (`0 B` egress),
     * wired through `challenge -> P-256 hardware ECDSA sign -> confirm_export_encrypted_backup` (`P0 #3`).
     */
    fun confirmExportEncryptedBackupJson(
        requestJson: String,
        proofJson: String = "",
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        effectiveBiometricGateProvenance.requireTrustedOrDebugEnrolledRootOrThrow("export_encrypted_backup")
        val trimmedProof = proofJson.trim()
        val needsChallengeCeremony =
            trimmedProof.isEmpty() || trimmedProof == "{}" || trimmedProof.equals("null", ignoreCase = true)

        if (needsChallengeCeremony) {
            val challengeObj = if (usingJvmFallbackCore) {
                val reqObj = JSONObject(requestJson)
                val scope = reqObj.optString("scope", "all")
                val dest = reqObj.optString("destination", "local_vault_exports")
                val includePrefs = reqObj.optBoolean("include_preferences", true)
                val digest = MeshWireValidator.sha256Hex(
                    "export_encrypted_backup:$scope:$dest:$includePrefs".toByteArray(StandardCharsets.UTF_8)
                )
                issueOrConsumeJvmGrantLocked("export_encrypted_backup", digest)!!
            } else {
                val raw = SelfwareCoreJni.nativeConfirmExportEncryptedBackupJson(h, requestJson, "{}")
                    ?: error("sw_mobile_confirm_export_encrypted_backup_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            }
            val issuedNonce = challengeObj.optString("confirmation_nonce", "").ifBlank {
                challengeObj.optString("challenge_nonce", "")
            }.trim()
            val intentSha = challengeObj.optString("intent_sha256", "").ifBlank {
                challengeObj.optString("payload_sha256", "")
            }.trim().lowercase(Locale.US)
            if (issuedNonce.isEmpty() || !MeshWireValidator.isValidHex(intentSha, 32)) {
                throw SecurityException(
                    "${challengeObj.optString("error_code", "backup_challenge_failed")}: ${challengeObj.optString("error", "Failed issuing encrypted backup challenge")}"
                )
            }
            val signer = signerOverride ?: biometricIntentSigner
                ?: throw SecurityException(
                    "biometric_receipt_required: no hardware P-256 BiometricIntentSigner registered for 'export_encrypted_backup'"
                )
            val proof = signer.signBiometricIntent(
                BiometricIntentChallenge(
                    intentKind = "export_encrypted_backup",
                    challengeNonce = issuedNonce,
                    payloadSha256 = intentSha,
                    issuedAtMs = challengeObj.optLong("issued_at_ms", 0L),
                    expiresAtMs = challengeObj.optLong("expires_at_ms", 0L)
                )
            ) ?: throw SecurityException(
                "biometric_receipt_required: BiometricIntentSigner returned null proof for 'export_encrypted_backup'"
            )
            HardwareBiometricIntentProofBuilder.verifyProofLocallyOrThrow(
                proof = proof,
                expectedIntentKind = "export_encrypted_backup",
                expectedChallengeNonce = issuedNonce,
                expectedPayloadSha256 = intentSha,
                expectedEnrolledPubkeyHex = enrolledBiometricPubkeyHex
            )
            val authedReq = JSONObject(requestJson).apply {
                put("confirmation_nonce", issuedNonce)
            }.toString()
            return@withHandle executeDirectEncryptedBackupSealLocked(h, authedReq, proof.toJsonString())
        }

        return@withHandle executeDirectEncryptedBackupSealLocked(h, requestJson, trimmedProof)
    }

    private fun executeDirectEncryptedBackupSealLocked(
        h: Long,
        requestJson: String,
        proofJson: String
    ): JSONObject {
        val reqObj = try {
            JSONObject(requestJson)
        } catch (err: Exception) {
            throw SecurityException("Malformed encrypted backup request JSON: ${err.message}", err)
        }
        val reqNonce = reqObj.optString("confirmation_nonce", "").trim()
        val proofObj = try {
            JSONObject(proofJson)
        } catch (err: Exception) {
            throw SecurityException("Malformed encrypted backup biometric proof JSON: ${err.message}", err)
        }
        val proofModel = BiometricApprovalProofModel(
            challengeNonce = proofObj.optString("challenge_nonce", ""),
            intentSha256 = proofObj.optString("intent_sha256", proofObj.optString("payload_sha256", "")),
            hsmPosture = proofObj.optString("hsm_posture", ""),
            attestationPayload = proofObj.optString("attestation_payload", ""),
            verifiedAtUnix = proofObj.optLong("verified_at_unix", 0L)
        )
        if (reqNonce.isEmpty()) {
            throw SecurityException("biometric_nonce_not_issued: backup request missing core-issued confirmation_nonce")
        }
        HardwareBiometricIntentProofBuilder.verifyProofLocallyOrThrow(
            proof = proofModel,
            expectedIntentKind = "export_encrypted_backup",
            expectedChallengeNonce = reqNonce,
            expectedPayloadSha256 = proofModel.intentSha256,
            expectedEnrolledPubkeyHex = enrolledBiometricPubkeyHex
        )
        if (usingJvmFallbackCore) {
            val confirm = confirmBiometricIntentJvmFallback(reqNonce, proofJson)
            if (!confirm.optBoolean("ok", false)) {
                throw SecurityException("${confirm.optString("error_code")}: ${confirm.optString("error")}")
            }
            val consume = issueOrConsumeJvmGrantLocked("export_encrypted_backup", proofModel.intentSha256)
            if (consume != null) {
                throw SecurityException("${consume.optString("error_code")}: ${consume.optString("error")}")
            }
            val archiveId = reqObj.optString("archive_id", "swbk_local").ifBlank { "swbk_local" }
            val exportsDir = File(vaultDir, "exports").apply { mkdirs() }
            val outFile = File(exportsDir, "$archiveId.swbk1.json")
            outFile.writeText(JSONObject().put("archive_id", archiveId).put("sealed", true).toString(), StandardCharsets.UTF_8)
            return JSONObject()
                .put("ok", true)
                .put("archive_id", archiveId)
                .put("export_path", outFile.absolutePath)
                .put("cloud_egress_bytes", 0)
        }
        val raw = SelfwareCoreJni.nativeConfirmExportEncryptedBackupJson(h, requestJson, proofJson)
            ?: error("sw_mobile_confirm_export_encrypted_backup_json returned null")
        val parsed = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
        if (!parsed.optBoolean("ok", false)) {
            throw SecurityException(
                "${parsed.optString("error_code", "backup_seal_denied")}: ${parsed.optString("error", "Encrypted backup sealing rejected")}"
            )
        }
        return parsed
    }

    /** Read or update local encrypted user preferences (`0 B` egress). */
    fun userPrefsJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeUserPrefsJson(h, requestJson)
            ?: error("sw_mobile_user_prefs_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /**
     * Split the device's `R_pq` sovereign identity into `M`-of-`N` `swpqs1...` Shamir shares (`0 B` egress),
     * wired through `challenge -> P-256 hardware ECDSA sign -> sw_mobile_confirm_biometric_intent_json -> split` (`P0 #3`).
     */
    fun pqSplitShamirJson(
        thresholdM: Int,
        totalN: Int,
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        require(totalN in 2..7 && thresholdM in 2..totalN) {
            "Invalid Shamir M-of-N parameters: $thresholdM-of-$totalN (expected 2 <= M <= N <= 7)"
        }
        executeBiometricChallengeConfirmLoopLocked(
            h = h,
            defaultIntentKind = "pq_split_shamir",
            signerOverride = signerOverride
        ) {
            if (usingJvmFallbackCore) {
                val rootHex = jvmFallbackLock.withLock { jvmFallbackPqRootHex }
                val fpTag = rootHex?.let { MeshWireValidator.sha256Hex(it.toByteArray(StandardCharsets.UTF_8)) }
                    ?: "unprovisioned"
                val payloadSha = MeshWireValidator.sha256Hex(
                    "pq_split_shamir:$fpTag:$thresholdM:$totalN".toByteArray(StandardCharsets.UTF_8)
                )
                val denied = issueOrConsumeJvmGrantLocked("pq_split_shamir", payloadSha)
                if (denied != null) {
                    denied
                } else {
                    val ensuredHex = jvmFallbackLock.withLock {
                        jvmFallbackPqRootHex ?: run {
                            val fresh = ByteArray(32).also { SecureRandom().nextBytes(it) }
                            MeshWireValidator.encodeHex(fresh).also {
                                jvmFallbackPqRootHex = it
                                File(vaultDir, "pq_root_v2.enc").writeText(it, StandardCharsets.UTF_8)
                            }
                        }
                    }
                    val fp = MeshWireValidator.sha256Hex(ensuredHex.toByteArray(StandardCharsets.UTF_8))
                    val shares = JSONArray()
                    for (idx in 1..totalN) {
                        shares.put("swpqs1_${thresholdM}of${totalN}_${idx}_${fp.take(16)}")
                    }
                    JSONObject()
                        .put("ok", true)
                        .put(
                            "kit",
                            JSONObject()
                                .put("threshold_m", thresholdM)
                                .put("total_n", totalN)
                                .put("recovery_fingerprint_hex", fp)
                                .put("shares_bech32m", shares)
                        )
                        .put("cloud_egress_bytes", 0)
                }
            } else {
                val raw = SelfwareCoreJni.nativePqSplitShamirJson(h, thresholdM, totalN)
                    ?: error("sw_mobile_pq_split_shamir_json returned null")
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            }
        }
    }

    /** Statelessly decode non-secret metadata from a Bech32m `swpqs1...` Shamir share (`0 B` egress). */
    fun pqDecodeShamirShareJson(share: String): JSONObject {
        val raw = SelfwareCoreJni.nativePqDecodeShamirShareJson(share)
            ?: error("sw_mobile_pq_decode_shamir_share_json returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Reconstruct sovereign PQ identity from `>= M` `swpqs1...` Shamir shares (`0 B` egress, `P0 #3`). */
    fun pqReconstructShamirJson(
        sharesJsonArray: String,
        persistToVault: Boolean,
        signerOverride: BiometricIntentSigner? = null
    ): JSONObject = withHandle { h ->
        if (persistToVault) {
            ensureEnrollmentAndKeyNotLockedOrThrow("pq_reconstruct_shamir")
            effectiveBiometricGateProvenance.requireTrustedOrDebugEnrolledRootOrThrow("pq_recover_identity")
        }
        val firstRaw = SelfwareCoreJni.nativePqReconstructShamirJson(h, sharesJsonArray, persistToVault)
            ?: error("sw_mobile_pq_reconstruct_shamir_json returned null")
        val first = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(firstRaw)
        if (first.optBoolean("ok", false) || !persistToVault) {
            return@withHandle first
        }
        val shamirErrCode = first.optString("error_code")
        if (shamirErrCode != "biometric_receipt_required" && shamirErrCode != "biometric_confirmation_required") {
            throw SecurityException(
                "${first.optString("error_code", "shamir_reconstruct_denied")}: ${first.optString("error", "Shamir reconstruction denied")}"
            )
        }
        val nonce = first.optString("challenge_nonce", "").trim()
        val payloadSha = first.optString("payload_sha256", "").trim().lowercase(Locale.US)
        val signer = signerOverride ?: biometricIntentSigner
            ?: throw SecurityException("biometric_confirmation_required (biometric_receipt_required): no hardware P-256 BiometricIntentSigner registered for 'pq_recover_identity'")
        val proof = signer.signBiometricIntent(
            BiometricIntentChallenge(
                intentKind = "pq_recover_identity",
                challengeNonce = nonce,
                payloadSha256 = payloadSha,
                issuedAtMs = first.optLong("issued_at_ms", 0L),
                expiresAtMs = first.optLong("expires_at_ms", 0L)
            )
        ) ?: throw SecurityException("biometric_receipt_required: BiometricIntentSigner returned null proof for 'pq_recover_identity'")
        HardwareBiometricIntentProofBuilder.verifyProofLocallyOrThrow(
            proof = proof,
            expectedIntentKind = "pq_recover_identity",
            expectedChallengeNonce = nonce,
            expectedPayloadSha256 = payloadSha,
            expectedEnrolledPubkeyHex = enrolledBiometricPubkeyHex
        )
        val inlineObj = JSONObject()
            .put("shares", JSONArray(sharesJsonArray))
            .put("biometric_proof", proof.toJson())
            .toString()
        val secondRaw = SelfwareCoreJni.nativePqReconstructShamirJson(h, inlineObj, true)
            ?: error("sw_mobile_pq_reconstruct_shamir_json returned null")
        val second = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(secondRaw)
        if (!second.optBoolean("ok", false)) {
            throw SecurityException(
                "${second.optString("error_code", "shamir_reconstruct_denied")}: ${second.optString("error", "Shamir reconstruction rejected")}"
            )
        }
        second
    }

    /** Verify a local workspace's `ML-DSA-65` post-quantum commit chain (`0 B` egress). */
    fun verifyWorkspacePqChainJson(workspaceId: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceVerifyPqChainJson(h, workspaceId)
            ?: error("sw_mobile_workspace_verify_pq_chain_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Approve a pending biometric-gated critical intent (`0 B` egress). */
    fun confirmBiometricIntentJson(
        nonce: String,
        selectedOption: String?,
        proofJson: String
    ): JSONObject = withHandle { h ->
        ensureEnrollmentAndKeyNotLockedOrThrow("confirm_biometric_intent")
        confirmBiometricIntentOnHandleLocked(h, nonce, selectedOption, proofJson)
    }

    /** Atomically roll back a multi-step voice chain execution (`0 B` egress). */
    fun rollbackChainSnapshotJson(snapshotId: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeRollbackChainSnapshotJson(h, snapshotId)
            ?: error("sw_mobile_rollback_chain_snapshot_json returned null")
        recordKnownOpGenerationFromRawJson(raw)
        recordKnownAppVersionFromRawJson(raw)
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Execute a bounded, zero-egress Invisible Forces sensor scan via Rust core (`0 B` egress). */
    fun invisibleForcesScanJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeInvisibleForcesScanJson(h, requestJson)
            ?: error("sw_mobile_invisible_forces_scan_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Execute a forgiving, context-aware Smart Coach turn via Rust core (`0 B` egress). */
    fun smartCoachTurnJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSmartCoachTurnJson(h, requestJson)
            ?: error("sw_mobile_smart_coach_turn_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    /** Revert the most recent Smart Coach mutation (or target `actionId`) via Rust core (`0 B` egress). */
    fun smartCoachUndoJson(actionId: String? = null): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSmartCoachUndoJson(h, actionId?.takeIf { it.isNotBlank() })
            ?: error("sw_mobile_smart_coach_undo_json returned null")
        SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    // MARK: - v4.4 Typed Convenience Wrappers (Preserving All Raw *Json Methods Above)

    /** Typed wrapper around `getOrCreatePqIdentity()` (`ML-KEM-768` + `ML-DSA-65`, `0 B` cloud egress). */
    fun getOrCreatePqIdentityTyped(): PqDeviceIdentityPublic {
        val obj = getOrCreatePqIdentity()
        if (!obj.optBoolean("ok", false)) {
            throw IllegalStateException(obj.optString("error", "Failed to load or create PQ identity"))
        }
        return V44SubstrateJsonParser.parsePqDeviceIdentityPublic(obj.toString())
    }

    /** Typed wrapper around `exportPqRecoveryKey()` (`swpq1...` offline recovery key, `0 B` egress). */
    fun exportPqRecoveryKeyTyped(): PqRecoveryKeyExport {
        val obj = exportPqRecoveryKey()
        if (!obj.optBoolean("ok", false)) {
            throw IllegalStateException(obj.optString("error", "Failed to export swpq1 recovery key"))
        }
        return V44SubstrateJsonParser.parsePqRecoveryKeyExport(obj.toString())
    }

    /** Typed wrapper around `shredPqIdentity(alsoDeleteHardwareKeys)` (`0 B` cloud egress). */
    fun shredPqIdentityTyped(alsoDeleteHardwareKeys: Boolean = true): PqKeyShredReceipt {
        val obj = shredPqIdentity(alsoDeleteHardwareKeys = alsoDeleteHardwareKeys)
        if (!obj.optBoolean("ok", false)) {
            throw IllegalStateException(obj.optString("error", "Failed to shred PQ identity"))
        }
        return V44SubstrateJsonParser.parsePqKeyShredReceipt(obj.toString())
    }

    /** Typed wrapper splitting `R_pq` into `M`-of-`N` Bech32m `swpqs1...` Shamir shares (`0 B` egress). */
    fun splitPqShamirShares(thresholdM: Int, totalN: Int): ShamirRecoveryKitModel {
        val obj = pqSplitShamirJson(thresholdM, totalN)
        if (!obj.optBoolean("ok", false)) {
            throw IllegalStateException(obj.optString("error", "Shamir split failed"))
        }
        return V44SubstrateJsonParser.parseShamirRecoveryKit(obj.toString())
    }

    /** Stateless typed decoder returning non-secret metadata for a `swpqs1...` Shamir share (`0 B` egress). */
    fun decodePqShamirShare(share: String): ShamirShareMetadataModel {
        val obj = pqDecodeShamirShareJson(share)
        if (!obj.optBoolean("ok", false)) {
            throw IllegalStateException(obj.optString("error", "Invalid swpqs1 Shamir share"))
        }
        return V44SubstrateJsonParser.parseShamirShareMetadata(obj.toString())
    }

    /** Typed wrapper reconstructing and optionally vault-sealing PQ identity from `>= M` `swpqs1...` shares. */
    fun reconstructPqFromShamirShares(
        shares: List<String>,
        persistToVault: Boolean = true
    ): PqDeviceIdentityPublic {
        val sharesArray = org.json.JSONArray()
        shares.forEach { sharesArray.put(it) }
        val obj = pqReconstructShamirJson(sharesArray.toString(), persistToVault)
        if (!obj.optBoolean("ok", false)) {
            throw IllegalStateException(obj.optString("error", "Shamir reconstruction failed"))
        }
        return V44SubstrateJsonParser.parsePqDeviceIdentityPublic(obj.toString())
    }

    /**
     * Typed wrapper verifying a workspace's `ML-DSA-65` commit chain (`0 B` egress).
     * Does not throw on tamper detection; returns `valid = false` with honest `error`.
     */
    fun verifyWorkspacePqChain(workspaceId: String): WorkspacePqChainVerificationModel {
        val obj = verifyWorkspacePqChainJson(workspaceId)
        return V44SubstrateJsonParser.parseWorkspacePqChainVerification(obj.toString())
    }

    /** Typed wrapper submitting a hardware-bound [BiometricApprovalProofModel] to Rust core. */
    fun confirmBiometricIntent(
        nonce: String,
        selectedOption: String?,
        proof: BiometricApprovalProofModel
    ): JSONObject = confirmBiometricIntentJson(
        nonce = nonce,
        selectedOption = selectedOption,
        proofJson = proof.toJsonString()
    )

    /** Typed convenience wrapper rolling back a multi-step voice chain snapshot atomically (`0 B` egress). */
    fun rollbackChainSnapshot(snapshotId: String): JSONObject = rollbackChainSnapshotJson(snapshotId)

    /** Run live OpenCL 1024f GPU compute smoke via dynamically loaded `libOpenCL.so`. */
    fun runOpenClComputeSmokeJson(): JSONObject {
        val raw = SelfwareCoreJni.nativeRunOpenClComputeSmokeJson()
            ?: error("nativeRunOpenClComputeSmokeJson returned null")
        return SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
    }

    override fun close() {
        activeCallbacks.values.forEach { it.set(true) }
        val hUrgent = urgentRawHandle
        if (!usingJvmFallbackCore && hUrgent != 0L) {
            SelfwareCoreJni.cancelActiveOperation(hUrgent)
        }
        val handleToDestroy: Long
        lock.withLock {
            if (isDestroying || handle == 0L) return
            isDestroying = true
            val current = handle
            if (!usingJvmFallbackCore && current > 0L) {
                runCatching { SelfwareCoreJni.nativeCancelOperation(current, 0L) }
            }
            while (activeCalls > 0) {
                handleReleasedCondition.await()
            }
            if (!usingJvmFallbackCore && current > 0L) {
                AirGapTransferPolicyController.global.unregisterNativeHandle(current)
            }
            urgentRawHandle = 0L
            handleToDestroy = handle
            handle = 0L
            vaultWipedPendingReinit = false
            modelsLoadedAttempted = false
            lastLoadedModelsDir = modelsDir
            invalidateCachedMicroAppState()
        }
        if (!usingJvmFallbackCore && handleToDestroy > 0L) {
            SelfwareCoreJni.nativeDestroy(handleToDestroy)
        }
    }

    // --- Deterministic Debug-Only JVM Twin Helpers for Mesh Pairing, Remote /decide & Workspace Rollback ---

    private fun loadOrCreateJvmMeshEd25519KeyPair(): KeyPair {
        enforceJvmFallbackDebugOnlyGuard(wantsJvmFallback = true, isNativeLoaded = SelfwareCoreJni.isLoaded)
        val identityFile = File(vaultDir, "mesh_identity.enc")
        val aadUtf8 = "selfware-mobile:v1:_mesh_identity:ed25519_seed"
        val provisioned = keystoreBackend.loadOrCreateVaultKey32()
        try {
            val existingPkcs8 = decryptSwmvV1BytesOrNull(provisioned.key32, aadUtf8, identityFile)
            if (existingPkcs8 != null) {
                try {
                    val obj = JSONObject(String(existingPkcs8, StandardCharsets.UTF_8))
                    val privBytes = Base64.getDecoder().decode(obj.getString("pkcs8_b64"))
                    val pubBytes = Base64.getDecoder().decode(obj.getString("x509_b64"))
                    val kf = MeshWireValidator.softwareEd25519KeyFactory()
                    val priv = kf.generatePrivate(java.security.spec.PKCS8EncodedKeySpec(privBytes))
                    val pub = kf.generatePublic(java.security.spec.X509EncodedKeySpec(pubBytes))
                    return KeyPair(pub, priv)
                } finally {
                    existingPkcs8.fill(0)
                }
            }
            val generated = MeshWireValidator.generateSoftwareEd25519KeyPair()
            val plain = JSONObject()
                .put("pkcs8_b64", Base64.getEncoder().encodeToString(generated.private.encoded))
                .put("x509_b64", Base64.getEncoder().encodeToString(generated.public.encoded))
                .toString()
                .toByteArray(StandardCharsets.UTF_8)
            try {
                val enc = encryptSwmvV1Bytes(provisioned.key32, aadUtf8, plain)
                writeVaultSwmvAtomically(identityFile, enc)
            } finally {
                plain.fill(0)
            }
            return generated
        } finally {
            provisioned.zeroize()
        }
    }

    private fun extractRawEd25519PublicKey32(publicKey: PublicKey): ByteArray {
        val spki = publicKey.encoded
        require(spki.size >= 32) { "Unexpected Ed25519 SubjectPublicKeyInfo length (${spki.size})" }
        return spki.copyOfRange(spki.size - 32, spki.size)
    }

    private fun signEd25519Hex(privateKey: PrivateKey, transcriptUtf8: String): String =
        MeshWireValidator.signSoftwareEd25519Hex(privateKey, transcriptUtf8)

    private fun computeTotp6DigitSha256(secretBytes: ByteArray, timestampMs: Long, stepSecs: Long = 30L): String {
        val counter = (timestampMs / 1000L) / stepSecs
        val counterBytes = ByteBuffer.allocate(8).putLong(counter).array()
        val mac = javax.crypto.Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(secretBytes, "HmacSHA256"))
        val digest = mac.doFinal(counterBytes)
        val offset = digest[digest.size - 1].toInt() and 0x0f
        val binCode = ((digest[offset].toInt() and 0x7f) shl 24) or
            ((digest[offset + 1].toInt() and 0xff) shl 16) or
            ((digest[offset + 2].toInt() and 0xff) shl 8) or
            (digest[offset + 3].toInt() and 0xff)
        return String.format(Locale.US, "%06d", binCode % 1_000_000)
    }

    private fun computeHmacSha256Hex(secretBytes: ByteArray, messageUtf8: String): String {
        val mac = javax.crypto.Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(secretBytes, "HmacSHA256"))
        return MeshWireValidator.encodeHex(mac.doFinal(messageUtf8.toByteArray(StandardCharsets.UTF_8)))
    }

    private fun extractPairingUriSecretBytes(pairingUri: String): ByteArray {
        val query = pairingUri.substringAfter('?', "")
        for (part in query.split('&')) {
            val idx = part.indexOf('=')
            if (idx <= 0) continue
            val k = part.substring(0, idx)
            if (k == "sec" || k == "secret") {
                val v = java.net.URLDecoder.decode(part.substring(idx + 1), StandardCharsets.UTF_8.name()).trim()
                return MeshWireValidator.decodeHexOrNull(v)
                    ?: throw IllegalArgumentException("Invalid hex secret in pairing URI")
            }
        }
        throw IllegalArgumentException("Missing secret ('sec') parameter in pairing URI")
    }

    private fun savePersistedPairedMeshSessionSwmv(record: PersistedVaultPairedMeshSessionRecord) {
        val provisioned = keystoreBackend.loadOrCreateVaultKey32()
        try {
            val plain = JSONObject()
                .put("device_id", record.deviceId)
                .put("device_public_key_hex", record.devicePublicKeyHex)
                .put("desktop_endpoint", record.desktopEndpoint)
                .put("desktop_public_key_hex", record.desktopPublicKeyHex)
                .put("desktop_fingerprint_hex", record.desktopFingerprintHex)
                .put("paired_timestamp_ms", record.pairedTimestampMs)
                .put("desktop_ack_signature_hex", record.desktopAckSignatureHex)
                .put("desktop_ack_verified", record.desktopAckVerified)
                .put("biometric_hardware_attested", record.biometricHardwareAttested)
                .toString()
                .toByteArray(StandardCharsets.UTF_8)
            try {
                val enc = encryptSwmvV1Bytes(
                    key32 = provisioned.key32,
                    aadUtf8 = "selfware-mobile:v1:_mesh_session:paired_ack",
                    plaintextBytes = plain
                )
                writeVaultSwmvAtomically(File(vaultDir, "mesh_paired_session.enc"), enc)
            } finally {
                plain.fill(0)
            }
        } finally {
            provisioned.zeroize()
        }
    }

    internal fun readPersistedVaultPairedMeshSessionRecordOrNull(): PersistedVaultPairedMeshSessionRecord? {
        val sessionFile = File(vaultDir, "mesh_paired_session.enc")
        if (!sessionFile.isFile) return null
        val provisioned = runCatching { keystoreBackend.loadOrCreateVaultKey32() }.getOrNull() ?: return null
        var plain: ByteArray? = null
        try {
            plain = decryptSwmvV1BytesOrNull(
                key32 = provisioned.key32,
                aadUtf8 = "selfware-mobile:v1:_mesh_session:paired_ack",
                targetFile = sessionFile
            ) ?: return null
            val obj = JSONObject(String(plain, StandardCharsets.UTF_8))
            return PersistedVaultPairedMeshSessionRecord(
                deviceId = obj.optString("device_id", "").trim(),
                devicePublicKeyHex = obj.optString("device_public_key_hex", "").trim().lowercase(Locale.US),
                desktopEndpoint = obj.optString("desktop_endpoint", "").trim().trimEnd('/'),
                desktopPublicKeyHex = obj.optString("desktop_public_key_hex", "").trim().lowercase(Locale.US),
                desktopFingerprintHex = obj.optString("desktop_fingerprint_hex", "").trim().lowercase(Locale.US),
                pairedTimestampMs = obj.optLong("paired_timestamp_ms", 0L),
                desktopAckSignatureHex = obj.optString("desktop_ack_signature_hex", "").trim().lowercase(Locale.US),
                desktopAckVerified = obj.optBoolean("desktop_ack_verified", false),
                biometricHardwareAttested = obj.optBoolean("biometric_hardware_attested", false)
            )
        } catch (_: Exception) {
            return null
        } finally {
            plain?.fill(0)
            provisioned.zeroize()
        }
    }

    internal fun readVerifiedPersistedPairedMeshSessionOrNull(
        deviceName: String = "Selfware Android",
        tlsCertFingerprintSha256Hex: String? = null
    ): PairedMeshSession? {
        if (privacyMode != PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) return null
        val sess = readPersistedVaultPairedMeshSessionRecordOrNull() ?: return null
        if (!sess.desktopAckVerified || !sess.biometricHardwareAttested) return null
        val desktopPkBytes = MeshWireValidator.decodeHexOrNull(sess.desktopPublicKeyHex, 32) ?: return null
        val desktopSigBytes = MeshWireValidator.decodeHexOrNull(sess.desktopAckSignatureHex, 64) ?: return null
        val ackTx = MeshWireValidator.buildPairedAckTranscript(
            deviceId = sess.deviceId,
            devicePublicKeyHex = sess.devicePublicKeyHex,
            timestampMs = sess.pairedTimestampMs
        )
        if (!MeshWireValidator.verifyEd25519Signature(
                publicKey32 = desktopPkBytes,
                messageUtf8 = ackTx.toByteArray(StandardCharsets.UTF_8),
                signature64 = desktopSigBytes
            )
        ) {
            return null
        }
        val persistedBio = readPersistedVaultBiometricEnrollmentOrNull() ?: return null
        if (persistedBio.deviceId != sess.deviceId) return null
        val activeAlias = when (val aliasOut = enrollmentCoordinator.readActiveAliasOutcome()) {
            is AndroidActiveAliasReadOutcome.Present -> aliasOut.record.activeAlias
            is AndroidActiveAliasReadOutcome.Absent -> StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
            is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt -> {
                enrollmentCoordinator.reconcileStartupActiveAliasPointerIfUnsafe()
                return null
            }
        }
        val provider = keystoreBackend.hardwareBiometricKeystoreProvider
        val inspected = provider?.let {
            StrongBoxKeystoreManager.inspectMatchingHardwareAttestedKeyOrNull(
                provider = it,
                primaryAlias = activeAlias,
                expectedPubkeyHex = persistedBio.biometricPubkeyHex
            )
        }
        val keyProv = inspected?.material?.provenance
            ?: if (persistedBio.keyProvenance == HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE) {
                StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
            } else {
                StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE
            }
        val spkiHex = inspected?.material?.publicKeySpkiDerHex
            ?: runCatching {
                val ecPub = HardwareBiometricIntentProofBuilder.decodeUncompressedP256PublicKey(
                    MeshWireValidator.decodeHexOrNull(persistedBio.biometricPubkeyHex, 65)!!
                )
                MeshWireValidator.encodeHex(ecPub.encoded)
            }.getOrNull() ?: return null
        val chainB64 = inspected?.material?.attestationChainDerBase64.orEmpty()
        return PairedMeshSession(
            endpoint = sess.desktopEndpoint,
            deviceId = sess.deviceId,
            deviceName = deviceName,
            devicePublicKeyHex = sess.devicePublicKeyHex,
            desktopPublicKeyHex = sess.desktopPublicKeyHex,
            desktopFingerprintHex = sess.desktopFingerprintHex,
            desktopSignatureHex = sess.desktopAckSignatureHex,
            biometricKeyProvenance = keyProv,
            biometricModality = inspected?.material?.biometricModality ?: "android_biometric_strong_class3",
            p256PublicKeyX963Hex = persistedBio.biometricPubkeyHex,
            p256PublicKeyDerHex = spkiHex,
            attestationChainDerBase64 = chainB64,
            pairedAtMs = sess.pairedTimestampMs,
            qrPinnedDesktopPubkeyHex = sess.desktopPublicKeyHex,
            tlsCertFingerprintSha256Hex = tlsCertFingerprintSha256Hex
        )
    }

    private fun promotePersistedPairedMeshSessionOnVerifiedAckLocked(
        parsed: JSONObject,
        validatedOutcome: NetworkSocketOutcome?
    ) {
        val pending = readPersistedVaultPairedMeshSessionRecordOrNull() ?: return
        val devId = parsed.optString("device_id", validatedOutcome?.deviceId.orEmpty()).trim()
        val devPkHex = parsed.optString("device_public_key_hex", validatedOutcome?.devicePublicKeyHex.orEmpty())
            .trim().lowercase(Locale.US)
        val tsMs = parsed.optLong("timestamp_ms", validatedOutcome?.timestampMs ?: 0L)
        val deskPkHex = parsed.optString("desktop_public_key_hex", validatedOutcome?.desktopPublicKeyHex.orEmpty())
            .trim().lowercase(Locale.US)
        val deskFpHex = parsed.optString("desktop_fingerprint_hex", validatedOutcome?.desktopFingerprintHex.orEmpty())
            .trim().lowercase(Locale.US)
        val deskSigHex = parsed.optString("desktop_signature_hex", validatedOutcome?.desktopSignatureHex.orEmpty())
            .trim().lowercase(Locale.US)
        if (devId != pending.deviceId ||
            !deskPkHex.equals(pending.desktopPublicKeyHex, ignoreCase = true) ||
            tsMs != pending.pairedTimestampMs
        ) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "mesh_pair_ack_session_mismatch",
                message = "Paired ack outcome does not match pending QR-pinned session"
            )
        }
        val deskPkBytes = MeshWireValidator.decodeHexOrNull(deskPkHex, 32)
            ?: throw PrivacyLedgerOutcomeException("invalid_desktop_pubkey", "Malformed desktop_public_key_hex")
        val deskSigBytes = MeshWireValidator.decodeHexOrNull(deskSigHex, 64)
            ?: throw PrivacyLedgerOutcomeException("invalid_desktop_signature", "Malformed desktop_signature_hex")
        val ackTx = MeshWireValidator.buildPairedAckTranscript(
            deviceId = devId,
            devicePublicKeyHex = devPkHex,
            timestampMs = tsMs
        )
        if (!MeshWireValidator.verifyEd25519Signature(
                publicKey32 = deskPkBytes,
                messageUtf8 = ackTx.toByteArray(StandardCharsets.UTF_8),
                signature64 = deskSigBytes
            )
        ) {
            ledgerDegraded = true
            throw PrivacyLedgerOutcomeException(
                errorCode = "invalid_desktop_pair_ack_signature",
                message = "Desktop Ed25519 signature over paired-ack transcript failed verification"
            )
        }
        savePersistedPairedMeshSessionSwmv(
            pending.copy(
                desktopFingerprintHex = deskFpHex.ifBlank { pending.desktopFingerprintHex },
                desktopAckSignatureHex = deskSigHex,
                desktopAckVerified = true
            )
        )
    }

    private fun pairLanNodeJvmFallback(
        preflight: QrPinnedPendingMeshSession,
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: Long,
        biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
    ): MeshPairHandshakeBundle {
        if (privacyMode != PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) {
            throw IllegalStateException("air_gap_hard_locked: Private LAN pairing requires PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING")
        }
        val cleanDev = deviceId.trim()
        val tsMs = if (timestampMs > 0L) timestampMs else System.currentTimeMillis()
        val secretBytes = extractPairingUriSecretBytes(pairingUri)
        val edKp = loadOrCreateJvmMeshEd25519KeyPair()
        val devicePk32 = extractRawEd25519PublicKey32(edKp.public)
        val devicePkHex = MeshWireValidator.encodeHex(devicePk32)
        val deviceFpHex = MeshWireValidator.sha256Hex(devicePk32).take(32)
        val totp = computeTotp6DigitSha256(secretBytes, tsMs)
        val pairTx = "selfware-mesh-pair:v1:$cleanDev:$devicePkHex:$totp:$tsMs"
        val hmacHex = computeHmacSha256Hex(secretBytes, pairTx)
        val devSigHex = signEd25519Hex(edKp.private, pairTx)

        var cleanBioPub: String? = null
        var mappedHonestProv: HonestKeystoreKeyProvenance? = null
        var rootIdForRecord: String? = null
        if (biometricKeyMaterial != null) {
            val allowedRoots = allowedTrustedAttestationRootSpkiSha256Hex()
            val verified = StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = biometricKeyMaterial.x509ChainDerHex,
                expectedEnrolledP256UncompressedHex = biometricKeyMaterial.publicKeySec1UncompressedHex,
                deviceId = cleanDev,
                challengeNonceHex = biometricKeyMaterial.challengeNonceHex.trim().lowercase(Locale.US),
                biometricEnrollmentSignatureHex = biometricKeyMaterial.biometricEnrollmentSignatureHex,
                requireEnrollmentSignature = true,
                trustedRootSpkiSha256Hex = allowedRoots
            )
            mappedHonestProv = HonestKeystoreKeyProvenance.fromKeyProvenance(verified.provenance)
            mappedHonestProv.requireTrustedHardwareOrThrow("pairLanNode")
            cleanBioPub = verified.leafPublicKeyUncompressedHex.trim().lowercase(Locale.US)
            val rootSpkiSha = MeshWireValidator.sha256Hex(
                StrongBoxKeystoreManager.decodeLowerHexStrict(
                    verified.rootSubjectPublicKeySpkiDerHex.trim().lowercase(Locale.US)
                )
            ).lowercase(Locale.US)
            rootIdForRecord = verified.rootPublicKeyUncompressedHex?.takeIf { it.isNotBlank() }?.lowercase(Locale.US)
                ?: rootSpkiSha
            val provisioned = keystoreBackend.loadOrCreateVaultKey32()
            try {
                enrollTrustedRootSpkiPinInSwmvVault(vaultDir, provisioned.key32, rootSpkiSha, allowedRoots)
                persistEnrolledHardwareBiometricInSwmvVaultIfChanged(
                    key32 = provisioned.key32,
                    deviceId = cleanDev,
                    platform = platform,
                    provenance = mappedHonestProv,
                    biometricPubkeyHex = cleanBioPub,
                    rootIdentifierHex = rootIdForRecord,
                    enrolledAtMs = tsMs
                )
            } finally {
                provisioned.zeroize()
            }
            val prevActive = runCatching { enrollmentCoordinator.resolveActiveBiometricAliasOrThrow() }
                .getOrDefault(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
            val committedAlias = biometricKeyMaterial.alias.trim().ifEmpty { prevActive }
            if (committedAlias.isNotBlank()) {
                enrollmentCoordinator.writeActiveAliasAtomically(
                    AndroidBiometricActiveAliasRecord(
                        schemaVersion = 1,
                        activeAlias = committedAlias,
                        publicKeyUncompressedHex = cleanBioPub,
                        opGeneration = enrollmentOpGeneration,
                        updatedAtMs = System.currentTimeMillis()
                    )
                )
                if (prevActive.isNotBlank() && prevActive != committedAlias) {
                    runCatching {
                        keystoreBackend.hardwareBiometricKeystoreProvider?.deleteKeyEntryQuietly(prevActive)
                    }
                }
            }
            adoptPersistedGoogleAttestedBiometricEnrollment(
                pubkeyHex = cleanBioPub,
                provenance = mappedHonestProv,
                deviceId = cleanDev,
                alias = committedAlias
            )
        }

        val resolvedDesktopFpHex = preflight.desktopFingerprintPrefixHex?.takeIf { it.isNotBlank() }?.lowercase(Locale.US)
            ?: MeshWireValidator.decodeHexOrNull(preflight.desktopPubkeyHex, 32)?.let { MeshWireValidator.sha256Hex(it) }
            ?: ""
        savePersistedPairedMeshSessionSwmv(
            PersistedVaultPairedMeshSessionRecord(
                deviceId = cleanDev,
                devicePublicKeyHex = devicePkHex,
                desktopEndpoint = preflight.endpoint.trimEnd('/'),
                desktopPublicKeyHex = preflight.desktopPubkeyHex.lowercase(Locale.US),
                desktopFingerprintHex = resolvedDesktopFpHex,
                pairedTimestampMs = tsMs,
                desktopAckSignatureHex = "",
                desktopAckVerified = false,
                biometricHardwareAttested = cleanBioPub != null
            )
        )

        val reqBody = JSONObject()
            .put("device_id", cleanDev)
            .put("device_name", deviceName.trim().ifBlank { "Selfware Mobile" })
            .put("platform", platform.trim().ifBlank { "android" })
            .put("device_public_key_hex", devicePkHex)
            .put("totp_code", totp)
            .put("timestamp_ms", tsMs)
            .put("hmac_hex", hmacHex)
            .put("device_signature_hex", devSigHex)

        if (cleanBioPub != null && biometricKeyMaterial != null && mappedHonestProv != null) {
            val bindTx = "selfware-mesh-biometric-bind:v1:$cleanDev:$devicePkHex:$cleanBioPub:$tsMs"
            val bindSigHex = signEd25519Hex(edKp.private, bindTx)
            val hexChainArr = JSONArray().apply { biometricKeyMaterial.x509ChainDerHex.forEach { put(it) } }
            val b64ChainArr = JSONArray().apply { biometricKeyMaterial.attestationChainDerBase64.forEach { put(it) } }
            reqBody.put("biometric_pubkey_hex", cleanBioPub)
            reqBody.put("biometric_key_algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
            reqBody.put("biometric_key_bind_sig_hex", bindSigHex)
            reqBody.put(
                "biometric_hardware_attestation",
                JSONObject()
                    .put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
                    .put("biometric_pubkey_hex", cleanBioPub)
                    .put("attestation_root_pubkey_hex", rootIdForRecord ?: "")
                    .put("x509_chain_der_hex", hexChainArr)
                    .put("attestation_chain_der_base64", b64ChainArr)
                    .put("challenge_nonce_hex", biometricKeyMaterial.challengeNonceHex.trim().lowercase(Locale.US))
                    .put(
                        "biometric_enrollment_signature_hex",
                        biometricKeyMaterial.biometricEnrollmentSignatureHex!!.trim().lowercase(Locale.US)
                    )
                    .put("key_provenance", mappedHonestProv.rustHsmPosture)
                    .put("hardware_backed", true)
                    .put("attestation_format", StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1)
            )
        }

        val pairUrl = "${preflight.endpoint.trimEnd('/')}/api/mesh/pair"
        return MeshPairHandshakeBundle(
            endpoint = preflight.endpoint.trimEnd('/'),
            pairUrl = pairUrl,
            desktopPublicKeyHex = preflight.desktopPubkeyHex.lowercase(Locale.US),
            desktopFingerprintHex = resolvedDesktopFpHex,
            deviceId = cleanDev,
            devicePublicKeyHex = devicePkHex,
            deviceFingerprintHex = deviceFpHex,
            totpCode = totp,
            timestampMs = tsMs,
            requestBodyJson = reqBody.toString(),
            cloudBytesSent = 0L
        )
    }

    private fun signMeshPollHeadersJvmFallback(
        endpoint: String,
        deviceId: String,
        timestampMs: Long
    ): MeshSignedPollHeaders {
        val cleanDev = deviceId.trim()
        val cleanEp = endpoint.trim().trimEnd('/')
        val edKp = loadOrCreateJvmMeshEd25519KeyPair()
        val tx = "selfware-mesh-poll:v1:$cleanDev:$cleanEp:$timestampMs"
        val sigHex = signEd25519Hex(edKp.private, tx)
        return MeshSignedPollHeaders(
            deviceId = cleanDev,
            timestampMs = timestampMs,
            signatureHex = sigHex
        )
    }

    private fun decideRemoteApprovalJvmFallback(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        timestampMs: Long,
        biometricChallengeNonce: String?,
        keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
        p256PublicKeyX963Hex: String?,
        p256PublicKeyDerHex: String?,
        p256SignatureDerHex: String?,
        attestationChainDerBase64: List<String>
    ): MeshApprovalDecisionBundle {
        if (privacyMode != PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) {
            throw IllegalStateException("air_gap_hard_locked: Remote approval decision blocked by Air-Gap Hard Lock")
        }
        val cleanDev = deviceId.trim()
        val cleanDecision = decision.trim().lowercase(Locale.US)
        require(cleanDecision == "once" || cleanDecision == "deny") {
            "Remote approvals only support 'once' or 'deny'"
        }
        val cleanNonce = biometricChallengeNonce?.trim()?.lowercase(Locale.US)
            ?.takeIf { MeshWireValidator.isValidMeshSlug(it, 8, 128) && !it.contains(':') }
            ?: throw IllegalStateException("biometric_hardware_attestation_required: missing or invalid server-issued biometric_challenge_nonce")
        val enrolledHw = readPersistedVaultBiometricEnrollmentOrNull()
            ?: throw IllegalStateException("biometric_hardware_attestation_required: no hardware-attested P-256 biometric key is enrolled in mesh_biometric.enc")
        if (enrolledHw.deviceId != cleanDev) {
            throw IllegalStateException(
                "biometric_hardware_attestation_required: decision device_id '$cleanDev' mismatches vaulted hardware biometric enrollment '${enrolledHw.deviceId}'"
            )
        }
        val pairedSess = readPersistedVaultPairedMeshSessionRecordOrNull()
            ?: throw IllegalStateException("desktop_paired_ack_unverified: no QR-pinned paired mesh session exists")
        if (!pairedSess.desktopAckVerified) {
            throw IllegalStateException("desktop_paired_ack_unverified: POST /api/mesh/pair desktop_signature_hex has not been verified")
        }
        if (pairedSess.deviceId != cleanDev) {
            throw IllegalStateException("mesh_device_mismatch: decision device_id '$cleanDev' mismatches paired session '${pairedSess.deviceId}'")
        }
        val suppliedPubHex = p256PublicKeyX963Hex?.trim()?.lowercase(Locale.US)
            ?: throw IllegalStateException("biometric_hardware_attestation_required: missing biometric_p256_pubkey_hex")
        if (!MeshWireValidator.constantTimeHexEquals(suppliedPubHex, enrolledHw.biometricPubkeyHex)) {
            throw IllegalStateException(
                "biometric_hardware_attestation_required: supplied biometric_pubkey_hex does not match enrolled hardware-attested P-256 key"
            )
        }
        val sigHex = p256SignatureDerHex?.trim()?.lowercase(Locale.US)
            ?: throw IllegalStateException("biometric_hardware_attestation_required: missing P-256 biometric signature")
        val sigBytes = MeshWireValidator.decodeHexOrNull(sigHex)
            ?: throw IllegalStateException("biometric_hardware_attestation_required: malformed DER signature hex")
        val tsMs = if (timestampMs > 0L) timestampMs else System.currentTimeMillis()
        val assertionTx = MeshWireValidator.buildBiometricAssertionTranscript(
            deviceId = cleanDev,
            approvalId = approvalId.trim(),
            biometricChallengeNonce = cleanNonce,
            payloadSha256 = payloadSha256.trim().lowercase(Locale.US),
            decision = cleanDecision,
            timestampMs = tsMs,
            biometricModality = biometricModality.trim().lowercase(Locale.US)
        )
        val ecPubKey = HardwareBiometricIntentProofBuilder.decodeUncompressedP256PublicKey(
            MeshWireValidator.decodeHexOrNull(enrolledHw.biometricPubkeyHex, 65)!!
        )
        val verified = runCatching {
            val verifier = Signature.getInstance("SHA256withECDSA")
            verifier.initVerify(ecPubKey)
            verifier.update(assertionTx.toByteArray(StandardCharsets.UTF_8))
            verifier.verify(sigBytes)
        }.getOrDefault(false)
        if (!verified) {
            throw IllegalStateException("biometric_hardware_attestation_required: hardware P-256 ECDSA assertion signature verification failed")
        }

        val edKp = loadOrCreateJvmMeshEd25519KeyPair()
        val devPkHex = MeshWireValidator.encodeHex(extractRawEd25519PublicKey32(edKp.public))
        val decideTx =
            "selfware-mesh-decide:v1:$cleanDev:${approvalId.trim()}:${payloadSha256.trim().lowercase(Locale.US)}:$cleanDecision:$tsMs:${biometricModality.trim().lowercase(Locale.US)}"
        val edSigHex = signEd25519Hex(edKp.private, decideTx)
        val chainArr = JSONArray().apply { attestationChainDerBase64.forEach { put(it) } }
        val reqBody = JSONObject()
            .put("device_id", cleanDev)
            .put("approval_id", approvalId.trim())
            .put("payload_sha256", payloadSha256.trim().lowercase(Locale.US))
            .put("decision", cleanDecision)
            .put("biometric_modality", biometricModality.trim().lowercase(Locale.US))
            .put("biometric_challenge_nonce", cleanNonce)
            .put("timestamp_ms", tsMs)
            .put("device_signature_hex", edSigHex)
            .put("biometric_key_algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
            .put("biometric_pubkey_hex", enrolledHw.biometricPubkeyHex)
            .put("biometric_p256_pubkey_hex", enrolledHw.biometricPubkeyHex)
            .put("biometric_p256_spki_hex", p256PublicKeyDerHex.orEmpty())
            .put("biometric_assertion_sig_hex", sigHex)
            .put("biometric_p256_sig_der_hex", sigHex)
            .put("key_provenance", (keyProvenance?.wireValue ?: enrolledHw.keyProvenance.rustHsmPosture))
            .put("hardware_backed", true)
            .put("attestation_chain_der_base64", chainArr)

        return MeshApprovalDecisionBundle(
            approvalId = approvalId.trim(),
            decision = cleanDecision,
            biometricModality = biometricModality.trim().lowercase(Locale.US),
            deviceId = cleanDev,
            devicePublicKeyHex = devPkHex,
            timestampMs = tsMs,
            requestBodyJson = reqBody.toString(),
            cloudBytesSent = 0L,
            biometricChallengeNonce = cleanNonce,
            biometricPubkeyHex = enrolledHw.biometricPubkeyHex,
            biometricAssertionSigHex = sigHex
        )
    }

    private fun buildJvmFallbackRenderedState(rec: JvmFallbackAppRecord): RenderedAppState {
        val collectionKey = "entries"
        return RenderedAppState(
            appId = rec.bundle.appId,
            version = rec.bundle.version,
            metrics = mapOf("entry_count" to rec.records.size.toString()),
            collections = mapOf(collectionKey to rec.records.map { it.toMap() }),
            stateValues = rec.stateValues.toMap(),
            recordCounts = mapOf(collectionKey to rec.records.size)
        )
    }

    private fun buildJvmFallbackMicroAppBundle(rec: JvmFallbackAppRecord): MicroAppBundle {
        val rendered = buildJvmFallbackRenderedState(rec)
        return rec.bundle.copy(
            state = rec.stateValues.toMap(),
            renderedState = rendered
        )
    }

    private fun installDefaultAppScaffoldJvmFallback(scaffoldId: String, seedDemoData: Boolean): JSONObject =
        jvmFallbackLock.withLock {
            val cleanId = scaffoldId.trim()
            require(cleanId.isNotEmpty()) { "scaffoldId must not be blank" }
            val records = mutableListOf<Map<String, Any?>>()
            if (seedDemoData) {
                records.add(mapOf("title" to "seed-entry-1"))
            }
            val stateMap = linkedMapOf("status" to "ready")
            val baseBundle = MicroAppBundle(
                appId = cleanId,
                name = cleanId,
                version = 1,
                summary = "Deterministic JVM twin scaffold for $cleanId",
                accentHex = "#6366F1",
                ui = UiNode(id = "root-$cleanId", kind = UiNodeKind.VStack),
                state = stateMap
            )
            val rec = JvmFallbackAppRecord(
                bundle = baseBundle,
                records = records,
                stateValues = stateMap,
                dataRevision = 1L
            )
            jvmFallbackApps[cleanId] = rec
            jvmFallbackOpGeneration += 1L
            val nextGen = jvmFallbackOpGeneration
            observeOpGeneration(nextGen)
            val hydrated = buildJvmFallbackMicroAppBundle(rec)
            cacheMicroAppSnapshot(hydrated)
            JSONObject()
                .put("ok", true)
                .put("app_id", cleanId)
                .put("version", 1)
                .put("op_generation", nextGen)
                .put("cloud_egress_bytes", 0)
        }

    private fun dispatchFencedWidgetActionJvmFallback(
        fence: WidgetOperationFence,
        actionId: String,
        inputs: Map<String, Any?>
    ): ActionDispatchResult = jvmFallbackLock.withLock {
        val rec = jvmFallbackApps[fence.appId.trim()]
            ?: throw IllegalStateException("Micro-app '${fence.appId}' not found")
        if (fence.opGeneration != jvmFallbackOpGeneration) {
            throw IllegalStateException(
                "action_completion_mismatch: expected op_generation=$jvmFallbackOpGeneration, got ${fence.opGeneration}"
            )
        }
        if (fence.expectedVersion != rec.bundle.version) {
            throw IllegalStateException(
                "action_completion_mismatch: expected version=${rec.bundle.version}, got ${fence.expectedVersion}"
            )
        }
        val entry = LinkedHashMap<String, Any?>()
        entry["action_id"] = actionId
        inputs.forEach { (k, v) -> entry[k] = v?.toString() }
        rec.records.add(entry)
        inputs.forEach { (k, v) ->
            if (v != null) rec.stateValues[k] = v.toString()
        }
        rec.dataRevision += 1L
        jvmFallbackOpGeneration += 1L
        val nextGen = jvmFallbackOpGeneration
        observeOpGeneration(nextGen)
        val rendered = buildJvmFallbackRenderedState(rec)
        val updatedBundle = buildJvmFallbackMicroAppBundle(rec)
        cacheMicroAppSnapshot(updatedBundle)
        ActionDispatchResult(
            ok = true,
            appId = rec.bundle.appId,
            actionId = actionId,
            renderedState = rendered,
            expectedVersion = rec.bundle.version,
            opGeneration = nextGen
        )
    }

    private fun buildJvmWorkspaceSummary(ws: JvmFallbackWorkspaceRecord): WorkspaceInfo = WorkspaceInfo(
        workspaceId = ws.workspaceId,
        description = ws.description,
        isActive = jvmFallbackActiveWorkspaceId == ws.workspaceId,
        activeBranch = ws.activeBranch,
        headCommit = ws.branches[ws.activeBranch],
        branches = ws.branches.keys.toList(),
        fileCount = ws.workingFiles.size,
        dirty = false,
        linkedAppIds = ws.linkedAppIds.toList()
    )

    private fun createWorkspaceJvmFallback(workspaceId: String, description: String?): WorkspaceMutationResult =
        jvmFallbackLock.withLock {
            val cleanId = workspaceId.trim()
            val ws = JvmFallbackWorkspaceRecord(workspaceId = cleanId, description = description.orEmpty())
            jvmFallbackWorkspaces[cleanId] = ws
            jvmFallbackActiveWorkspaceId = cleanId
            WorkspaceMutationResult(
                ok = true,
                activeWorkspaceId = cleanId,
                workspace = buildJvmWorkspaceSummary(ws),
                cloudEgressBytes = 0L
            )
        }

    private fun listWorkspacesJvmFallback(): WorkspaceListReport = jvmFallbackLock.withLock {
        WorkspaceListReport(
            ok = true,
            activeWorkspaceId = jvmFallbackActiveWorkspaceId,
            workspaces = jvmFallbackWorkspaces.values.map { buildJvmWorkspaceSummary(it) },
            cloudEgressBytes = 0L
        )
    }

    private fun switchWorkspaceJvmFallback(workspaceId: String): WorkspaceMutationResult = jvmFallbackLock.withLock {
        val cleanId = workspaceId.trim()
        val ws = jvmFallbackWorkspaces[cleanId]
            ?: return@withLock WorkspaceMutationResult(ok = false, error = "Workspace '$cleanId' not found")
        jvmFallbackActiveWorkspaceId = cleanId
        WorkspaceMutationResult(
            ok = true,
            activeWorkspaceId = cleanId,
            workspace = buildJvmWorkspaceSummary(ws),
            cloudEgressBytes = 0L
        )
    }

    private fun writeWorkspaceFileJvmFallback(
        workspaceId: String,
        relPath: String,
        contentUtf8: String
    ): WorkspaceFileWriteResult = jvmFallbackLock.withLock {
        val ws = jvmFallbackWorkspaces[workspaceId.trim()]
            ?: return@withLock WorkspaceFileWriteResult(ok = false, workspaceId = workspaceId, error = "Workspace not found")
        val cleanPath = relPath.trim().trimStart('/')
        ws.workingFiles[cleanPath] = contentUtf8
        val bytes = contentUtf8.toByteArray(StandardCharsets.UTF_8)
        WorkspaceFileWriteResult(
            ok = true,
            workspaceId = ws.workspaceId,
            file = WorkspaceFileEntry(
                relPath = cleanPath,
                path = cleanPath,
                sha256 = MeshWireValidator.sha256Hex(bytes),
                sizeBytes = bytes.size.toLong(),
                updatedAtUnix = System.currentTimeMillis() / 1000L
            ),
            cloudEgressBytes = 0L
        )
    }

    private fun readWorkspaceFileJvmFallback(workspaceId: String, relPath: String): WorkspaceFileContent =
        jvmFallbackLock.withLock {
            val ws = jvmFallbackWorkspaces[workspaceId.trim()]
                ?: return@withLock WorkspaceFileContent(ok = false, workspaceId = workspaceId, error = "Workspace not found")
            val cleanPath = relPath.trim().trimStart('/')
            val content = ws.workingFiles[cleanPath]
                ?: return@withLock WorkspaceFileContent(ok = false, workspaceId = ws.workspaceId, relPath = cleanPath, error = "File not found")
            val bytes = content.toByteArray(StandardCharsets.UTF_8)
            WorkspaceFileContent(
                ok = true,
                workspaceId = ws.workspaceId,
                relPath = cleanPath,
                path = cleanPath,
                contentUtf8 = content,
                sha256 = MeshWireValidator.sha256Hex(bytes),
                sizeBytes = bytes.size.toLong(),
                cloudEgressBytes = 0L
            )
        }

    private fun commitWorkspaceJvmFallback(workspaceId: String, message: String): WorkspaceCommitResult =
        jvmFallbackLock.withLock {
            val ws = jvmFallbackWorkspaces[workspaceId.trim()]
                ?: return@withLock WorkspaceCommitResult(ok = false, workspaceId = workspaceId, error = "Workspace not found")
            val parent = ws.branches[ws.activeBranch]
            val seq = ws.nextSeq++
            val appSnaps = LinkedHashMap<String, Pair<MicroAppBundle, Pair<List<Map<String, Any?>>, Map<String, String>>>>()
            for (appId in ws.linkedAppIds) {
                val appRec = jvmFallbackApps[appId] ?: continue
                appSnaps[appId] = appRec.bundle.copy() to (
                    appRec.records.map { it.toMap() } to LinkedHashMap(appRec.stateValues)
                    )
            }
            val commitId = MeshWireValidator.sha256Hex(
                "${ws.workspaceId}:${ws.activeBranch}:$seq:$message:${ws.workingFiles.entries.joinToString("|")}".toByteArray(StandardCharsets.UTF_8)
            )
            val snap = JvmFallbackWorkspaceCommitSnapshot(
                commitId = commitId,
                parentCommitId = parent,
                branch = ws.activeBranch,
                sequence = seq,
                message = message,
                files = LinkedHashMap(ws.workingFiles),
                appSnapshots = appSnaps,
                createdAtUnix = System.currentTimeMillis() / 1000L
            )
            ws.commitsById[commitId] = snap
            ws.branches[ws.activeBranch] = commitId
            WorkspaceCommitResult(
                ok = true,
                workspaceId = ws.workspaceId,
                commitHash = commitId,
                parent = parent,
                branch = ws.activeBranch,
                fileCount = snap.files.size,
                microAppCheckpointCount = appSnaps.size,
                message = message,
                cloudEgressBytes = 0L
            )
        }

    private fun rollbackWorkspaceJvmFallbackRawJson(workspaceId: String, targetRef: String): String =
        jvmFallbackLock.withLock {
            val ws = jvmFallbackWorkspaces[workspaceId.trim()]
                ?: return@withLock JSONObject().put("ok", false).put("error", "Workspace '$workspaceId' not found").toString()
            val cleanRef = targetRef.trim()
            val targetCommitId = when {
                cleanRef == "HEAD" -> ws.branches[ws.activeBranch]
                ws.branches.containsKey(cleanRef) -> ws.branches[cleanRef]
                ws.commitsById.containsKey(cleanRef) -> cleanRef
                cleanRef.length >= 7 -> ws.commitsById.keys.singleOrNull { it.startsWith(cleanRef) }
                else -> null
            } ?: return@withLock JSONObject().put("ok", false).put("error", "Commit '$cleanRef' not found").toString()
            val snap = ws.commitsById[targetCommitId]
                ?: return@withLock JSONObject().put("ok", false).put("error", "Commit '$targetCommitId' missing").toString()
            ws.workingFiles.clear()
            ws.workingFiles.putAll(snap.files)
            ws.branches[ws.activeBranch] = snap.commitId
            var restoredApps = 0
            for ((appId, saved) in snap.appSnapshots) {
                val (savedBundle, savedData) = saved
                jvmFallbackApps[appId] = JvmFallbackAppRecord(
                    bundle = savedBundle.copy(),
                    records = savedData.first.map { it.toMap() }.toMutableList(),
                    stateValues = LinkedHashMap(savedData.second),
                    dataRevision = (jvmFallbackApps[appId]?.dataRevision ?: 1L) + 1L
                )
                restoredApps += 1
            }
            jvmFallbackOpGeneration += 1L
            val nextGen = jvmFallbackOpGeneration
            JSONObject()
                .put("ok", true)
                .put("op_generation", nextGen)
                .put("workspace_id", ws.workspaceId)
                .put("branch", ws.activeBranch)
                .put("head_commit", snap.commitId)
                .put("file_count", snap.files.size)
                .put("restored_app_count", restoredApps)
                .put("cloud_egress_bytes", 0L)
                .toString()
        }

    private inline fun <T> withExclusiveHandleLock(block: () -> T): T = lock.withLock {
        check(!isDestroying) { "SelfwareSubstrateClient handle is already closed." }
        while (activeCalls > 0) {
            handleReleasedCondition.await()
        }
        block()
    }

    private inline fun <T> ensureVaultProvisionedForWriteLocked(
        shouldProvision: Boolean = true,
        isSuccess: (T) -> Boolean = { true },
        block: (Long) -> T
    ): T {
        val needsLazyProvision = shouldProvision && vaultWipedPendingReinit
        if (!needsLazyProvision) {
            return withHandle(block)
        }
        withExclusiveHandleLock {
            if (vaultWipedPendingReinit) {
                reinitializeAfterWipeLocked()
            }
        }
        return try {
            val result = withHandle(block)
            if (!isSuccess(result)) {
                withExclusiveHandleLock { rollbackWipedReinitLocked() }
            }
            result
        } catch (err: Throwable) {
            withExclusiveHandleLock { rollbackWipedReinitLocked() }
            throw err
        }
    }

    private fun tryAcquireHandleOrZero(): Long = lock.withLock {
        if (isDestroying || handle == 0L) return 0L
        activeCalls += 1
        handle
    }

    private fun acquireHandleOrThrow(): Long = lock.withLock {
        check(!isDestroying && handle != 0L) { "SelfwareSubstrateClient handle is already closed." }
        activeCalls += 1
        handle
    }

    private fun releaseHandle() {
        lock.withLock {
            activeCalls = (activeCalls - 1).coerceAtLeast(0)
            if (activeCalls == 0) {
                handleReleasedCondition.signalAll()
            }
        }
    }

    private inline fun <T> withHandle(block: (Long) -> T): T {
        val h = acquireHandleOrThrow()
        return try {
            block(h)
        } finally {
            releaseHandle()
        }
    }

    companion object {
        private val LIFECYCLE_EXECUTOR = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "sw-mobile-lifecycle-io").apply { isDaemon = true }
        }

        /**
         * Compile-time-enforced guard ensuring the JVM fallback state machine can NEVER be
         * activated in release builds (`!BuildConfig.DEBUG`), with zero public override hook (`M3`).
         */
        internal fun enforceJvmFallbackDebugOnlyGuard(
            wantsJvmFallback: Boolean,
            isNativeLoaded: Boolean
        ) {
            if ((wantsJvmFallback || !isNativeLoaded) && !design.selfware.substrate.BuildConfig.DEBUG) {
                throw IllegalStateException(
                    "JVM fallback core is prohibited in release builds; native libselfware_mobile_jni.so is required"
                )
            }
        }

        /**
         * Compile-time-bound runtime guard blocking synthetic test P-256 attestation root seeding
         * (`trusted_attestation_roots.enc`) in release builds (`P0 #2` + Wave-27B B8), with zero
         * caller-settable `isDebugBuild` parameter. Production enrollments MUST verify against Google's
         * official pinned Hardware Attestation Root CAs.
         */
        internal fun enforceDebugOnlyTestEnrollmentGuard(
            operation: String = "enrollHardwareBiometricIntentKey"
        ) {
            if (!design.selfware.substrate.BuildConfig.DEBUG) {
                throw SecurityException(
                    "Synthetic biometric root seeding ('$operation') is prohibited in release builds; Google Hardware Attestation Root CA X.509 chain required"
                )
            }
        }

        /**
         * Opens a [SelfwareSubstrateClient] bound to the real compiled Host-JNI library whenever
         * [SelfwareCoreJni.isLoaded] is true (e.g. via `-Dselfware.host.jni.dir`), or to the 1:1
         * fail-closed JVM verification state machine in debug/test builds when native libraries
         * are absent on the host. Never exposes a release-build override (`M3`).
         */
        fun openForHostJniOrJvmTest(
            modelsDir: File,
            vaultDir: File,
            keystoreBackend: SubstrateKeystoreBackend,
            privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            maxContext: Int = 4096,
            kvPrecision: KvPrecision = KvPrecision.ROTATED_Q4_0
        ): SelfwareSubstrateClient {
            val configuredHostDir = System.getProperty(SelfwareCoreJni.HOST_JNI_DIR_PROPERTY)?.trim()?.takeIf { it.isNotEmpty() }
                ?: System.getenv(SelfwareCoreJni.HOST_JNI_DIR_ENV)?.trim()?.takeIf { it.isNotEmpty() }
            if (configuredHostDir != null && !SelfwareCoreJni.isLoaded) {
                SelfwareCoreJni.tryLoadFromDirectory(File(configuredHostDir))
            }
            return SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = keystoreBackend,
                privacyMode = privacyMode,
                maxContext = maxContext,
                kvPrecision = kvPrecision,
                allowDeterministicJvmFallbackForTest = !SelfwareCoreJni.isHostJniRequired(),
                forceJvmFallbackTwinForTest = false
            )
        }

        internal fun openJvmFallbackTwinForTest(
            modelsDir: File,
            vaultDir: File,
            keystoreBackend: SubstrateKeystoreBackend,
            privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            maxContext: Int = 4096,
            kvPrecision: KvPrecision = KvPrecision.ROTATED_Q4_0
        ): SelfwareSubstrateClient = SelfwareSubstrateClient(
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            keystoreBackend = keystoreBackend,
            privacyMode = privacyMode,
            maxContext = maxContext,
            kvPrecision = kvPrecision,
            allowDeterministicJvmFallbackForTest = true,
            forceJvmFallbackTwinForTest = true
        )

        internal fun openWithCustomInspectorForTest(
            modelsDir: File,
            vaultDir: File,
            keystoreBackend: SubstrateKeystoreBackend,
            osSocketInspector: OsSocketTrafficStatsInspector,
            privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            maxContext: Int = 4096,
            kvPrecision: KvPrecision = KvPrecision.ROTATED_Q4_0
        ): SelfwareSubstrateClient {
            val configuredHostDir = System.getProperty(SelfwareCoreJni.HOST_JNI_DIR_PROPERTY)?.trim()?.takeIf { it.isNotEmpty() }
                ?: System.getenv(SelfwareCoreJni.HOST_JNI_DIR_ENV)?.trim()?.takeIf { it.isNotEmpty() }
            if (configuredHostDir != null && !SelfwareCoreJni.isLoaded) {
                SelfwareCoreJni.tryLoadFromDirectory(File(configuredHostDir))
            }
            return SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = keystoreBackend,
                privacyMode = privacyMode,
                maxContext = maxContext,
                kvPrecision = kvPrecision,
                allowDeterministicJvmFallbackForTest = !SelfwareCoreJni.isHostJniRequired(),
                forceJvmFallbackTwinForTest = false,
                initialOsSocketInspector = osSocketInspector
            )
        }
    }
}

// MARK: - P1 #5: Off-Main-Thread Execution Guard & Orchestrator

/**
 * Guarantees heavy JNI / disk / network bridge operations execute strictly off the Android
 * UI thread (`Dispatchers.IO` by default) so the main looper never stalls or ANRs (`P1 #5`).
 */
object SelfwareOffMainThreadOrchestrator {

    fun isOnAndroidMainThread(): Boolean = runCatching {
        val mainLooper = Looper.getMainLooper() ?: return@runCatching false
        Looper.myLooper() === mainLooper
    }.getOrDefault(false)

    fun assertNotOnMainThread(operationName: String = "JNI bridge call") {
        if (isOnAndroidMainThread()) {
            throw IllegalStateException("$operationName must not execute on the Android main UI thread.")
        }
    }

    suspend fun <T> executeOffMainThread(
        dispatcher: CoroutineDispatcher = Dispatchers.IO,
        block: () -> T
    ): T = withContext(dispatcher) {
        assertNotOnMainThread()
        block()
    }
}

// MARK: - P0 #2: Authoritative AirGapTransferPolicyController & Active Transfer Quiescence

/**
 * Verifiable quiescence receipt returned by [AirGapTransferPolicyController.engageHardLockAndAwaitQuiescence].
 */
data class AirGapQuiescenceReceipt(
    val locked: Boolean,
    val cancelledCount: Int,
    val activeRemaining: Int,
    val quiesced: Boolean,
    val policyEpoch: Long = 0L,
    val nativeCoreCancelled: Boolean = false
)

/**
 * Tracked active HTTP / LAN / GGUF download transfer subject to immediate disconnection and
 * coroutine job cancellation when Air-Gap Hard Lock engages (`P0 #2`).
 */
class CancellableTransfer internal constructor(
    val id: String,
    val purpose: String,
    val url: String,
    val policyEpoch: Long,
    @Volatile internal var job: Job? = null,
    @Volatile internal var connection: HttpURLConnection? = null,
    private val disconnectFn: () -> Unit = {}
) {
    private val cancelledFlag = AtomicBoolean(false)
    private val cancelledByEpoch = AtomicLong(0L)
    private val completedNormallyFlag = AtomicBoolean(false)
    private val activeWorkers = AtomicInteger(0)

    val isCancelled: Boolean
        get() = cancelledFlag.get()

    internal val isCompletedNormally: Boolean
        get() = completedNormallyFlag.get()

    internal val isWorkerExecuting: Boolean
        get() = activeWorkers.get() > 0 || (job?.let { !it.isCompleted } == true)

    internal fun markCompletedNormally() {
        if (!cancelledFlag.get()) {
            completedNormallyFlag.set(true)
        }
    }

    internal fun enterWorker() {
        activeWorkers.incrementAndGet()
        if (cancelledFlag.get()) {
            cancelNow()
        }
    }

    internal fun exitWorker() {
        activeWorkers.updateAndGet { cur -> if (cur > 0) cur - 1 else 0 }
    }

    fun cancelNow(triggerEpoch: Long = 0L): Boolean {
        if (completedNormallyFlag.get()) return false
        val firstCancel = cancelledFlag.compareAndSet(false, true)
        if (firstCancel && triggerEpoch > 0L) {
            cancelledByEpoch.compareAndSet(0L, triggerEpoch)
        }
        runCatching { disconnectFn() }
        runCatching { connection?.disconnect() }
        runCatching { job?.cancel(CancellationException("Aborted by Air-Gap Hard Lock")) }
        return firstCancel
    }

    internal fun wasCancelledByEpoch(epoch: Long): Boolean =
        epoch > 0L && !completedNormallyFlag.get() && cancelledByEpoch.get() == epoch
}

/**
 * Scoped handle returned by [AirGapTransferPolicyController.beginTransfer].
 * Callers MUST close the handle in a `finally` / `.use { ... }` block and check
 * [ensurePermittedOrThrow] across streaming chunks.
 */
class TransferHandle internal constructor(
    val id: String,
    val purpose: String,
    val url: String,
    val policyEpoch: Long,
    private val transfer: CancellableTransfer,
    private val controller: AirGapTransferPolicyController
) : Closeable {

    val isCancelled: Boolean
        get() = transfer.isCancelled || !controller.isTransferEpochValid(policyEpoch)

    fun attachConnection(conn: HttpURLConnection) {
        transfer.connection = conn
        if (isCancelled) {
            transfer.cancelNow(triggerEpoch = controller.policyEpoch.get())
            runCatching { conn.disconnect() }
            throw SecurityException("Transfer '$purpose' aborted by Air-Gap Hard Lock.")
        }
    }

    fun attachJob(job: Job) {
        transfer.job = job
        if (isCancelled) {
            transfer.cancelNow(triggerEpoch = controller.policyEpoch.get())
            job.cancel(CancellationException("Aborted by Air-Gap Hard Lock"))
            throw SecurityException("Transfer '$purpose' aborted by Air-Gap Hard Lock.")
        }
    }

    fun ensurePermittedOrThrow() {
        if (isCancelled) {
            transfer.cancelNow(triggerEpoch = controller.policyEpoch.get())
            throw SecurityException("Transfer '$purpose' aborted by Air-Gap Hard Lock.")
        }
    }

    inline fun <T> executeTransfer(block: (TransferHandle) -> T): T {
        enterBlockingSection()
        return try {
            ensurePermittedOrThrow()
            block(this)
        } finally {
            exitBlockingSectionAndClose()
        }
    }

    @PublishedApi
    internal fun enterBlockingSection() {
        transfer.enterWorker()
    }

    @PublishedApi
    internal fun exitBlockingSectionAndClose() {
        transfer.exitWorker()
        close()
    }

    override fun close() {
        controller.completeTransfer(id)
    }
}

/**
 * Process-authoritative Air-Gap transfer gate and active-transfer quiescence controller (`P0 #2`).
 *
 * - Defaults fail-closed (`hardLocked = true`, `downloadWindowUnlocked = false`).
 * - Rejects `beginTransfer(...)` immediately whenever `hardLocked.get() || !downloadWindowUnlocked.get()`.
 * - `engageHardLockAndAwaitQuiescence(timeoutMs)` atomically flips `hardLocked = true` and
 *   `downloadWindowUnlocked = false`, bumps `policyEpoch`, disconnects/cancels every in-flight
 *   `HttpURLConnection` and coroutine `Job`, signals `SelfwareCoreJni.cancelActive(handle)`,
 *   and awaits `activeCount == 0` up to `timeoutMs`.
 */
class AirGapTransferPolicyController(
    initialHardLocked: Boolean = true,
    initialDownloadWindowUnlocked: Boolean = !initialHardLocked,
    private val nativeCancelHook: ((Long) -> Boolean)? = null
) {
    val hardLocked: AtomicBoolean = AtomicBoolean(initialHardLocked)
    val downloadWindowUnlocked: AtomicBoolean =
        AtomicBoolean(!initialHardLocked && initialDownloadWindowUnlocked)
    val policyEpoch: AtomicLong = AtomicLong(1L)

    private val activeTransfers = ConcurrentHashMap<String, CancellableTransfer>()
    private val registeredNativeHandles = ConcurrentHashMap.newKeySet<Long>()
    private val quiescenceMutex = ReentrantLock()
    private val quiescenceCondition = quiescenceMutex.newCondition()

    val isHardLocked: Boolean
        get() = hardLocked.get()

    val isDownloadWindowUnlocked: Boolean
        get() = !hardLocked.get() && downloadWindowUnlocked.get()

    val activeCount: Int
        get() = activeTransfers.size

    fun registerNativeHandle(handle: Long) {
        if (handle != 0L) {
            registeredNativeHandles.add(handle)
        }
    }

    fun unregisterNativeHandle(handle: Long) {
        if (handle != 0L) {
            registeredNativeHandles.remove(handle)
        }
    }

    internal fun isTransferEpochValid(expectedEpoch: Long): Boolean =
        !hardLocked.get() && downloadWindowUnlocked.get() && policyEpoch.get() == expectedEpoch

    /**
     * Explicitly unlocks or locks the outbound transfer window.
     * Engaging `hardLock = true` always delegates to [engageHardLockAndAwaitQuiescence].
     */
    fun setAirGapMode(
        hardLock: Boolean,
        allowDownloadsOrLan: Boolean = !hardLock,
        quiesceTimeoutMs: Long = 2_500L
    ): AirGapQuiescenceReceipt? {
        if (hardLock) {
            return engageHardLockAndAwaitQuiescence(timeoutMs = quiesceTimeoutMs)
        }
        policyEpoch.incrementAndGet()
        hardLocked.set(false)
        downloadWindowUnlocked.set(allowDownloadsOrLan)
        return null
    }

    /** Opens an explicit user-authorized download / private LAN window (`hardLocked = false`). */
    fun unlockDownloadWindow(): Long {
        val epoch = policyEpoch.incrementAndGet()
        hardLocked.set(false)
        downloadWindowUnlocked.set(true)
        return epoch
    }

    /**
     * Registers a new outbound transfer if and only if `!hardLocked && downloadWindowUnlocked`.
     * Returns `null` immediately when Air-Gap Hard Lock is active (`P0 #2`).
     */
    fun beginTransfer(
        purpose: String,
        url: String,
        job: Job? = null,
        connection: HttpURLConnection? = null,
        disconnectFn: () -> Unit = {}
    ): TransferHandle? {
        if (hardLocked.get() || !downloadWindowUnlocked.get()) {
            return null
        }
        val epochAtStart = policyEpoch.get()
        val id = "${purpose.ifBlank { "transfer" }}-${UUID.randomUUID()}"
        val entry = CancellableTransfer(
            id = id,
            purpose = purpose,
            url = url,
            policyEpoch = epochAtStart,
            job = job,
            connection = connection,
            disconnectFn = disconnectFn
        )
        activeTransfers[id] = entry

        // Double-check policy after registration so a concurrent engageHardLockAndAwaitQuiescence
        // call can never allow a racing transfer to slip past un-aborted.
        if (hardLocked.get() || !downloadWindowUnlocked.get() || policyEpoch.get() != epochAtStart) {
            activeTransfers.remove(id)
            entry.cancelNow()
            signalIfEmpty()
            return null
        }
        return TransferHandle(
            id = id,
            purpose = purpose,
            url = url,
            policyEpoch = epochAtStart,
            transfer = entry,
            controller = this
        )
    }

    /** Fail-closed variant throwing [SecurityException] when transfer initiation is blocked. */
    fun beginTransferOrThrow(
        purpose: String,
        url: String,
        job: Job? = null,
        connection: HttpURLConnection? = null,
        disconnectFn: () -> Unit = {}
    ): TransferHandle = beginTransfer(
        purpose = purpose,
        url = url,
        job = job,
        connection = connection,
        disconnectFn = disconnectFn
    ) ?: throw SecurityException(
        "Outbound transfer '$purpose' blocked by Air-Gap Hard Lock (hardLocked=${hardLocked.get()}, windowUnlocked=${downloadWindowUnlocked.get()})."
    )

    internal fun completeTransfer(id: String) {
        val removed = activeTransfers.remove(id)
        if (removed != null) {
            removed.markCompletedNormally()
            signalIfEmpty()
        }
    }

    private fun signalIfEmpty() {
        if (activeTransfers.isEmpty()) {
            quiescenceMutex.withLock {
                quiescenceCondition.signalAll()
            }
        }
    }

    /**
     * Atomically engages Air-Gap Hard Lock, disconnects/cancels EVERY active HTTP / coroutine
     * transfer, signals native Rust cancellation, and awaits quiescence (`activeCount == 0`) (`P0 #2`).
     */
    fun engageHardLockAndAwaitQuiescence(
        timeoutMs: Long = 2_500L,
        nativeHandle: Long = 0L
    ): AirGapQuiescenceReceipt {
        val preFlipSnapshot = activeTransfers.entries.toList()
        val nextEpoch = policyEpoch.incrementAndGet()
        downloadWindowUnlocked.set(false)
        hardLocked.set(true)

        val candidates = LinkedHashMap<String, CancellableTransfer>()
        for ((id, transfer) in preFlipSnapshot) {
            candidates[id] = transfer
        }
        for ((id, transfer) in activeTransfers.entries) {
            candidates[id] = transfer
        }

        var cancelledCount = 0
        for ((id, transfer) in candidates) {
            if (!transfer.isCompletedNormally &&
                (transfer.cancelNow(triggerEpoch = nextEpoch) || transfer.wasCancelledByEpoch(nextEpoch))
            ) {
                cancelledCount += 1
            }
            if (!transfer.isWorkerExecuting) {
                activeTransfers.remove(id, transfer)
            }
        }

        var nativeCancelled = false
        val handlesToCancel = buildSet {
            if (nativeHandle != 0L) add(nativeHandle)
            addAll(registeredNativeHandles)
        }
        for (h in handlesToCancel) {
            val hookResult = nativeCancelHook?.invoke(h) ?: false
            val jniResult = SelfwareCoreJni.cancelActive(h)
            if (hookResult || jniResult) {
                nativeCancelled = true
            }
        }

        val deadlineNs = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeoutMs.coerceAtLeast(0L))
        quiescenceMutex.withLock {
            while (activeTransfers.isNotEmpty()) {
                // Reap any entries whose attached coroutine job has completed without explicit close().
                for ((id, transfer) in activeTransfers.entries.toList()) {
                    transfer.cancelNow()
                    if (!transfer.isWorkerExecuting) {
                        activeTransfers.remove(id, transfer)
                    }
                }
                if (activeTransfers.isEmpty()) break
                val remainingNs = deadlineNs - System.nanoTime()
                if (remainingNs <= 0L) break
                val waitSliceNs = minOf(remainingNs, TimeUnit.MILLISECONDS.toNanos(25L))
                runCatching { quiescenceCondition.awaitNanos(waitSliceNs) }
            }
        }

        val remaining = activeTransfers.size
        return AirGapQuiescenceReceipt(
            locked = hardLocked.get() && !downloadWindowUnlocked.get(),
            cancelledCount = cancelledCount,
            activeRemaining = remaining,
            quiesced = remaining == 0,
            policyEpoch = nextEpoch,
            nativeCoreCancelled = nativeCancelled
        )
    }

    companion object {
        /** Shared process-wide Air-Gap transfer policy controller. */
        val global = AirGapTransferPolicyController(
            initialHardLocked = true,
            initialDownloadWindowUnlocked = false
        )
    }
}

// MARK: - P0 #4: Authenticated, Zero-Redirect, Resolved-IP Pinned Sovereign LAN Control Channel

/**
 * Verified, DNS-resolved, literal-IP-pinned LAN endpoint guaranteed to connect without a second
 * DNS lookup (eliminating DNS rebinding TOCTOU) and with redirects strictly disabled (`P0 #4`).
 */
data class PinnedLanEndpoint(
    val originalUrl: String,
    val scheme: String,
    val originalHost: String,
    val effectivePort: Int,
    val pathWithQuery: String,
    val pinnedAddress: InetAddress,
    val pinnedIpLiteral: String,
    val pinnedUrl: String,
    val hostHeader: String,
    val allResolvedAddresses: List<InetAddress>,
    val isLoopback: Boolean
)

/**
 * Mutual-MAC verified HTTP response from a paired Sovereign LAN desktop node (`P0 #4`).
 */
data class VerifiedLanHttpResponse(
    val statusCode: Int,
    val bodyUtf8: String,
    val bodySha256: String,
    val transcriptMacHex: String,
    val pinnedIpLiteral: String
) {
    val is2xx: Boolean
        get() = statusCode in 200..299
}

/**
 * Sovereign LAN Control Channel Validator & Pinned Authenticated Transport (`P0 #4`):
 * 1. Syntactic check (`http`/`https` only, `userInfo == null`, no `..`/leading `.`, no dotted-host spoofing like `10.1.2.3.attacker.com`).
 * 2. DNS Resolved-IP Verification (`InetAddress.getAllByName`): `addrs.isNotEmpty()` AND **EVERY** resolved IPv4/IPv6 record is strictly Loopback (`127/8`, `::1`), RFC-1918 (`10/8`, `172.16/12`, `192.168/16`), IPv6 ULA/Link-Local (`fc00::/7`, `fe80::/10`), or Tailscale CGNAT (`100.64/10` excluding `100.100.100.200`). Dual-record rebinding (`[192.168.1.5, 8.8.8.8]`) and cloud IMDS (`169.254.169.254`, `100.100.100.200`, `fd00:ec2::254`) are hard-blocked before opening any socket.
 * 3. Socket pinned directly to verified literal IP with `Host` header preserved and `instanceFollowRedirects = false` (any `3xx` rejected fail-closed).
 * 4. Mutual `X-Selfware-Transcript-MAC` (`HmacSHA256` over `method + "\n" + path + "\n" + nonce + "\n" + bodySha256`) and approval `payloadSha256` verification.
 */
object SovereignLanChannelValidator {

    const val HEADER_TRANSCRIPT_MAC: String = "X-Selfware-Transcript-MAC"
    const val HEADER_REQUEST_NONCE: String = "X-Selfware-Request-Nonce"
    const val HEADER_PAYLOAD_SHA256: String = "X-Selfware-Payload-SHA256"

    private val ALLOWED_DOMAIN_SUFFIXES = listOf(".local", ".lan", ".ts.net")
    private val DNS_LABEL_REGEX = Regex("^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$")
    private val EMBEDDED_IPV4_PREFIX_REGEX = Regex("^\\d+\\.\\d+\\.\\d+\\.\\d+\\..+$")

    val defaultDnsResolver: (String) -> Array<InetAddress> = { host ->
        InetAddress.getAllByName(host)
    }

    /**
     * Syntactic validation of a candidate LAN endpoint URL (does not touch network).
     * Throws [SecurityException] on any non-LAN syntax, embedded credentials, path/host traversal,
     * or dotted-host spoofing (`10.1.2.3.attacker.com`).
     */
    fun validateSyntactic(rawUrl: String): URI {
        val trimmed = rawUrl.trim()
        if (trimmed.isEmpty() || trimmed.any { it.isWhitespace() || it.code < 0x20 }) {
            throw SecurityException("LAN endpoint URL is blank or contains control/whitespace characters.")
        }
        val uri = try {
            URI(trimmed)
        } catch (err: Exception) {
            throw SecurityException("Malformed LAN endpoint URI: ${err.message}", err)
        }
        val scheme = uri.scheme?.lowercase(Locale.US)
            ?: throw SecurityException("LAN endpoint missing scheme.")
        if (scheme != "http" && scheme != "https") {
            throw SecurityException("LAN endpoint scheme '$scheme' forbidden; only http/https allowed.")
        }
        if (uri.userInfo != null || uri.rawUserInfo != null || (uri.rawAuthority?.contains('@') == true)) {
            throw SecurityException("LAN endpoint must not contain userInfo credentials.")
        }
        if (uri.rawFragment != null) {
            throw SecurityException("LAN endpoint must not contain URI fragments.")
        }
        val rawHost = uri.host?.trim()
            ?: throw SecurityException("LAN endpoint missing valid host.")
        if (uri.port == 0 || uri.port < -1 || uri.port > 65535) {
            throw SecurityException("LAN endpoint has invalid port: ${uri.port}")
        }
        val rawPath = uri.rawPath.orEmpty()
        if (rawPath.split('/').any { it == ".." }) {
            throw SecurityException("LAN endpoint path must not contain '..' traversal segments.")
        }

        val isBracketedIpv6 = rawHost.startsWith("[") && rawHost.endsWith("]")
        val cleanHost = rawHost.removeSurrounding("[", "]").lowercase(Locale.US)
        if (cleanHost.isEmpty() || cleanHost.startsWith(".") || cleanHost.endsWith(".") || cleanHost.contains("..")) {
            throw SecurityException("LAN endpoint host '$rawHost' failed dot-boundary validation.")
        }

        if (isBracketedIpv6) {
            if (!cleanHost.contains(':') || cleanHost.contains('%')) {
                throw SecurityException("Invalid or zone-scoped IPv6 literal '$rawHost'.")
            }
            val parsedIpv6 = try {
                InetAddress.getByName(rawHost)
            } catch (err: Exception) {
                throw SecurityException("Malformed IPv6 literal '$rawHost'.", err)
            }
            if (!isPermittedSovereignAddress(parsedIpv6)) {
                throw SecurityException("IPv6 literal '$rawHost' is outside sovereign loopback/ULA/link-local boundary.")
            }
            return uri
        }

        if (cleanHost == "localhost") {
            return uri
        }

        // Check strict 4-octet decimal IPv4 literal (no octal leading zeros, no 5+ labels).
        val ipv4Octets = parseStrictDecimalIpv4Octets(cleanHost)
        if (ipv4Octets != null) {
            if (!isPermittedIpv4Octets(ipv4Octets[0], ipv4Octets[1], ipv4Octets[2], ipv4Octets[3])) {
                throw SecurityException("IPv4 address '$cleanHost' is outside sovereign loopback/RFC-1918/Tailscale boundary.")
            }
            return uri
        }

        // Reject dotted-IP spoofing such as 10.1.2.3.attacker.com or 10.1.2.3.evil.local
        // as well as single-integer / hex numeric IP encodings (e.g. 2130706433, 0x7f000001).
        if (EMBEDDED_IPV4_PREFIX_REGEX.matches(cleanHost) || cleanHost.all { it.isDigit() || it == '.' }) {
            throw SecurityException("Blocked dotted-IP spoofing or non-canonical numeric host '$cleanHost'.")
        }

        val matchedSuffix = ALLOWED_DOMAIN_SUFFIXES.firstOrNull { cleanHost.endsWith(it) }
            ?: throw SecurityException("Host '$cleanHost' is not a permitted sovereign LAN (.local/.lan/.ts.net) or private IP host.")

        val prefixPart = cleanHost.removeSuffix(matchedSuffix)
        if (prefixPart.isEmpty()) {
            throw SecurityException("Host '$cleanHost' missing hostname label before '$matchedSuffix'.")
        }
        val labels = cleanHost.split('.')
        if (labels.any { !DNS_LABEL_REGEX.matches(it) }) {
            throw SecurityException("Host '$cleanHost' contains invalid DNS label.")
        }

        return uri
    }

    /**
     * Performs both syntactic validation AND DNS resolution (`InetAddress.getAllByName`),
     * verifying `addrs.isNotEmpty()` and that **EVERY** resolved IPv4/IPv6 record lies strictly
     * inside the sovereign LAN boundary, then returns a literal-IP-pinned [PinnedLanEndpoint] (`P0 #4`).
     */
    fun resolveAndPinEndpoint(
        rawUrl: String,
        dnsResolver: (String) -> Array<InetAddress> = defaultDnsResolver
    ): PinnedLanEndpoint {
        val uri = validateSyntactic(rawUrl)
        val scheme = uri.scheme.lowercase(Locale.US)
        val rawHost = uri.host.trim()
        val isBracketedIpv6 = rawHost.startsWith("[") && rawHost.endsWith("]")
        val lookupHost = rawHost.removeSurrounding("[", "]")

        val resolvedArray = try {
            if (isBracketedIpv6) {
                arrayOf(InetAddress.getByName(rawHost))
            } else {
                val strictV4 = parseStrictDecimalIpv4Octets(lookupHost)
                if (strictV4 != null) {
                    arrayOf(
                        InetAddress.getByAddress(
                            lookupHost,
                            byteArrayOf(
                                strictV4[0].toByte(),
                                strictV4[1].toByte(),
                                strictV4[2].toByte(),
                                strictV4[3].toByte()
                            )
                        )
                    )
                } else {
                    dnsResolver(lookupHost)
                }
            }
        } catch (err: SecurityException) {
            throw err
        } catch (err: Exception) {
            throw SecurityException("DNS resolution failed for LAN host '$lookupHost': ${err.message}", err)
        }

        if (resolvedArray.isEmpty()) {
            throw SecurityException("DNS resolution returned zero addresses for LAN host '$lookupHost'.")
        }

        for (addr in resolvedArray) {
            if (!isPermittedSovereignAddress(addr)) {
                throw SecurityException(
                    "DNS rebinding / non-private IP blocked for '$lookupHost': resolved address '${addr.hostAddress}' is outside sovereign LAN boundary."
                )
            }
        }

        val primary = resolvedArray.first()
        val pinnedLiteral = formatPinnedIpLiteral(primary)
        val effectivePort = if (uri.port > 0) uri.port else if (scheme == "https") 443 else 80
        val rawPath = uri.rawPath?.takeIf { it.isNotEmpty() } ?: "/"
        val pathWithQuery = if (uri.rawQuery != null) "$rawPath?${uri.rawQuery}" else rawPath
        val hostForHeader = if (isBracketedIpv6) rawHost else lookupHost.lowercase(Locale.US)
        // Preserve original hostname in HTTPS URLs so TLS SNI and X.509 HostnameVerifier work properly (`P1 #5`);
        // pin the TCP socket to `primary` via PinnedInetAddressSslSocketFactory.
        val pinnedUrl = if (scheme == "https") {
            "$scheme://$hostForHeader:$effectivePort$pathWithQuery"
        } else {
            "$scheme://$pinnedLiteral:$effectivePort$pathWithQuery"
        }
        val hostHeader = if (uri.port > 0) "$hostForHeader:${uri.port}" else hostForHeader
        val allLoopback = resolvedArray.all { isLoopbackAddress(it) }

        return PinnedLanEndpoint(
            originalUrl = rawUrl.trim(),
            scheme = scheme,
            originalHost = lookupHost.lowercase(Locale.US),
            effectivePort = effectivePort,
            pathWithQuery = pathWithQuery,
            pinnedAddress = primary,
            pinnedIpLiteral = pinnedLiteral,
            pinnedUrl = pinnedUrl,
            hostHeader = hostHeader,
            allResolvedAddresses = resolvedArray.toList(),
            isLoopback = allLoopback
        )
    }

    /** Boolean predicate performing full syntactic + DNS resolved-IP validation (`P0 #4`). */
    fun isValidSovereignLanEndpoint(
        rawUrl: String,
        dnsResolver: (String) -> Array<InetAddress> = defaultDnsResolver
    ): Boolean = runCatching {
        resolveAndPinEndpoint(rawUrl, dnsResolver)
    }.isSuccess

    /** Checks whether a single [InetAddress] (`Inet4Address` or `Inet6Address`) is strictly sovereign private/loopback. */
    fun isPermittedSovereignAddress(addr: InetAddress): Boolean {
        val bytes = addr.address ?: return false
        return when (addr) {
            is Inet4Address -> {
                if (bytes.size != 4) return false
                isPermittedIpv4Octets(
                    bytes[0].toInt() and 0xFF,
                    bytes[1].toInt() and 0xFF,
                    bytes[2].toInt() and 0xFF,
                    bytes[3].toInt() and 0xFF
                )
            }
            is Inet6Address -> {
                if (bytes.size != 16) return false
                isPermittedIpv6Bytes(bytes)
            }
            else -> false
        }
    }

    internal fun isLoopbackAddress(addr: InetAddress): Boolean {
        val b = addr.address ?: return false
        return when (b.size) {
            4 -> (b[0].toInt() and 0xFF) == 127
            16 -> (0 until 15).all { b[it].toInt() == 0 } && (b[15].toInt() and 0xFF) == 1
            else -> false
        }
    }

    internal fun parseStrictDecimalIpv4Octets(host: String): IntArray? {
        val parts = host.split('.')
        if (parts.size != 4) return null
        val out = IntArray(4)
        for (i in 0 until 4) {
            val seg = parts[i]
            if (seg.isEmpty() || seg.length > 3 || !seg.all { it in '0'..'9' }) return null
            // Reject leading zero on multi-digit segments (prevents octal IP confusion like 0177.0.0.1).
            if (seg.length > 1 && seg[0] == '0') return null
            val v = seg.toIntOrNull() ?: return null
            if (v !in 0..255) return null
            out[i] = v
        }
        return out
    }

    internal fun isPermittedIpv4Octets(b0: Int, b1: Int, b2: Int, b3: Int): Boolean {
        if (b0 !in 0..255 || b1 !in 0..255 || b2 !in 0..255 || b3 !in 0..255) return false
        // Loopback 127.0.0.0/8
        if (b0 == 127) return true
        // RFC-1918 10.0.0.0/8
        if (b0 == 10) return true
        // RFC-1918 172.16.0.0/12
        if (b0 == 172 && b1 in 16..31) return true
        // RFC-1918 192.168.0.0/16
        if (b0 == 192 && b1 == 168) return true
        // Tailscale CGNAT 100.64.0.0/10 EXCLUDING cloud IMDS 100.100.100.200
        if (b0 == 100 && b1 in 64..127) {
            if (b1 == 100 && b2 == 100 && b3 == 200) return false
            return true
        }
        // Explicitly blocks 169.254.0.0/16 (including AWS/GCP/Azure IMDS 169.254.169.254), 0.0.0.0/8, multicast, and all public WAN.
        return false
    }

    internal fun isPermittedIpv6Bytes(bytes: ByteArray): Boolean {
        if (bytes.size != 16) return false
        val u = IntArray(16) { bytes[it].toInt() and 0xFF }

        // Unspecified ::
        if (u.all { it == 0 }) return false

        // Loopback ::1
        if ((0 until 15).all { u[it] == 0 } && u[15] == 1) return true

        // IPv4-mapped ::ffff:a.b.c.d
        if ((0 until 10).all { u[it] == 0 } && u[10] == 0xFF && u[11] == 0xFF) {
            return isPermittedIpv4Octets(u[12], u[13], u[14], u[15])
        }

        // Deprecated IPv4-compatible ::a.b.c.d
        if ((0 until 12).all { u[it] == 0 }) {
            return isPermittedIpv4Octets(u[12], u[13], u[14], u[15])
        }

        // Explicitly block AWS EC2 IPv6 IMDS fd00:ec2::254 (fd00:0ec2:0000:0000:0000:0000:0000:0254)
        if (u[0] == 0xFD && u[1] == 0x00 && u[2] == 0x0E && u[3] == 0xC2 &&
            (4 until 14).all { u[it] == 0 } && u[14] == 0x02 && u[15] == 0x54
        ) {
            return false
        }

        // IPv6 Unique Local Address (ULA) fc00::/7
        if ((u[0] and 0xFE) == 0xFC) return true

        // IPv6 Link-Local fe80::/10
        if (u[0] == 0xFE && (u[1] and 0xC0) == 0x80) return true

        return false
    }

    private fun formatPinnedIpLiteral(addr: InetAddress): String = when (addr) {
        is Inet4Address -> {
            val b = addr.address
            "${b[0].toInt() and 0xFF}.${b[1].toInt() and 0xFF}.${b[2].toInt() and 0xFF}.${b[3].toInt() and 0xFF}"
        }
        is Inet6Address -> {
            val stripped = (addr.hostAddress ?: "::1").substringBefore('%')
            "[$stripped]"
        }
        else -> throw SecurityException("Unsupported InetAddress family.")
    }

    /**
     * Computes canonical lowercase hex `HmacSHA256` transcript MAC over
     * `METHOD + "\n" + pathWithQuery + "\n" + nonce + "\n" + bodySha256` (`P0 #4`).
     */
    fun computeTranscriptMacHex(
        sessionKey: ByteArray,
        method: String,
        pathWithQuery: String,
        nonce: String,
        bodySha256: String
    ): String {
        require(sessionKey.size >= 16 && sessionKey.any { it.toInt() != 0 }) {
            "LAN session key must be at least 16 non-zero bytes."
        }
        val cleanNonce = nonce.trim()
        require(cleanNonce.length >= StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN && cleanNonce.none { it.isWhitespace() }) {
            "Transcript nonce must be at least ${StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN} non-whitespace characters."
        }
        val cleanSha = bodySha256.trim().lowercase(Locale.US)
        require(cleanSha.length == 64 && cleanSha.all { it in '0'..'9' || it in 'a'..'f' }) {
            "Transcript bodySha256 must be 64 lowercase hex chars."
        }
        val normalizedPath = pathWithQuery.ifBlank { "/" }
        val canonical = "${method.trim().uppercase(Locale.US)}\n$normalizedPath\n$cleanNonce\n$cleanSha"
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(sessionKey, "HmacSHA256"))
        val digest = mac.doFinal(canonical.toByteArray(StandardCharsets.UTF_8))
        return digest.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }

    /** Constant-time verification of `X-Selfware-Transcript-MAC` against response bytes (`P0 #4`). */
    fun verifyTranscriptMac(
        sessionKey: ByteArray,
        method: String,
        pathWithQuery: String,
        nonce: String,
        bodyBytes: ByteArray,
        receivedMacHex: String?
    ): Boolean {
        if (receivedMacHex.isNullOrBlank()) return false
        val cleanedMac = receivedMacHex.trim().lowercase(Locale.US)
        if (cleanedMac.length != 64) return false
        return try {
            val actualMacBytes = decodeHexExact(cleanedMac, 32)
            val bodySha = sha256Hex(bodyBytes)
            val expectedHex = computeTranscriptMacHex(
                sessionKey = sessionKey,
                method = method,
                pathWithQuery = pathWithQuery,
                nonce = nonce,
                bodySha256 = bodySha
            )
            val expectedMacBytes = decodeHexExact(expectedHex, 32)
            MessageDigest.isEqual(expectedMacBytes, actualMacBytes)
        } catch (_: Exception) {
            false
        }
    }

    /** Canonical SHA-256 hex over `toolName + "\n" + diffOrPreview` (`P0 #3` / `P0 #4`). */
    fun computeApprovalPayloadSha256(toolName: String, diffOrPreview: String): String =
        sha256Hex("$toolName\n$diffOrPreview".toByteArray(StandardCharsets.UTF_8))

    /** Constant-time verification that `claimedSha256 == sha256Hex(toolName + "\n" + diffOrPreview)`. */
    fun verifyApprovalPayloadSha256(
        toolName: String,
        diffOrPreview: String,
        claimedSha256: String?
    ): Boolean {
        if (claimedSha256.isNullOrBlank()) return false
        val clean = claimedSha256.trim().lowercase(Locale.US)
        if (clean.length != 64) return false
        return try {
            val actual = decodeHexExact(clean, 32)
            val expected = decodeHexExact(computeApprovalPayloadSha256(toolName, diffOrPreview), 32)
            MessageDigest.isEqual(expected, actual)
        } catch (_: Exception) {
            false
        }
    }

    /**
     * Executes an authenticated, zero-redirect, literal-IP-pinned LAN HTTP request governed by
     * [AirGapTransferPolicyController] and verifies the mutual `X-Selfware-Transcript-MAC` response (`P0 #2` + `P0 #4`).
     */
    fun executeAuthenticatedLanRequest(
        endpointUrl: String,
        method: String,
        requestNonce: String,
        sessionKey: ByteArray,
        requestBodyUtf8: String? = null,
        policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
        dnsResolver: (String) -> Array<InetAddress> = defaultDnsResolver,
        connectionFactory: (URL) -> HttpURLConnection = { url -> url.openConnection() as HttpURLConnection },
        connectTimeoutMs: Int = 5_000,
        readTimeoutMs: Int = 10_000
    ): VerifiedLanHttpResponse {
        val cleanMethod = method.trim().uppercase(Locale.US)
        val cleanNonce = requestNonce.trim()
        if (cleanNonce.length < StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN || cleanNonce.any { it.isWhitespace() }) {
            throw SecurityException("LAN request nonce must be at least ${StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN} non-whitespace chars.")
        }

        // Gate 1: Air-Gap policy check BEFORE resolving or opening any socket.
        val handle = policyController.beginTransferOrThrow(
            purpose = "lan_control:$cleanMethod",
            url = endpointUrl
        )

        return handle.executeTransfer { tx ->
            // Gate 2: Syntactic + DNS resolved-IP verification (every record private/loopback).
            val pinned = resolveAndPinEndpoint(endpointUrl, dnsResolver)
            tx.ensurePermittedOrThrow()

            // Gate 3: Connect with redirects disabled; for HTTPS keep original hostname in URL and pin TCP socket via PinnedInetAddressSslSocketFactory.
            val conn = connectionFactory(URL(pinned.pinnedUrl))
            tx.attachConnection(conn)
            conn.instanceFollowRedirects = false
            conn.connectTimeout = connectTimeoutMs
            conn.readTimeout = readTimeoutMs
            conn.requestMethod = cleanMethod
            conn.setRequestProperty("Host", pinned.hostHeader)
            conn.setRequestProperty(HEADER_REQUEST_NONCE, cleanNonce)
            conn.setRequestProperty("Accept", "application/json")
            if (conn is HttpsURLConnection) {
                PinnedInetAddressSslSocketFactory.installOnConnection(
                    conn = conn,
                    originalHost = pinned.originalHost,
                    pinnedAddress = pinned.pinnedAddress,
                    allowedResolvedAddresses = pinned.allResolvedAddresses,
                    connectTimeoutMs = connectTimeoutMs
                )
            }

            val reqBytes = requestBodyUtf8?.toByteArray(StandardCharsets.UTF_8) ?: ByteArray(0)
            val reqSha256 = sha256Hex(reqBytes)
            val outboundMac = computeTranscriptMacHex(
                sessionKey = sessionKey,
                method = cleanMethod,
                pathWithQuery = pinned.pathWithQuery,
                nonce = cleanNonce,
                bodySha256 = reqSha256
            )
            conn.setRequestProperty(HEADER_PAYLOAD_SHA256, reqSha256)
            conn.setRequestProperty(HEADER_TRANSCRIPT_MAC, outboundMac)

            try {
                if (requestBodyUtf8 != null) {
                    conn.doOutput = true
                    conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                    conn.outputStream.use { out ->
                        tx.ensurePermittedOrThrow()
                        out.write(reqBytes)
                        out.flush()
                    }
                }

                tx.ensurePermittedOrThrow()
                val code = conn.responseCode

                // Fail-closed on ANY 3xx redirect status or Location header redirect attempt.
                if (code in 300..399 || !conn.getHeaderField("Location").isNullOrBlank()) {
                    throw SecurityException("HTTP redirect ($code) blocked fail-closed on sovereign LAN control channel.")
                }

                val stream = if (code in 200..299) conn.inputStream else (conn.errorStream ?: conn.inputStream)
                val respBytes = stream?.use { input ->
                    tx.ensurePermittedOrThrow()
                    input.readBytes()
                } ?: ByteArray(0)

                val respMac = conn.getHeaderField(HEADER_TRANSCRIPT_MAC)
                if (!verifyTranscriptMac(
                        sessionKey = sessionKey,
                        method = cleanMethod,
                        pathWithQuery = pinned.pathWithQuery,
                        nonce = cleanNonce,
                        bodyBytes = respBytes,
                        receivedMacHex = respMac
                    )
                ) {
                    throw SecurityException("Mutual response X-Selfware-Transcript-MAC verification failed (HTTP $code).")
                }

                VerifiedLanHttpResponse(
                    statusCode = code,
                    bodyUtf8 = String(respBytes, StandardCharsets.UTF_8),
                    bodySha256 = sha256Hex(respBytes),
                    transcriptMacHex = respMac!!.trim().lowercase(Locale.US),
                    pinnedIpLiteral = pinned.pinnedIpLiteral
                )
            } finally {
                runCatching { conn.disconnect() }
            }
        }
    }

    internal fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        return digest.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }

    internal fun decodeHex(raw: String): ByteArray {
        val s = raw.trim()
        require(s.isNotEmpty() && s.length % 2 == 0) { "Hex string must be non-empty with even length." }
        return ByteArray(s.length / 2) { i ->
            val hi = Character.digit(s[i * 2], 16)
            val lo = Character.digit(s[i * 2 + 1], 16)
            require(hi >= 0 && lo >= 0) { "Invalid hex character." }
            ((hi shl 4) or lo).toByte()
        }
    }

    internal fun decodeHexExact(raw: String, expectedBytes: Int): ByteArray {
        val bytes = decodeHex(raw)
        require(bytes.size == expectedBytes) { "Expected $expectedBytes bytes, got ${bytes.size}" }
        return bytes
    }
}


// ============================================================================
// P0 #4 — Unified AirGapNetworkController Across Active Downloads & Mesh HTTP
// ============================================================================

sealed class AirGapNetworkException(message: String, cause: Throwable? = null) : IOException(message, cause) {
    class HardLockEngaged(
        message: String = "Blocked by Air-Gap Hard Lock (0 B egress enforced)"
    ) : AirGapNetworkException(message)

    class InvalidEndpointUrl(val url: String, detail: String) :
        AirGapNetworkException("Disallowed or malformed URL '$url': $detail")

    class UnpinnedModelDownloadUrl(val url: String) :
        AirGapNetworkException("Model download blocked: URL is not a pinned HTTPS HuggingFace GGUF artifact ($url)")

    class DnsResolutionBlocked(val host: String, detail: String) :
        AirGapNetworkException("DNS resolution failed or blocked for '$host': $detail")

    class DisallowedResolvedIp(val host: String, val ip: String) :
        AirGapNetworkException("Blocked DNS rebinding / non-sovereign IP '$ip' resolved for '$host'")

    class RedirectBlocked(val statusCode: Int) :
        AirGapNetworkException("Blocked HTTP redirect (status $statusCode); 0 redirects permitted")

    class ResponseTooLarge(val maxBytes: Int) :
        AirGapNetworkException("Mesh HTTP response exceeded $maxBytes byte cap (1 MiB)")

    class CancelledByHardLock(
        message: String = "Active network operation cancelled by Air-Gap Hard Lock"
    ) : AirGapNetworkException(message)
}

/** Controller-measured socket telemetry kept strictly separate from OS `TrafficStats.getUidTxBytes(Process.myUid())`. */
data class AirGapSocketTelemetry(
    val lanTxBytes: Long = 0L,
    val lanRxBytes: Long = 0L,
    val modelDownloadRxBytes: Long = 0L,
    val blockedRequests: Long = 0L,
    val cancelledTasks: Long = 0L,
    val activeTaskCount: Int = 0,
    val hardLocked: Boolean = true,
    val ledgerDegraded: Boolean = false
)

data class AirGapHttpResponse(
    val statusCode: Int,
    val headers: Map<String, String>,
    val bodyBytes: ByteArray,
    val resolvedIp: String,
    val txBytes: Long,
    val rxBytes: Long,
    val estimatedHeaderTxBytes: Long = 0L,
    val measuredBodyTxBytes: Long = 0L
) {
    val bodyUtf8: String
        get() = String(bodyBytes, StandardCharsets.UTF_8)
}

data class PinnedMeshEndpoint(
    val pinnedUrl: URL,
    val originalHost: String,
    val hostHeader: String,
    val resolvedIp: String,
    val pinnedAddress: InetAddress? = null,
    val allResolvedAddresses: List<InetAddress> = emptyList()
)

/**
 * SSLSocketFactory connecting TCP directly to a DNS-validated [pinnedAddress] while passing the
 * original [originalHost] to `delegate.createSocket(rawSocket, originalHost, port, true)`,
 * configuring `SNIHostName(originalHost)`, and enforcing
 * `HttpsURLConnection.getDefaultHostnameVerifier().verify(originalHost, sslSocket.session)` (`P1 #5`).
 *
 * This preserves TLS SNI and X.509 certificate hostname verification without ever replacing the
 * hostname in an `https://` [URL] with a raw IP literal!
 */
internal class PinnedInetAddressSslSocketFactory(
    private val delegate: SSLSocketFactory,
    private val originalHost: String,
    private val pinnedAddress: InetAddress,
    private val allowedResolvedAddresses: List<InetAddress> = listOf(pinnedAddress),
    private val connectTimeoutMs: Int = 10_000
) : SSLSocketFactory() {
    override fun getDefaultCipherSuites(): Array<String> = delegate.defaultCipherSuites
    override fun getSupportedCipherSuites(): Array<String> = delegate.supportedCipherSuites

    override fun createSocket(s: Socket?, host: String?, port: Int, autoClose: Boolean): Socket {
        val rawSocket = if (s != null && s.isConnected) {
            val connectedPeer = s.inetAddress
            val matchesAllowed = connectedPeer != null && allowedResolvedAddresses.any { allowed ->
                allowed.address.contentEquals(connectedPeer.address)
            }
            if (!matchesAllowed) {
                runCatching { s.close() }
                throw SecurityException(
                    "Blocked DNS rebinding on TLS socket for '$originalHost': connected IP '${connectedPeer?.hostAddress}' outside verified DNS set"
                )
            }
            s
        } else {
            runCatching { s?.close() }
            openPinnedTcpSocket(port, localAddress = null, localPort = 0)
        }
        return wrapAndVerifyTlsSocket(rawSocket, port, autoClose)
    }

    override fun createSocket(host: String?, port: Int): Socket {
        val rawSocket = openPinnedTcpSocket(port, localAddress = null, localPort = 0)
        return wrapAndVerifyTlsSocket(rawSocket, port, autoClose = true)
    }

    override fun createSocket(host: String?, port: Int, localHost: InetAddress?, localPort: Int): Socket {
        val rawSocket = openPinnedTcpSocket(port, localAddress = localHost, localPort = localPort)
        return wrapAndVerifyTlsSocket(rawSocket, port, autoClose = true)
    }

    override fun createSocket(host: InetAddress?, port: Int): Socket {
        val rawSocket = openPinnedTcpSocket(port, localAddress = null, localPort = 0)
        return wrapAndVerifyTlsSocket(rawSocket, port, autoClose = true)
    }

    override fun createSocket(address: InetAddress?, port: Int, localAddress: InetAddress?, localPort: Int): Socket {
        val rawSocket = openPinnedTcpSocket(port, localAddress = localAddress, localPort = localPort)
        return wrapAndVerifyTlsSocket(rawSocket, port, autoClose = true)
    }

    private fun openPinnedTcpSocket(port: Int, localAddress: InetAddress?, localPort: Int): Socket {
        val raw = Socket()
        try {
            if (localAddress != null || localPort > 0) {
                raw.bind(InetSocketAddress(localAddress, localPort))
            }
            raw.connect(InetSocketAddress(pinnedAddress, port), connectTimeoutMs.coerceAtLeast(1_000))
            return raw
        } catch (err: Throwable) {
            runCatching { raw.close() }
            throw err
        }
    }

    private fun wrapAndVerifyTlsSocket(rawSocket: Socket, port: Int, autoClose: Boolean): Socket {
        val cleanHost = AirGapNetworkController.stripIpv6Brackets(originalHost).trim()
        val wrapped = try {
            delegate.createSocket(rawSocket, cleanHost, port, autoClose)
        } catch (err: Throwable) {
            if (autoClose) runCatching { rawSocket.close() }
            throw err
        }
        if (wrapped is SSLSocket) {
            try {
                if (isDnsHostnameForSni(cleanHost)) {
                    val params: SSLParameters = wrapped.sslParameters
                    params.serverNames = listOf(SNIHostName(cleanHost))
                    wrapped.sslParameters = params
                }
                wrapped.startHandshake()
                val verified = HttpsURLConnection.getDefaultHostnameVerifier().verify(cleanHost, wrapped.session)
                if (!verified) {
                    runCatching { wrapped.close() }
                    throw SSLPeerUnverifiedException(
                        "TLS X.509 certificate hostname verification failed for '$cleanHost'"
                    )
                }
            } catch (err: Throwable) {
                runCatching { wrapped.close() }
                throw err
            }
        }
        return wrapped
    }

    companion object {
        fun isDnsHostnameForSni(host: String): Boolean {
            val clean = AirGapNetworkController.stripIpv6Brackets(host).trim()
            if (clean.isEmpty() || clean.contains(':')) return false
            val parts = clean.split('.')
            val isIpv4Literal = parts.size == 4 && parts.all { seg -> seg.isNotEmpty() && seg.all { it in '0'..'9' } }
            return !isIpv4Literal
        }

        fun installOnConnection(
            conn: HttpsURLConnection,
            originalHost: String,
            pinnedAddress: InetAddress,
            allowedResolvedAddresses: List<InetAddress> = listOf(pinnedAddress),
            connectTimeoutMs: Int = 10_000,
            baseFactory: SSLSocketFactory = HttpsURLConnection.getDefaultSSLSocketFactory()
        ) {
            val cleanHost = AirGapNetworkController.stripIpv6Brackets(originalHost).trim()
            conn.sslSocketFactory = PinnedInetAddressSslSocketFactory(
                delegate = baseFactory,
                originalHost = cleanHost,
                pinnedAddress = pinnedAddress,
                allowedResolvedAddresses = allowedResolvedAddresses.ifEmpty { listOf(pinnedAddress) },
                connectTimeoutMs = connectTimeoutMs
            )
            val defaultVerifier = HttpsURLConnection.getDefaultHostnameVerifier()
            conn.setHostnameVerifier { _, session ->
                defaultVerifier.verify(cleanHost, session)
            }
        }
    }
}

/**
 * QR-pinned LAN TLS `SSLSocketFactory` (`M4`) trusting the QR-pinned desktop X.509 certificate
 * DER SHA-256 or SPKI DER SHA-256 fingerprint (`&tls_fp=`) for sovereign LAN/loopback mesh
 * endpoints (`https://<rfc1918-lan-or-loopback>:<port>/api/mesh/...`) while rejecting wrong pins,
 * expired certificates, unpinned self-signed certificates, and non-sovereign WAN IPs fail-closed.
 */
class PinnedTlsSocketFactory(
    pinnedSha256Fingerprint: String,
    private val originalHost: String? = null,
    private val pinnedAddress: InetAddress? = null,
    private val allowedResolvedAddresses: List<InetAddress> =
        if (pinnedAddress != null) listOf(pinnedAddress) else emptyList(),
    private val connectTimeoutMs: Int = 10_000,
    private val enforceSovereignMeshIpBoundary: Boolean = true
) : SSLSocketFactory() {
    val normalizedPinSha256Hex: String = normalizeSha256PinHexOrThrow(pinnedSha256Fingerprint)
    private val expectedPinBytes: ByteArray = decodeSha256PinBytesOrThrow(normalizedPinSha256Hex)

    private val pinnedTrustManager = object : X509TrustManager {
        override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            throw CertificateException("Client certificate trust is not supported by PinnedTlsSocketFactory")
        }

        override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            if (chain.isNullOrEmpty()) {
                throw CertificateException("Peer presented empty X.509 certificate chain")
            }
            verifyCertificateMatchesPinOrThrow(chain[0], expectedPinBytes, normalizedPinSha256Hex)
        }

        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }

    private val sslContext: SSLContext = run {
        val ctx = try {
            SSLContext.getInstance("TLSv1.3")
        } catch (_: GeneralSecurityException) {
            SSLContext.getInstance("TLS")
        }
        ctx.init(null, arrayOf<TrustManager>(pinnedTrustManager), SecureRandom())
        ctx
    }

    private val delegate: SSLSocketFactory = sslContext.socketFactory

    override fun getDefaultCipherSuites(): Array<String> = delegate.defaultCipherSuites
    override fun getSupportedCipherSuites(): Array<String> = delegate.supportedCipherSuites

    override fun createSocket(s: Socket?, host: String?, port: Int, autoClose: Boolean): Socket {
        val rawSocket = if (s != null && s.isConnected) {
            validateConnectedPeerOrClose(s, host)
            s
        } else {
            runCatching { s?.close() }
            openTcpSocket(targetHost = host, targetAddr = null, port = port, localAddress = null, localPort = 0)
        }
        return wrapAndVerifyPinnedTlsSocket(rawSocket, host, port, autoClose)
    }

    override fun createSocket(host: String?, port: Int): Socket {
        val rawSocket = openTcpSocket(targetHost = host, targetAddr = null, port = port, localAddress = null, localPort = 0)
        return wrapAndVerifyPinnedTlsSocket(rawSocket, host, port, autoClose = true)
    }

    override fun createSocket(host: String?, port: Int, localHost: InetAddress?, localPort: Int): Socket {
        val rawSocket = openTcpSocket(targetHost = host, targetAddr = null, port = port, localAddress = localHost, localPort = localPort)
        return wrapAndVerifyPinnedTlsSocket(rawSocket, host, port, autoClose = true)
    }

    override fun createSocket(host: InetAddress?, port: Int): Socket {
        val rawSocket = openTcpSocket(targetHost = host?.hostAddress, targetAddr = host, port = port, localAddress = null, localPort = 0)
        return wrapAndVerifyPinnedTlsSocket(rawSocket, host?.hostAddress, port, autoClose = true)
    }

    override fun createSocket(address: InetAddress?, port: Int, localAddress: InetAddress?, localPort: Int): Socket {
        val rawSocket = openTcpSocket(targetHost = address?.hostAddress, targetAddr = address, port = port, localAddress = localAddress, localPort = localPort)
        return wrapAndVerifyPinnedTlsSocket(rawSocket, address?.hostAddress, port, autoClose = true)
    }

    private fun openTcpSocket(
        targetHost: String?,
        targetAddr: InetAddress?,
        port: Int,
        localAddress: InetAddress?,
        localPort: Int
    ): Socket {
        val resolvedTarget: InetAddress = pinnedAddress
            ?: targetAddr
            ?: run {
                val cleanHost = AirGapNetworkController.stripIpv6Brackets(
                    (targetHost ?: originalHost).orEmpty()
                ).trim()
                require(cleanHost.isNotEmpty()) { "PinnedTlsSocketFactory requires a non-empty target host or pinnedAddress" }
                InetAddress.getByName(cleanHost)
            }

        if (enforceSovereignMeshIpBoundary && !AirGapNetworkController.isAllowedSovereignMeshAddress(resolvedTarget)) {
            throw SecurityException(
                "PinnedTlsSocketFactory blocked non-sovereign mesh peer IP '${resolvedTarget.hostAddress}'"
            )
        }
        if (allowedResolvedAddresses.isNotEmpty()) {
            val matchesAllowed = allowedResolvedAddresses.any { allowed ->
                allowed.address.contentEquals(resolvedTarget.address)
            }
            if (!matchesAllowed) {
                throw SecurityException(
                    "PinnedTlsSocketFactory blocked IP '${resolvedTarget.hostAddress}' outside verified DNS set"
                )
            }
        }

        val raw = Socket()
        try {
            if (localAddress != null || localPort > 0) {
                raw.bind(InetSocketAddress(localAddress, localPort))
            }
            raw.connect(InetSocketAddress(resolvedTarget, port), connectTimeoutMs.coerceAtLeast(1_000))
            validateConnectedPeerOrClose(raw, targetHost)
            return raw
        } catch (err: Throwable) {
            runCatching { raw.close() }
            throw err
        }
    }

    private fun validateConnectedPeerOrClose(rawSocket: Socket, hostHint: String?) {
        val connectedPeer = rawSocket.inetAddress
        if (connectedPeer == null) {
            runCatching { rawSocket.close() }
            throw SecurityException("PinnedTlsSocketFactory rejected unconnected socket without peer address")
        }
        if (enforceSovereignMeshIpBoundary && !AirGapNetworkController.isAllowedSovereignMeshAddress(connectedPeer)) {
            runCatching { rawSocket.close() }
            throw SecurityException(
                "PinnedTlsSocketFactory blocked non-sovereign peer IP '${connectedPeer.hostAddress}' for '${hostHint ?: originalHost.orEmpty()}'"
            )
        }
        if (allowedResolvedAddresses.isNotEmpty()) {
            val matchesAllowed = allowedResolvedAddresses.any { allowed ->
                allowed.address.contentEquals(connectedPeer.address)
            }
            if (!matchesAllowed) {
                runCatching { rawSocket.close() }
                throw SecurityException(
                    "Blocked DNS rebinding on pinned TLS socket for '${hostHint ?: originalHost.orEmpty()}': connected IP '${connectedPeer.hostAddress}' outside verified DNS set"
                )
            }
        }
    }

    private fun wrapAndVerifyPinnedTlsSocket(
        rawSocket: Socket,
        hostHint: String?,
        port: Int,
        autoClose: Boolean
    ): Socket {
        val cleanHost = AirGapNetworkController.stripIpv6Brackets(
            (originalHost?.takeIf { it.isNotBlank() } ?: hostHint).orEmpty()
        ).trim().ifEmpty {
            rawSocket.inetAddress?.hostAddress ?: "127.0.0.1"
        }
        val wrapped = try {
            delegate.createSocket(rawSocket, cleanHost, port, autoClose)
        } catch (err: Throwable) {
            if (autoClose) runCatching { rawSocket.close() }
            throw err
        }
        if (wrapped is SSLSocket) {
            try {
                val modernProtocols = wrapped.supportedProtocols
                    ?.filter { it == "TLSv1.3" || it == "TLSv1.2" }
                    ?.toTypedArray()
                if (!modernProtocols.isNullOrEmpty()) {
                    wrapped.enabledProtocols = modernProtocols
                }
                if (PinnedInetAddressSslSocketFactory.isDnsHostnameForSni(cleanHost)) {
                    val params: SSLParameters = wrapped.sslParameters
                    params.serverNames = listOf(SNIHostName(cleanHost))
                    wrapped.sslParameters = params
                }
                wrapped.startHandshake()
                verifySessionMatchesPinOrThrow(
                    session = wrapped.session,
                    expectedPinBytes = expectedPinBytes,
                    expectedPinHex = normalizedPinSha256Hex
                )
            } catch (err: Throwable) {
                runCatching { wrapped.close() }
                throw err
            }
        }
        return wrapped
    }

    companion object {
        fun computeCertificateSha256Hex(cert: X509Certificate): String =
            MeshWireValidator.sha256Hex(cert.encoded)

        fun computeSpkiSha256Hex(cert: X509Certificate): String =
            MeshWireValidator.sha256Hex(cert.publicKey.encoded)

        fun normalizeSha256PinHexOrThrow(raw: String): String {
            val trimmed = raw.trim()
            require(trimmed.isNotEmpty()) { "Pinned TLS SHA-256 fingerprint must not be blank" }
            val strippedPrefix = when {
                trimmed.startsWith("sha256/", ignoreCase = true) -> {
                    val b64 = trimmed.substring("sha256/".length).trim()
                    val decoded = try {
                        Base64.getDecoder().decode(b64)
                    } catch (err: IllegalArgumentException) {
                        throw IllegalArgumentException("Malformed base64 TLS SHA-256 pin '$raw'", err)
                    }
                    require(decoded.size == 32 && decoded.any { it.toInt() != 0 }) {
                        "TLS SHA-256 pin must decode to 32 non-zero bytes"
                    }
                    return MeshWireValidator.encodeHex(decoded)
                }
                trimmed.startsWith("sha256:", ignoreCase = true) -> trimmed.substring("sha256:".length).trim()
                else -> trimmed
            }
            val hexCandidate = if (strippedPrefix.contains(':')) {
                val parts = strippedPrefix.split(':')
                require(parts.size == 32 && parts.all { seg -> seg.length == 2 }) {
                    "Colon-delimited TLS SHA-256 fingerprint must have 32 hex byte pairs"
                }
                parts.joinToString("")
            } else {
                strippedPrefix
            }
            val lower = hexCandidate.lowercase(Locale.US)
            val decoded = MeshWireValidator.decodeHexOrNull(lower, 32)
                ?: throw IllegalArgumentException(
                    "Pinned TLS SHA-256 fingerprint must be 64 hex characters (32 bytes), got '${raw.take(80)}'"
                )
            require(decoded.any { it.toInt() != 0 }) {
                "Pinned TLS SHA-256 fingerprint must not be all-zero"
            }
            return lower
        }

        internal fun decodeSha256PinBytesOrThrow(raw: String): ByteArray {
            val normalizedHex = normalizeSha256PinHexOrThrow(raw)
            return MeshWireValidator.decodeHexOrNull(normalizedHex, 32)
                ?: throw IllegalArgumentException("Invalid 32-byte SHA-256 pin")
        }

        internal fun verifyCertificateMatchesPinOrThrow(
            leaf: X509Certificate,
            expectedPinBytes: ByteArray,
            expectedPinHex: String
        ) {
            leaf.checkValidity()
            val certDigest = MessageDigest.getInstance("SHA-256").digest(leaf.encoded)
            val spkiDigest = MessageDigest.getInstance("SHA-256").digest(leaf.publicKey.encoded)
            val matchesCert = MessageDigest.isEqual(expectedPinBytes, certDigest)
            val matchesSpki = MessageDigest.isEqual(expectedPinBytes, spkiDigest)
            if (!matchesCert && !matchesSpki) {
                throw CertificateException(
                    "Desktop LAN TLS SHA-256 pin mismatch: expected $expectedPinHex, " +
                        "got cert=${MeshWireValidator.encodeHex(certDigest)} / spki=${MeshWireValidator.encodeHex(spkiDigest)}"
                )
            }
        }

        internal fun verifySessionMatchesPinOrThrow(
            session: javax.net.ssl.SSLSession,
            expectedPinBytes: ByteArray,
            expectedPinHex: String
        ) {
            val peerCerts = try {
                session.peerCertificates
            } catch (err: SSLPeerUnverifiedException) {
                throw err
            }
            val leaf = peerCerts.firstOrNull() as? X509Certificate
                ?: throw SSLPeerUnverifiedException("TLS session did not present an X.509 leaf certificate")
            try {
                verifyCertificateMatchesPinOrThrow(leaf, expectedPinBytes, expectedPinHex)
            } catch (certErr: CertificateException) {
                throw SSLPeerUnverifiedException(certErr.message ?: "TLS pin verification failed").apply {
                    initCause(certErr)
                }
            }
        }

        internal fun isAllowedSovereignTlsHost(host: String): Boolean {
            val clean = AirGapNetworkController.stripIpv6Brackets(host).trim().lowercase(Locale.US)
            if (clean.isEmpty()) return false
            if (AirGapNetworkController.isAllowedSovereignMeshIpLiteral(clean)) return true
            if (clean == "localhost") return true
            return (clean.endsWith(".local") || clean.endsWith(".lan") || clean.endsWith(".ts.net")) &&
                !clean.startsWith(".") &&
                !clean.contains("..")
        }

        fun installOnConnection(
            conn: HttpsURLConnection,
            pinnedSha256Fingerprint: String,
            originalHost: String? = null,
            pinnedAddress: InetAddress? = null,
            allowedResolvedAddresses: List<InetAddress> =
                if (pinnedAddress != null) listOf(pinnedAddress) else emptyList(),
            connectTimeoutMs: Int = 10_000,
            enforceSovereignMeshIpBoundary: Boolean = true
        ): PinnedTlsSocketFactory {
            val cleanHost = AirGapNetworkController.stripIpv6Brackets(
                (originalHost?.takeIf { it.isNotBlank() } ?: conn.url?.host).orEmpty()
            ).trim()
            val factory = PinnedTlsSocketFactory(
                pinnedSha256Fingerprint = pinnedSha256Fingerprint,
                originalHost = cleanHost.ifEmpty { null },
                pinnedAddress = pinnedAddress,
                allowedResolvedAddresses = allowedResolvedAddresses,
                connectTimeoutMs = connectTimeoutMs,
                enforceSovereignMeshIpBoundary = enforceSovereignMeshIpBoundary
            )
            val expectedPinBytes = factory.expectedPinBytes
            val expectedPinHex = factory.normalizedPinSha256Hex
            conn.sslSocketFactory = factory
            conn.setHostnameVerifier { sessionHost, session ->
                val targetHost = cleanHost.ifEmpty {
                    AirGapNetworkController.stripIpv6Brackets(sessionHost.orEmpty()).trim()
                }
                if (enforceSovereignMeshIpBoundary && !isAllowedSovereignTlsHost(targetHost)) {
                    return@setHostnameVerifier false
                }
                try {
                    verifySessionMatchesPinOrThrow(session, expectedPinBytes, expectedPinHex)
                    true
                } catch (_: Throwable) {
                    false
                }
            }
            return factory
        }
    }
}

/**
 * Unified network gatekeeper managing ALL GGUF model downloads and ALL `DeviceMeshHub` HTTP
 * `pair` / `poll` / `decide` requests (`P0 #4`):
 * - Tracks every active `HttpURLConnection` + coroutine `Job`
 * - Atomically cancels & disconnects all active tasks when Air-Gap Hard Lock turns ON, calls
 *   `cancelOperation(0L)`, and awaits quiescence (`activeTaskCount == 0`)
 * - Resolves hostnames via `InetAddress.getAllByName` (injectable for tests), verifying EVERY
 *   resolved IPv4/IPv6 is loopback, RFC-1918, ULA/link-local (excluding cloud IMDS), or Tailscale
 *   `100.64/10` excluding `100.100.100.200`
 * - Pins TCP connections directly to the verified literal IP with `instanceFollowRedirects = false`
 *   (hard-blocking all `3xx` redirects) and enforces a `1 MiB` (`1_048_576` byte) cap on mesh responses
 * - Records measured socket TX/RX/blocked outcomes into `PrivacyLedger` via `recordNetworkOutcome`
 */
class AirGapNetworkController(
    initiallyHardLocked: Boolean = true,
    private val dnsResolver: (String) -> Array<InetAddress> = { host -> InetAddress.getAllByName(host) },
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val connectionOpener: (URL) -> HttpURLConnection = { url -> url.openConnection() as HttpURLConnection }
) {
    class ManagedTaskHandle internal constructor(
        val taskId: Long,
        val purpose: String,
        val url: String,
        internal val job: Job?,
        internal val onCancelHook: (() -> Unit)? = null
    ) {
        internal val connectionRef = AtomicReference<HttpURLConnection?>(null)
        val cancelledByHardLock = AtomicBoolean(false)

        fun attachConnection(conn: HttpURLConnection) {
            connectionRef.set(conn)
            if (cancelledByHardLock.get()) {
                disconnectQuietly(conn)
            }
        }

        internal fun cancelForHardLock() {
            cancelledByHardLock.set(true)
            connectionRef.getAndSet(null)?.let { disconnectQuietly(it) }
            runCatching { onCancelHook?.invoke() }
            job?.cancel(CancellationException("Cancelled by Air-Gap Hard Lock"))
        }

        companion object {
            internal fun disconnectQuietly(conn: HttpURLConnection) {
                runCatching { conn.inputStream?.close() }
                runCatching { conn.errorStream?.close() }
                runCatching { conn.disconnect() }
            }
        }
    }

    private val stateLock = ReentrantLock()
    private var hardLocked: Boolean = initiallyHardLocked
    private var nextTaskId: Long = 1L
    private val activeTasks = LinkedHashMap<Long, ManagedTaskHandle>()
    private val quiescenceWaiters = mutableListOf<Continuation<Unit>>()

    private var lanTxBytes: Long = 0L
    private var lanRxBytes: Long = 0L
    private var modelDownloadRxBytes: Long = 0L
    private var blockedRequests: Long = 0L
    private var cancelledTasks: Long = 0L
    private var ledgerDegradedFlag: Boolean = false
    private val pinnedTlsFingerprints = LinkedHashMap<String, String>()

    private var boundMeshBridge: MeshCoreBridge? = null
    private var outcomeListener: ((NetworkSocketOutcome) -> Unit)? = null

    private val _telemetryFlow = MutableStateFlow(
        AirGapSocketTelemetry(hardLocked = initiallyHardLocked)
    )
    val telemetryFlow: StateFlow<AirGapSocketTelemetry> = _telemetryFlow.asStateFlow()

    val isHardLocked: Boolean
        get() = stateLock.withLock { hardLocked }

    val ledgerDegraded: Boolean
        get() = stateLock.withLock { ledgerDegradedFlag || (boundMeshBridge?.ledgerDegraded == true) }

    val activeTaskCount: Int
        get() = stateLock.withLock { activeTasks.size }

    val telemetrySnapshot: AirGapSocketTelemetry
        get() = stateLock.withLock { snapshotLocked() }

    val hasCoreBridgeBound: Boolean
        get() = stateLock.withLock { boundMeshBridge != null }

    internal fun isBoundToBridge(target: MeshCoreBridge): Boolean =
        stateLock.withLock { boundMeshBridge === target }

    fun resolveDnsAddresses(host: String): Array<InetAddress> = dnsResolver(host)

    fun pinMeshTlsFingerprint(endpointOrHost: String, sha256Fingerprint: String?) {
        val key = normalizeTlsPinEndpointKey(endpointOrHost)
        val normalizedPin = sha256Fingerprint?.trim()?.takeIf { it.isNotEmpty() }?.let {
            PinnedTlsSocketFactory.normalizeSha256PinHexOrThrow(it)
        }
        stateLock.withLock {
            if (normalizedPin == null) {
                pinnedTlsFingerprints.remove(key)
            } else {
                pinnedTlsFingerprints[key] = normalizedPin
            }
        }
    }

    fun lookupPinnedTlsFingerprint(urlOrEndpoint: String): String? {
        val key = normalizeTlsPinEndpointKey(urlOrEndpoint)
        if (key.isEmpty()) return null
        return stateLock.withLock { pinnedTlsFingerprints[key] }
    }

    private fun normalizeTlsPinEndpointKey(rawUrlOrHost: String): String {
        val trimmed = rawUrlOrHost.trim()
        if (trimmed.isEmpty()) return ""
        val parsed = runCatching { URI(trimmed) }.getOrNull()
        if (parsed != null && !parsed.host.isNullOrBlank()) {
            val scheme = (parsed.scheme ?: "https").lowercase(Locale.US)
            val cleanHost = stripIpv6Brackets(parsed.host).trim().lowercase(Locale.US)
            val portPart = if (parsed.port > 0) ":${parsed.port}" else ""
            return "$scheme://$cleanHost$portPart"
        }
        return stripIpv6Brackets(trimmed).trim().lowercase(Locale.US)
    }

    fun bindCoreBridge(
        bridge: MeshCoreBridge?,
        onOutcome: ((NetworkSocketOutcome) -> Unit)? = null
    ) {
        stateLock.withLock {
            boundMeshBridge = bridge
            if (onOutcome != null) {
                outcomeListener = onOutcome
            }
        }
    }

    internal fun currentBoundSubstrateClient(): SelfwareSubstrateClient? = stateLock.withLock {
        boundMeshBridge as? SelfwareSubstrateClient
    }

    /**
     * Synchronously updates Air-Gap Hard Lock state. When `locked == true`, atomically disconnects
     * and cancels every active download & mesh HTTP task and invokes `cancelOperation(0L)` on the native bridge.
     */
    fun setHardLocked(locked: Boolean) {
        val tasksToCancel: List<ManagedTaskHandle>
        val bridgeToCancel: MeshCoreBridge?
        val boundClient: SelfwareSubstrateClient?
        val wasLocked: Boolean
        stateLock.withLock {
            wasLocked = hardLocked
            hardLocked = locked
            boundClient = boundMeshBridge as? SelfwareSubstrateClient
            if (locked) {
                bridgeToCancel = boundMeshBridge
                tasksToCancel = activeTasks.values.toList()
                cancelledTasks += tasksToCancel.size.toLong()
            } else {
                bridgeToCancel = null
                tasksToCancel = emptyList()
            }
            publishSnapshotLocked()
        }

        if (locked) {
            runCatching { bridgeToCancel?.cancelOperation(0L) }
            tasksToCancel.forEach { it.cancelForHardLock() }
            val needsBaselineAnchor =
                tasksToCancel.isEmpty() && (!wasLocked || boundClient?.currentAirGapLockBaselineUidTx() == null)
            val lockOutcome = NetworkSocketOutcome(
                purpose = "air_gap_hard_lock",
                url = "selfware://airgap/lock",
                method = "LOCK",
                txBytes = 0L,
                rxBytes = 0L,
                blocked = false,
                hardLocked = true,
                estimatedHeaderTxBytes = 0L,
                measuredBodyTxBytes = 0L,
                txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
            )
            if (SelfwareCoreJni.isWitnessRunningOnMainUiThread()) {
                kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + Dispatchers.IO).launch {
                    if (needsBaselineAnchor) {
                        runCatching { boundClient?.engageAirGapHardLockBaseline() }
                    }
                    emitOutcome(lockOutcome)
                }
            } else {
                if (needsBaselineAnchor) {
                    runCatching { boundClient?.engageAirGapHardLockBaseline() }
                }
                emitOutcome(lockOutcome)
            }
        } else {
            runCatching { boundClient?.clearAirGapHardLockBaseline() }
        }
    }

    fun unlockPrivateLanWindow() {
        setHardLocked(false)
    }

    /**
     * Atomically engages Air-Gap Hard Lock, cancels all active download & mesh tasks, invokes
     * `cancelOperation(0L)`, suspends until `activeTaskCount == 0` (`P0 #4`), and anchors the
     * post-quiescence `TrafficStats` UID TX baseline on `Dispatchers.IO` (`P2 #4`).
     */
    suspend fun engageHardLock() {
        val wasLockedBefore = stateLock.withLock { hardLocked }
        withContext(Dispatchers.IO) {
            setHardLocked(true)
            awaitQuiescence()
            val boundClient = stateLock.withLock { boundMeshBridge as? SelfwareSubstrateClient }
            if (!wasLockedBefore || boundClient?.currentAirGapLockBaselineUidTx() == null) {
                runCatching { boundClient?.engageAirGapHardLockBaseline() }
            }
        }
    }

    /** Suspends until `activeTaskCount == 0`. */
    suspend fun awaitQuiescence() {
        suspendCancellableCoroutine { cont ->
            val immediate = stateLock.withLock {
                if (activeTasks.isEmpty()) {
                    true
                } else {
                    quiescenceWaiters.add(cont)
                    false
                }
            }
            if (immediate) {
                cont.resume(Unit)
            } else {
                cont.invokeOnCancellation {
                    stateLock.withLock { quiescenceWaiters.remove(cont) }
                }
            }
        }
    }

    /**
     * Registers a managed coroutine/network task for deterministic Hard Lock cancellation tracking.
     * Throws [AirGapNetworkException.HardLockEngaged] immediately if Hard Lock is active.
     */
    fun registerManagedTask(
        purpose: String,
        url: String,
        job: Job? = null,
        onCancelHook: (() -> Unit)? = null
    ): ManagedTaskHandle {
        val blockedNow = stateLock.withLock {
            if (hardLocked) {
                blockedRequests += 1L
                publishSnapshotLocked()
                null
            } else {
                val id = nextTaskId++
                val handle = ManagedTaskHandle(id, purpose, url, job, onCancelHook)
                activeTasks[id] = handle
                publishSnapshotLocked()
                handle
            }
        }
        if (blockedNow == null) {
            emitOutcome(
                NetworkSocketOutcome(
                    purpose = purpose,
                    url = url,
                    method = "LOCK_CHECK",
                    txBytes = 0L,
                    rxBytes = 0L,
                    blocked = true,
                    blockReason = "air_gap_hard_locked",
                    hardLocked = true,
                    estimatedHeaderTxBytes = 0L,
                    measuredBodyTxBytes = 0L,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
                )
            )
            throw AirGapNetworkException.HardLockEngaged()
        }
        return blockedNow
    }

    fun unregisterManagedTask(handle: ManagedTaskHandle) {
        val waitersToResume: List<Continuation<Unit>> = stateLock.withLock {
            activeTasks.remove(handle.taskId)
            publishSnapshotLocked()
            if (activeTasks.isEmpty() && quiescenceWaiters.isNotEmpty()) {
                val copy = quiescenceWaiters.toList()
                quiescenceWaiters.clear()
                copy
            } else {
                emptyList()
            }
        }
        waitersToResume.forEach { waiter ->
            runCatching { waiter.resume(Unit) }
        }
    }

    /**
     * Validates `rawUrl`, resolves every IPv4/IPv6 record via `dnsResolver`, verifies EVERY record
     * is inside the sovereign loopback/RFC-1918/ULA/Tailscale boundary, and rewrites the socket target
     * URL directly to the verified literal IP with `Host` preserved (`P0 #4`).
     */
    fun resolveAndPinMeshUrl(rawUrl: String, allowTailnet: Boolean = false): PinnedMeshEndpoint {
        val uri = try {
            URI(rawUrl.trim())
        } catch (err: Exception) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, err.message ?: "Malformed URI")
        }
        val scheme = uri.scheme?.lowercase(Locale.US)
            ?: throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Missing scheme")
        if (scheme != "http" && scheme != "https") {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Scheme must be http or https")
        }
        if (uri.rawUserInfo != null || uri.userInfo != null) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Embedded credentials forbidden")
        }
        if (uri.rawFragment != null) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "URI fragments forbidden")
        }
        val rawHost = uri.host
            ?: throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Missing host")
        if (uri.port > 65535 || uri.port == 0) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Invalid port ${uri.port}")
        }

        val cleanHost = stripIpv6Brackets(rawHost).trim()
        if (cleanHost.isEmpty()) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Empty host")
        }
        val lowerTrimmedDots = cleanHost.lowercase(Locale.US).trimEnd('.')
        if (!allowTailnet && (lowerTrimmedDots == "ts.net" || lowerTrimmedDots.endsWith(".ts.net"))) {
            throw AirGapNetworkException.InvalidEndpointUrl(
                rawUrl,
                "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
            )
        }

        val formattedOriginalHost = if (cleanHost.contains(':')) "[$cleanHost]" else cleanHost
        val hostHeader = if (uri.port > 0) "$formattedOriginalHost:${uri.port}" else formattedOriginalHost

        // Check whether cleanHost is already an IP literal or an allowed sovereign hostname.
        val literalAddr = parseStrictIpLiteralOrNull(cleanHost)
        val resolvedAddresses: Array<InetAddress> = if (literalAddr != null) {
            if (!isAllowedSovereignMeshAddress(literalAddr)) {
                throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, cleanHost)
            }
            if (!allowTailnet && isTailscaleCgnatAddress(literalAddr)) {
                throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, cleanHost)
            }
            arrayOf(literalAddr)
        } else {
            // Reject tricky octal/hex/shortened numeric IPv4 forms before DNS lookup!
            if (looksLikeNonCanonicalNumericHost(cleanHost)) {
                throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, cleanHost)
            }
            val lower = cleanHost.lowercase(Locale.US)
            val allowedHostname = lower == "localhost" ||
                ((lower.endsWith(".local") || lower.endsWith(".lan") || lower.endsWith(".ts.net")) &&
                    !lower.startsWith(".") &&
                    !lower.contains(".."))
            if (!allowedHostname) {
                throw AirGapNetworkException.InvalidEndpointUrl(
                    rawUrl,
                    "Hostname '$cleanHost' is outside sovereign localhost/.local/.lan/.ts.net boundary"
                )
            }
            try {
                dnsResolver(cleanHost)
            } catch (err: Exception) {
                throw AirGapNetworkException.DnsResolutionBlocked(cleanHost, err.message ?: "Resolution failed")
            }
        }

        if (resolvedAddresses.isEmpty()) {
            throw AirGapNetworkException.DnsResolutionBlocked(cleanHost, "Zero IPv4/IPv6 addresses returned")
        }
        for (addr in resolvedAddresses) {
            if (!isAllowedSovereignMeshAddress(addr)) {
                val ipStr = formatCanonicalIpLiteral(addr)
                throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, ipStr)
            }
            if (!allowTailnet && isTailscaleCgnatAddress(addr)) {
                val ipStr = formatCanonicalIpLiteral(addr)
                throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, ipStr)
            }
        }

        val primaryAddr = resolvedAddresses[0]
        val primaryIp = formatCanonicalIpLiteral(primaryAddr)
        val pinnedHostLiteral = if (primaryIp.contains(':')) "[$primaryIp]" else primaryIp
        // For HTTPS, NEVER replace the hostname in the URL with a raw IP literal (`P1 #5`);
        // preserve `formattedOriginalHost` in the URL and pin TCP via PinnedInetAddressSslSocketFactory.
        val urlHost = if (scheme == "https") formattedOriginalHost else pinnedHostLiteral
        val targetUri = URI(
            scheme,
            null,
            urlHost,
            uri.port,
            uri.rawPath?.ifEmpty { "/" } ?: "/",
            uri.rawQuery,
            null
        )
        return PinnedMeshEndpoint(
            pinnedUrl = URL(targetUri.toASCIIString()),
            originalHost = cleanHost,
            hostHeader = hostHeader,
            resolvedIp = primaryIp,
            pinnedAddress = primaryAddr,
            allResolvedAddresses = resolvedAddresses.toList()
        )
    }

    /**
     * Executes a sovereign mesh HTTP request (`POST /api/mesh/pair`, `GET /api/mesh/approvals`,
     * `POST /api/mesh/approvals/{id}/decide`) with `0` redirects permitted, TLS SNI preserved,
     * single-source byte accounting, a strict `1 MiB` response cap, and automatic Hard-Lock cancellation.
     */
    suspend fun performMeshRequest(
        url: String,
        method: String,
        headers: Map<String, String> = emptyMap(),
        bodyUtf8: String? = null,
        purpose: String,
        connectTimeoutMs: Int = 5_000,
        readTimeoutMs: Int = 12_000,
        maxResponseBytes: Int = MAX_MESH_RESPONSE_BYTES,
        tlsFingerprintSha256Hex: String? = null,
        emitOutcomeOnHttp2xx: Boolean = true,
        allowTailnet: Boolean = false
    ): AirGapHttpResponse {
        val currentJob = currentCoroutineContext()[Job]
        if (isHardLocked) {
            recordBlockedOutcome(purpose, url, method, "air_gap_hard_locked", hardLocked = true)
            throw AirGapNetworkException.HardLockEngaged()
        }

        val pinned = try {
            withContext(ioDispatcher) { resolveAndPinMeshUrl(url, allowTailnet = allowTailnet) }
        } catch (err: AirGapNetworkException) {
            recordBlockedOutcome(
                purpose = purpose,
                url = url,
                method = method,
                reason = err.message ?: "mesh_url_blocked",
                hardLocked = false
            )
            throw err
        }

        val taskHandle = registerManagedTask(purpose = purpose, url = url, job = currentJob)
        return try {
            withContext(ioDispatcher) {
                currentCoroutineContext().ensureActive()
                val effectiveCap = maxResponseBytes.coerceIn(1, MAX_MESH_RESPONSE_BYTES)
                val bodyBytes = bodyUtf8?.toByteArray(StandardCharsets.UTF_8)
                val conn = connectionOpener(pinned.pinnedUrl)
                taskHandle.attachConnection(conn)

                conn.instanceFollowRedirects = false
                conn.connectTimeout = connectTimeoutMs
                conn.readTimeout = readTimeoutMs
                conn.useCaches = false
                conn.requestMethod = method.uppercase(Locale.US)
                conn.setRequestProperty("Host", pinned.hostHeader)
                conn.setRequestProperty("Accept", "application/json")
                conn.setRequestProperty("Connection", "close")
                for ((k, v) in headers) {
                    conn.setRequestProperty(k, v)
                }

                val effectiveTlsPin = tlsFingerprintSha256Hex?.trim()?.takeIf { it.isNotEmpty() }
                    ?: lookupPinnedTlsFingerprint(url)
                if (conn is HttpsURLConnection && pinned.pinnedAddress != null) {
                    if (effectiveTlsPin != null) {
                        PinnedTlsSocketFactory.installOnConnection(
                            conn = conn,
                            pinnedSha256Fingerprint = effectiveTlsPin,
                            originalHost = pinned.originalHost,
                            pinnedAddress = pinned.pinnedAddress,
                            allowedResolvedAddresses = pinned.allResolvedAddresses,
                            connectTimeoutMs = connectTimeoutMs
                        )
                    } else {
                        PinnedInetAddressSslSocketFactory.installOnConnection(
                            conn = conn,
                            originalHost = pinned.originalHost,
                            pinnedAddress = pinned.pinnedAddress,
                            allowedResolvedAddresses = pinned.allResolvedAddresses,
                            connectTimeoutMs = connectTimeoutMs
                        )
                    }
                }

                val headerEstimate = (
                    headers.entries.sumOf { it.key.length + it.value.length + 4 } +
                        pinned.hostHeader.length + 64
                    ).toLong().coerceAtLeast(0L)
                var estimatedHeaderTx = 0L
                var measuredBodyTx = 0L
                var outcomeEmitted = false

                fun emitSingleSocketOutcome(
                    statusCode: Int? = null,
                    rxBytes: Long = 0L,
                    blocked: Boolean = false,
                    blockReason: String? = null,
                    hardLockedFlag: Boolean = false
                ) {
                    if (outcomeEmitted) return
                    outcomeEmitted = true
                    val totalTx = estimatedHeaderTx + measuredBodyTx
                    val basis = if (totalTx == 0L && rxBytes == 0L) {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
                    } else {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    }
                    emitOutcome(
                        NetworkSocketOutcome(
                            purpose = purpose,
                            url = url,
                            resolvedIp = pinned.resolvedIp,
                            method = method,
                            statusCode = statusCode,
                            txBytes = totalTx,
                            rxBytes = rxBytes,
                            blocked = blocked,
                            blockReason = blockReason,
                            hardLocked = hardLockedFlag,
                            estimatedHeaderTxBytes = estimatedHeaderTx,
                            measuredBodyTxBytes = measuredBodyTx,
                            txAccountingBasis = basis
                        )
                    )
                }

                try {
                    if (bodyBytes != null) {
                        conn.doOutput = true
                        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                        conn.setFixedLengthStreamingMode(bodyBytes.size)
                        conn.outputStream.use { out ->
                            out.write(bodyBytes)
                            out.flush()
                        }
                        estimatedHeaderTx = headerEstimate
                        measuredBodyTx = bodyBytes.size.toLong()
                    }

                    if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                        throw AirGapNetworkException.CancelledByHardLock()
                    }

                    val statusCode = conn.responseCode
                    if (estimatedHeaderTx == 0L) {
                        estimatedHeaderTx = headerEstimate
                    }
                    if (statusCode in 300..399 || !conn.getHeaderField("Location").isNullOrBlank()) {
                        emitSingleSocketOutcome(
                            statusCode = statusCode,
                            rxBytes = 0L,
                            blocked = true,
                            blockReason = "redirect_blocked_$statusCode",
                            hardLockedFlag = false
                        )
                        bumpBlockedCounter()
                        throw AirGapNetworkException.RedirectBlocked(statusCode)
                    }

                    val contentLen = conn.contentLengthLong
                    if (contentLen > effectiveCap.toLong()) {
                        emitSingleSocketOutcome(
                            statusCode = statusCode,
                            rxBytes = 0L,
                            blocked = true,
                            blockReason = "mesh_response_exceeded_1mib_cap",
                            hardLockedFlag = false
                        )
                        bumpBlockedCounter()
                        throw AirGapNetworkException.ResponseTooLarge(effectiveCap)
                    }

                    val stream = if (statusCode in 200..299) conn.inputStream else (conn.errorStream ?: conn.inputStream)
                    val outBuf = ByteArrayOutputStream()
                    if (stream != null) {
                        stream.use { input ->
                            val chunk = ByteArray(8 * 1024)
                            while (true) {
                                if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                                    throw AirGapNetworkException.CancelledByHardLock()
                                }
                                val n = input.read(chunk)
                                if (n < 0) break
                                if (n == 0) continue
                                if (outBuf.size() + n > effectiveCap) {
                                    emitSingleSocketOutcome(
                                        statusCode = statusCode,
                                        rxBytes = outBuf.size().toLong(),
                                        blocked = true,
                                        blockReason = "mesh_response_exceeded_1mib_cap",
                                        hardLockedFlag = false
                                    )
                                    bumpBlockedCounter()
                                    throw AirGapNetworkException.ResponseTooLarge(effectiveCap)
                                }
                                outBuf.write(chunk, 0, n)
                            }
                        }
                    }

                    if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                        throw AirGapNetworkException.CancelledByHardLock()
                    }

                    val responseBytes = outBuf.toByteArray()
                    val respHeaders = mutableMapOf<String, String>()
                    conn.headerFields?.forEach { (k, values) ->
                        if (k != null && !values.isNullOrEmpty()) {
                            respHeaders[k.lowercase(Locale.US)] = values.joinToString(", ")
                        }
                    }

                    val totalTx = estimatedHeaderTx + measuredBodyTx
                    if (emitOutcomeOnHttp2xx || statusCode !in 200..299) {
                        emitSingleSocketOutcome(
                            statusCode = statusCode,
                            rxBytes = responseBytes.size.toLong(),
                            blocked = false,
                            hardLockedFlag = false
                        )
                    } else {
                        outcomeEmitted = true
                    }

                    AirGapHttpResponse(
                        statusCode = statusCode,
                        headers = respHeaders,
                        bodyBytes = responseBytes,
                        resolvedIp = pinned.resolvedIp,
                        txBytes = totalTx,
                        rxBytes = responseBytes.size.toLong(),
                        estimatedHeaderTxBytes = estimatedHeaderTx,
                        measuredBodyTxBytes = measuredBodyTx
                    )
                } catch (err: Throwable) {
                    if (err is PrivacyLedgerOutcomeException || err is NativeBridgeFatalException) {
                        throw err
                    }
                    if (taskHandle.cancelledByHardLock.get() || isHardLocked || err is AirGapNetworkException.CancelledByHardLock) {
                        emitSingleSocketOutcome(
                            rxBytes = 0L,
                            blocked = true,
                            blockReason = "cancelled_by_hard_lock",
                            hardLockedFlag = true
                        )
                        throw AirGapNetworkException.CancelledByHardLock()
                    }
                    if (err !is AirGapNetworkException) {
                        emitSingleSocketOutcome(
                            rxBytes = 0L,
                            blocked = false,
                            blockReason = err.message ?: "socket_io_error",
                            hardLockedFlag = false
                        )
                    }
                    throw err
                } finally {
                    ManagedTaskHandle.disconnectQuietly(conn)
                }
            }
        } finally {
            unregisterManagedTask(taskHandle)
        }
    }

    /**
     * Streams a pinned HTTPS HuggingFace `.gguf` download (`P0 #3` & `P0 #4`):
     * - Manual redirect loop (`instanceFollowRedirects = false`, `maxHops = 3`) over HTTPS only (`301`/`302`/`303`/`307`/`308`)
     * - Validates every hop's `Location` URL is `https://` on an allowlisted HF host (`huggingface.co`, `*.hf.co`, `*.huggingface.co`, `cas-bridge.xethub.hf.co`)
     * - Strips auth/cookie headers across host transitions
     * - Re-verifies Air-Gap Hard Lock is NOT active before opening each hop
     * - Validates all DNS-resolved `InetAddress`es on every hop are global unicast (rejecting loopback, RFC-1918, link-local, multicast, CGNAT, ULA)
     * - Preserves original hostname in `HttpsURLConnection` with [PinnedInetAddressSslSocketFactory] so TLS SNI + X.509 hostname verification succeed
     * - Enforces exact pinned [expectedSizeBytes] ceiling while streaming to `.part` (aborting & deleting `.part` immediately on oversize or length mismatch).
     */
    suspend fun downloadPinnedModelToFile(
        modelId: String,
        downloadUrl: String,
        partFile: File,
        fallbackApproxBytes: Long,
        allowControlledHuggingFaceCdnRedirect: Boolean = false,
        expectedSizeBytes: Long = 0L,
        requestHeaders: Map<String, String> = emptyMap(),
        maxHops: Int = MAX_HUGGING_FACE_REDIRECT_HOPS,
        onProgress: (downloadedBytes: Long, totalBytes: Long) -> Unit
    ) {
        val currentJob = currentCoroutineContext()[Job]
        if (isHardLocked) {
            recordBlockedOutcome("verified_model_download", downloadUrl, "GET", "air_gap_hard_locked", hardLocked = true)
            throw AirGapNetworkException.HardLockEngaged()
        }
        if (!isAllowedModelDownloadUrl(downloadUrl)) {
            recordBlockedOutcome("verified_model_download", downloadUrl, "GET", "unpinned_model_download_url", hardLocked = false)
            throw AirGapNetworkException.UnpinnedModelDownloadUrl(downloadUrl)
        }

        val taskHandle = registerManagedTask(
            purpose = "verified_model_download:$modelId",
            url = downloadUrl,
            job = currentJob
        )
        var rxThisSession = 0L
        var estimatedHeaderTx = 0L
        var outcomeEmitted = false
        var lastResolvedIp: String? = null

        fun emitSingleDownloadOutcome(
            urlForOutcome: String = downloadUrl,
            statusCode: Int? = null,
            blocked: Boolean = false,
            blockReason: String? = null,
            hardLockedFlag: Boolean = false
        ) {
            if (outcomeEmitted) return
            outcomeEmitted = true
            val basis = if (estimatedHeaderTx == 0L && rxThisSession == 0L) {
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
            } else {
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
            }
            emitOutcome(
                NetworkSocketOutcome(
                    purpose = "verified_model_download",
                    url = urlForOutcome,
                    resolvedIp = lastResolvedIp,
                    method = "GET",
                    statusCode = statusCode,
                    txBytes = estimatedHeaderTx,
                    rxBytes = rxThisSession,
                    blocked = blocked,
                    blockReason = blockReason,
                    hardLocked = hardLockedFlag,
                    estimatedHeaderTxBytes = estimatedHeaderTx,
                    measuredBodyTxBytes = 0L,
                    txAccountingBasis = basis
                )
            )
        }

        try {
            withContext(ioDispatcher) {
                currentCoroutineContext().ensureActive()
                if (expectedSizeBytes > 0L && partFile.exists() && partFile.length() > expectedSizeBytes) {
                    runCatching { partFile.delete() }
                }
                val existingBytes = if (partFile.exists()) partFile.length() else 0L
                var currentTargetUrl = URL(downloadUrl)
                var activeHeaders = requestHeaders.toMap()
                var hops = 0
                val effectiveMaxHops = maxHops.coerceIn(0, MAX_HUGGING_FACE_REDIRECT_HOPS)
                var conn: HttpURLConnection? = null
                try {
                    while (true) {
                        currentCoroutineContext().ensureActive()
                        if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                            throw AirGapNetworkException.CancelledByHardLock()
                        }
                        val hopHost = stripIpv6Brackets(currentTargetUrl.host ?: "").trim()
                        if (hopHost.isEmpty() || !isAllowedHuggingFaceRedirectHost(hopHost)) {
                            bumpBlockedCounter()
                            emitSingleDownloadOutcome(
                                urlForOutcome = currentTargetUrl.toString(),
                                blocked = true,
                                blockReason = "untrusted_redirect_host"
                            )
                            throw AirGapNetworkException.InvalidEndpointUrl(
                                currentTargetUrl.toString(),
                                "Host '$hopHost' is not an allowlisted Hugging Face download host"
                            )
                        }
                        val resolvedHopAddresses = try {
                            validateAllResolvedGlobalUnicastOrThrow(hopHost) { h -> dnsResolver(h) }
                        } catch (err: AirGapNetworkException) {
                            bumpBlockedCounter()
                            emitSingleDownloadOutcome(
                                urlForOutcome = currentTargetUrl.toString(),
                                blocked = true,
                                blockReason = err.message ?: "disallowed_wan_dns"
                            )
                            throw err
                        }
                        lastResolvedIp = formatCanonicalIpLiteral(resolvedHopAddresses.first())

                        if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                            throw AirGapNetworkException.CancelledByHardLock()
                        }

                        val opened = connectionOpener(currentTargetUrl)
                        conn = opened
                        taskHandle.attachConnection(opened)
                        opened.instanceFollowRedirects = false
                        opened.connectTimeout = 15_000
                        opened.readTimeout = 30_000
                        opened.useCaches = false
                        opened.requestMethod = "GET"
                        opened.setRequestProperty("User-Agent", "SelfwareSubstrateAndroid/1.0")
                        for ((k, v) in activeHeaders) {
                            opened.setRequestProperty(k, v)
                        }
                        if (existingBytes > 0L) {
                            opened.setRequestProperty("Range", "bytes=$existingBytes-")
                        }
                        if (opened is HttpsURLConnection) {
                            PinnedInetAddressSslSocketFactory.installOnConnection(
                                conn = opened,
                                originalHost = hopHost,
                                pinnedAddress = resolvedHopAddresses.first(),
                                allowedResolvedAddresses = resolvedHopAddresses,
                                connectTimeoutMs = 15_000
                            )
                        }

                        val code = opened.responseCode
                        estimatedHeaderTx += 256L
                        if (code in 300..399) {
                            val location = opened.getHeaderField("Location")
                            ManagedTaskHandle.disconnectQuietly(opened)
                            conn = null
                            if (!allowControlledHuggingFaceCdnRedirect ||
                                code !in VALIDATED_HF_REDIRECT_STATUS_CODES ||
                                location.isNullOrBlank() ||
                                hops >= effectiveMaxHops
                            ) {
                                bumpBlockedCounter()
                                emitSingleDownloadOutcome(
                                    urlForOutcome = currentTargetUrl.toString(),
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "redirect_blocked_$code"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            val resolvedRedirect = try {
                                currentTargetUrl.toURI().resolve(location.trim()).toString()
                            } catch (err: Exception) {
                                bumpBlockedCounter()
                                emitSingleDownloadOutcome(
                                    urlForOutcome = location,
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "malformed_redirect_location"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            if (!isAllowedHuggingFaceCdnRedirectUrl(resolvedRedirect)) {
                                bumpBlockedCounter()
                                emitSingleDownloadOutcome(
                                    urlForOutcome = resolvedRedirect,
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "untrusted_redirect_host"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            val nextUrl = URL(resolvedRedirect)
                            activeHeaders = sanitizeHeadersAcrossHostTransition(
                                headers = activeHeaders,
                                previousHost = hopHost,
                                nextHost = nextUrl.host.orEmpty()
                            )
                            currentTargetUrl = nextUrl
                            hops += 1
                            continue
                        }
                        break
                    }

                    val activeConn = conn ?: error("Download connection was not initialized")
                    val code = activeConn.responseCode
                    val append = code == HttpURLConnection.HTTP_PARTIAL && existingBytes > 0L
                    if (code != HttpURLConnection.HTTP_OK &&
                        code != HttpURLConnection.HTTP_PARTIAL &&
                        code != 416
                    ) {
                        throw IllegalStateException("HTTP $code from model host")
                    }

                    if (code != 416) {
                        val rawContentLen = activeConn.contentLengthLong
                        if (expectedSizeBytes > 0L && rawContentLen > 0L) {
                            val projectedTotal = if (append) existingBytes + rawContentLen else rawContentLen
                            if (projectedTotal != expectedSizeBytes) {
                                runCatching { partFile.delete() }
                                throw IOException(
                                    "Pinned model size mismatch: HTTP Content-Length projected $projectedTotal B != expectedSizeBytes $expectedSizeBytes B"
                                )
                            }
                        }
                        val contentLen = rawContentLen.takeIf { it > 0L }
                            ?: expectedSizeBytes.takeIf { it > 0L }
                            ?: fallbackApproxBytes
                        val totalBytes = if (expectedSizeBytes > 0L) {
                            expectedSizeBytes
                        } else if (append) {
                            existingBytes + contentLen
                        } else {
                            contentLen
                        }
                        var written = if (append) existingBytes else 0L
                        onProgress(written, totalBytes)

                        activeConn.inputStream.use { input ->
                            FileOutputStream(partFile, append).use { out ->
                                val buf = ByteArray(64 * 1024)
                                while (true) {
                                    currentCoroutineContext().ensureActive()
                                    if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                                        throw AirGapNetworkException.CancelledByHardLock()
                                    }
                                    val n = input.read(buf)
                                    if (n < 0) break
                                    if (n == 0) continue
                                    if (expectedSizeBytes > 0L && written + n > expectedSizeBytes) {
                                        out.close()
                                        runCatching { partFile.delete() }
                                        throw IOException(
                                            "Model download exceeded pinned expectedSizeBytes ($expectedSizeBytes B); aborted and deleted .part"
                                        )
                                    }
                                    out.write(buf, 0, n)
                                    written += n
                                    rxThisSession += n
                                    onProgress(written, totalBytes)
                                }
                                out.fd.sync()
                            }
                        }
                    }

                    if (expectedSizeBytes > 0L) {
                        val finalPartLength = if (partFile.exists()) partFile.length() else -1L
                        if (finalPartLength != expectedSizeBytes) {
                            runCatching { partFile.delete() }
                            throw IOException(
                                "Final .part size ($finalPartLength B) != pinned expectedSizeBytes ($expectedSizeBytes B); deleted .part"
                            )
                        }
                    }

                    emitSingleDownloadOutcome(
                        statusCode = code,
                        blocked = false,
                        hardLockedFlag = false
                    )
                } catch (err: Throwable) {
                    if (err is PrivacyLedgerOutcomeException || err is NativeBridgeFatalException) {
                        throw err
                    }
                    if (taskHandle.cancelledByHardLock.get() || isHardLocked || err is AirGapNetworkException.CancelledByHardLock) {
                        emitSingleDownloadOutcome(
                            blocked = true,
                            blockReason = "cancelled_by_hard_lock",
                            hardLockedFlag = true
                        )
                        throw AirGapNetworkException.CancelledByHardLock()
                    }
                    if (!outcomeEmitted && err !is AirGapNetworkException) {
                        emitSingleDownloadOutcome(
                            blocked = false,
                            blockReason = err.message ?: "download_io_error",
                            hardLockedFlag = false
                        )
                    }
                    throw err
                } finally {
                    conn?.let { ManagedTaskHandle.disconnectQuietly(it) }
                }
            }
        } finally {
            unregisterManagedTask(taskHandle)
        }
    }

    fun emitOutcome(outcome: NetworkSocketOutcome) {
        val bridge: MeshCoreBridge?
        val listener: ((NetworkSocketOutcome) -> Unit)?
        stateLock.withLock {
            bridge = boundMeshBridge
            listener = outcomeListener
            val isMesh = outcome.purpose.contains("mesh") ||
                outcome.purpose.contains("lan") ||
                outcome.purpose.contains("pair") ||
                outcome.purpose.contains("approval")
            if (!outcome.blocked) {
                if (isMesh) {
                    lanTxBytes += outcome.txBytes.coerceAtLeast(0L)
                    lanRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                } else if (outcome.purpose.startsWith("verified_model_download")) {
                    modelDownloadRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                }
            }
            publishSnapshotLocked()
        }

        runCatching { listener?.invoke(outcome) }
        if (bridge != null) {
            try {
                bridge.recordNetworkOutcome(outcome)
            } catch (fatal: NativeBridgeFatalException) {
                stateLock.withLock {
                    ledgerDegradedFlag = true
                    publishSnapshotLocked()
                }
                throw fatal
            } catch (ledgerErr: PrivacyLedgerOutcomeException) {
                stateLock.withLock {
                    ledgerDegradedFlag = true
                    publishSnapshotLocked()
                }
                throw ledgerErr
            } catch (err: Throwable) {
                stateLock.withLock {
                    ledgerDegradedFlag = true
                    publishSnapshotLocked()
                }
                throw PrivacyLedgerOutcomeException(
                    errorCode = "record_network_outcome_failed",
                    message = err.message ?: "Failed recording network outcome into PrivacyLedger",
                    cause = err
                )
            }
        }
    }

    private fun bumpBlockedCounter() {
        stateLock.withLock {
            blockedRequests += 1L
            publishSnapshotLocked()
        }
    }

    internal fun recordTelemetryOnly(outcome: NetworkSocketOutcome) {
        val listener: ((NetworkSocketOutcome) -> Unit)?
        stateLock.withLock {
            listener = outcomeListener
            val isMesh = outcome.purpose.contains("mesh") ||
                outcome.purpose.contains("lan") ||
                outcome.purpose.contains("pair") ||
                outcome.purpose.contains("approval")
            if (!outcome.blocked) {
                if (isMesh) {
                    lanTxBytes += outcome.effectiveTxBytes.coerceAtLeast(0L)
                    lanRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                } else if (outcome.purpose.startsWith("verified_model_download")) {
                    modelDownloadRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                }
            }
            publishSnapshotLocked()
        }
        runCatching { listener?.invoke(outcome) }
    }

    internal fun recordPreConnectBlock(
        purpose: String,
        url: String,
        method: String,
        reason: String,
        hardLocked: Boolean
    ) {
        recordBlockedOutcome(
            purpose = purpose,
            url = url,
            method = method,
            reason = reason,
            hardLocked = hardLocked
        )
    }

    private fun recordBlockedOutcome(
        purpose: String,
        url: String,
        method: String,
        reason: String,
        hardLocked: Boolean
    ) {
        bumpBlockedCounter()
        emitOutcome(
            NetworkSocketOutcome(
                purpose = purpose,
                url = url,
                method = method,
                txBytes = 0L,
                rxBytes = 0L,
                blocked = true,
                blockReason = reason,
                hardLocked = hardLocked,
                estimatedHeaderTxBytes = 0L,
                measuredBodyTxBytes = 0L,
                txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
            )
        )
    }

    private fun snapshotLocked(): AirGapSocketTelemetry = AirGapSocketTelemetry(
        lanTxBytes = lanTxBytes,
        lanRxBytes = lanRxBytes,
        modelDownloadRxBytes = modelDownloadRxBytes,
        blockedRequests = blockedRequests,
        cancelledTasks = cancelledTasks,
        activeTaskCount = activeTasks.size,
        hardLocked = hardLocked,
        ledgerDegraded = ledgerDegradedFlag || (boundMeshBridge?.ledgerDegraded == true)
    )

    private fun publishSnapshotLocked() {
        _telemetryFlow.value = snapshotLocked()
    }

    companion object {
        const val MAX_MESH_RESPONSE_BYTES: Int = 1_048_576
        const val PINNED_HUGGING_FACE_HOST: String = "huggingface.co"
        const val PINNED_HF_XETHUB_BRIDGE_HOST: String = "cas-bridge.xethub.hf.co"
        const val MAX_HUGGING_FACE_REDIRECT_HOPS: Int = 3
        val VALIDATED_HF_REDIRECT_STATUS_CODES: Set<Int> = setOf(301, 302, 303, 307, 308)
        private val SENSITIVE_CROSS_HOST_HEADERS: Set<String> = setOf(
            "authorization",
            "proxy-authorization",
            "cookie",
            "cookie2",
            "x-api-key",
            "x-hf-token"
        )

        /** Process-wide shared controller coordinating ModelManager downloads, ControlPlane mesh requests, and PrivacyLedger Hard Lock. */
        val shared: AirGapNetworkController = AirGapNetworkController(initiallyHardLocked = true)

        fun stripIpv6Brackets(raw: String): String {
            val trimmed = raw.trim()
            return if (trimmed.startsWith("[") && trimmed.endsWith("]") && trimmed.length >= 2) {
                trimmed.substring(1, trimmed.length - 1)
            } else {
                trimmed
            }
        }

        fun isAllowedModelDownloadUrl(rawUrl: String): Boolean {
            val uri = runCatching { URI(rawUrl.trim()) }.getOrNull() ?: return false
            if (!uri.scheme.equals("https", ignoreCase = true)) return false
            if (uri.rawUserInfo != null || uri.userInfo != null) return false
            if (uri.rawFragment != null) return false
            val host = uri.host?.lowercase(Locale.US) ?: return false
            if (host != PINNED_HUGGING_FACE_HOST) return false
            val path = uri.rawPath ?: return false
            return path.endsWith(".gguf") && !path.contains("..")
        }

        fun isAllowedHuggingFaceRedirectHost(rawHost: String): Boolean {
            val host = stripIpv6Brackets(rawHost).trim().lowercase(Locale.US)
            if (host.isEmpty() || host.startsWith(".") || host.endsWith(".") || host.contains("..")) {
                return false
            }
            if (parseStrictIpLiteralOrNull(host) != null || looksLikeNonCanonicalNumericHost(host)) {
                return false
            }
            return host == PINNED_HUGGING_FACE_HOST ||
                host == PINNED_HF_XETHUB_BRIDGE_HOST ||
                (host.endsWith(".huggingface.co") && host.length > ".huggingface.co".length) ||
                (host.endsWith(".hf.co") && host.length > ".hf.co".length)
        }

        fun isAllowedHuggingFaceCdnRedirectUrl(rawUrl: String): Boolean {
            val uri = runCatching { URI(rawUrl.trim()) }.getOrNull() ?: return false
            if (!uri.scheme.equals("https", ignoreCase = true)) return false
            if (uri.rawUserInfo != null || uri.userInfo != null) return false
            if (uri.rawFragment != null) return false
            if (uri.port == 0 || uri.port > 65535) return false
            val host = uri.host?.lowercase(Locale.US) ?: return false
            if (!isAllowedHuggingFaceRedirectHost(host)) return false
            val path = uri.rawPath ?: return false
            return !path.contains("..")
        }

        fun sanitizeHeadersAcrossHostTransition(
            headers: Map<String, String>,
            previousHost: String,
            nextHost: String
        ): Map<String, String> {
            val cleanPrev = stripIpv6Brackets(previousHost).trim().lowercase(Locale.US)
            val cleanNext = stripIpv6Brackets(nextHost).trim().lowercase(Locale.US)
            if (cleanPrev == cleanNext) return headers
            return headers.filterKeys { key ->
                key.trim().lowercase(Locale.US) !in SENSITIVE_CROSS_HOST_HEADERS
            }
        }

        /**
         * Verifies an [InetAddress] is a public global unicast WAN address for Hugging Face CDN hops (`P0 #3`),
         * rejecting loopback, RFC-1918 site-local, link-local / cloud IMDS, multicast, broadcast,
         * CGNAT `100.64.0.0/10`, and IPv6 ULA `fc00::/7`.
         */
        fun isGlobalUnicastWanAddress(address: InetAddress): Boolean {
            if (address.isAnyLocalAddress ||
                address.isLoopbackAddress ||
                address.isLinkLocalAddress ||
                address.isSiteLocalAddress ||
                address.isMulticastAddress
            ) {
                return false
            }
            val bytes = address.address ?: return false
            return when (bytes.size) {
                4 -> isGlobalUnicastIpv4Octets(
                    bytes[0].toInt() and 0xFF,
                    bytes[1].toInt() and 0xFF,
                    bytes[2].toInt() and 0xFF,
                    bytes[3].toInt() and 0xFF
                )
                16 -> isGlobalUnicastIpv6Bytes(bytes)
                else -> false
            }
        }

        private fun isGlobalUnicastIpv4Octets(a: Int, b: Int, c: Int, d: Int): Boolean {
            if (a !in 1..223) return false // blocks 0.0.0.0/8, 224.0.0.0/4 multicast, 240.0.0.0/4 reserved/broadcast
            if (a == 10) return false // RFC-1918 10.0.0.0/8
            if (a == 100 && b in 64..127) return false // CGNAT 100.64.0.0/10 (incl. Tailscale & 100.100.100.200 IMDS)
            if (a == 127) return false // Loopback 127.0.0.0/8
            if (a == 169 && b == 254) return false // Link-local & cloud IMDS 169.254.0.0/16
            if (a == 172 && b in 16..31) return false // RFC-1918 172.16.0.0/12
            if (a == 192 && b == 0 && c == 0) return false // IETF protocol assignments 192.0.0.0/24
            if (a == 192 && b == 168) return false // RFC-1918 192.168.0.0/16
            if (a == 255 && b == 255 && c == 255 && d == 255) return false
            return true
        }

        private fun isGlobalUnicastIpv6Bytes(bytes: ByteArray): Boolean {
            if (bytes.size != 16) return false
            val u = IntArray(16) { bytes[it].toInt() and 0xFF }
            if (u.all { it == 0 }) return false // ::
            if ((0 until 15).all { u[it] == 0 } && u[15] == 1) return false // ::1
            if (u[0] == 0xFF) return false // multicast ff00::/8
            if ((u[0] and 0xFE) == 0xFC) return false // ULA fc00::/7 (incl. fd00:ec2::254)
            if (u[0] == 0xFE && (u[1] and 0xC0) == 0x80) return false // link-local fe80::/10
            if (u[0] == 0xFE && (u[1] and 0xC0) == 0xC0) return false // site-local fec0::/10
            // IPv4-mapped ::ffff:a.b.c.d
            if ((0 until 10).all { u[it] == 0 } && u[10] == 0xFF && u[11] == 0xFF) {
                return isGlobalUnicastIpv4Octets(u[12], u[13], u[14], u[15])
            }
            // Reject deprecated IPv4-compatible ::a.b.c.d
            if ((0 until 12).all { u[it] == 0 }) return false
            // Global unicast 2000::/3
            return (u[0] and 0xE0) == 0x20
        }

        fun validateAllResolvedGlobalUnicastOrThrow(
            host: String,
            resolver: (String) -> Array<InetAddress>
        ): List<InetAddress> {
            val cleanHost = stripIpv6Brackets(host).trim()
            if (cleanHost.isEmpty() || parseStrictIpLiteralOrNull(cleanHost) != null || looksLikeNonCanonicalNumericHost(cleanHost)) {
                throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, cleanHost)
            }
            val resolved = try {
                resolver(cleanHost)
            } catch (err: Exception) {
                throw AirGapNetworkException.DnsResolutionBlocked(cleanHost, err.message ?: "Resolution failed")
            }
            if (resolved.isEmpty()) {
                throw AirGapNetworkException.DnsResolutionBlocked(cleanHost, "Zero IPv4/IPv6 addresses returned")
            }
            for (addr in resolved) {
                if (!isGlobalUnicastWanAddress(addr)) {
                    throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, formatCanonicalIpLiteral(addr))
                }
            }
            return resolved.toList()
        }

        /**
         * Verifies an [InetAddress] belongs strictly to the sovereign mesh IP boundary:
         * - IPv4 loopback `127.0.0.0/8`, RFC-1918 (`10/8`, `172.16/12`, `192.168/16`), or
         *   Tailscale CGNAT `100.64.0.0/10` excluding `100.100.100.200` (rejecting `169.254/16`, `0/8`, multicast, public)
         * - IPv6 loopback `::1`, ULA `fc00::/7` excluding `fd00:ec2::254`, link-local `fe80::/10`,
         *   or IPv4-mapped `::ffff:a.b.c.d` where `a.b.c.d` is allowed IPv4.
         */
        fun isAllowedSovereignMeshAddress(address: InetAddress): Boolean {
            val bytes = address.address ?: return false
            return when (bytes.size) {
                4 -> isAllowedIpv4Octets(
                    bytes[0].toInt() and 0xFF,
                    bytes[1].toInt() and 0xFF,
                    bytes[2].toInt() and 0xFF,
                    bytes[3].toInt() and 0xFF
                )
                16 -> isAllowedIpv6Bytes(bytes)
                else -> false
            }
        }

        fun isAllowedSovereignMeshIpLiteral(ipLiteral: String): Boolean {
            val parsed = parseStrictIpLiteralOrNull(ipLiteral) ?: return false
            return isAllowedSovereignMeshAddress(parsed)
        }

        /** Returns `true` iff [address] is a Tailscale CGNAT IPv4 (`100.64.0.0/10` \ `100.100.100.200`) or `::ffff:`-mapped form. */
        fun isTailscaleCgnatAddress(address: InetAddress): Boolean {
            val bytes = address.address ?: return false
            fun isTailscaleV4(a: Int, b: Int, c: Int, d: Int): Boolean =
                a == 100 && b in 64..127 && !(b == 100 && c == 100 && d == 200)
            return when (bytes.size) {
                4 -> isTailscaleV4(
                    bytes[0].toInt() and 0xFF,
                    bytes[1].toInt() and 0xFF,
                    bytes[2].toInt() and 0xFF,
                    bytes[3].toInt() and 0xFF
                )
                16 -> (0 until 10).all { bytes[it].toInt() == 0 } &&
                    (bytes[10].toInt() and 0xFF) == 0xFF &&
                    (bytes[11].toInt() and 0xFF) == 0xFF &&
                    isTailscaleV4(
                        bytes[12].toInt() and 0xFF,
                        bytes[13].toInt() and 0xFF,
                        bytes[14].toInt() and 0xFF,
                        bytes[15].toInt() and 0xFF
                    )
                else -> false
            }
        }

        fun isTailscaleCgnatIpLiteral(ipLiteral: String): Boolean {
            val parsed = parseStrictIpLiteralOrNull(ipLiteral) ?: return false
            return isTailscaleCgnatAddress(parsed)
        }

        internal fun parseStrictIpLiteralOrNull(raw: String): InetAddress? {
            val unbracketed = stripIpv6Brackets(raw.trim()).substringBefore('%').trim()
            if (unbracketed.isEmpty()) return null

            if (unbracketed.contains(':')) {
                if (!unbracketed.all { ch ->
                        ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F' || ch == ':' || ch == '.'
                    }
                ) {
                    return null
                }
                // Check for IPv4-mapped `::ffff:a.b.c.d` vs legacy `::a.b.c.d` BEFORE InetAddress collapses them into 4-byte Inet4Address!
                if (unbracketed.contains('.')) {
                    val lower = unbracketed.lowercase(Locale.US)
                    val prefixBeforeV4 = lower.substringBeforeLast(':')
                    if (prefixBeforeV4 != "::ffff" && prefixBeforeV4 != "0:0:0:0:0:ffff" && prefixBeforeV4 != "0000:0000:0000:0000:0000:ffff") {
                        return null
                    }
                    val v4Tail = lower.substringAfterLast(':')
                    val v4Octets = parseCanonicalIpv4OctetsOrNull(v4Tail) ?: return null
                    val mapped16 = ByteArray(16)
                    mapped16[10] = 0xFF.toByte()
                    mapped16[11] = 0xFF.toByte()
                    mapped16[12] = v4Octets[0]
                    mapped16[13] = v4Octets[1]
                    mapped16[14] = v4Octets[2]
                    mapped16[15] = v4Octets[3]
                    return runCatching { Inet6Address.getByAddress(null, mapped16, -1) }.getOrNull()
                }
                return runCatching { InetAddress.getByName("[$unbracketed]") }.getOrNull()
            }

            val v4Bytes = parseCanonicalIpv4OctetsOrNull(unbracketed) ?: return null
            return runCatching { InetAddress.getByAddress(v4Bytes) }.getOrNull()
        }

        private fun parseCanonicalIpv4OctetsOrNull(dotted: String): ByteArray? {
            val parts = dotted.split('.')
            if (parts.size != 4) return null
            val out = ByteArray(4)
            for (i in 0..3) {
                val seg = parts[i]
                if (seg.isEmpty() || seg.length > 3 || !seg.all { it in '0'..'9' }) return null
                if (seg.length > 1 && seg[0] == '0') return null // reject octal ambiguity like 010.0.0.1
                val v = seg.toIntOrNull() ?: return null
                if (v !in 0..255) return null
                out[i] = v.toByte()
            }
            return out
        }

        private fun looksLikeNonCanonicalNumericHost(host: String): Boolean {
            if (host.all { it in '0'..'9' || it == '.' }) return true
            if (host.startsWith("0x", ignoreCase = true) && host.drop(2).all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) {
                return true
            }
            return false
        }

        private fun formatCanonicalIpLiteral(addr: InetAddress): String = when (addr) {
            is Inet4Address -> addr.hostAddress ?: "127.0.0.1"
            is Inet6Address -> (addr.hostAddress ?: "::1").substringBefore('%')
            else -> (addr.hostAddress ?: "").substringBefore('%')
        }

        private fun isAllowedIpv4Octets(a: Int, b: Int, c: Int, d: Int): Boolean {
            if (a == 0 || a >= 224) return false // unspecified, multicast, broadcast
            if (a == 169 && b == 254) return false // link-local / cloud IMDS 169.254.169.254
            if (a == 100 && b == 100 && c == 100 && d == 200) return false // Alibaba IMDS
            if (a == 127) return true // loopback
            if (a == 10) return true // RFC-1918
            if (a == 172 && b in 16..31) return true // RFC-1918
            if (a == 192 && b == 168) return true // RFC-1918
            if (a == 100 && b in 64..127) return true // Tailscale CGNAT
            return false
        }

        private fun isAllowedIpv6Bytes(bytes: ByteArray): Boolean {
            if (bytes.size != 16) return false
            if (bytes.all { it.toInt() == 0 }) return false // unspecified ::
            if ((bytes[0].toInt() and 0xFF) == 0xFF) return false // multicast ff00::/8
            // Loopback ::1
            if ((0 until 15).all { bytes[it].toInt() == 0 } && bytes[15].toInt() == 1) {
                return true
            }
            // Block AWS IPv6 IMDS fd00:ec2::254
            val awsImds = byteArrayOf(
                0xFD.toByte(), 0x00, 0x0E, 0xC2.toByte(),
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x02, 0x54
            )
            if (bytes.contentEquals(awsImds)) return false

            // IPv4-mapped ::ffff:a.b.c.d
            if ((0 until 10).all { bytes[it].toInt() == 0 } &&
                (bytes[10].toInt() and 0xFF) == 0xFF &&
                (bytes[11].toInt() and 0xFF) == 0xFF
            ) {
                return isAllowedIpv4Octets(
                    bytes[12].toInt() and 0xFF,
                    bytes[13].toInt() and 0xFF,
                    bytes[14].toInt() and 0xFF,
                    bytes[15].toInt() and 0xFF
                )
            }
            // Reject legacy IPv4-compatible ::a.b.c.d
            if ((0 until 12).all { bytes[it].toInt() == 0 }) return false

            val seg0 = ((bytes[0].toInt() and 0xFF) shl 8) or (bytes[1].toInt() and 0xFF)
            // ULA fc00::/7 or IPv6 link-local fe80::/10
            return (seg0 and 0xFE00) == 0xFC00 || (seg0 and 0xFFC0) == 0xFE80
        }
    }
}

// ============================================================================
// P0 #2 & P0 #3 — Real Desktop DeviceMeshHub HTTP Client & Transactional Approvals
// ============================================================================

/** Pending QR-pinned LAN pairing session carrying the QR-pinned `desktopPubkeyHex` (`P1 #5`). */
data class QrPinnedPendingMeshSession(
    val pairingUri: String,
    val endpoint: String,
    val deviceId: String,
    val desktopPubkeyHex: String,
    val desktopFingerprintPrefixHex: String? = null,
    val stagedAtMs: Long = System.currentTimeMillis(),
    val tlsCertFingerprintSha256Hex: String? = null
) {
    val hasValidPinnedDesktopPubkey: Boolean
        get() = endpoint.isNotBlank() && MeshWireValidator.isValidHex(desktopPubkeyHex, 32)
}

data class PairedMeshSession(
    val endpoint: String,
    val deviceId: String,
    val deviceName: String,
    val devicePublicKeyHex: String,
    val desktopPublicKeyHex: String,
    val desktopFingerprintHex: String,
    val desktopSignatureHex: String,
    val biometricKeyProvenance: StrongBoxKeystoreManager.KeyProvenance,
    val biometricModality: String,
    val p256PublicKeyX963Hex: String,
    val p256PublicKeyDerHex: String,
    val attestationChainDerBase64: List<String>,
    val pairedAtMs: Long = System.currentTimeMillis(),
    val qrPinnedDesktopPubkeyHex: String = desktopPublicKeyHex,
    val tlsCertFingerprintSha256Hex: String? = null
) {
    val hasQrPinnedDesktopPubkey: Boolean
        get() = endpoint.isNotBlank() &&
            MeshWireValidator.isValidHex(desktopPublicKeyHex, 32) &&
            MeshWireValidator.isValidHex(qrPinnedDesktopPubkeyHex, 32) &&
            desktopPublicKeyHex.equals(qrPinnedDesktopPubkeyHex, ignoreCase = true) &&
            MeshWireValidator.isValidHex(desktopSignatureHex, 64)
}

data class HardwareBiometricSignedAssertion(
    val provenance: StrongBoxKeystoreManager.KeyProvenance,
    val biometricModality: String,
    val p256PublicKeyX963Hex: String,
    val p256PublicKeyDerHex: String,
    val signatureDerHex: String,
    val attestationChainDerBase64: List<String> = emptyList(),
    val ed25519BiometricPubkeyHex: String? = null,
    val ed25519AssertionSigHex: String? = null
)

/**
 * Injectable hardware-backed biometric key provisioner and assertion signer for [DeviceMeshHubClient]
 * (backed by [StrongBoxKeystoreManager] + `BiometricPrompt.CryptoObject` on Android devices, and
 * testable in JVM unit tests without Robolectric).
 */
interface MeshBiometricHardwareProvider {
    suspend fun enrollOrLoadHardwareBiometricKey(
        deviceId: String,
        attestationChallenge: ByteArray
    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial

    suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
        deviceId: String,
        challengeNonceHex: String
    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
        val challengeSha256 = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        return enrollOrLoadHardwareBiometricKey(
            deviceId = deviceId,
            attestationChallenge = challengeSha256
        )
    }

    suspend fun signApprovalAssertion(
        transcriptUtf8: String,
        approvalId: String,
        toolName: String,
        decision: String
    ): HardwareBiometricSignedAssertion?
}

data class TransactionalDecisionOutcome(
    val committed: Boolean,
    val keepPending: Boolean,
    val approvalId: String,
    val decision: String? = null,
    val serverAck: MeshDecisionServerAck? = null,
    val errorCode: String? = null,
    val errorMessage: String? = null
) {
    companion object {
        fun keepPendingFailure(
            approvalId: String,
            errorCode: String,
            errorMessage: String
        ): TransactionalDecisionOutcome = TransactionalDecisionOutcome(
            committed = false,
            keepPending = true,
            approvalId = approvalId,
            errorCode = errorCode,
            errorMessage = errorMessage
        )
    }
}

/**
 * Production Kotlin HTTP client implementing the exact desktop `src/evolve/server/device_mesh.rs`
 * wire protocol (`POST /api/mesh/pair`, signed `GET /api/mesh/approvals`, and transactional
 * hardware-biometric `POST /api/mesh/approvals/{id}/decide`).
 */
class DeviceMeshHubClient internal constructor(
    private val coreBridge: MeshCoreBridge,
    private val networkController: AirGapNetworkController,
    private val biometricProvider: MeshBiometricHardwareProvider,
    private val clockMs: () -> Long,
    private val challengeNonceGenerator: () -> String,
    private val trustedAttestationRootSpkiSha256Hex: Set<String>
) {
    constructor(
        coreBridge: MeshCoreBridge,
        networkController: AirGapNetworkController,
        biometricProvider: MeshBiometricHardwareProvider,
        clockMs: () -> Long = { System.currentTimeMillis() },
        challengeNonceGenerator: () -> String = { generateFreshChallengeNonceHex() }
    ) : this(
        coreBridge = coreBridge,
        networkController = networkController,
        biometricProvider = biometricProvider,
        clockMs = clockMs,
        challengeNonceGenerator = challengeNonceGenerator,
        trustedAttestationRootSpkiSha256Hex = StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
    )

    @Volatile
    var pendingQrSession: QrPinnedPendingMeshSession? = null
        private set

    @Volatile
    var activePairedSession: PairedMeshSession? = null
        private set

    init {
        if (trustedAttestationRootSpkiSha256Hex != StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX) {
            SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard("DeviceMeshHubClient.customAttestationRoots")
        }
        val substrateBridge = coreBridge as? SelfwareSubstrateClient
        if (!networkController.isHardLocked && substrateBridge != null) {
            activePairedSession = try {
                substrateBridge.readVerifiedPersistedPairedMeshSessionOrNull()
            } catch (_: Throwable) {
                null
            }
        }
    }

    val pairedEndpoint: String?
        get() = activePairedSession?.endpoint

    val pairedDesktopPubkeyHex: String?
        get() = activePairedSession?.qrPinnedDesktopPubkeyHex

    @Volatile
    var livePendingApprovals: List<MeshRemoteApprovalCard> = emptyList()
        private set

    @Volatile
    var lastMeshHealth: MeshHealthEnvelope? = null
        private set

    @Volatile
    var lastMeshHealthError: String? = null
        private set

    @Volatile
    var lastMeshOffloadOutcome: MeshOffloadOutcome? = null
        private set

    @Volatile
    var lastVaultSyncAck: MeshVaultSyncAckEnvelope? = null
        private set

    @Volatile
    var lastVaultSyncError: String? = null
        private set

    /**
     * Explicit Sovereign Tailnet policy toggle for live mesh pairing and routes (`100.64.0.0/10` & `*.ts.net`).
     * Defaults to `false` (Strict LAN Only mode, matching Lean 4 `LM1` air-gap invariant); set to `true`
     * only when the user explicitly enables the Sovereign Tailnet Opt-In toggle in Control Plane.
     */
    @Volatile
    var allowTailnet: Boolean = false

    private fun enforceTailnetPolicyOrThrow(endpointUrl: String) {
        if (!allowTailnet && isTailscaleEndpointHost(endpointUrl)) {
            throw IllegalStateException(
                "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
            )
        }
    }

    fun clearPairedSession() {
        val prevEndpoint = activePairedSession?.endpoint ?: pendingQrSession?.endpoint
        pendingQrSession = null
        activePairedSession = null
        livePendingApprovals = emptyList()
        lastMeshHealth = null
        lastMeshHealthError = null
        lastMeshOffloadOutcome = null
        lastVaultSyncAck = null
        lastVaultSyncError = null
        if (!prevEndpoint.isNullOrBlank()) {
            networkController.pinMeshTlsFingerprint(prevEndpoint, null)
        }
    }

    /**
     * Stages a QR-pinned pending session from a `selfware://mesh/pair?...&pk=<64-hex>` QR URI (`P1 #5`).
     * Refuses bare HTTP endpoints, pairing URIs without a valid 32-byte `desktopPubkeyHex`, and
     * Tailscale (`100.64.0.0/10` or `*.ts.net`) endpoints when [allowTailnet] is `false`.
     */
    fun stageQrPinnedPendingSession(
        pairingUri: String,
        deviceId: String
    ): QrPinnedPendingMeshSession {
        val staged = parseQrPinnedPendingSessionOrThrow(
            pairingUri = pairingUri,
            deviceId = deviceId,
            stagedAtMs = clockMs(),
            allowTailnet = allowTailnet
        )
        enforceTailnetPolicyOrThrow(staged.endpoint)
        pendingQrSession = staged
        return staged
    }

    /**
     * Verifies a desktop `POST /api/mesh/pair` ack strictly against the active QR-pinned pending
     * session's `desktopPubkeyHex` (`P1 #5`). Refuses any pairing ack when no QR-pinned pending
     * session exists, if `desktop_public_key_hex` diverges from the QR-pinned key, or if Strict LAN
     * mode ([allowTailnet] == `false`) blocks a Tailscale endpoint.
     */
    fun verifyDesktopPairingAck(
        ackJson: String,
        expectedHandshake: MeshPairHandshakeBundle
    ): MeshPairServerAck {
        val pending = pendingQrSession
        if (pending == null || !pending.hasValidPinnedDesktopPubkey) {
            throw IllegalStateException(
                "Refusing desktop pairing ack: no active QR-pinned pending session with pinned desktopPubkeyHex"
            )
        }
        enforceTailnetPolicyOrThrow(pending.endpoint)
        if (expectedHandshake.endpoint.isNotBlank()) {
            enforceTailnetPolicyOrThrow(expectedHandshake.endpoint)
        }
        if (expectedHandshake.pairUrl.isNotBlank()) {
            enforceTailnetPolicyOrThrow(expectedHandshake.pairUrl)
        }
        if (expectedHandshake.desktopPublicKeyHex.isNotBlank() &&
            !expectedHandshake.desktopPublicKeyHex.equals(pending.desktopPubkeyHex, ignoreCase = true)
        ) {
            throw IllegalStateException(
                "Refusing desktop pairing ack: handshake desktop_public_key_hex diverged from QR-pinned desktopPubkeyHex"
            )
        }
        val verifiedAck = SelfwareJsonParser.parseAndVerifyMeshPairServerAck(
            json = ackJson,
            expectedHandshake = expectedHandshake,
            requireJcaSignatureIfNoNative = !SelfwareCoreJni.isLoaded
        )
        if (!verifiedAck.desktopPublicKeyHex.equals(pending.desktopPubkeyHex, ignoreCase = true)) {
            throw IllegalStateException(
                "Refusing desktop pairing ack: desktop_public_key_hex '${verifiedAck.desktopPublicKeyHex}' != QR-pinned '${pending.desktopPubkeyHex}'"
            )
        }
        if (!pending.desktopFingerprintPrefixHex.isNullOrBlank() &&
            verifiedAck.desktopFingerprintHex.isNotBlank() &&
            !verifiedAck.desktopFingerprintHex.lowercase(Locale.US)
                .startsWith(pending.desktopFingerprintPrefixHex.lowercase(Locale.US))
        ) {
            throw IllegalStateException(
                "Refusing desktop pairing ack: desktop_fingerprint_hex did not match QR-pinned fingerprint prefix"
            )
        }
        return verifiedAck
    }

    /**
     * Executes `POST {endpoint}/api/mesh/pair` with a hardware-backed StrongBox/TEE EC P-256
     * biometric key + locally validated X.509 attestation chain (`P0 #1`), requires a QR-pinned
     * pending session (`P1 #5`), verifies HTTP `200`, `status == "paired"`, `cloud_bytes_sent == 0`,
     * and `desktop_signature_hex`, records the verified ack via `recordNetworkOutcome`, and ONLY
     * THEN commits [activePairedSession] (`P0 #2`).
     */
    suspend fun pairWithDesktop(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware Android",
        platform: String = "android"
    ): PairedMeshSession {
        if (networkController.isHardLocked) {
            throw AirGapNetworkException.HardLockEngaged()
        }
        val cleanDeviceId = deviceId.trim()
        val stagedQr = stageQrPinnedPendingSession(
            pairingUri = pairingUri.trim(),
            deviceId = cleanDeviceId
        )
        enforceTailnetPolicyOrThrow(stagedQr.endpoint)
        try {
            val tsMs = clockMs()
            val challengeNonceHex = challengeNonceGenerator().trim().lowercase(Locale.US)
            val bioKey = biometricProvider.enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                deviceId = cleanDeviceId,
                challengeNonceHex = challengeNonceHex
            )
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
                provenance = bioKey.provenance,
                userAuthEnforcedByHardware = bioKey.userAuthEnforcedByHardware,
                attestationChainSize = bioKey.x509ChainDerHex.size,
                attestationSecurityLevel = bioKey.attestationSecurityLevel
            )
            check(bioKey.x509ChainDerHex.size >= 2) {
                "Hardware X.509 key attestation certificate chain requires >= 2 certificates; refusing LAN pairing"
            }
            if (bioKey.biometricEnrollmentSignatureHex.isNullOrBlank()) {
                throw SecurityException(
                    "Missing biometric_enrollment_signature_hex: LAN pairing requires a live hardware ECDSA signature."
                )
            }
            val effectiveChallengeNonce = bioKey.challengeNonceHex.ifBlank { challengeNonceHex }
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = bioKey.x509ChainDerHex,
                expectedEnrolledP256UncompressedHex = bioKey.publicKeySec1UncompressedHex,
                deviceId = cleanDeviceId,
                challengeNonceHex = effectiveChallengeNonce,
                biometricEnrollmentSignatureHex = bioKey.biometricEnrollmentSignatureHex,
                requireEnrollmentSignature = true,
                trustedRootSpkiSha256Hex = trustedAttestationRootSpkiSha256Hex
            )

            val handshake = coreBridge.pairLanNode(
                pairingUri = pairingUri.trim(),
                deviceId = cleanDeviceId,
                deviceName = deviceName,
                platform = platform,
                timestampMs = tsMs,
                biometricKeyMaterial = bioKey,
                allowTailnet = allowTailnet,
                trustedAttestationRootSpkiSha256Hex = trustedAttestationRootSpkiSha256Hex
            )
            val pairUrl = handshake.pairUrl.ifBlank { "${handshake.endpoint.trimEnd('/')}/api/mesh/pair" }
            validateAndroidPairingEndpointTransportOrThrow(pairUrl)
            enforceTailnetPolicyOrThrow(pairUrl)
            val httpResp = networkController.performMeshRequest(
                url = pairUrl,
                method = "POST",
                bodyUtf8 = handshake.requestBodyJson,
                purpose = "mesh_lan_pair",
                tlsFingerprintSha256Hex = stagedQr.tlsCertFingerprintSha256Hex,
                emitOutcomeOnHttp2xx = false,
                allowTailnet = allowTailnet
            )
            if (httpResp.statusCode != 200) {
                val errDetail = runCatching {
                    val errObj = JSONObject(httpResp.bodyUtf8)
                    errObj.optString("detail").ifBlank { errObj.optString("error") }
                }.getOrDefault("")
                throw IllegalStateException(
                    if (errDetail.isNotBlank()) {
                        "Desktop rejected pairing (HTTP ${httpResp.statusCode}): $errDetail"
                    } else {
                        "Desktop rejected pairing (HTTP ${httpResp.statusCode})"
                    }
                )
            }

            val reqBodyBytes = handshake.requestBodyJson.toByteArray(StandardCharsets.UTF_8).size.toLong()
            val measuredPairBodyTx = if (httpResp.measuredBodyTxBytes > 0L) httpResp.measuredBodyTxBytes else reqBodyBytes
            val estimatedPairHeaderTx = httpResp.estimatedHeaderTxBytes.coerceAtLeast(1L)
            val totalPairTx = estimatedPairHeaderTx + measuredPairBodyTx
            val pairRxBytes = httpResp.bodyBytes.size.toLong()

            val verifiedAck = try {
                verifyDesktopPairingAck(
                    ackJson = httpResp.bodyUtf8,
                    expectedHandshake = handshake
                )
            } catch (verifyErr: Throwable) {
                emitSingleAuthoritativeMeshOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_lan_pair",
                        url = pairUrl,
                        resolvedIp = httpResp.resolvedIp,
                        method = "POST",
                        statusCode = httpResp.statusCode,
                        txBytes = totalPairTx,
                        rxBytes = pairRxBytes,
                        blocked = false,
                        hardLocked = false,
                        estimatedHeaderTxBytes = estimatedPairHeaderTx,
                        measuredBodyTxBytes = measuredPairBodyTx,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    )
                )
                throw verifyErr
            }

            // Record single-source split-byte HTTP TX/RX + verified desktop pairing signature metadata.
            emitSingleAuthoritativeMeshOutcome(
                NetworkSocketOutcome(
                    purpose = "mesh_pair_ack_verified",
                    url = pairUrl,
                    resolvedIp = httpResp.resolvedIp,
                    method = "POST",
                    statusCode = httpResp.statusCode,
                    txBytes = totalPairTx,
                    rxBytes = pairRxBytes,
                    blocked = false,
                    hardLocked = false,
                    deviceId = handshake.deviceId,
                    devicePublicKeyHex = handshake.devicePublicKeyHex,
                    timestampMs = handshake.timestampMs,
                    desktopPublicKeyHex = verifiedAck.desktopPublicKeyHex,
                    desktopFingerprintHex = verifiedAck.desktopFingerprintHex,
                    desktopSignatureHex = verifiedAck.desktopSignatureHex,
                    estimatedHeaderTxBytes = estimatedPairHeaderTx,
                    measuredBodyTxBytes = measuredPairBodyTx,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                )
            )

            val session = PairedMeshSession(
                endpoint = handshake.endpoint.trimEnd('/'),
                deviceId = handshake.deviceId,
                deviceName = deviceName,
                devicePublicKeyHex = handshake.devicePublicKeyHex,
                desktopPublicKeyHex = verifiedAck.desktopPublicKeyHex,
                desktopFingerprintHex = verifiedAck.desktopFingerprintHex,
                desktopSignatureHex = verifiedAck.desktopSignatureHex,
                biometricKeyProvenance = bioKey.provenance,
                biometricModality = bioKey.biometricModality,
                p256PublicKeyX963Hex = bioKey.publicKeySec1UncompressedHex,
                p256PublicKeyDerHex = bioKey.publicKeySpkiDerHex,
                attestationChainDerBase64 = bioKey.attestationChainDerBase64,
                pairedAtMs = tsMs,
                qrPinnedDesktopPubkeyHex = stagedQr.desktopPubkeyHex.lowercase(Locale.US),
                tlsCertFingerprintSha256Hex = stagedQr.tlsCertFingerprintSha256Hex
            )
            if (!stagedQr.tlsCertFingerprintSha256Hex.isNullOrBlank()) {
                networkController.pinMeshTlsFingerprint(
                    endpointOrHost = handshake.endpoint.trimEnd('/'),
                    sha256Fingerprint = stagedQr.tlsCertFingerprintSha256Hex
                )
            }
            activePairedSession = session
            return session
        } finally {
            pendingQrSession = null
        }
    }

    /**
     * Executes signed `GET {endpoint}/api/mesh/approvals` attaching `x-selfware-mesh-device`,
     * `x-selfware-mesh-ts`, and `x-selfware-mesh-sig`, and decodes `{ approvals, count, cloud_bytes_sent: 0 }` (`P0 #2` & `P1 #5`).
     */
    suspend fun pollPendingApprovals(
        session: PairedMeshSession? = activePairedSession
    ): List<MeshRemoteApprovalCard> {
        val committed = activePairedSession
        val active = session ?: throw IllegalStateException("No verified QR-pinned desktop LAN node is paired")
        if (committed == null || active != committed || !active.hasQrPinnedDesktopPubkey) {
            throw IllegalStateException(
                "Refusing approvals poll: active QR-pinned paired session with desktopPubkeyHex is required"
            )
        }
        val pollUrl = "${active.endpoint.trimEnd('/')}/api/mesh/approvals"
        validateAndroidPairingEndpointTransportOrThrow(pollUrl)
        enforceTailnetPolicyOrThrow(pollUrl)
        if (networkController.isHardLocked) {
            networkController.recordPreConnectBlock(
                purpose = "mesh_poll_approvals",
                url = pollUrl,
                method = "GET",
                reason = "air_gap_hard_locked",
                hardLocked = true
            )
            throw AirGapNetworkException.HardLockEngaged()
        }
        val tsMs = clockMs()
        val signedHeaders = coreBridge.signMeshPollHeaders(
            endpoint = active.endpoint,
            deviceId = active.deviceId,
            timestampMs = tsMs
        )
        val httpResp = networkController.performMeshRequest(
            url = pollUrl,
            method = "GET",
            headers = signedHeaders.httpHeaders,
            purpose = "mesh_poll_approvals",
            tlsFingerprintSha256Hex = active.tlsCertFingerprintSha256Hex,
            allowTailnet = allowTailnet
        )
        if (httpResp.statusCode != 200) {
            val detail = runCatching {
                val obj = JSONObject(httpResp.bodyUtf8)
                obj.optString("detail").ifBlank { obj.optString("error") }
            }.getOrDefault("")
            throw IllegalStateException(
                if (detail.isNotBlank()) {
                    "Approvals poll rejected (HTTP ${httpResp.statusCode}): $detail"
                } else {
                    "Approvals poll rejected (HTTP ${httpResp.statusCode})"
                }
            )
        }
        val envelope = SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
            json = httpResp.bodyUtf8,
            expectedDesktopPubkeyHex = active.qrPinnedDesktopPubkeyHex,
            expectedDeviceId = active.deviceId,
            expectedRequestTimestampMs = signedHeaders.timestampMs,
            requireDesktopSignatures = true
        )
        livePendingApprovals = envelope.approvals
        return envelope.approvals
    }

    /**
     * Executes pinned-TLS `GET {endpoint}/api/mesh/health` (`0` redirects, `0 B` WAN egress) and
     * verifies desktop Ed25519 signature over `selfware-mesh-health:v1:...` + pinned TLS fingerprint.
     */
    suspend fun checkDesktopHealth(
        session: PairedMeshSession? = activePairedSession
    ): MeshHealthEnvelope {
        try {
            val committed = activePairedSession
            val active = session ?: throw IllegalStateException("No verified QR-pinned desktop LAN node is paired")
            if (committed == null || active != committed || !active.hasQrPinnedDesktopPubkey) {
                throw IllegalStateException(
                    "Refusing /api/mesh/health check: active QR-pinned paired session with desktopPubkeyHex is required"
                )
            }
            val healthUrl = "${active.endpoint.trimEnd('/')}/api/mesh/health"
            validateAndroidPairingEndpointTransportOrThrow(healthUrl)
            enforceTailnetPolicyOrThrow(healthUrl)
            if (networkController.isHardLocked) {
                networkController.recordPreConnectBlock(
                    purpose = "mesh_health",
                    url = healthUrl,
                    method = "GET",
                    reason = "air_gap_hard_locked",
                    hardLocked = true
                )
                throw AirGapNetworkException.HardLockEngaged()
            }
            val httpResp = networkController.performMeshRequest(
                url = healthUrl,
                method = "GET",
                purpose = "mesh_health",
                connectTimeoutMs = 4_000,
                readTimeoutMs = 5_000,
                tlsFingerprintSha256Hex = active.tlsCertFingerprintSha256Hex,
                allowTailnet = allowTailnet
            )
            if (httpResp.statusCode != 200) {
                val detail = runCatching {
                    val obj = JSONObject(httpResp.bodyUtf8)
                    obj.optString("detail").ifBlank { obj.optString("error") }
                }.getOrDefault("")
                throw IllegalStateException(
                    if (detail.isNotBlank()) "Mesh health rejected (HTTP ${httpResp.statusCode}): $detail"
                    else "Mesh health rejected (HTTP ${httpResp.statusCode})"
                )
            }
            val verified = SelfwareJsonParser.parseMeshHealthEnvelope(httpResp.bodyUtf8).verifyDesktopSignature(
                expectedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex,
                expectedTlsCertSha256Hex = active.tlsCertFingerprintSha256Hex,
                nowUnixMs = clockMs()
            )
            lastMeshHealth = verified
            lastMeshHealthError = null
            return verified
        } catch (err: Throwable) {
            lastMeshHealth = null
            lastMeshHealthError = err.message ?: err.javaClass.simpleName
            throw err
        }
    }

    /**
     * Escalates heavy synthesis to desktop `POST {endpoint}/api/mesh/offload` over pinned TLS +
     * Ed25519 request signing & desktop response signature verification (`0 B` WAN egress),
     * falling back to local FunctionGemma-270M ONLY when a real [localFg270mFallback] callback
     * executes and returns non-blank output (`AGENTS.md` Rule 3).
     */
    suspend fun offloadSynthesisToDesktop(
        prompt: String,
        systemPrompt: String? = null,
        model: String? = null,
        maxTokens: Int? = 1024,
        temperature: Float? = 0.2f,
        connectTimeoutMs: Int = 4_000,
        readTimeoutMs: Int = 20_000,
        session: PairedMeshSession? = activePairedSession,
        localFg270mFallback: (suspend (MeshOffloadFallbackReason, String) -> String?)? = null
    ): MeshOffloadOutcome {
        suspend fun fallback(reason: MeshOffloadFallbackReason, detail: String): MeshOffloadOutcome {
            val localOut = localFg270mFallback?.invoke(reason, detail)
            val didFallbackLocally = (localOut != null && localOut.isNotBlank())
            val outcome = MeshOffloadOutcome(
                servedByDesktop = false,
                desktopResponse = null,
                fallbackToLocalFg270m = didFallbackLocally,
                fallbackReason = reason,
                fallbackDetail = detail,
                localFg270mOutput = if (didFallbackLocally) localOut else null,
                cloudBytesSent = 0L
            )
            lastMeshOffloadOutcome = outcome
            return outcome
        }

        if (networkController.isHardLocked) {
            return fallback(MeshOffloadFallbackReason.AIR_GAP_HARD_LOCKED, "Air-Gap Hard Lock active.")
        }
        val committed = activePairedSession
        val active = session ?: return fallback(
            MeshOffloadFallbackReason.UNPAIRED_SESSION,
            "No verified QR-pinned desktop hub paired."
        )
        if (committed == null || active != committed || !active.hasQrPinnedDesktopPubkey) {
            return fallback(
                MeshOffloadFallbackReason.UNPAIRED_SESSION,
                "Active QR-pinned paired session required."
            )
        }
        val offloadUrl = "${active.endpoint.trimEnd('/')}/api/mesh/offload"
        if (!allowTailnet && isTailscaleEndpointHost(offloadUrl)) {
            return fallback(
                MeshOffloadFallbackReason.UNPAIRED_SESSION,
                "Tailscale overlay blocked in Strict LAN mode — enable Sovereign Tailnet opt-in."
            )
        }
        return try {
            validateAndroidPairingEndpointTransportOrThrow(offloadUrl)
            val tsMs = clockMs()
            val reqId = "offload_${challengeNonceGenerator().take(16)}"
            val signedReq = coreBridge.signMeshOffloadRequest(
                endpoint = active.endpoint,
                deviceId = active.deviceId,
                requestId = reqId,
                prompt = prompt,
                systemPrompt = systemPrompt,
                model = model,
                maxTokens = maxTokens,
                temperature = temperature,
                timestampMs = tsMs
            )
            val httpResp = networkController.performMeshRequest(
                url = offloadUrl,
                method = "POST",
                bodyUtf8 = signedReq.requestBodyJson,
                purpose = "mesh_offload",
                connectTimeoutMs = connectTimeoutMs.coerceAtLeast(1_000),
                readTimeoutMs = readTimeoutMs.coerceAtLeast(2_000),
                tlsFingerprintSha256Hex = active.tlsCertFingerprintSha256Hex,
                allowTailnet = allowTailnet
            )
            if (httpResp.statusCode == 503) {
                val errCode = runCatching { JSONObject(httpResp.bodyUtf8).optString("error") }.getOrDefault("")
                if (errCode == "cloud_upstream_blocked") {
                    return fallback(
                        MeshOffloadFallbackReason.CLOUD_UPSTREAM_BLOCKED,
                        "Desktop blocked non-sovereign cloud upstream (503 cloud_upstream_blocked)."
                    )
                }
            }
            if (httpResp.statusCode !in 200..299) {
                val detail = runCatching {
                    val obj = JSONObject(httpResp.bodyUtf8)
                    obj.optString("detail").ifBlank { obj.optString("error") }
                }.getOrDefault("HTTP ${httpResp.statusCode}")
                return fallback(MeshOffloadFallbackReason.HTTP_REJECTED, detail)
            }
            val verified = SelfwareJsonParser.parseMeshOffloadResponseEnvelope(httpResp.bodyUtf8)
                .verifyDesktopSignature(
                    expectedDeviceId = active.deviceId,
                    expectedRequestId = signedReq.requestId,
                    expectedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex
                )
            MeshOffloadOutcome(
                servedByDesktop = true,
                desktopResponse = verified,
                fallbackToLocalFg270m = false,
                fallbackReason = null,
                fallbackDetail = null,
                localFg270mOutput = null,
                cloudBytesSent = 0L
            ).also { lastMeshOffloadOutcome = it }
        } catch (hard: AirGapNetworkException.HardLockEngaged) {
            fallback(MeshOffloadFallbackReason.AIR_GAP_HARD_LOCKED, hard.message ?: "Air-Gap Hard Lock engaged.")
        } catch (timeout: java.net.SocketTimeoutException) {
            fallback(MeshOffloadFallbackReason.TIMEOUT, timeout.message ?: "Desktop mesh offload timed out.")
        } catch (io: java.io.IOException) {
            fallback(MeshOffloadFallbackReason.DESKTOP_UNREACHABLE_OR_ASLEEP, io.message ?: "Desktop unreachable or asleep.")
        } catch (err: Throwable) {
            val msg = err.message ?: err.javaClass.simpleName
            val reason = if (msg.contains("timed out", ignoreCase = true)) {
                MeshOffloadFallbackReason.TIMEOUT
            } else {
                MeshOffloadFallbackReason.INVALID_SIGNATURE_OR_PAYLOAD
            }
            fallback(reason, msg)
        }
    }

    /**
     * Uploads an opaque `SWMV\x01` encrypted CRDT vault delta to `POST {endpoint}/api/mesh/vault/sync`
     * over pinned TLS + Ed25519 signing and verifies the desktop ack signature (`0 B` WAN egress).
     */
    suspend fun syncEncryptedVaultDelta(
        appId: String,
        artifactKind: String,
        version: Long,
        encryptedSwmvBlob: ByteArray,
        session: PairedMeshSession? = activePairedSession
    ): MeshVaultSyncAckEnvelope {
        try {
            require(MeshWireValidator.isValidEncryptedSwmvBlob(encryptedSwmvBlob)) {
                "Vault delta must be a non-zero encrypted SWMV\\x01 blob (33 B .. 4 MiB; zero-byte placeholder ciphertext rejected)"
            }
            val committed = activePairedSession
            val active = session ?: throw IllegalStateException("No verified QR-pinned desktop LAN node is paired")
            if (committed == null || active != committed || !active.hasQrPinnedDesktopPubkey) {
                throw IllegalStateException(
                    "Refusing /api/mesh/vault/sync: active QR-pinned paired session with desktopPubkeyHex is required"
                )
            }
            val syncUrl = "${active.endpoint.trimEnd('/')}/api/mesh/vault/sync"
            validateAndroidPairingEndpointTransportOrThrow(syncUrl)
            enforceTailnetPolicyOrThrow(syncUrl)
            if (networkController.isHardLocked) {
                networkController.recordPreConnectBlock(
                    purpose = "mesh_vault_sync",
                    url = syncUrl,
                    method = "POST",
                    reason = "air_gap_hard_locked",
                    hardLocked = true
                )
                throw AirGapNetworkException.HardLockEngaged()
            }
            val tsMs = clockMs()
            val signedReq = coreBridge.signMeshVaultSyncRequest(
                endpoint = active.endpoint,
                deviceId = active.deviceId,
                appId = appId,
                artifactKind = artifactKind,
                version = version,
                encryptedSwmvBlob = encryptedSwmvBlob,
                timestampMs = tsMs
            )
            val httpResp = networkController.performMeshRequest(
                url = syncUrl,
                method = "POST",
                bodyUtf8 = signedReq.requestBodyJson,
                purpose = "mesh_vault_sync",
                connectTimeoutMs = 5_000,
                readTimeoutMs = 15_000,
                tlsFingerprintSha256Hex = active.tlsCertFingerprintSha256Hex,
                allowTailnet = allowTailnet
            )
            if (httpResp.statusCode != 200) {
                val detail = runCatching {
                    val obj = JSONObject(httpResp.bodyUtf8)
                    obj.optString("detail").ifBlank { obj.optString("error") }
                }.getOrDefault("")
                throw IllegalStateException(
                    if (detail.isNotBlank()) "Vault sync rejected (HTTP ${httpResp.statusCode}): $detail"
                    else "Vault sync rejected (HTTP ${httpResp.statusCode})"
                )
            }
            val verified = SelfwareJsonParser.parseMeshVaultSyncAckEnvelope(httpResp.bodyUtf8).verifyDesktopSignature(
                expectedDeviceId = active.deviceId,
                expectedAppId = signedReq.appId,
                expectedArtifactKind = signedReq.artifactKind,
                expectedVersion = version,
                expectedBlobSha256 = signedReq.blobSha256,
                expectedStoredBytes = encryptedSwmvBlob.count(),
                expectedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex
            )
            lastVaultSyncAck = verified
            lastVaultSyncError = null
            return verified
        } catch (err: Throwable) {
            lastVaultSyncAck = null
            lastVaultSyncError = err.message ?: err.javaClass.simpleName
            throw err
        }
    }

    /**
     * Transactionally signs and submits `POST {endpoint}/api/mesh/approvals/{id}/decide` (`P0 #2`, `P0 #3` & `P1 #5`):
     * - Requires an active QR-pinned paired session with valid `desktopPubkeyHex`
     * - Rejects expired approval cards (`card.expiresAtUnixMs <= nowUnixMs`)
     * - Signs `selfware-mesh-biometric-assertion:v1:{device_id}:{approval_id}:{biometric_challenge_nonce}:{payload_sha256}:{decision}:{ts}:{modality}`
     *   with a fresh hardware-backed StrongBox/TEE ECDSA signature
     * - Keeps the approval pending on EVERY failure (`toctou_verified == false`, expired ack, clock skew,
     *   `null` signature, legacy/software key provenance, missing `hardware_attestation_verified` on `"once"`,
     *   DNS/redirect block, network failure, or non-200 HTTP).
     */
    suspend fun submitTransactionalDecision(
        card: MeshRemoteApprovalCard,
        decision: String,
        session: PairedMeshSession? = activePairedSession
    ): TransactionalDecisionOutcome {
        if (card.isPreviewFixture) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "preview_fixture_rejected",
                errorMessage = "Refused preview/demo fixture approval card at live /decide boundary."
            )
        }
        val committed = activePairedSession
        val active = session ?: return TransactionalDecisionOutcome.keepPendingFailure(
            approvalId = card.approvalId,
            errorCode = "endpoint_unpaired",
            errorMessage = "No verified QR-pinned desktop LAN node is paired; approval kept pending."
        )
        if (committed == null || active != committed || !active.hasQrPinnedDesktopPubkey) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "unpinned_session",
                errorMessage = "Active QR-pinned paired session with pinned desktopPubkeyHex is required; approval kept pending."
            )
        }
        val decideUrl = "${active.endpoint.trimEnd('/')}/api/mesh/approvals/${card.approvalId}/decide"
        if (!allowTailnet && isTailscaleEndpointHost(decideUrl)) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "tailnet_opt_in_required",
                errorMessage = "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
            )
        }
        if (networkController.isHardLocked) {
            try {
                networkController.recordPreConnectBlock(
                    purpose = "mesh_decide_approval",
                    url = decideUrl,
                    method = "POST",
                    reason = "air_gap_hard_locked",
                    hardLocked = true
                )
            } catch (fatal: NativeBridgeFatalException) {
                throw fatal
            } catch (_: PrivacyLedgerOutcomeException) {
                // Keep approval pending fail-closed with air_gap_hard_locked below
            }
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "air_gap_hard_locked",
                errorMessage = "Air-Gap Hard Lock is active; remote approval kept pending."
            )
        }
        val canonicalDecision = when (decision.trim().lowercase(Locale.US)) {
            "once", "approve_once" -> "once"
            "deny", "reject" -> "deny"
            else -> return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "invalid_decision",
                errorMessage = "Remote approvals strictly support 'once' or 'deny' (YOLO forbidden)."
            )
        }
        if (!card.hasValidWireFields) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "invalid_approval_card",
                errorMessage = "Approval card missing valid biometric_challenge_nonce or 64-hex payload_sha256."
            )
        }
        val tsMs = clockMs()
        if (card.expiresAtUnixMs <= tsMs) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "approval_expired",
                errorMessage = "Approval card '${card.approvalId}' expired (${card.expiresAtUnixMs} <= $tsMs); approval kept pending."
            )
        }
        if (!active.biometricKeyProvenance.allowedForRemoteApprovalRelease) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "untrusted_key_provenance",
                errorMessage = "Refused '${active.biometricKeyProvenance.wireValue}' key; StrongBox/TEE hardware attestation required."
            )
        }

        val transcript = MeshWireValidator.buildBiometricAssertionTranscript(
            deviceId = active.deviceId,
            approvalId = card.approvalId,
            biometricChallengeNonce = card.biometricChallengeNonce,
            payloadSha256 = card.payloadSha256,
            decision = canonicalDecision,
            timestampMs = tsMs,
            biometricModality = active.biometricModality
        )

        val signedAssertion = try {
            biometricProvider.signApprovalAssertion(
                transcriptUtf8 = transcript,
                approvalId = card.approvalId,
                toolName = card.toolName,
                decision = canonicalDecision
            )
        } catch (err: Throwable) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "biometric_signing_failed",
                errorMessage = err.message ?: "Hardware biometric signing failed; approval kept pending."
            )
        }

        if (signedAssertion == null || signedAssertion.signatureDerHex.isBlank()) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "null_biometric_signature",
                errorMessage = "Biometric prompt cancelled or returned null signature; approval kept pending."
            )
        }
        if (!signedAssertion.provenance.allowedForRemoteApprovalRelease) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "untrusted_key_provenance",
                errorMessage = "Refused '${signedAssertion.provenance.wireValue}' assertion; hardware StrongBox/TEE required."
            )
        }
        if (canonicalDecision == "once" &&
            signedAssertion.attestationChainDerBase64.isEmpty() &&
            active.attestationChainDerBase64.isEmpty()
        ) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "hardware_attestation_missing",
                errorMessage = "Hardware X.509 attestation chain missing; approval kept pending."
            )
        }

        return try {
            val effectiveTranscript = if (!signedAssertion.biometricModality.equals(active.biometricModality, ignoreCase = true)) {
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "biometric_modality_mismatch",
                    errorMessage = "Signed biometric modality diverged from enrolled hardware modality."
                )
            } else {
                transcript
            }
            check(effectiveTranscript.isNotEmpty())

            val decisionBundle = coreBridge.decideRemoteApproval(
                approvalId = card.approvalId,
                payloadSha256 = card.payloadSha256,
                decision = canonicalDecision,
                biometricModality = signedAssertion.biometricModality,
                deviceId = active.deviceId,
                endpoint = active.endpoint,
                timestampMs = tsMs,
                biometricChallengeNonce = card.biometricChallengeNonce,
                keyProvenance = signedAssertion.provenance,
                p256PublicKeyX963Hex = signedAssertion.p256PublicKeyX963Hex,
                p256PublicKeyDerHex = signedAssertion.p256PublicKeyDerHex,
                p256SignatureDerHex = signedAssertion.signatureDerHex,
                attestationChainDerBase64 = signedAssertion.attestationChainDerBase64.ifEmpty {
                    active.attestationChainDerBase64
                },
                ed25519BiometricPubkeyHex = signedAssertion.ed25519BiometricPubkeyHex,
                ed25519AssertionSigHex = signedAssertion.ed25519AssertionSigHex,
                approvalCardJson = card.toCanonicalSignedCardJsonOrNull()
            )

            val httpResp = networkController.performMeshRequest(
                url = decideUrl,
                method = "POST",
                bodyUtf8 = decisionBundle.requestBodyJson,
                purpose = "mesh_decide_approval",
                tlsFingerprintSha256Hex = active.tlsCertFingerprintSha256Hex,
                emitOutcomeOnHttp2xx = false,
                allowTailnet = allowTailnet
            )
            if (httpResp.statusCode != 200) {
                val detail = runCatching {
                    val obj = JSONObject(httpResp.bodyUtf8)
                    obj.optString("detail").ifBlank { obj.optString("error") }
                }.getOrDefault("")
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "http_${httpResp.statusCode}",
                    errorMessage = if (detail.isNotBlank()) {
                        "Desktop rejected decision (HTTP ${httpResp.statusCode}): $detail"
                    } else {
                        "Desktop rejected decision (HTTP ${httpResp.statusCode}); approval kept pending."
                    }
                )
            }

            val reqBodyByteLen = decisionBundle.requestBodyJson.toByteArray(StandardCharsets.UTF_8).size.toLong()
            val measuredDecideBodyTx = if (httpResp.measuredBodyTxBytes > 0L) httpResp.measuredBodyTxBytes else reqBodyByteLen
            val estimatedDecideHeaderTx = httpResp.estimatedHeaderTxBytes.coerceAtLeast(1L)
            val totalDecideTx = estimatedDecideHeaderTx + measuredDecideBodyTx
            val decideRxBytes = httpResp.bodyBytes.size.toLong()

            val verifyNowMs = clockMs()
            val serverAck = try {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = httpResp.bodyUtf8,
                    expectedApprovalId = card.approvalId,
                    expectedPayloadSha256 = card.payloadSha256,
                    requestedDecision = canonicalDecision,
                    approvalExpiresAtUnixMs = card.expiresAtUnixMs,
                    approvalCreatedAtUnixMs = card.createdAtMs.takeIf { it > 0L },
                    nowUnixMs = verifyNowMs,
                    expectedDesktopPubkeyHex = active.qrPinnedDesktopPubkeyHex,
                    expectedDeviceId = active.deviceId,
                    expectedChallengeNonce = card.biometricChallengeNonce,
                    requireDesktopSignature = true,
                    expectedToctouMode = card.toctouMode.takeIf { it.isNotBlank() && it != "none" }
                )
            } catch (verifyErr: Throwable) {
                emitSingleAuthoritativeMeshOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_decide_approval",
                        url = decideUrl,
                        resolvedIp = httpResp.resolvedIp,
                        method = "POST",
                        statusCode = httpResp.statusCode,
                        txBytes = totalDecideTx,
                        rxBytes = decideRxBytes,
                        blocked = false,
                        hardLocked = false,
                        estimatedHeaderTxBytes = estimatedDecideHeaderTx,
                        measuredBodyTxBytes = measuredDecideBodyTx,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    )
                )
                throw verifyErr
            }
            if (!serverAck.toctouVerified) {
                emitSingleAuthoritativeMeshOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_decide_approval",
                        url = decideUrl,
                        resolvedIp = httpResp.resolvedIp,
                        method = "POST",
                        statusCode = httpResp.statusCode,
                        txBytes = totalDecideTx,
                        rxBytes = decideRxBytes,
                        blocked = false,
                        hardLocked = false,
                        estimatedHeaderTxBytes = estimatedDecideHeaderTx,
                        measuredBodyTxBytes = measuredDecideBodyTx,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    )
                )
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "toctou_unverified",
                    errorMessage = "Desktop hub reported toctou_verified == false; approval kept pending."
                )
            }

            // Route live /decide HTTP 200 responses through single-source split-byte accounting
            // (`txAccountingBasis = estimated_headers_measured_body`) with decideResponseJson = rawResponseBody
            // BEFORE returning a committed decision (Task 2 + P1 #4 + M3).
            emitSingleAuthoritativeMeshOutcome(
                NetworkSocketOutcome(
                    purpose = "mesh_decide_ack_verified",
                    url = decideUrl,
                    resolvedIp = httpResp.resolvedIp,
                    method = "POST",
                    statusCode = httpResp.statusCode,
                    txBytes = totalDecideTx,
                    rxBytes = decideRxBytes,
                    blocked = false,
                    hardLocked = false,
                    deviceId = active.deviceId,
                    timestampMs = verifyNowMs,
                    desktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex,
                    estimatedHeaderTxBytes = estimatedDecideHeaderTx,
                    measuredBodyTxBytes = measuredDecideBodyTx,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                    decideResponseJson = httpResp.bodyUtf8,
                    expectedApprovalId = card.approvalId,
                    expectedDecision = canonicalDecision,
                    expectedPayloadSha256 = card.payloadSha256
                )
            )

            livePendingApprovals = livePendingApprovals.filterNot { it.approvalId == card.approvalId }

            TransactionalDecisionOutcome(
                committed = true,
                keepPending = false,
                approvalId = card.approvalId,
                decision = canonicalDecision,
                serverAck = serverAck
            )
        } catch (fatal: NativeBridgeFatalException) {
            throw fatal
        } catch (ledgerErr: PrivacyLedgerOutcomeException) {
            TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = ledgerErr.errorCode.ifBlank { "ledger_outcome_failed" },
                errorMessage = ledgerErr.message ?: "Failed recording verified /decide outcome into PrivacyLedger."
            )
        } catch (err: Throwable) {
            val code = if (err.message?.contains("toctou_verified == false") == true) {
                "toctou_unverified"
            } else if (err.message?.contains("expired", ignoreCase = true) == true) {
                "ack_or_approval_expired"
            } else {
                "decision_commit_failed"
            }
            TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = code,
                errorMessage = err.message ?: "Remote approval commit failed; approval kept pending."
            )
        }
    }

    private fun emitSingleAuthoritativeMeshOutcome(outcome: NetworkSocketOutcome) {
        if (networkController.isBoundToBridge(coreBridge)) {
            networkController.emitOutcome(outcome)
        } else {
            networkController.recordTelemetryOnly(outcome)
            coreBridge.recordNetworkOutcome(outcome)
        }
    }

    companion object {
        fun generateFreshChallengeNonceHex(): String {
            val bytes = ByteArray(32)
            SecureRandom().nextBytes(bytes)
            return MeshWireValidator.encodeHex(bytes)
        }

        fun parseQrPinnedPendingSessionOrThrow(
            pairingUri: String,
            deviceId: String,
            stagedAtMs: Long = System.currentTimeMillis(),
            allowTailnet: Boolean = false
        ): QrPinnedPendingMeshSession {
            val trimmed = pairingUri.trim()
            val uri = try {
                URI(trimmed)
            } catch (err: Exception) {
                throw IllegalArgumentException("Malformed QR pairing URI '$trimmed': ${err.message}", err)
            }
            val rawQuery = uri.rawQuery
            if (rawQuery.isNullOrBlank()) {
                throw IllegalStateException(
                    "QR-pinned pairing URI with 64-hex desktop pubkey ('pk=') is required; unpinned LAN endpoints are forbidden."
                )
            }
            val params = mutableMapOf<String, String>()
            for (pair in rawQuery.split('&')) {
                if (pair.isBlank()) continue
                val eq = pair.indexOf('=')
                if (eq <= 0) continue
                val k = URLDecoder.decode(pair.substring(0, eq), StandardCharsets.UTF_8.name()).trim().lowercase(Locale.US)
                val v = URLDecoder.decode(pair.substring(eq + 1), StandardCharsets.UTF_8.name()).trim()
                params[k] = v
            }
            val desktopPubkeyHex = (
                params["pk"]
                    ?: params["desktop_pubkey_hex"]
                    ?: params["desktop_public_key_hex"]
                    ?: params["pubkey"]
                )?.trim()?.lowercase(Locale.US).orEmpty()
            if (!MeshWireValidator.isValidHex(desktopPubkeyHex, 32)) {
                throw IllegalStateException(
                    "QR-pinned pairing URI missing valid 64-hex desktop Ed25519 pubkey ('pk='); refusing unpinned pairing."
                )
            }
            val endpoint = when {
                !params["ep"].isNullOrBlank() -> params["ep"]!!.trim().trimEnd('/')
                !params["endpoint"].isNullOrBlank() -> params["endpoint"]!!.trim().trimEnd('/')
                uri.scheme.equals("http", ignoreCase = true) || uri.scheme.equals("https", ignoreCase = true) -> {
                    val portPart = if (uri.port > 0) ":${uri.port}" else ""
                    "${uri.scheme.lowercase(Locale.US)}://${uri.host}$portPart"
                }
                else -> ""
            }
            if (endpoint.isBlank()) {
                throw IllegalStateException("QR-pinned pairing URI missing LAN endpoint ('ep=').")
            }
            validateAndroidPairingEndpointTransportOrThrow(endpoint)
            val endpointHost = runCatching { URI(endpoint).host }.getOrNull()
                ?.removeSurrounding("[", "]")
                ?.trim()
                ?.lowercase(Locale.US)
                .orEmpty()
            val cleanHostNoDot = endpointHost.trimEnd('.')
            if ((cleanHostNoDot == "ts.net" || cleanHostNoDot.endsWith(".ts.net")) &&
                !isCanonicalTailscaleMagicDnsHost(cleanHostNoDot)
            ) {
                throw IllegalStateException(
                    "Blocked: Malformed Tailscale MagicDNS hostname '$endpointHost' in QR pairing URI."
                )
            }
            if (!allowTailnet && isTailscaleEndpointHost(endpoint)) {
                throw IllegalStateException(
                    "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in in Control Plane."
                )
            }
            val fpPrefix = params["fp"]?.trim()?.lowercase(Locale.US)?.takeIf {
                it.length in 8..64 && it.all { ch -> ch in '0'..'9' || ch in 'a'..'f' }
            }
            val rawTlsFpKey = listOf("tls_fp", "tls_fingerprint", "cert_fp", "spki_fp")
                .firstOrNull { params.containsKey(it) }
            val tlsFpHex = if (rawTlsFpKey != null) {
                try {
                    PinnedTlsSocketFactory.normalizeSha256PinHexOrThrow(params[rawTlsFpKey].orEmpty())
                } catch (err: IllegalArgumentException) {
                    throw IllegalStateException(
                        "QR-pinned pairing URI contains malformed TLS SHA-256 fingerprint ('$rawTlsFpKey='): ${err.message}",
                        err
                    )
                }
            } else {
                null
            }
            return QrPinnedPendingMeshSession(
                pairingUri = trimmed,
                endpoint = endpoint,
                deviceId = deviceId.trim(),
                desktopPubkeyHex = desktopPubkeyHex,
                desktopFingerprintPrefixHex = fpPrefix,
                stagedAtMs = stagedAtMs,
                tlsCertFingerprintSha256Hex = tlsFpHex
            )
        }

        const val DEFAULT_EMULATOR_LOOPBACK_PAIRING_ENDPOINT: String = "https://10.0.2.2:8443"
        val PERMITTED_CLEARTEXT_LOOPBACK_HOSTS: Set<String> = setOf(
            "127.0.0.1",
            "localhost",
            "::1"
        )

        /**
         * AN-1 & MC1: Aligns Android desktop pairing transport with `res/xml/network_security_config.xml`.
         * Requires `https://` TLS for all remote/RFC-1918 LAN endpoints (including `10.0.2.2`), permitting `http://`
         * strictly for local loopback (`127.0.0.1`, `localhost`, `::1`),
         * and fails closed with an actionable QR-pinned TLS pairing message instead of an opaque OS cleartext error.
         */
        fun validateAndroidPairingEndpointTransportOrThrow(endpointUrl: String): String {
            val cleaned = endpointUrl.trim()
            val parsed = try {
                URI(cleaned)
            } catch (err: Exception) {
                throw IllegalArgumentException("Malformed pairing endpoint URL '$cleaned': ${err.message}", err)
            }
            val scheme = parsed.scheme?.lowercase(Locale.US)
                ?: throw IllegalStateException("Blocked: Pairing endpoint '$cleaned' is missing https:// scheme.")
            val host = (parsed.host ?: "").removeSurrounding("[", "]").trim().lowercase(Locale.US)
            if (host.isBlank()) {
                throw IllegalStateException("Blocked: Pairing endpoint '$cleaned' is missing a valid host.")
            }
            if (scheme == "https") {
                return cleaned
            }
            if (scheme == "http") {
                if (host in PERMITTED_CLEARTEXT_LOOPBACK_HOSTS) {
                    return cleaned
                }
                throw IllegalStateException(
                    "Blocked: Plain http:// LAN pairing to '$host' is rejected by Android cleartext policy (network_security_config.xml). " +
                        "Scan the desktop Selfware pinned-HTTPS pairing QR (https://<lan-ip>:<tls-port> with tls_fp= SHA-256 certificate pin), " +
                        "or use http://127.0.0.1 / http://localhost / http://[::1] strictly for local loopback."
                )
            }
            throw IllegalStateException(
                "Blocked: Unsupported pairing scheme '$scheme://'; use https:// TLS for LAN pairing."
            )
        }

        /** Returns `true` iff `host` is a canonical RFC-1123 `*.ts.net` Tailscale MagicDNS hostname (`>= 3` labels). */
        fun isCanonicalTailscaleMagicDnsHost(host: String): Boolean {
            val lower = host.trim().lowercase(Locale.US)
            if (!lower.endsWith(".ts.net") || lower.length > 253) return false
            val labels = lower.split('.')
            if (labels.size < 3) return false
            return labels.all { label ->
                label.isNotEmpty() &&
                    label.length <= 63 &&
                    !label.startsWith('-') &&
                    !label.endsWith('-') &&
                    label.all { ch -> ch in 'a'..'z' || ch in '0'..'9' || ch == '-' }
            }
        }

        /** Returns `true` iff [endpointUrl] targets Tailscale CGNAT (`100.64.0.0/10` \ `100.100.100.200`, incl. `::ffff:`) or `*.ts.net`. */
        fun isTailscaleEndpointHost(endpointUrl: String): Boolean {
            val parsed = runCatching { URI(endpointUrl.trim()) }.getOrNull() ?: return false
            val host = (parsed.host ?: "").removeSurrounding("[", "]").trim().lowercase(Locale.US)
            if (host.isEmpty()) return false
            val cleanNoDot = host.trimEnd('.')
            if (cleanNoDot == "ts.net" || cleanNoDot.endsWith(".ts.net")) return true
            return AirGapNetworkController.isTailscaleCgnatIpLiteral(host)
        }
    }
}

private val PERMITTED_VAULT_LOCK_FILENAMES: Set<String> = setOf(
    ".vault.lock",
    ".keystore_provision.lock"
)

/**
 * Best-effort overwrites and unlinks any stray non-lockfile files/subdirectories remaining under
 * [vaultDir] (plus any ephemeral `selfware_tts_verify_*` / `selfware_health_*` cache artifacts in
 * sibling `cache` directory) and returns the exact count of non-lockfile artifacts that still exist.
 */
internal fun sweepAndCountResidualVaultAndCacheArtifacts(
    vaultDir: File,
    extraCacheDirs: List<File> = emptyList()
): Int {
    fun overwriteAndDeletePath(target: File) {
        runCatching {
            val p = target.toPath()
            if (java.nio.file.Files.isSymbolicLink(p)) {
                java.nio.file.Files.deleteIfExists(p)
                return
            }
            if (target.isDirectory) {
                target.listFiles()?.forEach { child -> overwriteAndDeletePath(child) }
                target.delete()
            } else if (target.isFile) {
                val len = target.length().coerceIn(0L, 1_048_576L).toInt()
                if (len > 0) {
                    java.io.RandomAccessFile(target, "rws").use { raf ->
                        raf.seek(0L)
                        raf.write(ByteArray(len))
                    }
                }
                if (!target.delete()) {
                    java.nio.file.Files.deleteIfExists(p)
                }
            }
        }
    }

    if (vaultDir.exists()) {
        vaultDir.listFiles()?.forEach { child ->
            if (child.name !in PERMITTED_VAULT_LOCK_FILENAMES) {
                overwriteAndDeletePath(child)
            }
        }
    }

    val inferredAppCache = vaultDir.parentFile?.parentFile?.let { appRoot ->
        File(appRoot, "cache").takeIf { it.isDirectory }
    }
    val cacheDirs = buildList {
        inferredAppCache?.let { add(it) }
        addAll(extraCacheDirs)
    }.distinct()
    for (cacheDir in cacheDirs) {
        cacheDir.listFiles()?.forEach { f ->
            if (f.name.startsWith("selfware_tts_verify_") ||
                f.name.startsWith("selfware_health_") ||
                f.name.startsWith("selfware_pcm_")
            ) {
                overwriteAndDeletePath(f)
            }
        }
    }

    var residual = 0
    fun countRemainingInVault(dir: File) {
        dir.listFiles()?.forEach { child ->
            if (dir == vaultDir && child.name in PERMITTED_VAULT_LOCK_FILENAMES && child.isFile) {
                return@forEach
            }
            if (child.isDirectory) {
                residual += 1
                countRemainingInVault(child)
            } else {
                residual += 1
            }
        }
    }
    if (vaultDir.exists()) {
        countRemainingInVault(vaultDir)
    }
    for (cacheDir in cacheDirs) {
        cacheDir.listFiles()?.forEach { f ->
            if (f.exists() && (
                    f.name.startsWith("selfware_tts_verify_") ||
                        f.name.startsWith("selfware_health_") ||
                        f.name.startsWith("selfware_pcm_")
                    )
            ) {
                residual += 1
            }
        }
    }
    return residual
}

/**
 * Pure fail-closed reconciliation of native vault zeroization, Android hardware Keystore alias
 * deletion, and residual artifact verification (`§2.6` / `AGENTS.md` Rule 3).
 */
internal fun reconcileWholeVaultCryptographicWipe(
    nativeResult: HealthWipeResult,
    keystoreReport: StrongBoxKeystoreManager.KeystoreWipeVerificationReport,
    residualVaultOrCacheArtifacts: Int,
    biometricVerified: Boolean = false,
    requireBiometricVerification: Boolean = true
): HealthWipeResult {
    val totalResidualArtifacts =
        residualVaultOrCacheArtifacts.coerceAtLeast(0) + keystoreReport.remainingWrappedFiles.size
    val failed = mutableListOf<String>()
    if (requireBiometricVerification && !biometricVerified) {
        failed += "Class 3 Biometric Authentication Required"
    }
    if (!nativeResult.ok || !nativeResult.keyZeroized) {
        failed += (nativeResult.error?.takeIf { it.isNotBlank() } ?: "Native Vault Zeroization Failed")
    }
    if (!keystoreReport.keystoreVerifiedEmpty) {
        val aliasDetail = if (keystoreReport.remainingAliases.isNotEmpty()) {
            " (${keystoreReport.remainingAliases.joinToString(",")})"
        } else {
            ""
        }
        failed += "Hardware Keystore Deletion Failed$aliasDetail"
    }
    if (!keystoreReport.ok && keystoreReport.keystoreVerifiedEmpty && keystoreReport.remainingWrappedFiles.isNotEmpty()) {
        failed += "Wrapped Key Blob Deletion Failed (${keystoreReport.remainingWrappedFiles.joinToString(",")})"
    }
    if (residualVaultOrCacheArtifacts > 0) {
        failed += "Residual Vault/Cache Artifacts Remain ($residualVaultOrCacheArtifacts)"
    }

    val overallOk = (!requireBiometricVerification || biometricVerified) &&
        nativeResult.ok &&
        nativeResult.keyZeroized &&
        keystoreReport.ok &&
        keystoreReport.keystoreVerifiedEmpty &&
        totalResidualArtifacts == 0 &&
        failed.isEmpty()

    val combinedError = if (overallOk) {
        null
    } else {
        "Wipe Incomplete: ${failed.joinToString("; ")}"
    }

    return nativeResult.copy(
        ok = overallOk,
        platformKeyDeleted = keystoreReport.ok && keystoreReport.keystoreVerifiedEmpty,
        keystoreVerifiedEmpty = keystoreReport.keystoreVerifiedEmpty,
        residualArtifacts = totalResidualArtifacts,
        failedSubsystems = failed,
        biometricVerified = biometricVerified,
        error = combinedError
    )
}

/**
 * Exact mirror of Rust `validate_state_kv_override_for_posture` (`ffi.rs:1940`) +
 * `validate_kv_precision_for_posture` (`neural.rs:606`) used to verify Q8_0 KV eligibility
 * honestly in real-device & CI test harnesses (`New P2`, Rule-5 Android twin of iOS).
 */
enum class ExpectedQ8KvOutcome(val wireCode: String) {
    MUST_SUCCEED("must_succeed"),
    MUST_REFUSE_UNMEASURED_POSTURE("must_refuse_unmeasured_posture"),
    MUST_REFUSE_INCOMPATIBLE_POSTURE("must_refuse_incompatible_posture")
}

data class AndroidQ8KvPostureSnapshot(
    val ramMeasured: Boolean,
    val thermalMeasured: Boolean,
    val totalRamMb: Long,
    val availableRamMb: Long,
    val effectiveThermalCode: Int,
    val lowPowerMode: Boolean,
    val memoryPressureActive: Boolean
) {
    val effectiveAvailableRamMb: Long
        get() = if (memoryPressureActive) minOf(availableRamMb, 2_048L) else availableRamMb

    val expectedQ8Outcome: ExpectedQ8KvOutcome
        get() {
            val postureFullyMeasured =
                ramMeasured && thermalMeasured && totalRamMb > 0L && effectiveAvailableRamMb > 0L
            if (!postureFullyMeasured) return ExpectedQ8KvOutcome.MUST_REFUSE_UNMEASURED_POSTURE
            if (memoryPressureActive ||
                effectiveThermalCode >= 2 ||
                totalRamMb <= 6_144L ||
                effectiveAvailableRamMb < 3_584L ||
                lowPowerMode
            ) {
                return ExpectedQ8KvOutcome.MUST_REFUSE_INCOMPATIBLE_POSTURE
            }
            return ExpectedQ8KvOutcome.MUST_SUCCEED
        }
}

data class AndroidQ8KvEvaluationResult(
    val ok: Boolean,
    val detail: String
)

object AndroidQ8KvPostureEvaluator {
    fun snapshotFromProbeJson(root: JSONObject): AndroidQ8KvPostureSnapshot {
        val profile = root.optJSONObject("profile") ?: JSONObject()
        val plan = root.optJSONObject("plan") ?: JSONObject()
        val ramMeasured = profile.optBoolean("ram_measured", false)
        val profileThermalMeasured = profile.optBoolean("thermal_measured", false)
        val totalRamMb = profile.optLong("total_ram_mb", 0L)
        val availableRamMb = profile.optLong("available_ram_mb", 0L)
        val lowPowerMode = profile.optBoolean("low_power_mode", false)
        val urgentTc = root.optInt("urgent_thermal_code", 255)
        val urgentTm = urgentTc in 0..3
        val thermalMeasured = profileThermalMeasured || urgentTm
        val profileTc = when (profile.optString("thermal_state", "").lowercase(Locale.US)) {
            "nominal" -> 0
            "fair" -> 1
            "serious" -> 2
            "critical" -> 3
            else -> 0
        }
        val effectiveTc = when {
            profileThermalMeasured && urgentTm -> maxOf(profileTc, urgentTc)
            profileThermalMeasured -> profileTc
            urgentTm -> urgentTc
            else -> 255
        }
        val notes = plan.optString("notes", "")
        val memoryPressureActive = notes.contains("memory_pressure_downgraded")
        return AndroidQ8KvPostureSnapshot(
            ramMeasured = ramMeasured,
            thermalMeasured = thermalMeasured,
            totalRamMb = totalRamMb,
            availableRamMb = availableRamMb,
            effectiveThermalCode = effectiveTc,
            lowPowerMode = lowPowerMode,
            memoryPressureActive = memoryPressureActive
        )
    }

    fun evaluate(
        posture: AndroidQ8KvPostureSnapshot,
        response: SetKvPrecisionResponse
    ): AndroidQ8KvEvaluationResult {
        val expected = posture.expectedQ8Outcome
        val desc = "total=${posture.totalRamMb}MiB avail=${posture.effectiveAvailableRamMb}MiB " +
            "ram_measured=${posture.ramMeasured} thermal_measured=${posture.thermalMeasured} " +
            "thermal_code=${posture.effectiveThermalCode} low_power=${posture.lowPowerMode} " +
            "mem_pressure=${posture.memoryPressureActive}"
        val errText = response.error.orEmpty()
        return when (expected) {
            ExpectedQ8KvOutcome.MUST_SUCCEED -> {
                if (response.ok) {
                    AndroidQ8KvEvaluationResult(true, "4 modes switched cleanly ($desc)")
                } else {
                    AndroidQ8KvEvaluationResult(
                        false,
                        "setKvPrecision(q8_0) failed on eligible unconstrained posture ($desc): ${errText.ifBlank { "ok=false with empty error" }}"
                    )
                }
            }
            ExpectedQ8KvOutcome.MUST_REFUSE_INCOMPATIBLE_POSTURE -> {
                if (response.ok) {
                    AndroidQ8KvEvaluationResult(
                        false,
                        "setKvPrecision(q8_0) unexpectedly succeeded despite constrained posture ($desc)"
                    )
                } else if (errText.contains("incompatible_kv_for_posture", ignoreCase = true) ||
                    errText.contains("constrained RAM", ignoreCase = true) ||
                    errText.contains("thermal posture", ignoreCase = true) ||
                    errText.contains("memory-pressure", ignoreCase = true)
                ) {
                    AndroidQ8KvEvaluationResult(
                        true,
                        "q8_0 honestly refused by incompatible_kv_for_posture ($desc): $errText"
                    )
                } else {
                    AndroidQ8KvEvaluationResult(
                        false,
                        "setKvPrecision(q8_0) returned ok=false without typed incompatible_kv_for_posture error ($desc): ${errText.ifBlank { "<empty>" }}"
                    )
                }
            }
            ExpectedQ8KvOutcome.MUST_REFUSE_UNMEASURED_POSTURE -> {
                if (response.ok) {
                    AndroidQ8KvEvaluationResult(
                        false,
                        "setKvPrecision(q8_0) unexpectedly succeeded while posture is unmeasured ($desc)"
                    )
                } else if (errText.contains("unmeasured_device_posture", ignoreCase = true) ||
                    errText.contains("unmeasured", ignoreCase = true)
                ) {
                    AndroidQ8KvEvaluationResult(
                        true,
                        "q8_0 honestly refused by unmeasured_device_posture ($desc): $errText"
                    )
                } else {
                    AndroidQ8KvEvaluationResult(
                        false,
                        "setKvPrecision(q8_0) returned ok=false without typed unmeasured_device_posture error ($desc): ${errText.ifBlank { "<empty>" }}"
                    )
                }
            }
        }
    }
}


