package design.selfware.substrate.bridge

import android.content.Context
import android.os.Looper
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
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
import java.security.MessageDigest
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
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLEngine
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.SSLSession
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.TrustManager
import javax.net.ssl.X509ExtendedTrustManager
import java.net.InetSocketAddress
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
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

/**
 * Typed failure causes surfaced via `sw_mobile_permission_guide_json(NULL, "__last_init_error__")` (`FFI-4`)
 * when `sw_mobile_init` returns a null handle (`0L`).
 */
enum class NativeInitFailureCause(val wireCode: String) {
    WEAK_OR_EXAMPLE_KEY("weak_or_example_key"),
    KEY_AUTH_FAILED("key_auth_failed"),
    DOWNGRADE_BLOCKED("downgrade_blocked"),
    MIGRATION_FAILED("migration_failed"),
    CORRUPT_LEDGER("corrupt_ledger"),
    CORRUPT_VAULT("corrupt_vault"),
    INVALID_PATH("invalid_path"),
    INTERNAL_PANIC("internal_panic"),
    UNKNOWN("unknown_init_error");

    companion object {
        fun fromWireCodeOrNull(raw: String?): NativeInitFailureCause? {
            val clean = raw?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() } ?: return null
            return entries.firstOrNull { it != UNKNOWN && it.wireCode == clean }
        }

        fun inferFromText(text: String?): NativeInitFailureCause {
            val lower = text?.lowercase(Locale.US).orEmpty()
            return when {
                lower.contains("weak_or_example_key") || lower.contains("weak key") || lower.contains("example key") || lower.contains("all-zero") ->
                    WEAK_OR_EXAMPLE_KEY
                lower.contains("key_auth_failed") || lower.contains("authentication tag") || lower.contains("gcm tag") || lower.contains("decryption failed") ->
                    KEY_AUTH_FAILED
                lower.contains("downgrade_blocked") || lower.contains("downgrade") ->
                    DOWNGRADE_BLOCKED
                lower.contains("migration_failed") || lower.contains("migration") ->
                    MIGRATION_FAILED
                lower.contains("corrupt_ledger") ->
                    CORRUPT_LEDGER
                lower.contains("invalid_path") || lower.contains("symlink") || lower.contains("vault_dir_utf8") ->
                    INVALID_PATH
                lower.contains("internal_panic") || lower.contains("panic caught at sw_mobile_init") ->
                    INTERNAL_PANIC
                lower.contains("corrupt_vault") || lower.contains("corrupt") ->
                    CORRUPT_VAULT
                else -> UNKNOWN
            }
        }
    }
}

/** Structured `sw_mobile_init` diagnostic surfaced via `sw_mobile_permission_guide_json(0L, "__last_init_error__")` (`B-P2-7`). */
data class NativeInitDiagnostic(
    val errorCode: String,
    val detail: String,
    val recoverable: Boolean,
    val failedPhase: String? = null,
    val remediation: String? = null,
    val causeKind: NativeInitFailureCause =
        NativeInitFailureCause.fromWireCodeOrNull(errorCode)
            ?: NativeInitFailureCause.inferFromText("$errorCode $detail")
)

/** Typed initialization exception naming the exact `FFI-4` / `B-P2-7` cause, `errorCode`, `detail`, and `recoverable` posture when `sw_mobile_init` fails. */
class NativeSubstrateInitException(
    val causeKind: NativeInitFailureCause,
    val errorCode: String,
    val detail: String,
    val recoverable: Boolean = false,
    val failedPhase: String? = null,
    val remediation: String? = null
) : IllegalStateException(
    buildString {
        append("sw_mobile_init failed [").append(errorCode).append("]: ").append(detail)
        if (!failedPhase.isNullOrBlank()) {
            append(" (phase=").append(failedPhase).append(", recoverable=").append(recoverable).append(')')
        }
    }
) {
    val lastInitDiagnostic: NativeInitDiagnostic
        get() = NativeInitDiagnostic(
            errorCode = errorCode,
            detail = detail,
            recoverable = recoverable,
            failedPhase = failedPhase,
            remediation = remediation,
            causeKind = causeKind
        )
}

/**
 * Low-level JNI bridge binding directly to `libselfware_mobile.so` (built from `crates/selfware-mobile`).
 * Every method maps 1-to-1 to the C-ABI contract in `crates/selfware-mobile/include/selfware_mobile.h`.
 */
object SelfwareCoreJni {
    @Volatile
    var isLoaded: Boolean = false
        private set

    val isNativeLoaded: Boolean
        get() = isLoaded

    @Volatile
    var loadError: String? = null
        private set

    init {
        try {
            System.loadLibrary("selfware_mobile")
            System.loadLibrary("selfware_mobile_jni")
            isLoaded = true
        } catch (err: UnsatisfiedLinkError) {
            isLoaded = false
            loadError = err.message
                ?: "libselfware_mobile.so / libselfware_mobile_jni.so not found in jniLibs/arm64-v8a"
        }
    }

    /**
     * Explicitly loads host-compiled `libselfware_mobile` + `libselfware_mobile_jni` (`.dylib` / `.so`)
     * for real end-to-end JNI -> Rust FFI contract tests on desktop JVMs (`P0 #1`).
     */
    @Synchronized
    internal fun loadHostNativeLibrariesForTest(hostLibDir: File): Boolean {
        if (isLoaded) return true
        val coreFile = File(hostLibDir, System.mapLibraryName("selfware_mobile"))
        val jniFile = File(hostLibDir, System.mapLibraryName("selfware_mobile_jni"))
        require(coreFile.isFile && jniFile.isFile) {
            "Missing host native libraries in ${hostLibDir.absolutePath}: expected ${coreFile.name} and ${jniFile.name}"
        }
        System.load(coreFile.absolutePath)
        System.load(jniFile.absolutePath)
        isLoaded = true
        loadError = null
        return true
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

    /** Maps to `sw_mobile_voice_command_with_context_v2(...)`. */
    @JvmStatic
    external fun nativeVoiceCommandWithContextV2(
        handle: Long,
        transcriptUtf8: String,
        activeAppIdUtf8: String?,
        activeWsIdUtf8: String?,
        uxContextJsonUtf8: String?,
        visionDigestJsonUtf8: String?,
        callback: TokenStreamCallback?
    ): String?

    /** Maps to `sw_mobile_package_workspace_zip_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativePackageWorkspaceZipJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_inspect_workspace_zip_json(zip_path_utf8)`. */
    @JvmStatic
    external fun nativeInspectWorkspaceZipJson(zipPathUtf8: String): String?

    /** Maps to `sw_mobile_vfs_retrieve_and_verify_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeVfsRetrieveAndVerifyJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_audit_layout_guidelines_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeAuditLayoutGuidelinesJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_list_app_archetypes_json(family_filter_or_null)`. */
    @JvmStatic
    external fun nativeListAppArchetypesJson(familyFilterOrNull: String?): String?

    /** Maps to `sw_mobile_recall_app_archetype_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeRecallAppArchetypeJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_sculpt_ui_surface_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeSculptUiSurfaceJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_apply_one_click_suggestion_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeApplyOneClickSuggestionJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_validate_ui_oracle_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeValidateUiOracleJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_markdown_context_roundtrip_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeMarkdownContextRoundtripJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_export_sanitized_blueprint_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeExportSanitizedBlueprintJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_sacred_space_disclaimer_json()`. */
    @JvmStatic
    external fun nativeSacredSpaceDisclaimerJson(): String?

    /** Maps to `sw_mobile_permission_guide_json(handle, task_utf8)`. */
    @JvmStatic
    external fun nativePermissionGuideJson(handle: Long, taskUtf8: String): String?

    /** Maps to `sw_mobile_permission_cards_json(handle)`. */
    @JvmStatic
    external fun nativePermissionCardsJson(handle: Long): String?

    /** Maps to `sw_mobile_vault_migration_status_json(handle)`. */
    @JvmStatic
    external fun nativeVaultMigrationStatusJson(handle: Long): String?

    /** Maps to `sw_mobile_assistant_turn_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeAssistantTurnJson(handle: Long, requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_assistant_thread_json(handle, request_json_utf8)`. */
    @JvmStatic
    external fun nativeAssistantThreadJson(handle: Long, requestJsonUtf8: String?): String?

    /** Maps to `sw_mobile_assistant_burn_thread_json(handle, thread_id_utf8)`. */
    @JvmStatic
    external fun nativeAssistantBurnThreadJson(handle: Long, threadIdUtf8: String?): String?

    /** Maps to `sw_mobile_ble_comovement_score_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeBleComovementScoreJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_readonly_nfc_checkpoint_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeReadonlyNfcCheckpointJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_rolling_shutter_pwm_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeRollingShutterPwmJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_low_ram_survival_plan_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeLowRamSurvivalPlanJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_acoustic_pomodoro_masker_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeAcousticPomodoroMaskerJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_swpqp1_qr_roundtrip_verify_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeSwpqp1QrRoundtripVerifyJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_dark_pattern_roachtel_shield_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeDarkPatternRoachtelShieldJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_ultrasonic_48khz_beacon_shield_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeUltrasonic48khzBeaconShieldJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_baro_mains_storm_outage_kit_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeBaroMainsStormOutageKitJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_non_nfc_tablet_qr_care_checkin_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeNonNfcTabletQrCareCheckinJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_imu_mag_bearing_inspector_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeImuMagBearingInspectorJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_discover_and_probe_endpoints_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeDiscoverAndProbeEndpointsJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_spawn_local_inference_stack_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeSpawnLocalInferenceStackJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_connect_openrouter_catalog_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeConnectOpenRouterCatalogJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_configure_and_register_endpoint_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeConfigureAndRegisterEndpointJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_bind_workload_routing_matrix_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeBindWorkloadRoutingMatrixJson(requestJsonUtf8: String): String?

    /** Maps to `sw_mobile_verify_endpoint_doctor_and_failover_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeVerifyEndpointDoctorAndFailoverJson(requestJsonUtf8: String): String?

    /**
     * Stateless Sacred-Space disclaimer fetch via `sw_mobile_sacred_space_disclaimer_json` when JNI
     * is loaded, falling back deterministically when native libraries are absent in JVM tests (`P1-2`).
     */
    fun sacredSpaceDisclaimerOrFallback(): SacredSpaceDisclaimerBridgeModel {
        if (!isLoaded) {
            return SacredSpaceDisclaimerBridgeModel.deterministicFallback()
        }
        return try {
            val raw = nativeSacredSpaceDisclaimerJson()
                ?: return SacredSpaceDisclaimerBridgeModel.deterministicFallback()
            SelfwareDeepAssistantJniParser.parseSacredSpaceDisclaimer(raw)
        } catch (_: UnsatisfiedLinkError) {
            SacredSpaceDisclaimerBridgeModel.deterministicFallback()
        } catch (_: Throwable) {
            SacredSpaceDisclaimerBridgeModel.deterministicFallback()
        }
    }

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
    fun notifyLifecycleUrgent(
        handle: Long,
        lifecycleCode: Int,
        thermalCode: Int
    ): Boolean {
        if (!isLoaded || handle == 0L) return false
        val clampedLifecycle = lifecycleCode.coerceIn(0, 3)
        val clampedThermal = thermalCode.coerceIn(0, 3)
        return try {
            nativeNotifyLifecycleUrgent(handle, clampedLifecycle, clampedThermal)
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
        val clampedThermal = thermalLevel.wireValue.toInt().coerceIn(0, 3)
        return when (event) {
            MobileLifecycleEvent.FOREGROUND ->
                notifyLifecycleUrgent(handle = handle, lifecycleCode = 0, thermalCode = clampedThermal)
            MobileLifecycleEvent.BACKGROUND ->
                notifyLifecycleUrgent(handle = handle, lifecycleCode = 2, thermalCode = clampedThermal)
            MobileLifecycleEvent.MEMORY_WARNING -> {
                // Memory warning occurs while foregrounded or backgrounded: preempt active ops lock-free
                // without clobbering `app_in_foreground_atomic` to false (`UrgentLifecycleCode >= 2`).
                val c1 = cancelActiveOperation(handle)
                val c2 = runCatching { nativeCancelOperation(handle, 0L) == 0 }.getOrDefault(false)
                c1 || c2
            }
            MobileLifecycleEvent.THERMAL_CHANGE ->
                if (clampedThermal >= 3) {
                    val c1 = cancelActiveOperation(handle)
                    val c2 = runCatching { nativeCancelOperation(handle, 0L) == 0 }.getOrDefault(false)
                    c1 || c2
                } else {
                    notifyLifecycleUrgent(handle = handle, lifecycleCode = 0, thermalCode = clampedThermal)
                }
        }
    }

    const val MAX_AIRLOCK_PAYLOAD_BYTES: Int = 16 * 1024 * 1024
    const val LAST_INIT_ERROR_PROBE_TASK: String = "__last_init_error__"

    @Volatile
    var nativeLastInitErrorProbeOverride: (() -> String?)? = null

    /**
     * Queries `sw_mobile_permission_guide_json(NULL, "__last_init_error__")` (`FFI-4` / `B-P2-7`) when
     * `sw_mobile_init` returns `0L`, parsing `last_init_diagnostic` / `diagnostic` (`error_code`, `detail`,
     * `recoverable` / `retryable`, `failed_phase`, `remediation`) and degrading gracefully when absent.
     */
    fun queryLastNativeInitDiagnostic(
        fallbackMessage: String = "sw_mobile_init returned null handle (0)."
    ): NativeInitDiagnostic = queryLastNativeInitFailure(fallbackMessage).lastInitDiagnostic

    fun queryLastNativeInitFailure(
        fallbackMessage: String = "sw_mobile_init returned null handle (0)."
    ): NativeSubstrateInitException {
        fun JSONObject.optCleanString(key: String): String =
            if (isNull(key)) "" else optString(key, "").trim()

        val raw = runCatching {
            val probeOverride = nativeLastInitErrorProbeOverride
            when {
                probeOverride != null -> probeOverride()
                isLoaded -> nativePermissionGuideJson(0L, LAST_INIT_ERROR_PROBE_TASK)
                else -> null
            }
        }.getOrNull()?.trim().orEmpty()

        if (raw.isEmpty()) {
            return NativeSubstrateInitException(
                causeKind = NativeInitFailureCause.UNKNOWN,
                errorCode = NativeInitFailureCause.UNKNOWN.wireCode,
                detail = fallbackMessage,
                recoverable = false
            )
        }

        val parsedObj = runCatching { JSONObject(raw) }.getOrNull()
        if (parsedObj == null) {
            val inferred = NativeInitFailureCause.inferFromText(raw)
            val code = if (inferred != NativeInitFailureCause.UNKNOWN) inferred.wireCode else NativeInitFailureCause.UNKNOWN.wireCode
            return NativeSubstrateInitException(
                causeKind = inferred,
                errorCode = code,
                detail = raw,
                recoverable = false
            )
        }

        val nested = parsedObj.optJSONObject("last_init_diagnostic")
            ?: parsedObj.optJSONObject("diagnostic")
            ?: parsedObj.optJSONObject("last_init_error")
            ?: parsedObj.optJSONObject("init_error")
            ?: parsedObj

        val rawCode = listOf(
            nested.optCleanString("error_code"),
            nested.optCleanString("code"),
            nested.optCleanString("cause"),
            nested.optCleanString("kind"),
            parsedObj.optCleanString("error_code"),
            parsedObj.optCleanString("code"),
            parsedObj.optCleanString("cause"),
            parsedObj.optCleanString("error")
        ).firstOrNull { it.isNotBlank() }.orEmpty()

        val failedPhase = listOf(
            nested.optCleanString("failed_phase"),
            nested.optCleanString("phase"),
            parsedObj.optCleanString("failed_phase"),
            parsedObj.optCleanString("phase")
        ).firstOrNull { it.isNotBlank() }.orEmpty()

        val remediation = listOf(
            nested.optCleanString("remediation"),
            nested.optCleanString("guidance"),
            parsedObj.optCleanString("remediation"),
            parsedObj.optCleanString("guidance")
        ).firstOrNull { it.isNotBlank() }.orEmpty()

        val rawDetail = listOf(
            nested.optCleanString("detail"),
            nested.optCleanString("message"),
            nested.optCleanString("reason"),
            nested.optCleanString("summary"),
            parsedObj.optCleanString("detail"),
            parsedObj.optCleanString("message"),
            remediation,
            parsedObj.optCleanString("error")
        ).firstOrNull { it.isNotBlank() }.orEmpty()

        val recoverable = when {
            !nested.isNull("recoverable") -> nested.optBoolean("recoverable", false)
            !nested.isNull("retryable") -> nested.optBoolean("retryable", false)
            !parsedObj.isNull("recoverable") -> parsedObj.optBoolean("recoverable", false)
            !parsedObj.isNull("retryable") -> parsedObj.optBoolean("retryable", false)
            else -> false
        }

        if (parsedObj.has("has_error") && !parsedObj.optBoolean("has_error", true) && rawCode.isBlank() && rawDetail.isBlank()) {
            return NativeSubstrateInitException(
                causeKind = NativeInitFailureCause.UNKNOWN,
                errorCode = NativeInitFailureCause.UNKNOWN.wireCode,
                detail = fallbackMessage,
                recoverable = false
            )
        }

        val combinedProbe = "$rawCode $rawDetail"
        val causeKind = NativeInitFailureCause.fromWireCodeOrNull(rawCode)
            ?: NativeInitFailureCause.inferFromText(combinedProbe)

        // Degrade gracefully if an older Rust core simply rejected NULL handle on permission_guide_json
        val isGenericNullHandleRejection = causeKind == NativeInitFailureCause.UNKNOWN &&
            (rawCode.equals("null_handle", ignoreCase = true) ||
                rawCode.equals("invalid_handle", ignoreCase = true) ||
                combinedProbe.contains("null handle", ignoreCase = true))
        val effectiveCode = when {
            causeKind != NativeInitFailureCause.UNKNOWN -> causeKind.wireCode
            !isGenericNullHandleRejection && rawCode.isNotBlank() -> rawCode
            else -> NativeInitFailureCause.UNKNOWN.wireCode
        }
        val effectiveDetail = when {
            !isGenericNullHandleRejection && rawDetail.isNotBlank() -> rawDetail
            causeKind != NativeInitFailureCause.UNKNOWN -> "Native vault initialization failed (${causeKind.wireCode})."
            else -> fallbackMessage
        }
        return NativeSubstrateInitException(
            causeKind = causeKind,
            errorCode = effectiveCode,
            detail = effectiveDetail,
            recoverable = if (isGenericNullHandleRejection) false else recoverable,
            failedPhase = failedPhase.takeIf { !isGenericNullHandleRejection && it.isNotBlank() },
            remediation = remediation.takeIf { !isGenericNullHandleRejection && it.isNotBlank() }
        )
    }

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

    internal var nativeSeekerTxPreflightOverride: ((String) -> String?)? = null

    /**
     * Runs Solana MWA 2.0 offline transaction preflight via JNI (`P1 #6` & `P1 #8d`).
     * Never throws and never returns `ALLOW`/`SAFE` on error, empty output, `UnsatisfiedLinkError`, `JSONException`, `ok == false`,
     * or unloaded JNI (`!isLoaded && nativeSeekerTxPreflightOverride == null` unconditionally returns `UNKNOWN_BLOCKED`).
     */
    fun seekerTxPreflight(requestJsonUtf8: String): SeekerTxPreflightReport = try {
        val overrideInvoker = nativeSeekerTxPreflightOverride
        if (overrideInvoker != null) {
            val raw = overrideInvoker(requestJsonUtf8)
            if (raw.isNullOrBlank()) {
                SeekerTxPreflightReport.unknownBlockedFailClosed(
                    reason = "UNKNOWN / BLOCKED: sw_mobile_seeker_tx_preflight returned null or empty."
                )
            } else {
                SelfwareJsonParser.parseSeekerTxPreflightReport(raw)
            }
        } else if (isLoaded) {
            val raw = nativeSeekerTxPreflight(requestJsonUtf8)
            if (raw.isNullOrBlank()) {
                SeekerTxPreflightReport.unknownBlockedFailClosed(
                    reason = "UNKNOWN / BLOCKED: sw_mobile_seeker_tx_preflight returned null or empty."
                )
            } else {
                SelfwareJsonParser.parseSeekerTxPreflightReport(raw)
            }
        } else {
            SeekerTxPreflightReport.unknownBlockedFailClosed(
                reason = "UNKNOWN / BLOCKED: Native Rust Seeker transaction preflight engine (libselfware_mobile.so) is not loaded."
            )
        }
    } catch (err: Throwable) {
        SeekerTxPreflightReport.unknownBlockedFailClosed(
            reason = "UNKNOWN / BLOCKED: Seeker preflight exception (${err.javaClass.simpleName}: ${err.message ?: "failed closed"})."
        )
    }

    /**
     * Maps container or alias `widget_kind` tokens onto canonical Rust `WidgetActionBuildRequest` kinds
     * accepted by `sw_mobile_build_widget_action_json` (`P1/P2 #8`).
     */
    fun normalizeNativeWidgetKind(rawKind: String): String = when (rawKind.trim().lowercase(Locale.US)) {
        "timepicker", "time_picker" -> "DatePicker"
        "card", "list", "table" -> "Button"
        "flashcards", "flashcard", "flashcard_deck", "flashcarddeck" -> "FlashcardDeck"
        else -> rawKind.trim()
    }

    /**
     * Deterministically builds and validates interactive widget `ActionDispatchRequest` JSON
     * via `sw_mobile_build_widget_action_json` when JNI is loaded, with an exact 1:1 pure-Kotlin
     * fallback for JVM unit tests (`P1 #7`).
     */
    fun buildWidgetActionJson(
        appId: String,
        actionId: String,
        expectedVersion: Int,
        opGeneration: Long,
        widgetKind: String? = null,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null,
        clientOpId: Long? = null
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
        if (clientOpId != null) {
            require(clientOpId >= 1L) {
                "client_op_id must be >= 1 (got $clientOpId)"
            }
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
            if (clientOpId != null) {
                put("client_op_id", clientOpId)
            }

            val explicitRecordId = (inputs["record_id"] ?: inputs["id"] ?: inputs["item_id"])
                ?.let { it as? String }
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
            if (explicitRecordId != null) {
                put("record_id", explicitRecordId)
            }

            if (!widgetKind.isNullOrBlank()) {
                val cleanKind = widgetKind.trim()
                val canonicalKind = if (cleanKind.equals("flashcards", ignoreCase = true) ||
                    cleanKind.equals("flashcard", ignoreCase = true) ||
                    cleanKind.equals("flashcard_deck", ignoreCase = true)
                ) {
                    "FlashcardDeck"
                } else {
                    cleanKind
                }
                if (!inputsJson.has("widget_kind")) {
                    inputsJson.put("widget_kind", canonicalKind)
                }
                put("widget_kind", canonicalKind)

                val kindLower = canonicalKind.lowercase(Locale.US)
                val metadataKeys = setOf(
                    "widget_kind",
                    "id",
                    "record_id",
                    "item_id",
                    "field",
                    "status_field",
                    "key_field",
                    "min",
                    "max",
                    "step",
                    "options"
                )
                val explicitField = (inputs["field"] as? String)?.trim()?.takeIf { it.isNotEmpty() }

                when (kindLower) {
                    "flashcarddeck" -> {
                        (inputs["fsrs_grade"] ?: inputs["rating"] ?: inputs["grade"])
                            ?.let { (it as? Number)?.toInt() ?: it.toString().toIntOrNull() }
                            ?.takeIf { it in 1..4 }
                            ?.let { put("fsrs_grade", it) }

                        val rawRepsVal = (inputs["prev_reps"] ?: inputs["reps"])
                            ?.let { (it as? Number)?.toLong() ?: it.toString().toLongOrNull() }
                            ?.takeIf { it >= 0L } ?: 0L
                        val lapsesVal = (inputs["prev_lapses"] ?: inputs["lapses"])
                            ?.let { (it as? Number)?.toLong() ?: it.toString().toLongOrNull() }
                            ?.takeIf { it >= 0L }
                        if (lapsesVal != null) {
                            put("prev_lapses", lapsesVal)
                        }

                        val parsedStability = (inputs["prev_stability_days"] ?: inputs["stability_days"] ?: inputs["stability"])
                            ?.let { (it as? Number)?.toDouble() ?: it.toString().toDoubleOrNull() }
                            ?.takeIf { it.isFinite() && it > 0.0 }
                        val parsedDifficulty = (inputs["prev_difficulty"] ?: inputs["difficulty"])
                            ?.let { (it as? Number)?.toDouble() ?: it.toString().toDoubleOrNull() }
                            ?.takeIf { it.isFinite() && it in 1.0..10.0 }

                        // Emit (prev_stability_days, prev_difficulty) ONLY as a valid pair with prev_reps >= 1 (`P1/P2 #8`).
                        val hasValidPriorPair = rawRepsVal >= 1L && parsedStability != null && parsedDifficulty != null
                        val effectivePrevReps = if (hasValidPriorPair) rawRepsVal else 0L
                        put("prev_reps", effectivePrevReps)
                        inputsJson.put("prev_reps", effectivePrevReps)
                        inputsJson.put("reps", effectivePrevReps)
                        if (hasValidPriorPair) {
                            put("prev_stability_days", parsedStability!!)
                            put("prev_difficulty", parsedDifficulty!!)
                        } else {
                            inputsJson.remove("prev_stability_days")
                            inputsJson.remove("stability_days")
                            inputsJson.remove("stability")
                            inputsJson.remove("prev_difficulty")
                            inputsJson.remove("difficulty")
                        }

                        for (fieldKey in listOf(
                            "stability_field",
                            "difficulty_field",
                            "due_field",
                            "reps_field",
                            "lapses_field"
                        )) {
                            (inputs[fieldKey] as? String)?.trim()?.takeIf { it.isNotEmpty() }?.let {
                                put(fieldKey, it)
                            }
                        }

                        val currentDayVal = inputs["current_day"]
                            ?.let { (it as? Number)?.toLong() ?: it.toString().toLongOrNull() }
                            ?.takeIf { it >= 0L }
                            ?: (System.currentTimeMillis().coerceAtLeast(0L) / 86_400_000L)
                        put("current_day", currentDayVal)
                        inputsJson.put("current_day", currentDayVal)

                        val priorReviewDayVal = (
                            inputs["prior_review_day"]
                                ?: inputs["previous_review_day"]
                                ?: inputs["last_review_day"]
                                ?: inputs["reviewed_at_day"]
                            )?.let { (it as? Number)?.toLong() ?: it.toString().toLongOrNull() }
                            ?.takeIf { it >= 0L }

                        val rawElapsed = inputs["elapsed_days"]
                            ?.let { (it as? Number)?.toDouble() ?: it.toString().toDoubleOrNull() }
                            ?.takeIf { it.isFinite() && it >= 0.0 }

                        // Ignore stale elapsed_days == 0.0 whenever priorReviewDay is known (`P1/P2 #8`).
                        val resolvedElapsed = when {
                            priorReviewDayVal != null && (rawElapsed == null || rawElapsed == 0.0) ->
                                (currentDayVal - priorReviewDayVal).coerceAtLeast(0L).toDouble()
                            rawElapsed != null -> rawElapsed
                            priorReviewDayVal != null ->
                                (currentDayVal - priorReviewDayVal).coerceAtLeast(0L).toDouble()
                            else -> 0.0
                        }
                        put("elapsed_days", resolvedElapsed)
                        inputsJson.put("elapsed_days", resolvedElapsed)

                        // Persist reviewed_at_day & last_review_day as currentDayVal on the record (`P1/P2 #8`).
                        inputsJson.put("reviewed_at_day", currentDayVal)
                        inputsJson.put("last_review_day", currentDayVal)
                        inputsJson.remove("prior_review_day")
                        inputsJson.remove("previous_review_day")
                    }

                    "slider", "numberinput", "number_input" -> {
                        val numericEntry = if (explicitField != null && inputs[explicitField] != null) {
                            explicitField to inputs[explicitField]
                        } else {
                            inputs.entries.lastOrNull { (k, v) ->
                                k !in metadataKeys && ((v as? Number)?.toDouble()?.isFinite() == true ||
                                    (v as? String)?.trim()?.toDoubleOrNull()?.isFinite() == true)
                            }?.let { it.key to it.value }
                        }
                        val numVal = numericEntry?.second?.let { raw ->
                            (raw as? Number)?.toDouble() ?: raw.toString().trim().toDoubleOrNull()
                        }?.takeIf { it.isFinite() }
                        if (numericEntry != null && numVal != null) {
                            put("field", numericEntry.first)
                            put("value", numVal)
                        }
                        (inputs["min"] as? Number)?.toDouble()?.takeIf { it.isFinite() }?.let { put("min", it) }
                        (inputs["max"] as? Number)?.toDouble()?.takeIf { it.isFinite() }?.let { put("max", it) }
                        (inputs["step"] as? Number)?.toDouble()?.takeIf { it.isFinite() && it > 0.0 }?.let { put("step", it) }
                    }

                    "segmentedcontrol", "segmented_control" -> {
                        val segEntry = if (explicitField != null && inputs[explicitField] != null) {
                            explicitField to inputs[explicitField]
                        } else {
                            inputs.entries.lastOrNull { (k, v) ->
                                k !in metadataKeys && v is String && v.trim().isNotEmpty()
                            }?.let { it.key to it.value }
                        }
                        val selStr = (inputs["selected"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
                            ?: (segEntry?.second as? String)?.trim()?.takeIf { it.isNotEmpty() }
                        if (segEntry != null) {
                            put("field", segEntry.first)
                        }
                        if (selStr != null) {
                            put("selected", selStr)
                            put("value", selStr)
                        }
                    }

                    "toggle", "checklist" -> {
                        val boolEntry = if (explicitField != null && inputs[explicitField] != null) {
                            explicitField to inputs[explicitField]
                        } else {
                            inputs.entries.lastOrNull { (k, v) ->
                                k !in metadataKeys && (v is Boolean || (v is String && (v.equals("true", true) || v.equals("false", true))))
                            }?.let { it.key to it.value }
                        }
                        val boolVal = (inputs["checked"] as? Boolean)
                            ?: (boolEntry?.second as? Boolean)
                            ?: (boolEntry?.second as? String)?.lowercase(Locale.US)?.let {
                                when (it) {
                                    "true" -> true
                                    "false" -> false
                                    else -> null
                                }
                            }
                        if (boolEntry != null) {
                            put("field", boolEntry.first)
                        }
                        if (boolVal != null) {
                            put("checked", boolVal)
                            put("value", boolVal)
                        }
                    }

                    "kanbanboard", "kanban_board", "kanban" -> {
                        val explicitStatusField = (inputs["status_field"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
                        val resolvedStatusField = explicitStatusField
                            ?: if (inputs["status"] is String) {
                                "status"
                            } else if (explicitRecordId != null) {
                                inputs.entries.firstOrNull { (k, v) ->
                                    k !in metadataKeys && k != "title" && v is String && v.trim().isNotEmpty()
                                }?.key
                            } else {
                                null
                            }
                        if (resolvedStatusField != null) {
                            put("status_field", resolvedStatusField)
                            (inputs[resolvedStatusField] as? String)?.trim()?.takeIf { it.isNotEmpty() }?.let { lane ->
                                put("selected", lane)
                                put("value", lane)
                            }
                        }
                        inputsJson.remove("status_field")
                    }

                    "datepicker", "date_picker", "timepicker", "time_picker",
                    "textinput", "text_input", "suggestionchips", "suggestion_chips", "searchbar", "search_bar" -> {
                        val primaryEntry = if (explicitField != null && inputs[explicitField] != null) {
                            explicitField to inputs[explicitField]
                        } else {
                            val candidates = inputs.entries.filter { it.key !in metadataKeys && it.value != null }
                            if (candidates.size == 1) candidates.single().let { it.key to it.value } else null
                        }
                        if (primaryEntry != null && primaryEntry.second != null) {
                            put("field", primaryEntry.first)
                            put("value", encodeDeterministicJsonValue(primaryEntry.second))
                        }
                    }
                }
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
            val nativeReqJson = if (reqObj.has("widget_kind")) {
                val mappedKind = normalizeNativeWidgetKind(reqObj.optString("widget_kind", ""))
                if (mappedKind != reqObj.optString("widget_kind", "")) {
                    val clone = JSONObject(reqJson).apply {
                        put("widget_kind", mappedKind)
                    }
                    toDeterministicSortedJsonString(clone)
                } else {
                    reqJson
                }
            } else {
                reqJson
            }
            val raw = nativeBuildWidgetActionJson(nativeReqJson)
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
            val enrichedPayload = runCatching {
                val obj = JSONObject(payloadStr)
                for (key in reqObj.keys()) {
                    if (!obj.has(key)) {
                        obj.put(key, reqObj.get(key))
                    }
                }
                if (clientOpId != null && !obj.has("client_op_id")) {
                    obj.put("client_op_id", clientOpId)
                }
                toDeterministicSortedJsonString(obj)
            }.getOrDefault(payloadStr)
            return enrichedPayload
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
     */
    fun meshParsePairingUri(uri: String, unixMs: Long = 0L): MeshParsedPairingUri {
        if (isLoaded) {
            val raw = nativeMeshParsePairingUri(uri, unixMs)
                ?: error("sw_mobile_mesh_parse_pairing_uri returned null")
            val parsed = SelfwareJsonParser.parseMeshPairingUriReport(raw)
            val parsedUrl = URI(parsed.endpoint)
            val scheme = parsedUrl.scheme?.lowercase(Locale.US)
            val rawEndpointHost = parsedUrl.host ?: throw IllegalArgumentException("Missing host")
            val isLoopback = isStrictLoopbackHost(rawEndpointHost)
            require(scheme == "https" || (scheme == "http" && isLoopback)) {
                "Mesh endpoint must use https (cleartext http forbidden outside strict local loopback)"
            }
            return parsed.copy(
                privacyTier = if (isLoopback) "sovereign_loopback" else "private_lan_compute"
            )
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
        val rawEndpointHost = parsedUrl.host ?: error("Missing host")
        val host = AirGapNetworkController.stripIpv6Brackets(rawEndpointHost).lowercase(Locale.US)
        val isLoopback = isStrictLoopbackHost(rawEndpointHost)
        require(scheme == "https" || (scheme == "http" && isLoopback)) {
            "Mesh endpoint must use https (cleartext http forbidden outside strict local loopback)"
        }
        require(parsedUrl.userInfo == null) { "Mesh endpoint must not embed credentials" }
        val isPrivateLan = isPrivateIpv4Lan(host) ||
            (rawEndpointHost.startsWith("[") && rawEndpointHost.endsWith("]") &&
                AirGapNetworkController.parseStrictIpLiteralOrNull(host)
                    ?.let { AirGapNetworkController.isAllowedSovereignMeshAddress(it) } == true) ||
            ((host.endsWith(".ts.net") || host.endsWith(".local") || host.endsWith(".lan")) &&
                !host.startsWith(".") && !host.contains(".."))
        require(isLoopback || isPrivateLan) { "Mesh pairing endpoint '$host' is outside sovereign loopback/LAN boundary" }

        val pkHex = (params["pk"] ?: error("Missing 'pk'")).lowercase(Locale.US)
        val secHex = params["sec"] ?: error("Missing 'sec'")
        val fpHex = (params["fp"] ?: error("Missing 'fp'")).lowercase(Locale.US)
        val pkBytes = decodeHexExact(pkHex, 32)
        val secBytes = decodeHex(secHex)
        require(secBytes.size in 16..64 && secBytes.any { it.toInt() != 0 }) { "Invalid pairing secret" }
        val fullFp = sha256Hex(pkBytes)
        require(fpHex.length in 16..64 && fullFp.startsWith(fpHex)) { "Public key SHA-256 fingerprint mismatch" }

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
            timestampMs = effectiveMs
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

    /**
     * Recognizes strict local kernel loopback hosts (`127.0.0.1`, `::1`, `[::1]`, expanded IPv6
     * `[0:0:0:0:0:0:0:1]`, and `localhost`) matching `res/xml/network_security_config.xml` (`B-P2-17`).
     * Never classifies `10.0.2.2` (routable RFC-1918 LAN IP on real physical networks) or IPv4-mapped
     * IPv6 (`::ffff:127.0.0.1` / `::ffff:10.0.2.2`) as strict loopback.
     */
    fun isStrictLoopbackHost(rawHost: String): Boolean {
        val trimmed = rawHost.trim()
        if (trimmed.isEmpty()) return false
        val unbracketed = AirGapNetworkController.stripIpv6Brackets(trimmed).trim()
        if (unbracketed.isEmpty() || unbracketed.contains('%')) return false
        val lower = unbracketed.lowercase(Locale.US)
        if (lower == "localhost" || lower == "127.0.0.1" || lower == "::1") return true
        // Recognize canonical expanded IPv6 loopback (e.g. `0:0:0:0:0:0:0:1`), rejecting IPv4-mapped `::ffff:*`.
        if (lower.contains(':') && !lower.contains('.')) {
            val parsed = AirGapNetworkController.parseStrictIpLiteralOrNull(lower) ?: return false
            val bytes = parsed.address ?: return false
            return bytes.size == 16 && (0 until 15).all { bytes[it].toInt() == 0 } && (bytes[15].toInt() and 0xFF) == 1
        }
        return false
    }

    /**
     * Verifies whether an endpoint URL is permitted under `network_security_config.xml` (`B-P2-17`):
     * - `https://` sovereign loopback/LAN endpoints pass syntactic + DNS resolved-IP validation.
     * - `http://` cleartext endpoints are permitted ONLY for strict local loopback (`127.0.0.1`, `::1` / `[::1]`,
     *   and `localhost` resolving exclusively to loopback addresses) in [physicalDeviceMode] (`true` by default).
     *   `10.0.2.2` is rejected in [physicalDeviceMode] because `10.0.2.2` is a routable RFC-1918 LAN IP on real Wi-Fi networks.
     */
    fun isCleartextOrPinnedLanEndpointPermitted(
        rawUrl: String,
        physicalDeviceMode: Boolean = true,
        dnsResolver: (String) -> Array<InetAddress> = SovereignLanChannelValidator.defaultDnsResolver
    ): Boolean = runCatching {
        val uri = URI(rawUrl.trim())
        val scheme = uri.scheme?.lowercase(Locale.US) ?: return@runCatching false
        if (scheme == "https") {
            SovereignLanChannelValidator.resolveAndPinEndpoint(rawUrl, dnsResolver, allowStrictLoopbackCleartext = false)
            return@runCatching true
        }
        if (scheme != "http") return@runCatching false
        val rawHost = uri.host?.trim() ?: return@runCatching false
        val cleanHost = AirGapNetworkController.stripIpv6Brackets(rawHost).lowercase(Locale.US)
        if (!physicalDeviceMode && cleanHost == "10.0.2.2") {
            return@runCatching uri.userInfo == null && uri.rawFragment == null && (uri.port == -1 || uri.port in 1..65535)
        }
        if (!isStrictLoopbackHost(rawHost)) return@runCatching false
        val pinned = SovereignLanChannelValidator.resolveAndPinEndpoint(
            rawUrl = rawUrl,
            dnsResolver = dnsResolver,
            allowStrictLoopbackCleartext = true
        )
        pinned.isLoopback
    }.getOrDefault(false)

    fun meshParsePairingUri(
        uri: String,
        unixMs: Long,
        dnsResolver: (String) -> Array<InetAddress>
    ): MeshParsedPairingUri {
        val parsed = meshParsePairingUri(uri, unixMs)
        val pinned = SovereignLanChannelValidator.resolveAndPinEndpoint(
            rawUrl = parsed.endpoint,
            dnsResolver = dnsResolver,
            allowStrictLoopbackCleartext = true
        )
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

    fun signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: Long = 0L
    ): MeshSignedPollHeaders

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
        p256SignatureDerHex: String? = null
    ): MeshApprovalDecisionBundle

    fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger?
}

/**
 * Thrown when `sw_mobile_record_network_outcome` rejects an unverified mesh ack/receipt
 * (`desktop_paired_ack_unverified`, `approval_decide_response_unverified`, `approvals_poll_response_unverified`,
 * `desktop_offload_receipt_unverified`) while confirming `ledger_degraded == false` (`P1 #6`).
 */
class MeshProtocolVerificationException(
    val errorCode: String,
    message: String
) : IllegalStateException(message)


/**
 * Thread-safe high-level Kotlin client managing the lifetime of a native `SwMobileHandle*`.
 * Uses non-blocking reader refcounting so lock-free `cancelOperation` / `cancelActiveOperation`
 * and lifecycle background/memory notifications never block the Android UI thread behind active GGUF synthesis (`P1 #5`).
 */
class SelfwareSubstrateClient private constructor(
    val modelsDir: File,
    val vaultDir: File,
    private val keystoreManager: StrongBoxKeystoreManager?,
    val privacyMode: PrivacyMode,
    val maxContext: Int,
    val kvPrecision: KvPrecision,
    private val nativePairLanNodeOverride: ((Long, String) -> String?)?,
    syntheticTestHandle: Long,
    private val rawHostTestKey32: ByteArray? = null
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
        keystoreManager = keystoreManager,
        privacyMode = privacyMode,
        maxContext = maxContext,
        kvPrecision = kvPrecision,
        nativePairLanNodeOverride = null,
        syntheticTestHandle = 0L,
        rawHostTestKey32 = null
    )

    enum class DrainOutcome {
        DRAINED,
        TIMED_OUT_DEFERRED
    }

    private val lock = ReentrantLock()
    private val handleReleasedCondition = lock.newCondition()
    private var handle: Long = 0L
    private var activeCalls: Int = 0
    private var isDestroying: Boolean = false
    private var deferredDestroyOnLastRelease: Boolean = false

    @Volatile
    private var urgentRawHandle: Long = 0L

    internal var nativePrivacyLedgerOverride: ((Long) -> String?)? = null
    internal var nativeDestroyOverride: ((Long) -> Unit)? = null
    internal var nativeCancelOperationOverride: ((Long, Long) -> Int)? = null
    internal var nativeDispatchActionOverride: ((Long, String, String) -> String?)? = null
    internal var nativeRollbackMicroAppOverride: ((Long, String, Long) -> String?)? = null
    internal var nativeSmartCoachTurnOverride: ((Long, String?) -> String?)? = null

    /**
     * When `true` (default `true` across all clients, `AN-4` & Wave 20 Addendum #6), cryptographic
     * panic-wipe of health/vault keys and hardware PQ identity shred fail closed unless a
     * hardware-verified [VerifiedPanicWipeBiometricAuth] from `BiometricGateManager` (or a verified
     * hardware-enrolled P-256 critical-intent assertion on PQ key shred) is supplied.
     */
    @Volatile
    var requireHardwareBiometricForPanicWipe: Boolean = true

    /**
     * Optional client-registered P-256 ECDSA-SHA256 signer invoked over
     * `"selfware-critical-intent:v1:{intent_id}:{action}:{challenge_nonce}:{timestamp_ms}"`
     * when hardware biometrics are enrolled in `<vault>/mesh_biometric.enc` (`P0 #3`).
     */
    @Volatile
    var criticalIntentBiometricTranscriptSigner: ((String) -> String)? = null

    @Volatile
    var criticalIntentSuspendBiometricTranscriptSigner: (suspend (String) -> String)? = null

    @Volatile
    var verifiedPairedMeshSession: PairedMeshSession? = null
        private set

    internal val isDeferredDestroyPending: Boolean
        get() = lock.withLock { deferredDestroyOnLastRelease }

    internal val activeInFlightCallCount: Int
        get() = lock.withLock { activeCalls }

    private val nextOpSeq = AtomicLong(1L)
    private val activeCallbacks = ConcurrentHashMap<Long, AtomicBoolean>()
    private val observedAppVersions = ConcurrentHashMap<String, Int>()

    private var activePersonaFallback: PersonaId = SelfwarePersonaFallback.DEFAULT_PERSONA
    private var modelsLoadedAttempted: Boolean = false
    private var lastLoadedModelsDir: File = modelsDir

    @Volatile
    var vaultWipedPendingReinit: Boolean = false
        private set

    private val _ledgerDegradedFlow = MutableStateFlow(false)
    val ledgerDegradedFlow: StateFlow<Boolean> = _ledgerDegradedFlow.asStateFlow()

    @Volatile
    var ledgerDegradedReason: String? = null
        private set

    val ledgerDegraded: Boolean
        get() = _ledgerDegradedFlow.value

    internal var nativeRecordNetworkOutcomeOverride: ((Long, String) -> String?)? = null

    internal fun markLedgerDegraded(reason: String) {
        val clean = reason.trim().ifEmpty { "privacy_ledger_outcome_sync_degraded" }
        ledgerDegradedReason = clean
        _ledgerDegradedFlow.value = true
    }

    var strongBoxBacked: Boolean
        private set

    var keyProvenance: StrongBoxKeystoreManager.KeyProvenance
        private set

    var keystoreSecurityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel
        private set

    init {
        modelsDir.mkdirs()
        vaultDir.mkdirs()

        if (nativePairLanNodeOverride != null && syntheticTestHandle != 0L) {
            strongBoxBacked = true
            keyProvenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
            keystoreSecurityLevel = StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX
            handle = syntheticTestHandle
            urgentRawHandle = syntheticTestHandle
        } else if (rawHostTestKey32 != null) {
            check(SelfwareCoreJni.isLoaded) {
                "Native Rust core libselfware_mobile is not loaded: ${SelfwareCoreJni.loadError}"
            }
            require(rawHostTestKey32.size == StrongBoxKeystoreManager.VAULT_KEY_BYTES) {
                "Vault key must be 32 bytes."
            }
            strongBoxBacked = true
            keyProvenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
            keystoreSecurityLevel = StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX
            handle = SelfwareCoreJni.nativeInit(
                vaultDir = vaultDir.absolutePath,
                deviceKey32 = rawHostTestKey32,
                privacyMode = privacyMode.wireValue
            )
            if (handle == 0L) {
                throw SelfwareCoreJni.queryLastNativeInitFailure()
            }
            urgentRawHandle = handle
            AirGapTransferPolicyController.global.registerNativeHandle(handle)
            registerActiveLiveClient(this)
        } else {
            check(SelfwareCoreJni.isLoaded) {
                "Native Rust core libselfware_mobile.so is not loaded: ${SelfwareCoreJni.loadError}"
            }
            val ks = requireNotNull(keystoreManager) { "StrongBoxKeystoreManager is required" }
            val provisioned = ks.loadOrCreateVaultKey32()
            strongBoxBacked = provisioned.strongBoxBacked
            keyProvenance = provisioned.provenance
            keystoreSecurityLevel = provisioned.securityLevel
            try {
                require(provisioned.key32.size == StrongBoxKeystoreManager.VAULT_KEY_BYTES) {
                    "Vault key must be 32 bytes."
                }
                handle = SelfwareCoreJni.nativeInit(
                    vaultDir = vaultDir.absolutePath,
                    deviceKey32 = provisioned.key32,
                    privacyMode = privacyMode.wireValue
                )
                if (handle == 0L) {
                    throw SelfwareCoreJni.queryLastNativeInitFailure()
                }
                urgentRawHandle = handle
                AirGapTransferPolicyController.global.registerNativeHandle(handle)
                registerActiveLiveClient(this)
            } finally {
                provisioned.zeroize()
            }
        }
    }

    /**
     * Lock-free cancellation of in-flight native V2 synthesis/voice turns (`P1 #8b`, `operationId == 0L` cancels all active operations).
     * Reads [urgentRawHandle] directly without acquiring [lock] so Main-thread UI cancel taps NEVER block on in-flight FFI calls.
     */
    override fun cancelOperation(operationId: Long): Int {
        if (operationId <= 0L) {
            activeCallbacks.values.forEach { it.set(true) }
        } else {
            activeCallbacks[operationId]?.set(true)
        }
        // Core op_generation advances on cancel (`Pass-2 P0 #2`); increment observed core generation
        // immediately and sync with native if loaded so pre-cancel widget envelopes cannot commit post-cancel.
        observedRuntimeOpGeneration.incrementAndGet()
        if (SelfwareCoreJni.isLoaded) {
            needsOpGenRefresh.set(true)
        }
        val h = urgentRawHandle
        if (h == 0L) return -1
        val cancelOverride = nativeCancelOperationOverride
        if (cancelOverride != null) {
            return cancelOverride(h, operationId.coerceAtLeast(0L))
        }
        if (operationId <= 0L) {
            SelfwareCoreJni.cancelActiveOperation(h)
        }
        if (!SelfwareCoreJni.isLoaded) {
            return 0
        }
        val rc = try {
            SelfwareCoreJni.nativeCancelOperation(h, operationId.coerceAtLeast(0L))
        } catch (_: UnsatisfiedLinkError) {
            if (SelfwareCoreJni.cancelActiveOperation(h)) 0 else -1
        }
        runCatching { inspectNativeOperationsJson() }
        return rc
    }

    /** Lock-free cancellation of an active long-running native operation (`P1 #5`, `Pass-2 P0 #1`). */
    fun cancelActiveOperation(): Boolean {
        activeCallbacks.values.forEach { it.set(true) }
        observedRuntimeOpGeneration.incrementAndGet()
        if (SelfwareCoreJni.isLoaded) {
            needsOpGenRefresh.set(true)
        }
        val h = urgentRawHandle
        if (h == 0L) return false
        val cancelOverride = nativeCancelOperationOverride
        if (cancelOverride != null) {
            return cancelOverride(h, 0L) == 0
        }
        val cancelledV1 = SelfwareCoreJni.cancelActiveOperation(h)
        val cancelledV2 = runCatching { SelfwareCoreJni.nativeCancelOperation(h, 0L) == 0 }.getOrDefault(false)
        runCatching { inspectNativeOperationsJson() }
        return cancelledV1 || cancelledV2
    }

    /**
     * Lock-free pre-start operation reservation via `sw_mobile_smart_coach_turn_json`
     * (`{"action":"reserve_operation","kind":...}`, `Pass-2 P0 #1`).
     * Degrades gracefully to a monotonic reservation when JNI is unloaded in JVM tests or pre-merge.
     */
    fun reserveNativeOperation(kind: NativeOperationKind): ReservedNativeOperation {
        val reqJson = JSONObject()
            .put("action", "reserve_operation")
            .put("kind", kind.wireValue)
            .toString()
        val rawHandle = urgentRawHandle
        val rawResp: String? = when {
            nativeSmartCoachTurnOverride != null && rawHandle != 0L ->
                runCatching { nativeSmartCoachTurnOverride?.invoke(rawHandle, reqJson) }.getOrNull()
            SelfwareCoreJni.isLoaded && rawHandle != 0L ->
                runCatching { SelfwareCoreJni.nativeSmartCoachTurnJson(rawHandle, reqJson) }.getOrNull()
            else -> null
        }
        if (!rawResp.isNullOrBlank()) {
            recordRuntimeOpGenFromJson(rawResp)
            val parsed = runCatching { JSONObject(rawResp) }.getOrNull()
            val opId = parsed?.optLong("op_id", 0L) ?: 0L
            if (parsed?.optBoolean("ok", false) == true && opId >= 1L) {
                nextOpSeq.updateAndGet { cur -> maxOf(cur, opId + 1L) }
                val opGen = parsed.optLong("op_generation", observedRuntimeOpGeneration.get()).coerceAtLeast(1L)
                observedRuntimeOpGeneration.updateAndGet { cur -> maxOf(cur, opGen) }
                needsOpGenRefresh.set(false)
                return ReservedNativeOperation(
                    opId = opId,
                    opGeneration = observedRuntimeOpGeneration.get(),
                    kind = kind,
                    status = parsed.optString("status", "reserved").ifBlank { "reserved" }
                )
            }
        }
        val localOpId = nextOpSeq.getAndIncrement()
        return ReservedNativeOperation(
            opId = localOpId,
            opGeneration = observedRuntimeOpGeneration.get().coerceAtLeast(1L),
            kind = kind
        )
    }

    /** Lock-free native active-operations & core `op_generation` inspection via `sw_mobile_smart_coach_turn_json`. */
    fun inspectNativeOperationsJson(): JSONObject {
        val reqJson = JSONObject().put("action", "inspect_operations").toString()
        val rawHandle = urgentRawHandle
        val rawResp: String? = when {
            nativeSmartCoachTurnOverride != null && rawHandle != 0L ->
                runCatching { nativeSmartCoachTurnOverride?.invoke(rawHandle, reqJson) }.getOrNull()
            SelfwareCoreJni.isLoaded && rawHandle != 0L ->
                runCatching { SelfwareCoreJni.nativeSmartCoachTurnJson(rawHandle, reqJson) }.getOrNull()
            else -> null
        }
        if (!rawResp.isNullOrBlank()) {
            recordRuntimeOpGenFromJson(rawResp)
            val obj = runCatching { JSONObject(rawResp) }.getOrNull()
            if (obj != null && obj.optBoolean("ok", false)) {
                return obj
            }
        }
        val activeArr = JSONArray()
        for ((opId, flag) in activeCallbacks.entries) {
            if (!flag.get()) {
                activeArr.put(JSONObject().put("op_id", opId).put("status", "running"))
            }
        }
        return JSONObject()
            .put("ok", true)
            .put("op_generation", observedRuntimeOpGeneration.get().coerceAtLeast(1L))
            .put("active_ops", activeArr)
    }

    /** Queries Smart Coach state (`{"action":"get_coach_state"}`) lock-free with deterministic fallback. */
    fun getCoachStateJson(): JSONObject {
        val reqJson = JSONObject().put("action", "get_coach_state").toString()
        val rawHandle = urgentRawHandle
        val rawResp: String? = when {
            nativeSmartCoachTurnOverride != null && rawHandle != 0L ->
                runCatching { nativeSmartCoachTurnOverride?.invoke(rawHandle, reqJson) }.getOrNull()
            SelfwareCoreJni.isLoaded && rawHandle != 0L ->
                runCatching { SelfwareCoreJni.nativeSmartCoachTurnJson(rawHandle, reqJson) }.getOrNull()
            else -> null
        }
        if (!rawResp.isNullOrBlank()) {
            recordRuntimeOpGenFromJson(rawResp)
            val obj = runCatching { JSONObject(rawResp) }.getOrNull()
            if (obj != null && obj.optBoolean("ok", false)) {
                return obj
            }
        }
        return JSONObject()
            .put("ok", true)
            .put("op_generation", observedRuntimeOpGeneration.get().coerceAtLeast(1L))
            .put("next_actions", JSONArray())
            .put("pending_proposals", JSONArray())
    }

    /** Approves an `authorization_pending` Smart Coach proposal (`{"action":"approve_proposal","proposal_id":...}`). */
    fun approveCoachProposalJson(proposalId: String): JSONObject {
        val cleanId = proposalId.trim()
        require(cleanId.isNotEmpty()) { "proposalId must not be blank" }
        val reqJson = JSONObject()
            .put("action", "approve_proposal")
            .put("proposal_id", cleanId)
            .toString()
        val rawHandle = urgentRawHandle
        val rawResp: String? = when {
            nativeSmartCoachTurnOverride != null && rawHandle != 0L ->
                runCatching { nativeSmartCoachTurnOverride?.invoke(rawHandle, reqJson) }.getOrNull()
            SelfwareCoreJni.isLoaded && rawHandle != 0L ->
                runCatching { SelfwareCoreJni.nativeSmartCoachTurnJson(rawHandle, reqJson) }.getOrNull()
            else -> null
        }
        if (!rawResp.isNullOrBlank()) {
            recordRuntimeOpGenFromJson(rawResp)
            val obj = runCatching { JSONObject(rawResp) }.getOrNull()
            if (obj != null) return obj
        }
        return JSONObject()
            .put("ok", true)
            .put("proposal_id", cleanId)
            .put("approved", true)
    }

    /** Dismisses a Smart Coach next-action pill (`{"action":"dismiss_next_action","action_id":...}`). */
    fun dismissCoachNextActionJson(actionId: String): JSONObject {
        val cleanId = actionId.trim()
        require(cleanId.isNotEmpty()) { "actionId must not be blank" }
        val reqJson = JSONObject()
            .put("action", "dismiss_next_action")
            .put("action_id", cleanId)
            .toString()
        val rawHandle = urgentRawHandle
        val rawResp: String? = when {
            nativeSmartCoachTurnOverride != null && rawHandle != 0L ->
                runCatching { nativeSmartCoachTurnOverride?.invoke(rawHandle, reqJson) }.getOrNull()
            SelfwareCoreJni.isLoaded && rawHandle != 0L ->
                runCatching { SelfwareCoreJni.nativeSmartCoachTurnJson(rawHandle, reqJson) }.getOrNull()
            else -> null
        }
        if (!rawResp.isNullOrBlank()) {
            recordRuntimeOpGenFromJson(rawResp)
            val obj = runCatching { JSONObject(rawResp) }.getOrNull()
            if (obj != null) return obj
        }
        return JSONObject()
            .put("ok", true)
            .put("action_id", cleanId)
            .put("dismissed", true)
    }

    private fun enrichUxContextJson(
        baseUxContextJson: String?,
        reservedOpId: Long? = null,
        clientOpId: Long? = null,
        hostApprovedProposalId: String? = null
    ): String? {
        if (reservedOpId == null && clientOpId == null && hostApprovedProposalId.isNullOrBlank()) {
            return baseUxContextJson?.takeIf { it.isNotEmpty() }
        }
        val obj = runCatching {
            if (!baseUxContextJson.isNullOrBlank()) JSONObject(baseUxContextJson) else JSONObject()
        }.getOrElse { JSONObject() }
        if (reservedOpId != null && reservedOpId >= 1L) {
            obj.put("reserved_op_id", reservedOpId)
        }
        if (clientOpId != null && clientOpId >= 1L) {
            obj.put("client_op_id", clientOpId)
        }
        if (!hostApprovedProposalId.isNullOrBlank()) {
            obj.put(
                "host_approval",
                JSONObject()
                    .put("proposal_id", hostApprovedProposalId.trim())
                    .put("host_user_confirmed", true)
            )
        }
        return obj.toString()
    }

    /** Lock-free urgent lifecycle / thermal pressure notification bypassing the client mutex (`P1 #5`). */
    fun notifyLifecycleUrgent(
        event: MobileLifecycleEvent,
        thermalLevel: MobileThermalLevel
    ): Boolean {
        if (event == MobileLifecycleEvent.BACKGROUND ||
            event == MobileLifecycleEvent.MEMORY_WARNING ||
            thermalLevel == MobileThermalLevel.CRITICAL
        ) {
            needsOpGenRefresh.set(true)
        }
        val h = urgentRawHandle
        return if (h != 0L) SelfwareCoreJni.notifyLifecycleUrgent(h, event, thermalLevel) else false
    }

    fun probeDevice(): DeviceProbeReport = withHandle { h ->
        val json = SelfwareCoreJni.nativeProbeDeviceJson(h)
            ?.takeIf { it.isNotBlank() }
            ?: error("sw_mobile_probe_device_json returned null or blank")
        val report = SelfwareJsonParser.parseDeviceProbeReport(json)
        recordRuntimeOpGenFromJson(json)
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
        reservedOpId: Long? = null,
        onToken: ((String) -> Boolean)? = null
    ): VoiceCommandResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val opToken = reservedOpId?.takeIf { it >= 1L } ?: nextOpSeq.getAndIncrement()
        if (reservedOpId != null && reservedOpId >= 1L) {
            nextOpSeq.updateAndGet { cur -> maxOf(cur, reservedOpId + 1L) }
        }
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
            recordRuntimeOpGenFromJson(json)
            if (cancelFlag.get()) {
                throw CancellationException("Voice command cancelled")
            }
            val result = SelfwareJsonParser.parseVoiceCommandResult(json)
            if (!result.ok && !result.error.isNullOrEmpty()) {
                if (result.error.contains("cancel", ignoreCase = true)) {
                    throw CancellationException(result.error)
                }
                throw IllegalStateException(result.error)
            }
            result
        } finally {
            activeCallbacks.remove(opToken)
        }
    }

    /** Runs the full on-device Voice Morph loop with live UX state (`ux=...`) and local Vision digest (`vis=...`). */
    fun voiceCommandWithContext(
        transcript: String,
        activeAppId: String? = null,
        activeWorkspaceId: String? = null,
        uxContextJson: String? = null,
        visionDigestJson: String? = null,
        reservedOpId: Long? = null,
        clientOpId: Long? = null,
        hostApprovedProposalId: String? = null,
        onToken: ((String) -> Boolean)? = null
    ): VoiceCommandResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val opToken = reservedOpId?.takeIf { it >= 1L } ?: nextOpSeq.getAndIncrement()
        if (reservedOpId != null && reservedOpId >= 1L) {
            nextOpSeq.updateAndGet { cur -> maxOf(cur, reservedOpId + 1L) }
        }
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
            val enrichedUx = enrichUxContextJson(
                baseUxContextJson = uxContextJson,
                reservedOpId = reservedOpId,
                clientOpId = clientOpId,
                hostApprovedProposalId = hostApprovedProposalId
            )
            val json = SelfwareCoreJni.nativeVoiceCommandWithContext(
                handle = h,
                transcriptUtf8 = transcript,
                activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
                activeWsIdUtf8 = activeWorkspaceId?.takeIf { it.isNotEmpty() },
                uxContextJsonUtf8 = enrichedUx,
                visionDigestJsonUtf8 = visionDigestJson?.takeIf { it.isNotEmpty() },
                callback = callback
            ) ?: error("sw_mobile_voice_command_with_context returned null")
            recordRuntimeOpGenFromJson(json)
            if (cancelFlag.get()) {
                throw CancellationException("Voice command cancelled")
            }
            val result = SelfwareJsonParser.parseVoiceCommandResult(json)
            if (!result.ok && !result.error.isNullOrEmpty()) {
                if (result.error.contains("cancel", ignoreCase = true)) {
                    throw CancellationException(result.error)
                }
                throw IllegalStateException(result.error)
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
        val authoritativeCoreGen = currentRuntimeOpGeneration
        if (fence.opGeneration != authoritativeCoreGen) {
            throw IllegalStateException(
                "Stale widget action rejected by core op_generation fence (envelope op_generation=${fence.opGeneration}, core op_generation=$authoritativeCoreGen)"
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
            activeTab = activeTab,
            clientOpId = fence.clientOpId
        )
        val dispatchOverride = nativeDispatchActionOverride
        val json = if (dispatchOverride != null) {
            dispatchOverride(h, fence.appId, payloadJson)
        } else {
            SelfwareCoreJni.nativeDispatchAction(h, fence.appId, payloadJson)
        } ?: error("sw_mobile_dispatch_action returned null")
        recordRuntimeOpGenFromJson(json)
        val result = SelfwareJsonParser.parseActionDispatchResult(json)
        if (!result.ok && !result.error.isNullOrEmpty()) {
            throw IllegalStateException(result.error)
        }
        if (result.appId.isNotEmpty() && result.appId != fence.appId) {
            throw IllegalStateException(
                "Action dispatch app_id mismatch: expected '${fence.appId}', got '${result.appId}'"
            )
        }
        if (result.renderedState.version >= 1) {
            observedAppVersions[fence.appId] = result.renderedState.version
        }
        result.copy(
            expectedVersion = result.expectedVersion ?: fence.expectedVersion,
            opGeneration = result.opGeneration ?: fence.opGeneration,
            clientOpId = result.clientOpId ?: fence.clientOpId
        )
    }

    /**
     * Dispatches an interactive widget action via `sw_mobile_dispatch_action` and returns live `RenderedAppState`,
     * automatically populating `(opGeneration = currentRuntimeOpGeneration, expectedVersion = activeVersion, widgetKind)`
     * fences when omitted (`P2 #9`, `Pass-2 P0 #2`).
     */
    fun dispatchAction(
        appId: String,
        actionId: String,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null,
        expectedVersion: Int? = null,
        opGeneration: Long? = null,
        widgetKind: String? = null,
        clientOpId: Long? = null
    ): ActionDispatchResult {
        val resolvedOpGen = opGeneration ?: currentRuntimeOpGeneration
        require(resolvedOpGen >= 1L) {
            "op_generation must be >= 1 (got $resolvedOpGen)"
        }
        val resolvedExpectedVer = expectedVersion
            ?: observedAppVersions[appId]
            ?: getMicroApp(appId).version
        require(resolvedExpectedVer >= 1) {
            "expected_version must be >= 1 for app '$appId' (got $resolvedExpectedVer)"
        }
        return dispatchFencedWidgetAction(
            fence = WidgetOperationFence(
                opGeneration = resolvedOpGen,
                appId = appId,
                expectedVersion = resolvedExpectedVer,
                clientOpId = clientOpId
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
        reservedOpId: Long? = null,
        onToken: (String) -> Boolean
    ): MicroAppBundle = ensureVaultProvisionedForWriteLocked { h ->
        val opToken = reservedOpId?.takeIf { it >= 1L } ?: nextOpSeq.getAndIncrement()
        if (reservedOpId != null && reservedOpId >= 1L) {
            nextOpSeq.updateAndGet { cur -> maxOf(cur, reservedOpId + 1L) }
        }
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
            recordRuntimeOpGenFromJson(json)
            if (cancelFlag.get()) {
                throw CancellationException("Micro-app synthesis cancelled")
            }
            SelfwareJsonParser.parseMicroAppBundle(json).also { bundle ->
                if (bundle.appId.isNotEmpty() && bundle.version >= 1) {
                    observedAppVersions[bundle.appId] = bundle.version
                }
            }
        } finally {
            activeCallbacks.remove(opToken)
        }
    }

    fun listMicroApps(): List<MicroAppBundle> = withHandle { h ->
        val json = SelfwareCoreJni.nativeListMicroAppsJson(h)
            ?: error("sw_mobile_list_micro_apps_json returned null")
        recordRuntimeOpGenFromJson(json)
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
            if (resolved.appId.isNotEmpty() && resolved.version >= 1) {
                observedAppVersions[resolved.appId] = resolved.version
            }
            resolved
        }
    }

    fun getMicroApp(appId: String): MicroAppBundle = withHandle { h ->
        val json = SelfwareCoreJni.nativeGetMicroAppJson(h, appId)
            ?: error("sw_mobile_get_micro_app_json returned null")
        recordRuntimeOpGenFromJson(json)
        SelfwareJsonParser.parseMicroAppBundle(json).also { bundle ->
            if (bundle.appId.isNotEmpty() && bundle.version >= 1) {
                observedAppVersions[bundle.appId] = bundle.version
            }
        }
    }

    fun rollbackMicroApp(appId: String, targetVersion: Long = 0L): MicroAppBundle =
        ensureVaultProvisionedForWriteLocked { h ->
            val genBefore = observedRuntimeOpGeneration.get()
            val overrideInvoker = nativeRollbackMicroAppOverride
            val json = if (overrideInvoker != null) {
                overrideInvoker(h, appId, targetVersion)
            } else {
                SelfwareCoreJni.nativeRollbackMicroApp(h, appId, targetVersion)
            } ?: error("sw_mobile_rollback_micro_app returned null")
            recordRuntimeOpGenFromJson(json)
            // Rollback advances core op_generation (`Pass-2 P0 #2`).
            if (observedRuntimeOpGeneration.get() <= genBefore) {
                observedRuntimeOpGeneration.set(genBefore + 1L)
            }
            SelfwareJsonParser.parseMicroAppBundle(json).also { bundle ->
                if (bundle.appId.isNotEmpty() && bundle.version >= 1) {
                    observedAppVersions[bundle.appId] = bundle.version
                }
            }
        }

    fun privacyLedger(): PrivacyLedger = withHandle { h ->
        val overrideInvoker = nativePrivacyLedgerOverride
        val json = if (overrideInvoker != null) {
            overrideInvoker(h)
        } else {
            SelfwareCoreJni.nativePrivacyLedgerJson(h)
        } ?: error("sw_mobile_privacy_ledger_json returned null")
        val parsed = SelfwareJsonParser.parsePrivacyLedger(json)
        if (parsed.ledgerDegraded || parsed.isFailClosedBlocked) {
            markLedgerDegraded(parsed.ledgerDegradedReason ?: "native privacy ledger reported degraded state")
        }
        if (_ledgerDegradedFlow.value && !parsed.ledgerDegraded) {
            parsed.copy(
                ledgerDegraded = true,
                cloudBytesMeasured = false,
                ledgerDegradedReason = parsed.ledgerDegradedReason ?: ledgerDegradedReason
            )
        } else {
            parsed
        }
    }

    fun readNativePairedMeshSessionOrNull(): NativePairedMeshSessionInfo? =
        runCatching { privacyLedger().pairedMeshSession }.getOrNull()

    val isDesktopAckVerified: Boolean
        get() {
            val nativeInfo = readNativePairedMeshSessionOrNull()
            if (nativeInfo != null) {
                return nativeInfo.desktopAckVerified
            }
            val localSession = verifiedPairedMeshSession
            return localSession != null &&
                localSession.hasQrPinnedDesktopPubkey &&
                localSession.desktopSignatureHex.isNotBlank() &&
                !SelfwareCoreJni.isLoaded &&
                nativePrivacyLedgerOverride == null
        }

    /**
     * Transactional LAN pairing wrapper (`P1 #8d`) enforcing native `"paired_mesh_session"` truth:
     * snapshots any prior verified session and, if a re-pair attempt fails, restores the prior session
     * ONLY when `desktop_ack_verified == true` is confirmed by `nativePrivacyLedgerJson`, otherwise
     * transitioning cleanly to unpaired/unknown!
     */
    suspend fun pairWithDesktopLan(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware Android",
        platform: String = "android",
        meshClient: DeviceMeshHubClient
    ): PairedMeshSession {
        val snapshotSession = verifiedPairedMeshSession ?: meshClient.activePairedSession
        val snapshotNativeInfo = readNativePairedMeshSessionOrNull()
        val snapshotConfirmedByNative = snapshotSession != null &&
            snapshotSession.hasQrPinnedDesktopPubkey &&
            snapshotSession.desktopSignatureHex.isNotBlank() &&
            (snapshotNativeInfo?.desktopAckVerified == true)

        return try {
            val newSession = meshClient.pairWithDesktop(
                pairingUri = pairingUri,
                deviceId = deviceId,
                deviceName = deviceName,
                platform = platform
            )
            val postPairNative = readNativePairedMeshSessionOrNull()
            if (postPairNative != null && !postPairNative.desktopAckVerified) {
                meshClient.clearPairedSession()
                verifiedPairedMeshSession = null
                throw IllegalStateException("Native privacy ledger paired_mesh_session reported desktop_ack_verified=false")
            }
            verifiedPairedMeshSession = newSession
            newSession
        } catch (err: Throwable) {
            val currentNative = readNativePairedMeshSessionOrNull()
            // P1 #6: If native paired_mesh_session is missing OR unverified (`!desktopAckVerified`, e.g. after
            // HTTP-200 forged-ack rejection before `mesh_pair_ack_verified`), trigger native pairing rollback first!
            if (currentNative == null || !currentNative.desktopAckVerified) {
                val rollbackUrl = runCatching {
                    val stagedEp = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(pairingUri, deviceId).endpoint
                    "${stagedEp.trimEnd('/')}/api/mesh/pair"
                }.getOrElse {
                    "${(snapshotSession?.endpoint ?: "https://127.0.0.1").trimEnd('/')}/api/mesh/pair"
                }
                try {
                    recordNetworkOutcome(
                        NetworkSocketOutcome(
                            purpose = "mesh_lan_pair",
                            url = rollbackUrl,
                            method = "POST",
                            txBytes = 0L,
                            rxBytes = 0L,
                            blocked = true,
                            blockReason = "desktop_paired_ack_unverified",
                            hardLocked = false,
                            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                        )
                    )
                } catch (_: MeshProtocolVerificationException) {
                    // Expected protocol rollback notification
                } catch (recordErr: Throwable) {
                    markLedgerDegraded(recordErr.message ?: recordErr.javaClass.simpleName)
                    err.addSuppressed(recordErr)
                }
            }
            if (snapshotSession != null && snapshotConfirmedByNative) {
                val afterRollbackNative = readNativePairedMeshSessionOrNull()
                if (afterRollbackNative == null || !afterRollbackNative.desktopAckVerified) {
                    try {
                        recordNetworkOutcome(
                            NetworkSocketOutcome(
                                purpose = "mesh_pair_ack_verified",
                                url = "${snapshotSession.endpoint.trimEnd('/')}/api/mesh/pair",
                                method = "POST",
                                statusCode = 200,
                                txBytes = 0L,
                                rxBytes = 0L,
                                blocked = false,
                                hardLocked = false,
                                deviceId = snapshotSession.deviceId,
                                devicePublicKeyHex = snapshotSession.devicePublicKeyHex,
                                timestampMs = snapshotSession.pairedAtMs,
                                desktopPublicKeyHex = snapshotSession.desktopPublicKeyHex,
                                desktopFingerprintHex = snapshotSession.desktopFingerprintHex,
                                desktopSignatureHex = snapshotSession.desktopSignatureHex
                            )
                        )
                    } catch (_: MeshProtocolVerificationException) {
                        // Snapshot session could not re-verify against native state; fall through to clearPairedSession()
                    } catch (recordErr: Throwable) {
                        markLedgerDegraded(recordErr.message ?: recordErr.javaClass.simpleName)
                        err.addSuppressed(recordErr)
                    }
                }
                val recheckedNative = readNativePairedMeshSessionOrNull()
                if (recheckedNative?.desktopAckVerified == true) {
                    meshClient.restoreVerifiedSessionSnapshot(snapshotSession)
                    verifiedPairedMeshSession = snapshotSession
                } else {
                    meshClient.clearPairedSession()
                    verifiedPairedMeshSession = null
                }
            } else {
                meshClient.clearPairedSession()
                verifiedPairedMeshSession = null
            }
            throw err
        }
    }

    /** Fail-closed privacy ledger snapshot decode (`P1 #8`): missing mandatory fields yield `UnknownBlocked`. */
    fun privacyLedgerFailClosed(): PrivacyDecodeState = withHandle { h ->
        val json = SelfwareCoreJni.nativePrivacyLedgerJson(h)
        StrictPrivacySnapshotParser.parseFailClosed(json)
    }

    internal val hasNativeRecordNetworkOutcome: Boolean
        get() = SelfwareCoreJni.isLoaded && nativeRecordNetworkOutcomeOverride == null

    /** Records actual socket TX/RX/blocked/paired-ack/poll-ack/decide-ack telemetry via `sw_mobile_record_network_outcome`. */
    override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? = try {
        withHandle { h ->
            val overrideInvoker = nativeRecordNetworkOutcomeOverride
            val json = if (overrideInvoker != null) {
                overrideInvoker(h, outcome.toJsonString())
            } else {
                SelfwareCoreJni.nativeRecordNetworkOutcome(h, outcome.toJsonString())
            }
            if (json.isNullOrBlank()) {
                markLedgerDegraded("sw_mobile_record_network_outcome returned null or empty")
                error("sw_mobile_record_network_outcome returned null")
            }
            val root = JSONObject(json)
            val ledgerObj = root.optJSONObject("ledger") ?: root
            val hasExplicitNonDegradedFlag =
                (root.has("ledger_degraded") && root.opt("ledger_degraded") == false) ||
                    (ledgerObj.has("ledger_degraded") && ledgerObj.opt("ledger_degraded") == false) ||
                    (root.has("ledgerDegraded") && root.opt("ledgerDegraded") == false) ||
                    (ledgerObj.has("ledgerDegraded") && ledgerObj.opt("ledgerDegraded") == false)
            val degradedFlag = (root.opt("ledger_degraded") == true) ||
                (ledgerObj.opt("ledger_degraded") == true) ||
                (root.opt("ledgerDegraded") == true) ||
                (ledgerObj.opt("ledgerDegraded") == true)
            if (degradedFlag) {
                val reason = root.optString("ledger_degraded_reason", "")
                    .ifBlank { root.optString("degraded_reason", "") }
                    .ifBlank { ledgerObj.optString("ledger_degraded_reason", "") }
                    .ifBlank { ledgerObj.optString("degraded_reason", "") }
                    .ifBlank { root.optString("error", "native privacy ledger reported ledger_degraded=true") }
                markLedgerDegraded(reason)
            }
            if (root.has("ok") && !root.optBoolean("ok", true)) {
                val err = root.optString("error", "sw_mobile_record_network_outcome failed")
                val detail = root.optString("detail", "")
                val combined = if (detail.isNotBlank() && detail != err) "$err: $detail" else err
                val isProtocolAckRejection = err in setOf(
                    "desktop_paired_ack_unverified",
                    "desktop_offload_receipt_unverified",
                    "approval_decide_response_unverified",
                    "approval_poll_response_unverified",
                    "approvals_poll_response_unverified"
                )
                if (!degradedFlag && isProtocolAckRejection) {
                    throw MeshProtocolVerificationException(errorCode = err, message = combined)
                }
                markLedgerDegraded(combined)
                throw IllegalStateException(combined)
            }
            if (outcome.purpose.trim().equals("mesh_pair_ack_verified", ignoreCase = true) && !outcome.blocked) {
                val requiresNativePairVerify = (SelfwareCoreJni.isLoaded && overrideInvoker == null) ||
                    root.has("paired_ack_verified")
                if (requiresNativePairVerify && root.opt("paired_ack_verified") != true) {
                    throw MeshProtocolVerificationException(
                        errorCode = "desktop_paired_ack_unverified",
                        message = "Native sw_mobile_record_network_outcome did not confirm paired_ack_verified == true"
                    )
                }
            }
            if (!outcome.decideResponseJson.isNullOrBlank()) {
                val requiresNativeDecideVerify = (SelfwareCoreJni.isLoaded && overrideInvoker == null) ||
                    root.has("decide_ack_verified")
                if (requiresNativeDecideVerify && root.opt("decide_ack_verified") != true) {
                    throw MeshProtocolVerificationException(
                        errorCode = "approval_decide_response_unverified",
                        message = "Native sw_mobile_record_network_outcome did not confirm decide_ack_verified == true"
                    )
                }
            }
            if (!outcome.pollResponseJson.isNullOrBlank()) {
                val requiresNativePollVerify = (SelfwareCoreJni.isLoaded && overrideInvoker == null) ||
                    root.has("poll_ack_verified")
                if (requiresNativePollVerify && root.opt("poll_ack_verified") != true) {
                    throw MeshProtocolVerificationException(
                        errorCode = "approvals_poll_response_unverified",
                        message = "Native sw_mobile_record_network_outcome did not confirm poll_ack_verified == true"
                    )
                }
            }
            val parsed = if (root.has("ledger") || root.has("privacy_mode") || root.has("cloud_bytes_sent")) {
                SelfwareJsonParser.parsePrivacyLedger(json)
            } else {
                markLedgerDegraded("sw_mobile_record_network_outcome omitted ledger snapshot")
                error("sw_mobile_record_network_outcome omitted mandatory ledger snapshot")
            }
            if (parsed.isFailClosedBlocked || parsed.ledgerDegraded) {
                markLedgerDegraded(parsed.ledgerDegradedReason ?: "privacy ledger snapshot fail-closed or degraded")
            }
            if (_ledgerDegradedFlow.value && !parsed.ledgerDegraded) {
                parsed.copy(
                    ledgerDegraded = true,
                    cloudBytesMeasured = false,
                    ledgerDegradedReason = parsed.ledgerDegradedReason ?: ledgerDegradedReason
                )
            } else {
                parsed
            }
        }
    } catch (protocolErr: MeshProtocolVerificationException) {
        throw protocolErr
    } catch (t: Throwable) {
        markLedgerDegraded(t.message ?: t.javaClass.simpleName)
        throw t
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

    /** Builds and signs a Sovereign Device Mesh pairing handshake via `sw_mobile_pair_lan_node` (`P0 #1`). */
    override fun pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: Long,
        biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
    ): MeshPairHandshakeBundle = withHandle { h ->
        val keyMaterial = biometricKeyMaterial
            ?: throw SecurityException(
                "biometric_hardware_attestation_required: non-null hardware-attested MeshBiometricKeyMaterial is mandatory for production LAN pairing"
            )
        StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
            provenance = keyMaterial.provenance,
            userAuthEnforcedByHardware = keyMaterial.userAuthEnforcedByHardware,
            attestationChainSize = keyMaterial.x509ChainDerHex.size,
            attestationSecurityLevel = keyMaterial.attestationSecurityLevel
        )
        if (keyMaterial.x509ChainDerHex.size < 2) {
            throw SecurityException("Hardware X.509 key attestation chain must contain >= 2 DER certificates")
        }
        if (keyMaterial.challengeNonceHex.isBlank() || keyMaterial.biometricEnrollmentSignatureHex.isBlank()) {
            throw SecurityException("Hardware biometric enrollment requires non-empty challenge_nonce_hex and biometric_enrollment_signature_hex")
        }
        val resolvedFormat = keyMaterial.attestationFormat
            .takeIf {
                it.isNotBlank() &&
                    it != StrongBoxKeystoreManager.LEGACY_ANDROID_KEY_ATTESTATION_FORMAT_V1
            }
            ?: StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1
        val payload = JSONObject().apply {
            put("pairing_uri", pairingUri)
            put("device_id", deviceId)
            put("device_name", deviceName)
            put("platform", platform)
            if (timestampMs > 0L) put("timestamp_ms", timestampMs)
            val hwAttestObj = JSONObject().apply {
                put("algorithm", "p256_ecdsa_sha256")
                put("biometric_pubkey_hex", keyMaterial.publicKeySec1UncompressedHex)
                put("key_provenance", keyMaterial.provenance.wireValue)
                put("hardware_backed", true)
                put("attestation_format", resolvedFormat)
                put("challenge_nonce_hex", keyMaterial.challengeNonceHex.trim().lowercase(Locale.US))
                put(
                    "biometric_enrollment_signature_hex",
                    keyMaterial.biometricEnrollmentSignatureHex.trim().lowercase(Locale.US)
                )
                val hexChainArr = JSONArray()
                keyMaterial.x509ChainDerHex.forEach { hexChainArr.put(it) }
                put("x509_chain_der_hex", hexChainArr)
            }
            put("hardware_attestation", hwAttestObj)
        }.toString()
        val nativeInvoker = nativePairLanNodeOverride
        val json = if (nativeInvoker != null) {
            nativeInvoker(h, payload)
        } else {
            SelfwareCoreJni.nativePairLanNode(h, payload)
        } ?: error("sw_mobile_pair_lan_node returned null")
        SelfwareJsonParser.parseMeshPairHandshakeBundle(json)
    }

    /** Signs authenticated `GET /api/mesh/approvals` headers via `sw_mobile_sign_mesh_poll_headers`. */
    override fun signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: Long
    ): MeshSignedPollHeaders = withHandle { h ->
        val ts = if (timestampMs > 0L) timestampMs else System.currentTimeMillis()
        val payload = JSONObject().apply {
            put("endpoint", endpoint.trim().trimEnd('/'))
            put("device_id", deviceId.trim())
            put("timestamp_ms", ts)
        }.toString()
        val json = SelfwareCoreJni.nativeSignMeshPollHeaders(h, payload)
            ?: error("sw_mobile_sign_mesh_poll_headers returned null")
        SelfwareJsonParser.parseMeshSignedPollHeaders(json)
    }

    /** Signs a TOCTOU-checked remote approval decision (`deny` | `once`) via `sw_mobile_decide_remote_approval` (`P0 #1`). */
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
        p256SignatureDerHex: String?
    ): MeshApprovalDecisionBundle = withHandle { h ->
        if (keyProvenance != null) {
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(keyProvenance)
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
                put("biometric_pubkey_hex", p256PublicKeyX963Hex)
                put("biometric_p256_pubkey_hex", p256PublicKeyX963Hex)
            }
            if (!p256PublicKeyDerHex.isNullOrBlank()) {
                put("biometric_p256_spki_hex", p256PublicKeyDerHex)
            }
            if (!p256SignatureDerHex.isNullOrBlank()) {
                put("biometric_assertion_sig_hex", p256SignatureDerHex)
                put("biometric_p256_sig_der_hex", p256SignatureDerHex)
                put("biometric_assertion_p256_sig_hex", p256SignatureDerHex)
            }
        }.toString()
        val json = SelfwareCoreJni.nativeDecideRemoteApproval(h, payload)
            ?: error("sw_mobile_decide_remote_approval returned null")
        SelfwareJsonParser.parseMeshApprovalDecisionBundle(json)
    }

    private val lifecycleDispatchSeq = AtomicLong(0L)
    private val observedRuntimeOpGeneration = AtomicLong(1L)
    private val needsOpGenRefresh = AtomicBoolean(true)

    private fun recordRuntimeOpGenFromJson(json: String) {
        if (!json.contains("\"op_generation\"")) return
        val m = OP_GEN_JSON_REGEX.find(json) ?: return
        val parsed = m.groupValues.getOrNull(1)?.toLongOrNull() ?: return
        if (parsed >= 1L) {
            observedRuntimeOpGeneration.set(parsed)
            needsOpGenRefresh.set(false)
        }
    }

    val currentRuntimeOpGeneration: Long
        get() {
            if (needsOpGenRefresh.get()) {
                runCatching { probeDevice() }
            }
            return observedRuntimeOpGeneration.get().coerceAtLeast(1L)
        }

    fun onLifecycleEvent(event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        lifecycleDispatchSeq.incrementAndGet()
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
        val seq = lifecycleDispatchSeq.incrementAndGet()
        notifyLifecycleUrgent(event, thermalLevel)
        if (event == MobileLifecycleEvent.BACKGROUND || event == MobileLifecycleEvent.MEMORY_WARNING) {
            cancelOperation(0L)
        }
        LIFECYCLE_EXECUTOR.execute {
            if ((event == MobileLifecycleEvent.BACKGROUND || event == MobileLifecycleEvent.MEMORY_WARNING) &&
                lifecycleDispatchSeq.get() != seq
            ) {
                return@execute
            }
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

    /** Dispatches `burnConfidantSession` onto the bounded background lifecycle executor so UI threads never block (`P1 #6`). */
    fun burnConfidantSessionNonBlocking(burnNow: Boolean = true, ttlSeconds: Long? = null) {
        LIFECYCLE_EXECUTOR.execute {
            runCatching { burnConfidantSession(burnNow = burnNow, ttlSeconds = ttlSeconds) }
        }
    }

    /** Dispatches `burnEphemeralHealth` onto the bounded background lifecycle executor so UI threads never block (`P1 #6`). */
    fun burnEphemeralHealthNonBlocking() {
        LIFECYCLE_EXECUTOR.execute {
            runCatching { burnEphemeralHealth() }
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
        expectedVersion: Int? = null,
        opGeneration: Long? = null,
        widgetKind: String? = null,
        clientOpId: Long? = null,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): ActionDispatchResult = runOffMainThread(ioDispatcher) {
        dispatchAction(
            appId = appId,
            actionId = actionId,
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab,
            expectedVersion = expectedVersion,
            opGeneration = opGeneration,
            widgetKind = widgetKind,
            clientOpId = clientOpId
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
        JSONObject(raw)
    }

    /** Registers a user-confirmed peripheral grant in Rust's zero-trust `PeripheralPolicyEngine`. */
    fun authorizePeripheralGrant(grantJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePeripheralsAuthorize(h, grantJson)
            ?: error("sw_mobile_peripherals_authorize returned null")
        JSONObject(raw)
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
        JSONObject(raw)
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
            keystoreManager?.deleteSocialByoToken()
        }
        JSONObject(raw)
    }

    /** Revokes a single peripheral interface grant (`"$appId:$interfaceId"`) for a Micro-App. */
    fun revokePeripheralInterface(appId: String, interfaceId: String): JSONObject = withHandle { h ->
        val selector = "$appId:$interfaceId"
        val raw = SelfwareCoreJni.nativePeripheralsRevoke(h, selector)
            ?: error("sw_mobile_peripherals_revoke returned null")
        JSONObject(raw)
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
        JSONObject(raw)
    }

    /** Recommends least-privilege peripheral interfaces for a user voice/text prompt. */
    fun recommendPeripherals(prompt: String): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsRecommendJson(prompt)
            ?: error("sw_mobile_peripherals_recommend_json returned null")
        return JSONObject(raw)
    }

    /** Decodes a Bluetooth SIG GATT characteristic payload (`0x2A37`/`0x2A19`/`0x2A9D`/`0x2A1C`). */
    fun decodeBleCharacteristic(charUuid: String, payloadHex: String): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsDecodeBleJson(charUuid, payloadHex)
            ?: error("sw_mobile_peripherals_decode_ble_json returned null")
        return JSONObject(raw)
    }

    /** Decodes an NFC Forum NDEF 1.0 binary message from hex into typed JSON records. */
    fun decodeNdef(payloadHex: String): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsDecodeNdefJson(payloadHex)
            ?: error("sw_mobile_peripherals_decode_ndef_json returned null")
        return JSONObject(raw)
    }

    /** Executes the pure-Rust peripheral HAL micro-benchmark suite and returns nanosecond latencies. */
    fun benchmarkPeripherals(iterations: Int = 1000): JSONObject {
        val raw = SelfwareCoreJni.nativePeripheralsBenchmarkJson(iterations)
            ?: error("sw_mobile_peripherals_benchmark_json returned null")
        return JSONObject(raw)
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
        JSONObject(raw)
    }

    /** Evaluates preflight feasibility and benchmarks a local GGUF model via Rust `sw_mobile_benchmark_model_json`. */
    fun benchmarkModel(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeBenchmarkModelJson(h, requestJson)
            ?: error("sw_mobile_benchmark_model_json returned null")
        JSONObject(raw)
    }

    /** Probes MedGemma 2 4B (E4B) RAM/thermal capability and `0 B` cloud egress invariant. */
    fun healthCapability(): HealthCapabilityReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthCapabilityJson(h)
            ?: error("sw_mobile_health_capability_json returned null")
        HealthJsonParser.parseCapabilityReport(raw)
    }

    /** Executes an on-device MedGemma 2 4B (E4B) health interaction (`ephemeral_burn` or `encrypted_local_timeline`). */
    fun healthInteract(request: HealthInteractRequest): HealthInteractResult =
        ensureVaultProvisionedForWriteLocked(
            shouldProvision = request.persistenceMode == HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE,
            isSuccess = { it.ok }
        ) { h ->
            val payload = request.toJsonString()
            val raw = SelfwareCoreJni.nativeHealthInteractJson(h, payload)
                ?: error("sw_mobile_health_interact_json returned null")
            HealthJsonParser.parseInteractResult(raw)
        }

    /** Explicitly burns any active ephemeral health session, calibration profile, and engine KV/scratch buffers. */
    fun burnEphemeralHealth(): HealthBurnResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthBurnEphemeralJson(h)
            ?: error("sw_mobile_health_burn_ephemeral_json returned null")
        HealthJsonParser.parseBurnResult(raw)
    }

    /** Lists non-destroyed encrypted local health timeline records sorted canonically. */
    fun listHealthRecords(): HealthTimelineListResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthListRecordsJson(h)
            ?: error("sw_mobile_health_list_records_json returned null")
        HealthJsonParser.parseTimelineListResult(raw)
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
     * Executes a single decisive cryptographic panic-wipe across Rust vault files, KV/ephemeral buffers,
     * and Android StrongBox/Keystore + `noBackupFilesDir/selfware_vault_key_v1.gcm`.
     */
    fun wipeAllHealthRecords(
        biometricAuth: VerifiedPanicWipeBiometricAuth? = null,
        requireBiometricVerification: Boolean = requireHardwareBiometricForPanicWipe
    ): HealthWipeResult {
        if (requireBiometricVerification || biometricAuth != null) {
            val auth = biometricAuth
                ?: throw SecurityException("Hardware biometric authentication via BiometricGateManager is required before executing panic-wipe.")
            auth.requireValidOrThrow()
            design.selfware.substrate.ui.AndroidBiometricGateManager.verifySignatureAgainstKeystoreWhenPresentOrThrow(
                challengeSha256Hex = auth.challengeSha256Hex,
                signatureHex = auth.signatureHex
            )
        }
        return withHandle { h ->
            val raw = SelfwareCoreJni.nativeHealthWipeAllJson(h)
                ?: error("sw_mobile_health_wipe_all_json returned null")
            val parsed = HealthJsonParser.parseWipeResult(raw)
            val platformKeyDeleted = if (parsed.ok && parsed.requiresPlatformKeyDelete) {
                keystoreManager?.deleteAllHardwareKeys() ?: false
            } else {
                false
            }
            if (parsed.ok && parsed.keyZeroized) {
                vaultWipedPendingReinit = true
            }
            val wipeFullySucceeded = parsed.ok &&
                parsed.keyZeroized &&
                parsed.kvZeroized &&
                (!parsed.requiresPlatformKeyDelete || platformKeyDeleted)
            parsed.copy(
                ok = wipeFullySucceeded,
                platformKeyDeleted = platformKeyDeleted,
                error = if (wipeFullySucceeded) {
                    parsed.error
                } else {
                    parsed.error ?: "Hardware keystore deletion failed; erasure incomplete."
                }
            )
        }
    }

    fun wipeAllHealthRecordsAuthenticated(
        biometricAuth: VerifiedPanicWipeBiometricAuth
    ): HealthWipeResult {
        biometricAuth.requireValidOrThrow()
        return wipeAllHealthRecords(biometricAuth = biometricAuth)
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

        val ks = requireNotNull(keystoreManager) { "StrongBoxKeystoreManager is required" }
        val provisioned = ks.loadOrCreateVaultKey32()
        try {
            require(provisioned.key32.size == StrongBoxKeystoreManager.VAULT_KEY_BYTES) {
                "Vault key must be 32 bytes."
            }
            val nextHandle = SelfwareCoreJni.nativeInit(
                vaultDir = vaultDir.absolutePath,
                deviceKey32 = provisioned.key32,
                privacyMode = privacyMode.wireValue
            )
            if (nextHandle == 0L) {
                throw SelfwareCoreJni.queryLastNativeInitFailure()
            }
            val previousHandle = handle
            if (previousHandle != 0L) {
                AirGapTransferPolicyController.global.unregisterNativeHandle(previousHandle)
                urgentRawHandle = 0L
                SelfwareCoreJni.nativeDestroy(previousHandle)
            }
            handle = nextHandle
            urgentRawHandle = nextHandle
            AirGapTransferPolicyController.global.registerNativeHandle(nextHandle)
            registerActiveLiveClient(this)
            strongBoxBacked = provisioned.strongBoxBacked
            keyProvenance = provisioned.provenance
            keystoreSecurityLevel = provisioned.securityLevel
            vaultWipedPendingReinit = false
            if (SelfwareCoreJni.isLoaded) {
                runCatching {
                    SelfwareCoreJni.nativeSetPersona(nextHandle, activePersonaFallback.wireValue)
                }
                if (modelsLoadedAttempted) {
                    val targetModelsDir = if (modelsDir != this.modelsDir) modelsDir else lastLoadedModelsDir
                    lastLoadedModelsDir = targetModelsDir
                    runCatching {
                        SelfwareCoreJni.nativeLoadModels(nextHandle, targetModelsDir.absolutePath)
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
        if (handle != 0L) {
            runCatching { SelfwareCoreJni.nativeHealthWipeAllJson(handle) }
        }
        runCatching { keystoreManager?.deleteVaultKey() }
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
        val raw = SelfwareCoreJni.nativeWorkspaceCreate(h, workspaceId, description)
            ?: error("sw_mobile_workspace_create returned null")
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceMutationResult(raw)
    }

    fun listWorkspaces(): WorkspaceListReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceListJson(h)
            ?: error("sw_mobile_workspace_list_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceListReport(raw)
    }

    fun switchWorkspace(workspaceId: String): WorkspaceMutationResult =
        ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
            val raw = SelfwareCoreJni.nativeWorkspaceSwitch(h, workspaceId)
                ?: error("sw_mobile_workspace_switch returned null")
            WorkspaceAndCompatibilityJsonParser.parseWorkspaceMutationResult(raw)
        }

    fun writeWorkspaceFile(
        workspaceId: String,
        relPath: String,
        contentUtf8: String
    ): WorkspaceFileWriteResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceWriteFile(h, workspaceId, relPath, contentUtf8)
            ?: error("sw_mobile_workspace_write_file returned null")
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceFileWriteResult(raw)
    }

    fun readWorkspaceFile(workspaceId: String, relPath: String): WorkspaceFileContent = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceReadFile(h, workspaceId, relPath)
            ?: error("sw_mobile_workspace_read_file returned null")
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceFileContent(raw)
    }

    fun listWorkspaceFiles(workspaceId: String): WorkspaceFileListReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceListFilesJson(h, workspaceId)
            ?: error("sw_mobile_workspace_list_files_json returned null")
        WorkspaceAndCompatibilityJsonParser.parseWorkspaceFileListReport(raw)
    }

    fun commitWorkspace(workspaceId: String, message: String): WorkspaceCommitResult =
        ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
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
            WorkspaceAndCompatibilityJsonParser.parseWorkspaceBranchResult(raw)
        }

    fun rollbackWorkspace(workspaceId: String, targetRef: String): WorkspaceRollbackResult =
        ensureVaultProvisionedForWriteLocked(isSuccess = { it.ok }) { h ->
            val raw = SelfwareCoreJni.nativeWorkspaceRollback(h, workspaceId, targetRef)
                ?: error("sw_mobile_workspace_rollback returned null")
            WorkspaceAndCompatibilityJsonParser.parseWorkspaceRollbackResult(raw)
        }

    fun workspaceLog(workspaceId: String): WorkspaceLogReport = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceLogJson(h, workspaceId)
            ?: error("sw_mobile_workspace_log_json returned null")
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
        SelfwareJsonParser.parseMicroAppBundle(raw)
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
        JSONObject(raw)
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
        val parsed = JSONObject(raw)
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
        val parsed = JSONObject(raw)
        require(parsed.optBoolean("ok", false)) {
            parsed.optString("error", "Social fetch denied")
        }
        parsed
    }

    /** Tier 2: Ingest untrusted feed bytes into RAM quarantine & build `tools = []` calm digest. */
    fun ingestSocialDigestPrompt(channel: String, rawBody: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSocialIngestDigestPromptJson(h, channel, rawBody)
            ?: error("sw_mobile_social_ingest_and_build_digest_prompt_json returned null")
        val parsed = JSONObject(raw)
        require(parsed.optBoolean("ok", false)) {
            parsed.optString("error", "Social digest ingest failed")
        }
        parsed
    }

    /** Instant Panic Kill-Switch & Shred for the Social Airlock (`0 B` egress). */
    fun panicWipeSocialAirlock(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSocialPanicWipeJson(h)
            ?: error("sw_mobile_social_panic_wipe returned null")
        JSONObject(raw)
    }

    /** Load or provision persistent NIST FIPS 203 (`ML-KEM-768`) + FIPS 204 (`ML-DSA-65`) identity. */
    fun getOrCreatePqIdentity(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePqIdentityGetOrCreateJson(h)
            ?: error("sw_mobile_pq_identity_get_or_create_json returned null")
        JSONObject(raw)
    }

    private data class StagedCriticalBiometricIntent(
        val intentId: String,
        val action: String,
        val challengeNonce: String,
        val confirmationNonce: String,
        val hardwareBiometricEnrolled: Boolean
    )

    private fun stageCriticalBiometricIntent(action: String): StagedCriticalBiometricIntent = withHandle { h ->
        val rawStage = SelfwareCoreJni.nativeConfirmBiometricIntentJson(h, "__stage__", action, "{}")
            ?: error("sw_mobile_confirm_biometric_intent_json('__stage__') returned null")
        val stageObj = JSONObject(rawStage)
        if (!stageObj.optBoolean("ok", false) || !stageObj.optBoolean("staged", false)) {
            val err = stageObj.optString("error", "Failed to stage critical biometric intent '$action'")
            val detail = stageObj.optString("detail", "")
            throw SecurityException(if (detail.isNotBlank() && detail != err) "$err: $detail" else err)
        }
        val challengeNonce = stageObj.optString(
            "challenge_nonce",
            stageObj.optString("confirmation_nonce", "")
        ).trim()
        val confirmationNonce = stageObj.optString("confirmation_nonce", challengeNonce).trim()
        val intentId = stageObj.optString("intent_id", challengeNonce).trim()
        val resolvedAction = stageObj.optString("action", action).trim().ifEmpty { action }
        if (intentId.isEmpty() || challengeNonce.isEmpty() || confirmationNonce.isEmpty()) {
            throw SecurityException("Staged critical biometric intent '$action' missing intent_id or challenge_nonce")
        }
        StagedCriticalBiometricIntent(
            intentId = intentId,
            action = resolvedAction,
            challengeNonce = challengeNonce,
            confirmationNonce = confirmationNonce,
            hardwareBiometricEnrolled = stageObj.optBoolean("hardware_biometric_enrolled", true)
        )
    }

    private fun buildCriticalIntentProofJson(
        staged: StagedCriticalBiometricIntent,
        timestampMs: Long,
        rawSignature: String
    ): String {
        val cleanSig = rawSignature.trim()
        if (cleanSig.isEmpty()) {
            throw SecurityException(
                "hardware_biometric_assertion_required: biometricTranscriptSigner returned empty P-256 signature for '${staged.action}'"
            )
        }
        return JSONObject()
            .put("intent_id", staged.intentId)
            .put("action", staged.action)
            .put("challenge_nonce", staged.challengeNonce)
            .put("timestamp_ms", timestampMs)
            .put("biometric_assertion_sig_hex", cleanSig)
            .toString()
    }

    private fun <T> confirmAndExecuteCriticalBiometricOperationLocked(
        staged: StagedCriticalBiometricIntent,
        proofJson: String,
        operation: (handle: Long, hardwareAttested: Boolean) -> T
    ): T = withHandle { h ->
        val rawConfirm = SelfwareCoreJni.nativeConfirmBiometricIntentJson(
            h,
            staged.confirmationNonce,
            staged.action,
            proofJson
        ) ?: error("sw_mobile_confirm_biometric_intent_json returned null")
        val confirmObj = JSONObject(rawConfirm)
        if (!confirmObj.optBoolean("ok", false) || !confirmObj.optBoolean("approved", false)) {
            val err = confirmObj.optString(
                "error",
                "hardware_biometric_assertion_required: critical biometric confirmation rejected"
            )
            val detail = confirmObj.optString("detail", "")
            throw SecurityException(if (detail.isNotBlank() && detail != err) "$err: $detail" else err)
        }
        val hwAttested = confirmObj.optBoolean("hardware_attested", false) ||
            confirmObj.optString("biometric_gate") == "hardware_p256_verified"
        operation(h, hwAttested)
    }

    private fun resolveSyncCriticalIntentSigner(
        explicitSigner: ((String) -> String)?
    ): ((String) -> String)? {
        if (explicitSigner != null) return explicitSigner
        criticalIntentBiometricTranscriptSigner?.let { return it }
        val suspendSigner = criticalIntentSuspendBiometricTranscriptSigner
        if (suspendSigner != null && !SelfwareOffMainThreadOrchestrator.isOnAndroidMainThread()) {
            return { tx -> kotlinx.coroutines.runBlocking { suspendSigner(tx) } }
        }
        return null
    }

    private fun <T> executeWithOptionalCriticalBiometricProof(
        action: String,
        biometricTranscriptSigner: ((String) -> String)?,
        operation: (handle: Long, hardwareAttested: Boolean) -> T
    ): T {
        val signer = resolveSyncCriticalIntentSigner(biometricTranscriptSigner)
            ?: return withHandle { h -> operation(h, false) }
        val staged = stageCriticalBiometricIntent(action)
        if (!staged.hardwareBiometricEnrolled) {
            return withHandle { h -> operation(h, false) }
        }
        val tsMs = System.currentTimeMillis()
        val transcript = MeshWireValidator.buildCriticalIntentBiometricTranscript(
            intentId = staged.intentId,
            action = staged.action,
            challengeNonce = staged.challengeNonce,
            timestampMs = tsMs
        )
        val sig = signer(transcript)
        val proofJson = buildCriticalIntentProofJson(staged, tsMs, sig)
        return confirmAndExecuteCriticalBiometricOperationLocked(staged, proofJson, operation)
    }

    private suspend fun <T> executeWithOptionalCriticalBiometricProofSuspend(
        action: String,
        biometricTranscriptSigner: (suspend (String) -> String)?,
        operation: (handle: Long, hardwareAttested: Boolean) -> T
    ): T {
        val suspendSigner: (suspend (String) -> String) = biometricTranscriptSigner
            ?: criticalIntentSuspendBiometricTranscriptSigner
            ?: criticalIntentBiometricTranscriptSigner?.let { sync ->
                val adapted: suspend (String) -> String = { tx -> sync(tx) }
                adapted
            }
            ?: return withHandle { h -> operation(h, false) }
        val staged = stageCriticalBiometricIntent(action)
        if (!staged.hardwareBiometricEnrolled) {
            return withHandle { h -> operation(h, false) }
        }
        val tsMs = System.currentTimeMillis()
        val transcript = MeshWireValidator.buildCriticalIntentBiometricTranscript(
            intentId = staged.intentId,
            action = staged.action,
            challengeNonce = staged.challengeNonce,
            timestampMs = tsMs
        )
        val sig = suspendSigner(transcript)
        val proofJson = buildCriticalIntentProofJson(staged, tsMs, sig)
        return confirmAndExecuteCriticalBiometricOperationLocked(staged, proofJson, operation)
    }

    private fun throwCriticalPqFfiFailure(obj: JSONObject, defaultMessage: String): Nothing {
        val err = obj.optString("error", defaultMessage).ifBlank { defaultMessage }
        val detail = obj.optString("detail", "")
        val combined = if (detail.isNotBlank() && detail != err) "$err: $detail" else err
        if (err == "hardware_biometric_assertion_required" || combined.contains("hardware_biometric_assertion_required")) {
            throw SecurityException(combined)
        }
        throw IllegalStateException(combined)
    }

    /** Export offline user-held BIP-350 Bech32m recovery key (`swpq1...`, `0 B` cloud escrow). */
    fun exportPqRecoveryKey(
        biometricTranscriptSigner: ((String) -> String)? = null
    ): JSONObject = executeWithOptionalCriticalBiometricProof(
        action = "pq_export_recovery_key",
        biometricTranscriptSigner = biometricTranscriptSigner
    ) { h, _ ->
        val raw = SelfwareCoreJni.nativePqExportRecoveryKeyJson(h)
            ?: error("sw_mobile_pq_export_recovery_key_json returned null")
        JSONObject(raw)
    }

    /** Statelessly verify an offline `swpq1...` recovery key checksum and fingerprint. */
    fun verifyPqRecoveryKey(swpqKey: String): JSONObject {
        val raw = SelfwareCoreJni.nativePqVerifyRecoveryKeyJson(swpqKey)
            ?: error("sw_mobile_pq_verify_recovery_key_json returned null")
        return JSONObject(raw)
    }

    /** Deterministically recover a FIPS 203/204 device identity from an offline `swpq1...` key. */
    fun recoverPqIdentity(swpqKey: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePqRecoverIdentityJson(h, swpqKey)
            ?: error("sw_mobile_pq_recover_identity_json returned null")
        JSONObject(raw)
    }

    /** Sign a challenge with NIST FIPS 204 `ML-DSA-65` (`3,309 B` signature). */
    fun signPqChallenge(message: String, context: String = "selfware-pq-challenge-v2"): JSONObject =
        withHandle { h ->
            val raw = SelfwareCoreJni.nativePqSignChallengeJson(h, message, context)
                ?: error("sw_mobile_pq_sign_challenge_json returned null")
            JSONObject(raw)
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
        return JSONObject(raw)
    }

    /** Seal a UTF-8 backup payload into a portable `SWMV` v2 (`ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65`) envelope. */
    fun sealPqPortableBackup(plaintext: String, aadLabel: String = "vault-snapshot"): JSONObject =
        withHandle { h ->
            val raw = SelfwareCoreJni.nativePqSealBackupJson(h, plaintext, aadLabel)
                ?: error("sw_mobile_pq_seal_backup_json returned null")
            JSONObject(raw)
        }

    /** Verify and decrypt a portable `SWMV` v2 backup envelope using this device's PQ identity. */
    fun openPqPortableBackup(envelopeJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePqOpenBackupJson(h, envelopeJson)
            ?: error("sw_mobile_pq_open_backup_json returned null")
        JSONObject(raw)
    }

    private fun finalizePqShredJsonLocked(
        h: Long,
        alsoDeleteHardwareKeys: Boolean,
        hasVerifiedPanicAuth: Boolean,
        hardwareP256GateVerified: Boolean
    ): JSONObject {
        if (requireHardwareBiometricForPanicWipe &&
            alsoDeleteHardwareKeys &&
            !hasVerifiedPanicAuth &&
            !hardwareP256GateVerified
        ) {
            throw SecurityException(
                "Hardware biometric authentication via BiometricGateManager or enrolled P-256 critical-intent signer is required before shredding hardware & PQ keys."
            )
        }
        val raw = SelfwareCoreJni.nativePqShredIdentityJson(h)
            ?: error("sw_mobile_pq_shred_identity_json returned null")
        val obj = JSONObject(raw)
        if (alsoDeleteHardwareKeys && obj.optBoolean("ok", false)) {
            val ks = keystoreManager
            val deleted = when {
                ks != null -> ks.deleteAllHardwareKeys()
                rawHostTestKey32 != null -> {
                    rawHostTestKey32.fill(0)
                    true
                }
                else -> false
            }
            obj.put("platform_hardware_keys_deleted", deleted)
            if (!deleted) {
                obj.put("ok", false)
                if (obj.optString("error").isBlank()) {
                    obj.put("error", "Hardware keystore deletion failed; PQ shred incomplete.")
                }
            }
        }
        return obj
    }

    /** 1-tap cryptographic key shred of local PQ identity, Social Airlock, and optional AndroidKeyStore keys (`AN-4`, `P0 #3`). */
    fun shredPqIdentity(
        alsoDeleteHardwareKeys: Boolean = false,
        biometricAuth: VerifiedPanicWipeBiometricAuth? = null,
        biometricTranscriptSigner: ((String) -> String)? = null
    ): JSONObject {
        val effectiveSigner = resolveSyncCriticalIntentSigner(biometricTranscriptSigner)
        if (biometricAuth != null) {
            biometricAuth.requireValidOrThrow()
            design.selfware.substrate.ui.AndroidBiometricGateManager.verifySignatureAgainstKeystoreWhenPresentOrThrow(
                challengeSha256Hex = biometricAuth.challengeSha256Hex,
                signatureHex = biometricAuth.signatureHex
            )
        } else if (requireHardwareBiometricForPanicWipe && alsoDeleteHardwareKeys && effectiveSigner == null) {
            throw SecurityException("Hardware biometric authentication via BiometricGateManager is required before shredding hardware & PQ keys.")
        }
        return executeWithOptionalCriticalBiometricProof(
            action = "pq_shred_identity",
            biometricTranscriptSigner = effectiveSigner
        ) { h, hwAttested ->
            finalizePqShredJsonLocked(
                h = h,
                alsoDeleteHardwareKeys = alsoDeleteHardwareKeys,
                hasVerifiedPanicAuth = biometricAuth != null,
                hardwareP256GateVerified = hwAttested
            )
        }
    }

    /** Build capability-tiered Router/Builder/Clinical prompts tailored to the live device profile. */
    fun buildCapabilityPromptJson(
        deviceServiceMapJson: String? = null,
        appId: String? = null
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeBuildCapabilityPromptJson(h, deviceServiceMapJson, appId)
            ?: error("sw_mobile_build_capability_prompt_json returned null")
        JSONObject(raw)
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
        JSONObject(raw)
    }

    /** Typed runtime KV-cache precision override (`Auto`, `TurboQuantK3V2`, `RotatedQ4_0`, etc.). */
    fun setKvPrecision(precision: String): SetKvPrecisionResponse =
        SelfwareJsonParser.parseSetKvPrecisionResponse(setKvPrecisionJson(precision).toString())

    /** List all 10 built-in default iOS/Android replacement Micro-App scaffolds and 30 pathways. */
    fun listDefaultAppScaffoldsJson(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeListDefaultAppScaffoldsJson(h)
            ?: error("sw_mobile_list_default_app_scaffolds_json returned null")
        JSONObject(raw)
    }

    /** Install a built-in v1 default phone app scaffold into the encrypted vault (`seedDemoData = false` in production, `P1 #6`). */
    fun installDefaultAppScaffoldJson(
        scaffoldId: String,
        seedDemoData: Boolean = false
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeInstallDefaultAppScaffoldJson(h, scaffoldId, seedDemoData)
            ?: error("sw_mobile_install_default_app_scaffold_json returned null")
        JSONObject(raw)
    }

    /** Evolve an installed default phone app scaffold along one of its composable pathways. */
    fun evolveDefaultAppPathwayJson(
        scaffoldId: String,
        pathwayId: String
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeEvolveDefaultAppPathwayJson(h, scaffoldId, pathwayId)
            ?: error("sw_mobile_evolve_default_app_pathway_json returned null")
        JSONObject(raw)
    }

    /** Apply a structured direct in-place user edit patch (`DirectAppEditPatch` JSON) to any installed micro-app. */
    fun editMicroAppDirectJson(
        appId: String,
        patchJson: String
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeEditMicroAppDirectJson(h, appId, patchJson)
            ?: error("sw_mobile_edit_micro_app_direct_json returned null")
        JSONObject(raw)
    }

    /** Run live on-device Vulkan 10-kernel parity, SME2 parity, Q4_0 matvec & KV-cache endurance benchmark. */
    fun benchmarkLiveInferenceJson(
        kvPrecision: String = "turboquant_k3v2",
        numTokens: Int = 512
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeBenchmarkLiveInferenceJson(h, kvPrecision, numTokens)
            ?: error("sw_mobile_benchmark_live_inference_json returned null")
        JSONObject(raw)
    }

    /** Execute the complete `selfware-device-probe-v2` verification suite (`0 B` cloud egress). */
    fun runVerifiedDeviceProbeJson(hostSensorJson: String? = null): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeRunVerifiedDeviceProbeJson(h, hostSensorJson)
            ?: error("sw_mobile_run_verified_device_probe_json returned null")
        JSONObject(raw)
    }

    /** Query local encrypted vault records read-only across installed apps (`0 B` egress). */
    fun queryVaultRecordsJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeQueryVaultRecordsJson(h, requestJson)
            ?: error("sw_mobile_query_vault_records_json returned null")
        JSONObject(raw)
    }

    /** Manage or evaluate offline local trigger rules (`0 B` egress). */
    fun localTriggersJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeLocalTriggersJson(h, requestJson)
            ?: error("sw_mobile_local_triggers_json returned null")
        JSONObject(raw)
    }

    /** Confirm and seal a biometric-gated PQ-wrapped `swbk1` offline backup (`0 B` egress). */
    fun confirmExportEncryptedBackupJson(requestJson: String, proofJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeConfirmExportEncryptedBackupJson(h, requestJson, proofJson)
            ?: error("sw_mobile_confirm_export_encrypted_backup_json returned null")
        JSONObject(raw)
    }

    /** Read or update local encrypted user preferences (`0 B` egress). */
    fun userPrefsJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeUserPrefsJson(h, requestJson)
            ?: error("sw_mobile_user_prefs_json returned null")
        JSONObject(raw)
    }

    /** Split the device's `R_pq` sovereign identity into `M`-of-`N` `swpqs1...` Shamir shares (`0 B` egress, `P0 #3`). */
    fun pqSplitShamirJson(
        thresholdM: Int,
        totalN: Int,
        biometricTranscriptSigner: ((String) -> String)? = null
    ): JSONObject = executeWithOptionalCriticalBiometricProof(
        action = "pq_split_shamir",
        biometricTranscriptSigner = biometricTranscriptSigner
    ) { h, _ ->
        val raw = SelfwareCoreJni.nativePqSplitShamirJson(h, thresholdM, totalN)
            ?: error("sw_mobile_pq_split_shamir_json returned null")
        JSONObject(raw)
    }

    /** Statelessly decode non-secret metadata from a Bech32m `swpqs1...` Shamir share (`0 B` egress). */
    fun pqDecodeShamirShareJson(share: String): JSONObject {
        val raw = SelfwareCoreJni.nativePqDecodeShamirShareJson(share)
            ?: error("sw_mobile_pq_decode_shamir_share_json returned null")
        return JSONObject(raw)
    }

    /** Reconstruct sovereign PQ identity from `>= M` `swpqs1...` Shamir shares (`0 B` egress). */
    fun pqReconstructShamirJson(sharesJsonArray: String, persistToVault: Boolean): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePqReconstructShamirJson(h, sharesJsonArray, persistToVault)
            ?: error("sw_mobile_pq_reconstruct_shamir_json returned null")
        JSONObject(raw)
    }

    /** Verify a local workspace's `ML-DSA-65` post-quantum commit chain (`0 B` egress). */
    fun verifyWorkspacePqChainJson(workspaceId: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeWorkspaceVerifyPqChainJson(h, workspaceId)
            ?: error("sw_mobile_workspace_verify_pq_chain_json returned null")
        JSONObject(raw)
    }

    /** Approve a pending biometric-gated critical intent (`0 B` egress). */
    fun confirmBiometricIntentJson(
        nonce: String,
        selectedOption: String?,
        proofJson: String
    ): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeConfirmBiometricIntentJson(h, nonce, selectedOption, proofJson)
            ?: error("sw_mobile_confirm_biometric_intent_json returned null")
        JSONObject(raw)
    }

    /** Atomically roll back a multi-step voice chain execution (`0 B` egress). */
    fun rollbackChainSnapshotJson(snapshotId: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeRollbackChainSnapshotJson(h, snapshotId)
            ?: error("sw_mobile_rollback_chain_snapshot_json returned null")
        JSONObject(raw)
    }

    /** Execute a bounded, zero-egress Invisible Forces sensor scan via Rust core (`0 B` egress). */
    fun invisibleForcesScanJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeInvisibleForcesScanJson(h, requestJson)
            ?: error("sw_mobile_invisible_forces_scan_json returned null")
        JSONObject(raw)
    }

    /** Execute a forgiving, context-aware Smart Coach turn via Rust core (`0 B` egress). */
    fun smartCoachTurnJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSmartCoachTurnJson(h, requestJson)
            ?: error("sw_mobile_smart_coach_turn_json returned null")
        JSONObject(raw)
    }

    /** Revert the most recent Smart Coach mutation (or target `actionId`) via Rust core (`0 B` egress). */
    fun smartCoachUndoJson(actionId: String? = null): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSmartCoachUndoJson(h, actionId?.takeIf { it.isNotBlank() })
            ?: error("sw_mobile_smart_coach_undo_json returned null")
        JSONObject(raw)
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

    /** Off-main-thread `Dispatchers.IO` wrapper for `getOrCreatePqIdentityTyped()` so onboarding/UI never stalls the main looper (`P3`). */
    suspend fun getOrCreatePqIdentityOffMain(
        dispatcher: CoroutineDispatcher = Dispatchers.IO
    ): PqDeviceIdentityPublic = SelfwareOffMainThreadOrchestrator.executeOffMainThread(dispatcher) {
        getOrCreatePqIdentityTyped()
    }

    /** Typed wrapper around `exportPqRecoveryKey()` (`swpq1...` offline recovery key, `0 B` egress, `P0 #3`). */
    fun exportPqRecoveryKeyTyped(
        biometricTranscriptSigner: ((String) -> String)? = null
    ): PqRecoveryKeyExport {
        val obj = exportPqRecoveryKey(biometricTranscriptSigner = biometricTranscriptSigner)
        if (!obj.optBoolean("ok", false)) {
            throwCriticalPqFfiFailure(obj, "Failed to export swpq1 recovery key")
        }
        return V44SubstrateJsonParser.parsePqRecoveryKeyExport(obj.toString())
    }

    suspend fun exportPqRecoveryKeyTypedSuspend(
        biometricTranscriptSigner: (suspend (String) -> String)? = null
    ): PqRecoveryKeyExport {
        val obj = executeWithOptionalCriticalBiometricProofSuspend(
            action = "pq_export_recovery_key",
            biometricTranscriptSigner = biometricTranscriptSigner
        ) { h, _ ->
            val raw = SelfwareCoreJni.nativePqExportRecoveryKeyJson(h)
                ?: error("sw_mobile_pq_export_recovery_key_json returned null")
            JSONObject(raw)
        }
        if (!obj.optBoolean("ok", false)) {
            throwCriticalPqFfiFailure(obj, "Failed to export swpq1 recovery key")
        }
        return V44SubstrateJsonParser.parsePqRecoveryKeyExport(obj.toString())
    }

    /** Typed wrapper around `shredPqIdentity(alsoDeleteHardwareKeys)` (`0 B` cloud egress, `AN-4`, `P0 #3`). */
    fun shredPqIdentityTyped(
        alsoDeleteHardwareKeys: Boolean = true,
        biometricAuth: VerifiedPanicWipeBiometricAuth? = null,
        biometricTranscriptSigner: ((String) -> String)? = null
    ): PqKeyShredReceipt {
        val obj = shredPqIdentity(
            alsoDeleteHardwareKeys = alsoDeleteHardwareKeys,
            biometricAuth = biometricAuth,
            biometricTranscriptSigner = biometricTranscriptSigner
        )
        if (!obj.optBoolean("ok", false)) {
            throwCriticalPqFfiFailure(obj, "Failed to shred PQ identity")
        }
        return V44SubstrateJsonParser.parsePqKeyShredReceipt(obj.toString())
    }

    fun shredPqIdentityAuthenticated(
        biometricAuth: VerifiedPanicWipeBiometricAuth,
        alsoDeleteHardwareKeys: Boolean = true,
        biometricTranscriptSigner: ((String) -> String)? = null
    ): PqKeyShredReceipt {
        biometricAuth.requireValidOrThrow()
        return shredPqIdentityTyped(
            alsoDeleteHardwareKeys = alsoDeleteHardwareKeys,
            biometricAuth = biometricAuth,
            biometricTranscriptSigner = biometricTranscriptSigner
        )
    }

    suspend fun shredPqIdentityAuthenticatedSuspend(
        biometricAuth: VerifiedPanicWipeBiometricAuth? = null,
        alsoDeleteHardwareKeys: Boolean = true,
        biometricTranscriptSigner: (suspend (String) -> String)? = null
    ): PqKeyShredReceipt {
        val hasSuspendSigner = biometricTranscriptSigner != null ||
            criticalIntentSuspendBiometricTranscriptSigner != null ||
            criticalIntentBiometricTranscriptSigner != null
        if (biometricAuth != null) {
            biometricAuth.requireValidOrThrow()
            design.selfware.substrate.ui.AndroidBiometricGateManager.verifySignatureAgainstKeystoreWhenPresentOrThrow(
                challengeSha256Hex = biometricAuth.challengeSha256Hex,
                signatureHex = biometricAuth.signatureHex
            )
        } else if (requireHardwareBiometricForPanicWipe && alsoDeleteHardwareKeys && !hasSuspendSigner) {
            throw SecurityException("Hardware biometric authentication via BiometricGateManager is required before shredding hardware & PQ keys.")
        }
        val obj = executeWithOptionalCriticalBiometricProofSuspend(
            action = "pq_shred_identity",
            biometricTranscriptSigner = biometricTranscriptSigner
        ) { h, hwAttested ->
            finalizePqShredJsonLocked(
                h = h,
                alsoDeleteHardwareKeys = alsoDeleteHardwareKeys,
                hasVerifiedPanicAuth = biometricAuth != null,
                hardwareP256GateVerified = hwAttested
            )
        }
        if (!obj.optBoolean("ok", false)) {
            throwCriticalPqFfiFailure(obj, "Failed to shred PQ identity")
        }
        return V44SubstrateJsonParser.parsePqKeyShredReceipt(obj.toString())
    }

    /** Typed wrapper splitting `R_pq` into `M`-of-`N` Bech32m `swpqs1...` Shamir shares (`0 B` egress, `P0 #3`). */
    fun splitPqShamirShares(
        thresholdM: Int,
        totalN: Int,
        biometricTranscriptSigner: ((String) -> String)? = null
    ): ShamirRecoveryKitModel {
        val obj = pqSplitShamirJson(
            thresholdM = thresholdM,
            totalN = totalN,
            biometricTranscriptSigner = biometricTranscriptSigner
        )
        if (!obj.optBoolean("ok", false)) {
            throwCriticalPqFfiFailure(obj, "Shamir split failed")
        }
        return V44SubstrateJsonParser.parseShamirRecoveryKit(obj.toString())
    }

    suspend fun splitPqShamirSharesSuspend(
        thresholdM: Int,
        totalN: Int,
        biometricTranscriptSigner: (suspend (String) -> String)? = null
    ): ShamirRecoveryKitModel {
        val obj = executeWithOptionalCriticalBiometricProofSuspend(
            action = "pq_split_shamir",
            biometricTranscriptSigner = biometricTranscriptSigner
        ) { h, _ ->
            val raw = SelfwareCoreJni.nativePqSplitShamirJson(h, thresholdM, totalN)
                ?: error("sw_mobile_pq_split_shamir_json returned null")
            JSONObject(raw)
        }
        if (!obj.optBoolean("ok", false)) {
            throwCriticalPqFfiFailure(obj, "Shamir split failed")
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
        return JSONObject(raw)
    }

    // MARK: - Full 146-Symbol JNI Parity Wrappers (`P1-2`)

    /** Runs context-grounded Voice Morph via `sw_mobile_voice_command_with_context_v2`. */
    fun voiceCommandWithContextV2(
        transcript: String,
        activeAppId: String? = null,
        activeWorkspaceId: String? = null,
        uxContextJson: String? = null,
        visionDigestJson: String? = null,
        reservedOpId: Long? = null,
        clientOpId: Long? = null,
        hostApprovedProposalId: String? = null,
        onToken: ((String) -> Boolean)? = null
    ): VoiceCommandResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val opToken = reservedOpId?.takeIf { it >= 1L } ?: nextOpSeq.getAndIncrement()
        if (reservedOpId != null && reservedOpId >= 1L) {
            nextOpSeq.updateAndGet { cur -> maxOf(cur, reservedOpId + 1L) }
        }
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
            val enrichedUx = enrichUxContextJson(
                baseUxContextJson = uxContextJson,
                reservedOpId = reservedOpId,
                clientOpId = clientOpId,
                hostApprovedProposalId = hostApprovedProposalId
            )
            val json = SelfwareCoreJni.nativeVoiceCommandWithContextV2(
                handle = h,
                transcriptUtf8 = transcript,
                activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
                activeWsIdUtf8 = activeWorkspaceId?.takeIf { it.isNotEmpty() },
                uxContextJsonUtf8 = enrichedUx,
                visionDigestJsonUtf8 = visionDigestJson?.takeIf { it.isNotEmpty() },
                callback = callback
            ) ?: error("sw_mobile_voice_command_with_context_v2 returned null")
            recordRuntimeOpGenFromJson(json)
            if (cancelFlag.get()) {
                throw CancellationException("Voice command cancelled")
            }
            val result = SelfwareJsonParser.parseVoiceCommandResult(json)
            if (!result.ok && !result.error.isNullOrEmpty()) {
                if (result.error.contains("cancel", ignoreCase = true)) {
                    throw CancellationException(result.error)
                }
                throw IllegalStateException(result.error)
            }
            result
        } finally {
            activeCallbacks.remove(opToken)
        }
    }

    /** Packages a local `WorkspaceScm` workspace into a DLP-scrubbed, optionally `ML-DSA-65` signed `.zip` (`0 B` egress). */
    fun packageWorkspaceZipJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePackageWorkspaceZipJson(h, requestJson)
            ?: error("sw_mobile_package_workspace_zip_json returned null")
        JSONObject(raw)
    }

    /** Safely inspects a `.zip` workspace Central Directory without extracting (`0 B` egress). */
    fun inspectWorkspaceZipJson(zipPath: String): JSONObject {
        val raw = SelfwareCoreJni.nativeInspectWorkspaceZipJson(zipPath)
            ?: error("sw_mobile_inspect_workspace_zip_json returned null")
        return JSONObject(raw)
    }

    /** Executes Sovereign VFS viewer classification, grounded BM25 retrieval, or citation/numeric verification (`0 B` egress). */
    fun vfsRetrieveAndVerifyJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeVfsRetrieveAndVerifyJson(h, requestJson)
            ?: error("sw_mobile_vfs_retrieve_and_verify_json returned null")
        JSONObject(raw)
    }

    /** Audits a declarative `MicroAppBundle` or rendered viewport snapshot against WCAG/HIG/Material 3 guidelines (`0 B` egress). */
    fun auditLayoutGuidelinesJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeAuditLayoutGuidelinesJson(requestJson)
            ?: error("sw_mobile_audit_layout_guidelines_json returned null")
        return JSONObject(raw)
    }

    /** Lists all 100 canonical parametric app archetypes (or filters by family when [familyFilter] is non-null; `0 B` egress). */
    fun listAppArchetypesJson(familyFilter: String? = null): JSONObject {
        val raw = SelfwareCoreJni.nativeListAppArchetypesJson(familyFilter?.takeIf { it.isNotBlank() })
            ?: error("sw_mobile_list_app_archetypes_json returned null")
        return JSONObject(raw)
    }

    /** Instantiates a canonical parametric app archetype with OKLCH WCAG-verified tokens and UI oracle report (`0 B` egress). */
    fun recallAppArchetypeJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeRecallAppArchetypeJson(h, requestJson)
            ?: error("sw_mobile_recall_app_archetype_json returned null")
        JSONObject(raw)
    }

    /** Applies live `< 2 ms` deterministic semantic UI sculpting with OKLCH WCAG solving and Undo history (`0 B` egress). */
    fun sculptUiSurfaceJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeSculptUiSurfaceJson(h, requestJson)
            ?: error("sw_mobile_sculpt_ui_surface_json returned null")
        JSONObject(raw)
    }

    /** Executes a pre-compiled 1-click suggestion chip in `< 2 ms` with zero LLM round-trip (`0 B` egress). */
    fun applyOneClickSuggestionJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeApplyOneClickSuggestionJson(h, requestJson)
            ?: error("sw_mobile_apply_one_click_suggestion_json returned null")
        JSONObject(raw)
    }

    /** Runs the headless 5-viewport Stage 1–3 UI Validation Oracle across all 4 WCAG themes (`0 B` egress). */
    fun validateUiOracleJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeValidateUiOracleJson(requestJson)
            ?: error("sw_mobile_validate_ui_oracle_json returned null")
        return JSONObject(raw)
    }

    /** Round-trips, verifies, taint-partitions, and canonicalizes 4-File Sovereign Markdown Context documents (`0 B` egress). */
    fun markdownContextRoundtripJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeMarkdownContextRoundtripJson(requestJson)
            ?: error("sw_mobile_markdown_context_roundtrip_json returned null")
        return JSONObject(raw)
    }

    /** Exports a Bubble-Safe DLP-scrubbed Markdown Context blueprint requiring explicit user consent (`0 B` egress). */
    fun exportSanitizedBlueprintJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeExportSanitizedBlueprintJson(requestJson)
            ?: error("sw_mobile_export_sanitized_blueprint_json returned null")
        return JSONObject(raw)
    }

    /** Returns raw JSON from `sw_mobile_sacred_space_disclaimer_json` (`0 B` egress). */
    fun sacredSpaceDisclaimerJson(): JSONObject {
        val raw = SelfwareCoreJni.nativeSacredSpaceDisclaimerJson()
            ?: error("sw_mobile_sacred_space_disclaimer_json returned null")
        return JSONObject(raw)
    }

    /** Typed wrapper returning the live Rust Sacred-Space disclaimer payload (`0 B` egress). */
    fun sacredSpaceDisclaimer(): SacredSpaceDisclaimerBridgeModel {
        if (!SelfwareCoreJni.isLoaded) {
            return SacredSpaceDisclaimerBridgeModel.deterministicFallback()
        }
        val raw = SelfwareCoreJni.nativeSacredSpaceDisclaimerJson()
            ?: error("sw_mobile_sacred_space_disclaimer_json returned null")
        return SelfwareDeepAssistantJniParser.parseSacredSpaceDisclaimer(raw)
    }

    /** Returns raw JSON from `sw_mobile_permission_guide_json` for [task] (`0 B` egress). */
    fun permissionGuideJson(task: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePermissionGuideJson(h, task)
            ?: error("sw_mobile_permission_guide_json returned null")
        JSONObject(raw)
    }

    /** Typed wrapper returning plain-language permission guide entries matched by Rust for [task] (`0 B` egress). */
    fun permissionGuide(
        task: String,
        isSeekerDevice: Boolean = false,
        airGapLocked: Boolean = (privacyMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
    ): List<PlainLanguagePermissionGuideEntry> = withHandle { h ->
        val raw = SelfwareCoreJni.nativePermissionGuideJson(h, task)
            ?: error("sw_mobile_permission_guide_json returned null")
        SelfwareDeepAssistantJniParser.parsePermissionGuideEntries(
            rawJson = raw,
            isSeekerDevice = isSeekerDevice,
            airGapLocked = airGapLocked
        )
    }

    /** Returns raw JSON from `sw_mobile_permission_cards_json` for all 12 hardware interfaces (`0 B` egress). */
    fun permissionCardsJson(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePermissionCardsJson(h)
            ?: error("sw_mobile_permission_cards_json returned null")
        JSONObject(raw)
    }

    /** Typed wrapper merging the 12 live Rust peripheral permission cards with the 4 sovereign flow guides (`0 B` egress). */
    fun permissionCards(
        isSeekerDevice: Boolean = false,
        airGapLocked: Boolean = (privacyMode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
    ): List<PlainLanguagePermissionGuideEntry> = withHandle { h ->
        val raw = SelfwareCoreJni.nativePermissionCardsJson(h)
            ?: error("sw_mobile_permission_cards_json returned null")
        SelfwareDeepAssistantJniParser.parseMerged16PermissionGuides(
            rawJson = raw,
            isSeekerDevice = isSeekerDevice,
            airGapLocked = airGapLocked
        )
    }

    /** Returns raw JSON from `sw_mobile_vault_migration_status_json` (`0 B` egress). */
    fun vaultMigrationStatusJson(): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeVaultMigrationStatusJson(h)
            ?: error("sw_mobile_vault_migration_status_json returned null")
        JSONObject(raw)
    }

    /** Typed wrapper returning live `VaultManifest` v2 health, key epoch, migration report, and quarantine state (`0 B` egress). */
    fun vaultMigrationStatus(
        baseState: VaultMigrationAndRotationState = VaultMigrationAndRotationEngine.sampleCurrentV2State()
    ): VaultMigrationAndRotationState = withHandle { h ->
        val raw = SelfwareCoreJni.nativeVaultMigrationStatusJson(h)
            ?: error("sw_mobile_vault_migration_status_json returned null")
        SelfwareDeepAssistantJniParser.parseVaultMigrationStatus(
            rawJson = raw,
            baseState = baseState,
            strongBoxBacked = strongBoxBacked
        )
    }

    /** Returns raw JSON from `sw_mobile_assistant_turn_json` (`0 B` egress). */
    fun assistantTurnJson(requestJson: String): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeAssistantTurnJson(h, requestJson)
            ?: error("sw_mobile_assistant_turn_json returned null")
        JSONObject(raw)
    }

    /** Executes one grounded, policy-gated 8-stage Deep Assistant turn via live Rust `sw_mobile_assistant_turn_json` (`0 B` egress). */
    fun assistantTurn(
        request: AssistantTurnRequest,
        session: DeepAssistantSessionState = DeepAssistantSessionState()
    ): AssistantTurnOutcome = ensureVaultProvisionedForWriteLocked(
        shouldProvision = (request.mode == AssistantThreadMode.ENCRYPTED_VAULT),
        isSuccess = { true }
    ) { h ->
        val reqJson = SelfwareDeepAssistantJniParser.encodeAssistantTurnRequestJson(request)
        val raw = SelfwareCoreJni.nativeAssistantTurnJson(h, reqJson)
            ?: error("sw_mobile_assistant_turn_json returned null")
        val parsedOutcome = SelfwareDeepAssistantJniParser.parseAssistantTurnOutcome(
            rawJson = raw,
            request = request,
            session = session
        )
        if (parsedOutcome is AssistantTurnOutcome.Success && !parsedOutcome.envelope.bestIntentions.blocked) {
            val threadLookupReq = JSONObject()
                .put("op", "get")
                .put("thread_id", parsedOutcome.envelope.threadId)
                .put("mode", parsedOutcome.envelope.mode.wireValue)
                .toString()
            val threadRaw = runCatching { SelfwareCoreJni.nativeAssistantThreadJson(h, threadLookupReq) }.getOrNull()
            val authoritativeThread = threadRaw?.let {
                runCatching { SelfwareDeepAssistantJniParser.parseAssistantThreadResponse(it).thread }.getOrNull()
            }
            if (authoritativeThread != null) {
                val syncedThread = authoritativeThread.copy(
                    diskBytesWritten = parsedOutcome.envelope.diskBytesWritten
                )
                val syncedSession = when (parsedOutcome.envelope.mode) {
                    AssistantThreadMode.ENCRYPTED_VAULT -> parsedOutcome.updatedSession.copy(
                        encryptedThreads = parsedOutcome.updatedSession.encryptedThreads +
                            (syncedThread.threadId to syncedThread)
                    )
                    AssistantThreadMode.BURNABLE -> parsedOutcome.updatedSession.copy(
                        burnableThreads = parsedOutcome.updatedSession.burnableThreads +
                            (syncedThread.threadId to syncedThread.copy(diskBytesWritten = 0L, persistedToVault = false))
                    )
                }
                return@ensureVaultProvisionedForWriteLocked parsedOutcome.copy(updatedSession = syncedSession)
            }
        }
        parsedOutcome
    }

    /** Returns raw JSON from `sw_mobile_assistant_thread_json` (`null` defaults to `{"op":"list"}`; `0 B` egress). */
    fun assistantThreadJson(requestJson: String? = null): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeAssistantThreadJson(h, requestJson?.takeIf { it.isNotBlank() })
            ?: error("sw_mobile_assistant_thread_json returned null")
        JSONObject(raw)
    }

    /** Typed wrapper listing, inspecting, creating, or deleting Deep Assistant threads via `sw_mobile_assistant_thread_json` (`0 B` egress). */
    fun assistantThread(
        op: String = "list",
        threadId: String? = null,
        mode: AssistantThreadMode = AssistantThreadMode.ENCRYPTED_VAULT,
        activeAppId: String? = null,
        activeWorkspaceId: String? = null,
        scopeId: String? = null,
        nowUnix: Long? = null
    ): AssistantThreadBridgeResult = ensureVaultProvisionedForWriteLocked(
        shouldProvision = (op == "create" && mode == AssistantThreadMode.ENCRYPTED_VAULT),
        isSuccess = { it.ok }
    ) { h ->
        val reqJson = if (op == "list" && threadId == null) {
            null
        } else {
            JSONObject().apply {
                put("op", op)
                put("mode", mode.wireValue)
                threadId?.takeIf { it.isNotBlank() }?.let { put("thread_id", it) }
                activeAppId?.takeIf { it.isNotBlank() }?.let { put("active_app_id", it) }
                activeWorkspaceId?.takeIf { it.isNotBlank() }?.let { put("active_workspace_id", it) }
                scopeId?.takeIf { it.isNotBlank() }?.let { put("scope_id", it) }
                nowUnix?.takeIf { it > 0L }?.let { put("now_unix", it) }
            }.toString()
        }
        val raw = SelfwareCoreJni.nativeAssistantThreadJson(h, reqJson)
            ?: error("sw_mobile_assistant_thread_json returned null")
        SelfwareDeepAssistantJniParser.parseAssistantThreadResponse(raw)
    }

    /** Returns raw JSON from `sw_mobile_assistant_burn_thread_json` (`null` zeroizes all burnable threads; `0 B` egress). */
    fun assistantBurnThreadJson(threadId: String? = null): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativeAssistantBurnThreadJson(h, threadId?.takeIf { it.isNotBlank() })
            ?: error("sw_mobile_assistant_burn_thread_json returned null")
        JSONObject(raw)
    }

    /** Typed wrapper cryptographically burning and zeroizing a Deep Assistant thread (or all RAM-only burnable threads when [threadId] is `null`; `0 B` egress). */
    fun assistantBurnThread(threadId: String? = null): AssistantBurnReceipt = withHandle { h ->
        val raw = SelfwareCoreJni.nativeAssistantBurnThreadJson(h, threadId?.takeIf { it.isNotBlank() })
            ?: error("sw_mobile_assistant_burn_thread_json returned null")
        SelfwareDeepAssistantJniParser.parseAssistantBurnReceipt(raw)
    }

    /** Evaluates passive BLE advertisement co-movement persistence (`0 B` egress). */
    fun bleComovementScoreJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeBleComovementScoreJson(requestJson)
            ?: error("sw_mobile_ble_comovement_score_json returned null")
        return JSONObject(raw)
    }

    /** Evaluates a strictly read-only NFC / optical-QR eyes-free habit checkpoint (`0 B` egress). */
    fun readonlyNfcCheckpointJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeReadonlyNfcCheckpointJson(requestJson)
            ?: error("sw_mobile_readonly_nfc_checkpoint_json returned null")
        return JSONObject(raw)
    }

    /** Evaluates rolling-shutter LED/OLED PWM flicker (`100..2400 Hz`) via exact DFT (`0 B` egress). */
    fun rollingShutterPwmJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeRollingShutterPwmJson(requestJson)
            ?: error("sw_mobile_rolling_shutter_pwm_json returned null")
        return JSONObject(raw)
    }

    /** Evaluates the hardware-honest `dg5`/`dg6` low-RAM survival plan (`0 B` egress). */
    fun lowRamSurvivalPlanJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeLowRamSurvivalPlanJson(requestJson)
            ?: error("sw_mobile_low_ram_survival_plan_json returned null")
        return JSONObject(raw)
    }

    /** Evaluates zero-recording `300..3400 Hz` acoustic focus masking and Pomodoro break nudges (`0 B` egress). */
    fun acousticPomodoroMaskerJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeAcousticPomodoroMaskerJson(requestJson)
            ?: error("sw_mobile_acoustic_pomodoro_masker_json returned null")
        return JSONObject(raw)
    }

    /** Encodes and/or verifies `SWQR1` multi-QR `SWPQP1` post-quantum (`ML-DSA-65` + salted Merkle) proofs (`0 B` egress). */
    fun swpqp1QrRoundtripVerifyJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeSwpqp1QrRoundtripVerifyJson(requestJson)
            ?: error("sw_mobile_swpqp1_qr_roundtrip_verify_json returned null")
        return JSONObject(raw)
    }

    /** Evaluates checkout/fine-print OCR inside `<UNTRUSTED_VISION_OCR>` for dark-pattern subscription traps (`0 B` egress). */
    fun darkPatternRoachtelShieldJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeDarkPatternRoachtelShieldJson(requestJson)
            ?: error("sw_mobile_dark_pattern_roachtel_shield_json returned null")
        return JSONObject(raw)
    }

    /** Evaluates `>= 44.1/48 kHz` audio for narrowband `18..22 kHz` ultrasonic beacons or DolphinAttack carriers (`0 B` egress). */
    fun ultrasonic48khzBeaconShieldJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeUltrasonic48khzBeaconShieldJson(requestJson)
            ?: error("sw_mobile_ultrasonic_48khz_beacon_shield_json returned null")
        return JSONObject(raw)
    }

    /** Fuses barometric `dP/dt` storm tendency with 3-axis magnetometer `50/60 Hz` AC mains-hum dropout detection (`0 B` egress). */
    fun baroMainsStormOutageKitJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeBaroMainsStormOutageKitJson(requestJson)
            ?: error("sw_mobile_baro_mains_storm_outage_kit_json returned null")
        return JSONObject(raw)
    }

    /** Evaluates a hardware-honest non-NFC tablet caregiver QR check-in inside `<UNTRUSTED_QR_PAYLOAD>` (`0 B` egress). */
    fun nonNfcTabletQrCareCheckinJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeNonNfcTabletQrCareCheckinJson(requestJson)
            ?: error("sw_mobile_non_nfc_tablet_qr_care_checkin_json returned null")
        return JSONObject(raw)
    }

    /** Fuses 3-axis contact IMU crest factor, magnetic `50/60 Hz` slip frequency, and `16 kHz` acoustic FFT bearing ratio (`0 B` egress). */
    fun imuMagBearingInspectorJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeImuMagBearingInspectorJson(requestJson)
            ?: error("sw_mobile_imu_mag_bearing_inspector_json returned null")
        return JSONObject(raw)
    }

    /** Classifies and scores candidate LLM endpoints with strict `EE1` per-origin API-key isolation (`0 B` egress). */
    fun discoverAndProbeEndpointsJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeDiscoverAndProbeEndpointsJson(requestJson)
            ?: error("sw_mobile_discover_and_probe_endpoints_json returned null")
        return JSONObject(raw)
    }

    /** Plans a hardware-aware loopback local inference stack command/config (`EE3`, `0 B` egress). */
    fun spawnLocalInferenceStackJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeSpawnLocalInferenceStackJson(requestJson)
            ?: error("sw_mobile_spawn_local_inference_stack_json returned null")
        return JSONObject(raw)
    }

    /** Filters the OpenRouter Zero-Data-Retention catalog with fail-closed Air-Gap enforcement (`EE2`). */
    fun connectOpenRouterCatalogJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeConnectOpenRouterCatalogJson(requestJson)
            ?: error("sw_mobile_connect_openrouter_catalog_json returned null")
        return JSONObject(raw)
    }

    /** Generates a validated `[models.<alias>]` TOML snippet with zero plaintext secrets (`EE4`, `0 B` egress). */
    fun configureAndRegisterEndpointJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeConfigureAndRegisterEndpointJson(requestJson)
            ?: error("sw_mobile_configure_and_register_endpoint_json returned null")
        return JSONObject(raw)
    }

    /** Binds verified endpoints across the 7 canonical workload slots (`EE5`, `0 B` egress). */
    fun bindWorkloadRoutingMatrixJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeBindWorkloadRoutingMatrixJson(requestJson)
            ?: error("sw_mobile_bind_workload_routing_matrix_json returned null")
        return JSONObject(raw)
    }

    /** Validates `llm-doctor` smoke telemetry and cycle-free offline-terminating failover chains (`EE6`, `0 B` egress). */
    fun verifyEndpointDoctorAndFailoverJson(requestJson: String): JSONObject {
        val raw = SelfwareCoreJni.nativeVerifyEndpointDoctorAndFailoverJson(requestJson)
            ?: error("sw_mobile_verify_endpoint_doctor_and_failover_json returned null")
        return JSONObject(raw)
    }

    private fun destroyDetachedHandle(handleToDestroy: Long) {
        if (handleToDestroy == 0L) return
        val destroyOverride = nativeDestroyOverride
        if (destroyOverride != null) {
            destroyOverride(handleToDestroy)
            return
        }
        if (nativePairLanNodeOverride == null && SelfwareCoreJni.isLoaded) {
            SelfwareCoreJni.nativeDestroy(handleToDestroy)
        }
    }

    /**
     * Bounded handle drain (`P1 #8b`): waits at most [timeoutMs] for in-flight FFI calls to finish.
     * If an FFI call is still active at timeout, keeps `isDestroying = true` and defers `nativeDestroy`
     * to [releaseHandle] when `activeCalls` reaches `0` — zero use-after-free and zero indefinite ANR hang!
     */
    fun closeWithBoundedDrain(timeoutMs: Long = DEFAULT_CLOSE_DRAIN_TIMEOUT_MS): DrainOutcome {
        unregisterActiveLiveClient(this)
        activeCallbacks.values.forEach { it.set(true) }
        verifiedPairedMeshSession = null
        val hUrgent = urgentRawHandle
        urgentRawHandle = 0L
        if (hUrgent != 0L) {
            val cancelOverride = nativeCancelOperationOverride
            if (cancelOverride != null) {
                runCatching { cancelOverride(hUrgent, 0L) }
            } else {
                SelfwareCoreJni.cancelActiveOperation(hUrgent)
            }
        }
        var handleToDestroy = 0L
        var outcome = DrainOutcome.DRAINED
        val timeoutNs = TimeUnit.MILLISECONDS.toNanos(timeoutMs.coerceAtLeast(1L))
        lock.withLock {
            if (handle == 0L) {
                return DrainOutcome.DRAINED
            }
            if (!isDestroying) {
                isDestroying = true
                val current = handle
                val cancelOverride = nativeCancelOperationOverride
                if (cancelOverride != null) {
                    runCatching { cancelOverride(current, 0L) }
                } else if (SelfwareCoreJni.isLoaded) {
                    runCatching { SelfwareCoreJni.nativeCancelOperation(current, 0L) }
                }
                AirGapTransferPolicyController.global.unregisterNativeHandle(current)
            }
            val deadlineNs = System.nanoTime() + timeoutNs
            while (activeCalls > 0) {
                val remainingNs = deadlineNs - System.nanoTime()
                if (remainingNs <= 0L) break
                try {
                    handleReleasedCondition.awaitNanos(remainingNs)
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    break
                }
            }
            if (activeCalls > 0) {
                deferredDestroyOnLastRelease = true
                outcome = DrainOutcome.TIMED_OUT_DEFERRED
            } else {
                deferredDestroyOnLastRelease = false
                handleToDestroy = handle
                handle = 0L
                vaultWipedPendingReinit = false
                modelsLoadedAttempted = false
                lastLoadedModelsDir = modelsDir
                outcome = DrainOutcome.DRAINED
            }
        }
        if (handleToDestroy != 0L) {
            destroyDetachedHandle(handleToDestroy)
        }
        return outcome
    }

    /**
     * Non-blocking teardown suitable for `Activity.onDestroy` (`AN-3`): signals `cancelOperation(0L)`
     * and urgent lifecycle preemption immediately without acquiring [lock] on the caller thread,
     * then drains/destroys on [CLOSE_DRAIN_EXECUTOR] with a bounded [drainTimeoutMs] deadline.
     */
    fun closeAsyncNonBlocking(drainTimeoutMs: Long = DEFAULT_CLOSE_DRAIN_TIMEOUT_MS) {
        unregisterActiveLiveClient(this)
        activeCallbacks.values.forEach { it.set(true) }
        verifiedPairedMeshSession = null
        runCatching { notifyLifecycleUrgent(MobileLifecycleEvent.BACKGROUND, MobileThermalLevel.NOMINAL) }
        runCatching { cancelOperation(0L) }
        CLOSE_DRAIN_EXECUTOR.execute {
            runCatching { closeWithBoundedDrain(drainTimeoutMs) }
        }
    }

    override fun close() {
        if (SelfwareOffMainThreadOrchestrator.isOnAndroidMainThread()) {
            closeAsyncNonBlocking(DEFAULT_CLOSE_DRAIN_TIMEOUT_MS)
            return
        }
        closeWithBoundedDrain(DEFAULT_CLOSE_DRAIN_TIMEOUT_MS)
    }

    private inline fun <T> withExclusiveHandleLock(
        timeoutMs: Long = DEFAULT_EXCLUSIVE_DRAIN_TIMEOUT_MS,
        block: () -> T
    ): T = lock.withLock {
        check(!isDestroying) { "SelfwareSubstrateClient handle is already closed." }
        val timeoutNs = TimeUnit.MILLISECONDS.toNanos(timeoutMs.coerceAtLeast(1L))
        val deadlineNs = System.nanoTime() + timeoutNs
        while (activeCalls > 0) {
            val remainingNs = deadlineNs - System.nanoTime()
            if (remainingNs <= 0L) break
            try {
                handleReleasedCondition.awaitNanos(remainingNs)
            } catch (ie: InterruptedException) {
                Thread.currentThread().interrupt()
                throw IllegalStateException("Interrupted while waiting for active FFI calls to drain.", ie)
            }
        }
        check(!isDestroying) { "SelfwareSubstrateClient handle is already closed." }
        check(activeCalls == 0) {
            "Timed out after ${timeoutMs}ms waiting for $activeCalls active FFI call(s) to drain."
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

    internal fun acquireHandleForTest(): Long = acquireHandleOrThrow()

    internal fun releaseHandleForTest() {
        releaseHandle()
    }

    private fun releaseHandle() {
        var deferredHandleToDestroy = 0L
        lock.withLock {
            activeCalls = (activeCalls - 1).coerceAtLeast(0)
            if (activeCalls == 0) {
                if (deferredDestroyOnLastRelease && handle != 0L) {
                    deferredHandleToDestroy = handle
                    handle = 0L
                    deferredDestroyOnLastRelease = false
                    vaultWipedPendingReinit = false
                    modelsLoadedAttempted = false
                    lastLoadedModelsDir = modelsDir
                }
                handleReleasedCondition.signalAll()
            }
        }
        if (deferredHandleToDestroy != 0L) {
            destroyDetachedHandle(deferredHandleToDestroy)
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
        const val DEFAULT_CLOSE_DRAIN_TIMEOUT_MS: Long = 1_500L
        const val DEFAULT_EXCLUSIVE_DRAIN_TIMEOUT_MS: Long = 3_000L
        private val OP_GEN_JSON_REGEX = Regex(""""op_generation"\s*:\s*([0-9]+)""")
        private val LIFECYCLE_EXECUTOR = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "sw-mobile-lifecycle-io").apply { isDaemon = true }
        }
        private val CLOSE_DRAIN_EXECUTOR = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "sw-mobile-close-drain").apply { isDaemon = true }
        }
        private val ACTIVE_LIVE_CLIENTS = java.util.concurrent.CopyOnWriteArrayList<java.lang.ref.WeakReference<SelfwareSubstrateClient>>()

        private fun registerActiveLiveClient(client: SelfwareSubstrateClient) {
            if (client.nativePairLanNodeOverride != null) return
            ACTIVE_LIVE_CLIENTS.removeAll { ref ->
                val existing = ref.get()
                existing == null || existing === client || existing.isDestroying || existing.urgentRawHandle == 0L
            }
            ACTIVE_LIVE_CLIENTS.add(java.lang.ref.WeakReference(client))
        }

        private fun unregisterActiveLiveClient(client: SelfwareSubstrateClient) {
            ACTIVE_LIVE_CLIENTS.removeAll { ref ->
                val existing = ref.get()
                existing == null || existing === client
            }
        }

        /**
         * Returns the most recently initialized live [SelfwareSubstrateClient] when native JNI is loaded
         * and the handle is open, or `null` in pure-JVM tests / unloaded previews (`P1-2`).
         */
        fun activeLiveClientOrNull(): SelfwareSubstrateClient? {
            if (!SelfwareCoreJni.isLoaded) return null
            for (i in ACTIVE_LIVE_CLIENTS.size - 1 downTo 0) {
                val candidate = ACTIVE_LIVE_CLIENTS.getOrNull(i)?.get() ?: continue
                if (!candidate.isDestroying && candidate.urgentRawHandle != 0L && candidate.nativePairLanNodeOverride == null) {
                    return candidate
                }
            }
            return null
        }

        internal fun createForJvmContractTest(
            modelsDir: File,
            vaultDir: File,
            privacyMode: PrivacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING,
            syntheticTestHandle: Long = 0x5E1F_4A2EL,
            nativePairLanNodeSpy: (Long, String) -> String?
        ): SelfwareSubstrateClient = SelfwareSubstrateClient(
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            keystoreManager = null,
            privacyMode = privacyMode,
            maxContext = 4096,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            nativePairLanNodeOverride = nativePairLanNodeSpy,
            syntheticTestHandle = syntheticTestHandle
        )

        internal fun createWithRealHostJniForTest(
            modelsDir: File,
            vaultDir: File,
            rawKey32: ByteArray,
            privacyMode: PrivacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
        ): SelfwareSubstrateClient = SelfwareSubstrateClient(
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            keystoreManager = null,
            privacyMode = privacyMode,
            maxContext = 4096,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            nativePairLanNodeOverride = null,
            syntheticTestHandle = 0L,
            rawHostTestKey32 = rawKey32
        )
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
    private val activeWorkers = AtomicInteger(0)
    internal val countedInHardLockReceipt = AtomicBoolean(false)

    val isCancelled: Boolean
        get() = cancelledFlag.get()

    internal val isWorkerExecuting: Boolean
        get() = activeWorkers.get() > 0 || (job?.let { !it.isCompleted } == true)

    internal fun enterWorker() {
        activeWorkers.incrementAndGet()
        if (cancelledFlag.get()) {
            cancelNow()
        }
    }

    internal fun exitWorker() {
        activeWorkers.updateAndGet { cur -> if (cur > 0) cur - 1 else 0 }
    }

    fun cancelNow(): Boolean {
        val firstCancel = cancelledFlag.compareAndSet(false, true)
        runCatching { disconnectFn() }
        runCatching { connection?.disconnect() }
        runCatching { job?.cancel(CancellationException("Aborted by Air-Gap Hard Lock")) }
        return firstCancel
    }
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
        get() {
            val epochInvalid = !controller.isTransferEpochValid(policyEpoch, purpose, url)
            if (epochInvalid) {
                controller.recordEpochInvalidatedCancellation(transfer)
            }
            return transfer.isCancelled || epochInvalid
        }

    fun attachConnection(conn: HttpURLConnection) {
        transfer.connection = conn
        if (isCancelled) {
            controller.recordEpochInvalidatedCancellation(transfer)
            runCatching { conn.disconnect() }
            throw SecurityException("Transfer '$purpose' aborted by Air-Gap Hard Lock.")
        }
    }

    fun attachJob(job: Job) {
        transfer.job = job
        if (isCancelled) {
            controller.recordEpochInvalidatedCancellation(transfer)
            job.cancel(CancellationException("Aborted by Air-Gap Hard Lock"))
            throw SecurityException("Transfer '$purpose' aborted by Air-Gap Hard Lock.")
        }
    }

    fun ensurePermittedOrThrow() {
        if (isCancelled) {
            controller.recordEpochInvalidatedCancellation(transfer)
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
    private val nativeCancelHook: ((Long) -> Boolean)? = null,
    initialPrivateLanUnlocked: Boolean = !initialHardLocked
) {
    val hardLocked: AtomicBoolean = AtomicBoolean(initialHardLocked)
    val downloadWindowUnlocked: AtomicBoolean =
        AtomicBoolean(!initialHardLocked && initialDownloadWindowUnlocked)
    val privateLanUnlocked: AtomicBoolean =
        AtomicBoolean(!initialHardLocked && initialPrivateLanUnlocked)
    val policyEpoch: AtomicLong = AtomicLong(1L)

    private val activeTransfers = ConcurrentHashMap<String, CancellableTransfer>()
    private val epochInvalidatedTransfers = ConcurrentHashMap<String, CancellableTransfer>()
    private val registeredNativeHandles = ConcurrentHashMap.newKeySet<Long>()
    private val quiescenceMutex = ReentrantLock()
    private val quiescenceCondition = quiescenceMutex.newCondition()

    val isHardLocked: Boolean
        get() = hardLocked.get()

    val isDownloadWindowUnlocked: Boolean
        get() = !hardLocked.get() && downloadWindowUnlocked.get()

    val isPrivateLanUnlocked: Boolean
        get() = !hardLocked.get() && privateLanUnlocked.get()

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

    fun isLanTransferPurpose(purpose: String, url: String? = null): Boolean {
        val clean = purpose.trim().lowercase(Locale.US)
        if (clean.startsWith("lan_") || clean.startsWith("mesh_")) {
            return true
        }
        if (!url.isNullOrBlank() && clean == "lan") {
            return true
        }
        return false
    }

    /**
     * Scoped transfer authorization (`Pass-2 P0 #4`, `AN-6`):
     * - Rejects unconditionally when [isHardLocked].
     * - LAN control/mesh transfers require [privateLanUnlocked].
     * - Public WAN model downloads, Social Airlock external pulls, and all non-LAN transfers strictly require [downloadWindowUnlocked].
     */
    fun canAuthorize(purpose: String, url: String? = null): Boolean {
        if (hardLocked.get()) return false
        return if (isLanTransferPurpose(purpose, url)) {
            privateLanUnlocked.get()
        } else {
            downloadWindowUnlocked.get()
        }
    }

    internal fun isTransferEpochValid(
        expectedEpoch: Long,
        purpose: String = "download",
        url: String? = null
    ): Boolean = canAuthorize(purpose, url) && policyEpoch.get() == expectedEpoch

    /**
     * Atomically updates scoped LAN vs public WAN download consent (`Pass-2 P0 #4`).
     * Enabling Private LAN (`allowPrivateLan = true, allowPublicDownloads = false`) NEVER auto-unlocks
     * public WAN model downloads or Social Airlock pulls!
     */
    fun setScopedTransferConsent(
        hardLock: Boolean,
        allowPrivateLan: Boolean,
        allowPublicDownloads: Boolean,
        quiesceTimeoutMs: Long = 2_500L
    ): AirGapQuiescenceReceipt? {
        if (hardLock || (!allowPrivateLan && !allowPublicDownloads)) {
            return engageHardLockAndAwaitQuiescence(timeoutMs = quiesceTimeoutMs)
        }
        policyEpoch.incrementAndGet()
        epochInvalidatedTransfers.entries.removeIf { it.value.countedInHardLockReceipt.get() }
        hardLocked.set(false)
        privateLanUnlocked.set(allowPrivateLan)
        downloadWindowUnlocked.set(allowPublicDownloads)
        return null
    }

    /** Unlocks ONLY the private RFC-1918 / loopback LAN pairing window while keeping public WAN downloads locked (`Pass-2 P0 #4`). */
    fun unlockPrivateLanOnly(): Long {
        val epoch = policyEpoch.incrementAndGet()
        epochInvalidatedTransfers.entries.removeIf { it.value.countedInHardLockReceipt.get() }
        hardLocked.set(false)
        privateLanUnlocked.set(true)
        return epoch
    }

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
        epochInvalidatedTransfers.entries.removeIf { it.value.countedInHardLockReceipt.get() }
        hardLocked.set(false)
        privateLanUnlocked.set(allowDownloadsOrLan)
        downloadWindowUnlocked.set(allowDownloadsOrLan)
        return null
    }

    /** Opens an explicit user-authorized download window (`hardLocked = false`, `downloadWindowUnlocked = true`). */
    fun unlockDownloadWindow(): Long {
        val epoch = policyEpoch.incrementAndGet()
        epochInvalidatedTransfers.entries.removeIf { it.value.countedInHardLockReceipt.get() }
        hardLocked.set(false)
        downloadWindowUnlocked.set(true)
        return epoch
    }

    /**
     * Registers a new outbound transfer if and only if [canAuthorize] permits [purpose].
     * Returns `null` immediately when Air-Gap Hard Lock is active or the required consent scope is locked (`P0 #2`, `Pass-2 P0 #4`).
     */
    fun beginTransfer(
        purpose: String,
        url: String,
        job: Job? = null,
        connection: HttpURLConnection? = null,
        disconnectFn: () -> Unit = {}
    ): TransferHandle? {
        if (!canAuthorize(purpose, url)) {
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
        if (!canAuthorize(purpose, url) || policyEpoch.get() != epochAtStart) {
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
        "Outbound transfer '$purpose' blocked by Air-Gap policy (hardLocked=${hardLocked.get()}, lanUnlocked=${privateLanUnlocked.get()}, downloadUnlocked=${downloadWindowUnlocked.get()})."
    )

    internal fun recordEpochInvalidatedCancellation(transfer: CancellableTransfer) {
        if (!isTransferEpochValid(transfer.policyEpoch, transfer.purpose, transfer.url)) {
            epochInvalidatedTransfers.putIfAbsent(transfer.id, transfer)
        }
        transfer.cancelNow()
    }

    internal fun completeTransfer(id: String) {
        val removed = activeTransfers.remove(id)
        if (removed != null) {
            if (removed.isCancelled || !isTransferEpochValid(removed.policyEpoch, removed.purpose, removed.url)) {
                epochInvalidatedTransfers.putIfAbsent(removed.id, removed)
                removed.cancelNow()
            }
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
     * Captures a race-free snapshot of [activeTransfers] via explicit `hasNext()`/`next()` iteration.
     * Avoids Kotlin `Collection.toList()`'s `size == 1 -> iterator().next()` optimization, which can
     * throw [NoSuchElementException] if a worker removes the sole active transfer concurrently.
     */
    private fun snapshotActiveTransfers(): List<Map.Entry<String, CancellableTransfer>> {
        val out = ArrayList<Map.Entry<String, CancellableTransfer>>()
        for (entry in activeTransfers.entries) {
            out.add(entry)
        }
        return out
    }

    private fun snapshotRegisteredNativeHandles(extraHandle: Long): Set<Long> {
        val out = LinkedHashSet<Long>()
        if (extraHandle != 0L) {
            out.add(extraHandle)
        }
        for (h in registeredNativeHandles) {
            out.add(h)
        }
        return out
    }

    private fun snapshotEpochInvalidatedTransfers(): List<Map.Entry<String, CancellableTransfer>> {
        val out = ArrayList<Map.Entry<String, CancellableTransfer>>()
        for (entry in epochInvalidatedTransfers.entries) {
            out.add(entry)
        }
        return out
    }

    private fun drainAndCountCancelledTransfers(maxEpochExclusive: Long): Int {
        var newlyCounted = 0
        for ((id, transfer) in snapshotActiveTransfers()) {
            if (transfer.policyEpoch < maxEpochExclusive) {
                transfer.cancelNow()
                if (transfer.countedInHardLockReceipt.compareAndSet(false, true)) {
                    newlyCounted += 1
                }
                if (!transfer.isWorkerExecuting) {
                    activeTransfers.remove(id, transfer)
                }
            }
        }
        for ((id, transfer) in snapshotEpochInvalidatedTransfers()) {
            if (transfer.policyEpoch < maxEpochExclusive) {
                epochInvalidatedTransfers.remove(id, transfer)
                if (transfer.countedInHardLockReceipt.compareAndSet(false, true)) {
                    newlyCounted += 1
                }
            }
        }
        return newlyCounted
    }

    /**
     * Atomically engages Air-Gap Hard Lock, disconnects/cancels EVERY active HTTP / coroutine
     * transfer, signals native Rust cancellation, and awaits quiescence (`activeCount == 0`) (`P0 #2`).
     */
    fun engageHardLockAndAwaitQuiescence(
        timeoutMs: Long = 2_500L,
        nativeHandle: Long = 0L
    ): AirGapQuiescenceReceipt {
        val nextEpoch = policyEpoch.incrementAndGet()
        privateLanUnlocked.set(false)
        downloadWindowUnlocked.set(false)
        hardLocked.set(true)

        var cancelledCount = drainAndCountCancelledTransfers(nextEpoch)

        var nativeCancelled = false
        val handlesToCancel = snapshotRegisteredNativeHandles(nativeHandle)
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
                // Reap any entries whose attached coroutine job has completed without explicit close()
                // and collect any worker-first epoch-invalidated cancellations deterministically.
                cancelledCount += drainAndCountCancelledTransfers(nextEpoch)
                if (activeTransfers.isEmpty()) break
                val remainingNs = deadlineNs - System.nanoTime()
                if (remainingNs <= 0L) break
                val waitSliceNs = minOf(remainingNs, TimeUnit.MILLISECONDS.toNanos(25L))
                runCatching { quiescenceCondition.awaitNanos(waitSliceNs) }
            }
        }
        cancelledCount += drainAndCountCancelledTransfers(nextEpoch)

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
    fun validateSyntactic(rawUrl: String): URI =
        validateSyntactic(rawUrl = rawUrl, allowStrictLoopbackCleartext = false)

    fun validateSyntactic(rawUrl: String, allowStrictLoopbackCleartext: Boolean): URI {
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
        val rawHost = uri.host?.trim()
            ?: throw SecurityException("LAN endpoint missing valid host.")
        if (scheme != "https") {
            val loopbackCleartextAllowed = allowStrictLoopbackCleartext &&
                scheme == "http" &&
                SelfwareCoreJni.isStrictLoopbackHost(rawHost)
            if (!loopbackCleartextAllowed) {
                throw SecurityException("LAN endpoint scheme '$scheme' forbidden; cleartext HTTP is disabled (https required).")
            }
        }
        if (uri.userInfo != null || uri.rawUserInfo != null || (uri.rawAuthority?.contains('@') == true)) {
            throw SecurityException("LAN endpoint must not contain userInfo credentials.")
        }
        if (uri.rawFragment != null) {
            throw SecurityException("LAN endpoint must not contain URI fragments.")
        }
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
    ): PinnedLanEndpoint = resolveAndPinEndpoint(
        rawUrl = rawUrl,
        dnsResolver = dnsResolver,
        allowStrictLoopbackCleartext = false
    )

    fun resolveAndPinEndpoint(
        rawUrl: String,
        dnsResolver: (String) -> Array<InetAddress>,
        allowStrictLoopbackCleartext: Boolean
    ): PinnedLanEndpoint {
        val uri = validateSyntactic(rawUrl, allowStrictLoopbackCleartext = allowStrictLoopbackCleartext)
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

        val allLoopback = resolvedArray.all { isLoopbackAddress(it) }
        if (scheme == "http" && (!allowStrictLoopbackCleartext || !allLoopback)) {
            throw SecurityException(
                "Cleartext HTTP blocked for '$lookupHost': every resolved record must be strict local loopback (127.0.0.1 / ::1)."
            )
        }

        val primary = resolvedArray.first()
        val pinnedLiteral = formatPinnedIpLiteral(primary)
        val defaultSchemePort = if (scheme == "http") 80 else 443
        val effectivePort = if (uri.port > 0) uri.port else defaultSchemePort
        val rawPath = uri.rawPath?.takeIf { it.isNotEmpty() } ?: "/"
        val pathWithQuery = if (uri.rawQuery != null) "$rawPath?${uri.rawQuery}" else rawPath
        val hostForHeader = if (isBracketedIpv6) rawHost else lookupHost.lowercase(Locale.US)
        // Preserve original hostname in HTTPS URLs so TLS SNI and X.509 HostnameVerifier work properly (`P1 #5`);
        // pin the TCP socket to `primary` via PinnedInetAddressSslSocketFactory (or verified loopback literal on http://).
        val urlHostForConn = if (scheme == "http") pinnedLiteral else hostForHeader
        val pinnedUrl = "$scheme://$urlHostForConn:$effectivePort$pathWithQuery"
        val hostHeader = if (uri.port > 0) "$hostForHeader:${uri.port}" else hostForHeader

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
            val stripped = if (isLoopbackAddress(addr)) {
                "::1"
            } else {
                (addr.hostAddress ?: "::1").substringBefore('%')
            }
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
     * Executes an authenticated, zero-redirect, literal-IP-pinned LAN HTTPS request governed by
     * [AirGapTransferPolicyController], verifies the pinned server TLS identity and mutual
     * `X-Selfware-Transcript-MAC` response, and emits measured [NetworkSocketOutcome] telemetry (`P0 #2`, `P0 #4`, `P1 #5`).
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
        readTimeoutMs: Int = 10_000,
        lanTlsPin: LanTlsServerPin? = null,
        onRecordNetworkOutcome: ((NetworkSocketOutcome) -> Unit)? = null,
        purposeOverride: String? = null,
        includeDecideResponseInOutcome: Boolean = false,
        expectedApprovalId: String? = null,
        expectedDecision: String? = null,
        expectedPayloadSha256: String? = null,
        expectedApprovalExpiresAtMs: Long? = null,
        failClosedOnOutcomeRejection: Boolean = false
    ): VerifiedLanHttpResponse {
        val cleanMethod = method.trim().uppercase(Locale.US)
        val cleanNonce = requestNonce.trim()
        val purpose = purposeOverride?.trim()?.takeIf { it.isNotEmpty() } ?: "lan_control:$cleanMethod"
        fun deliverOutcome(outcome: NetworkSocketOutcome) {
            if (onRecordNetworkOutcome != null) {
                onRecordNetworkOutcome(outcome)
            } else if (failClosedOnOutcomeRejection) {
                AirGapNetworkController.shared.emitOutcomeFailClosed(outcome)
            } else {
                AirGapNetworkController.shared.emitOutcome(outcome)
            }
        }
        if (cleanNonce.length < StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN || cleanNonce.any { it.isWhitespace() }) {
            throw SecurityException("LAN request nonce must be at least ${StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN} non-whitespace chars.")
        }

        // Gate 1: Air-Gap policy check BEFORE resolving or opening any socket.
        val handle = try {
            policyController.beginTransferOrThrow(
                purpose = purpose,
                url = endpointUrl
            )
        } catch (err: SecurityException) {
            deliverOutcome(
                NetworkSocketOutcome(
                    purpose = purpose,
                    url = endpointUrl,
                    method = cleanMethod,
                    txBytes = 0L,
                    rxBytes = 0L,
                    blocked = true,
                    blockReason = "air_gap_hard_locked",
                    hardLocked = policyController.isHardLocked,
                    estimatedHeaderTxBytes = 0L,
                    measuredBodyTxBytes = 0L,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                )
            )
            throw err
        }

        return handle.executeTransfer { tx ->
            // Gate 2: Syntactic + DNS resolved-IP verification (every record private/loopback).
            val pinned = try {
                resolveAndPinEndpoint(endpointUrl, dnsResolver)
            } catch (err: SecurityException) {
                deliverOutcome(
                    NetworkSocketOutcome(
                        purpose = purpose,
                        url = endpointUrl,
                        method = cleanMethod,
                        txBytes = 0L,
                        rxBytes = 0L,
                        blocked = true,
                        blockReason = err.message ?: "lan_endpoint_blocked",
                        hardLocked = false,
                        estimatedHeaderTxBytes = 0L,
                        measuredBodyTxBytes = 0L,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                    )
                )
                throw err
            }
            tx.ensurePermittedOrThrow()

            // Gate 3: Connect with redirects disabled; keep original hostname in HTTPS URL and pin TCP + TLS cert/SPKI.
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
                val activePin = lanTlsPin ?: throw SSLPeerUnverifiedException(
                    "Refusing unpinned LAN HTTPS connection to '${pinned.originalHost}'; QR-pinned LanTlsServerPin required."
                )
                PinnedLanServerTrustManager.installPinnedTlsOnConnection(
                    conn = conn,
                    originalHost = pinned.originalHost,
                    pinnedAddress = pinned.pinnedAddress,
                    allowedResolvedAddresses = pinned.allResolvedAddresses,
                    pin = activePin,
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

            val effectiveHeaders = LinkedHashMap<String, String>().apply {
                put("Host", pinned.hostHeader)
                put(HEADER_REQUEST_NONCE, cleanNonce)
                put("Accept", "application/json")
                put(HEADER_PAYLOAD_SHA256, reqSha256)
                put(HEADER_TRANSCRIPT_MAC, outboundMac)
                if (requestBodyUtf8 != null) {
                    put("Content-Type", "application/json; charset=utf-8")
                }
            }
            val headerEstimate = AirGapNetworkController.estimateHttpRequestTxBytes(
                method = cleanMethod,
                url = URL(pinned.pinnedUrl),
                headers = effectiveHeaders,
                bodyBytesLen = 0L
            ).coerceAtLeast(1L)
            var estimatedHeaderTx = 0L
            var measuredBodyTx = 0L
            var outcomeEmitted = false
            fun emitLanOutcome(
                statusCode: Int? = null,
                rxBytes: Long = 0L,
                blocked: Boolean = false,
                blockReason: String? = null,
                responseBodyUtf8: String? = null
            ) {
                if (outcomeEmitted) return
                outcomeEmitted = true
                val totalTx = estimatedHeaderTx + measuredBodyTx
                val basis = if (blocked && totalTx == 0L) {
                    NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                } else {
                    NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                }
                val attachDecideBody = includeDecideResponseInOutcome && !blocked && statusCode == 200 && !responseBodyUtf8.isNullOrBlank()
                deliverOutcome(
                    NetworkSocketOutcome(
                        purpose = purpose,
                        url = endpointUrl,
                        resolvedIp = pinned.pinnedIpLiteral.removeSurrounding("[", "]"),
                        method = cleanMethod,
                        statusCode = statusCode,
                        txBytes = totalTx,
                        rxBytes = rxBytes,
                        blocked = blocked,
                        blockReason = blockReason,
                        hardLocked = tx.isCancelled,
                        estimatedHeaderTxBytes = estimatedHeaderTx,
                        measuredBodyTxBytes = measuredBodyTx,
                        txAccountingBasis = basis,
                        decideResponseJson = if (attachDecideBody) responseBodyUtf8 else null,
                        expectedApprovalId = if (attachDecideBody) expectedApprovalId else null,
                        expectedDecision = if (attachDecideBody) expectedDecision else null,
                        expectedPayloadSha256 = if (attachDecideBody) expectedPayloadSha256 else null,
                        expectedApprovalExpiresAtMs = if (attachDecideBody) expectedApprovalExpiresAtMs else null,
                        clientNowUnixMs = if (attachDecideBody) System.currentTimeMillis() else null
                    )
                )
            }

            try {
                // Account for request headers before writing body / reading responseCode.
                estimatedHeaderTx = headerEstimate
                if (requestBodyUtf8 != null) {
                    conn.doOutput = true
                    conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                    conn.outputStream.use { out ->
                        tx.ensurePermittedOrThrow()
                        out.write(reqBytes)
                        out.flush()
                    }
                    measuredBodyTx = reqBytes.size.toLong()
                }

                tx.ensurePermittedOrThrow()
                val code = conn.responseCode

                // Fail-closed on ANY 3xx redirect status or Location header redirect attempt.
                if (code in 300..399 || !conn.getHeaderField("Location").isNullOrBlank()) {
                    emitLanOutcome(
                        statusCode = code,
                        rxBytes = 0L,
                        blocked = true,
                        blockReason = "redirect_blocked_$code"
                    )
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
                    emitLanOutcome(
                        statusCode = code,
                        rxBytes = respBytes.size.toLong(),
                        blocked = true,
                        blockReason = "transcript_mac_unverified"
                    )
                    throw SecurityException("Mutual response X-Selfware-Transcript-MAC verification failed (HTTP $code).")
                }

                val respBodyUtf8 = String(respBytes, StandardCharsets.UTF_8)
                emitLanOutcome(
                    statusCode = code,
                    rxBytes = respBytes.size.toLong(),
                    blocked = false,
                    responseBodyUtf8 = respBodyUtf8
                )

                VerifiedLanHttpResponse(
                    statusCode = code,
                    bodyUtf8 = respBodyUtf8,
                    bodySha256 = sha256Hex(respBytes),
                    transcriptMacHex = respMac!!.trim().lowercase(Locale.US),
                    pinnedIpLiteral = pinned.pinnedIpLiteral
                )
            } catch (err: Throwable) {
                if (!outcomeEmitted) {
                    emitLanOutcome(
                        rxBytes = 0L,
                        blocked = tx.isCancelled,
                        blockReason = err.message ?: "lan_socket_error"
                    )
                }
                throw err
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
    val modelDownloadTxBytes: Long = 0L,
    val ledgerDegraded: Boolean = false,
    val ledgerDegradedReason: String? = null
)

data class AirGapHttpResponse(
    val statusCode: Int,
    val headers: Map<String, String>,
    val bodyBytes: ByteArray,
    val resolvedIp: String,
    val txBytes: Long,
    val rxBytes: Long,
    val estimatedHeaderTxBytes: Long = txBytes,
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
 * QR-pinned cryptographic server TLS identity for Sovereign LAN `HttpsURLConnection`s (`P1 #6`).
 *
 * Supports constant-time verification against:
 * - [tlsCertSha256Hex]: 32-byte SHA-256 of the DER-encoded leaf X.509 certificate,
 * - [tlsSpkiSha256Hex]: 32-byte SHA-256 of the leaf `SubjectPublicKeyInfo` DER,
 * - [desktopFingerprintHex]: 32-byte QR-pinned SHA-256 fingerprint matching either the leaf X.509
 *   certificate DER or `SubjectPublicKeyInfo` DER on self-signed desktop `https://<lan-ip>:<port>`
 *   endpoints without requiring a public system CA (`B-P2-17`), or
 * - [desktopPubkeyHex]: 32-byte Ed25519 desktop public key (`302a300506032b6570032100 || pk32` SPKI).
 */
data class LanTlsServerPin(
    val desktopPubkeyHex: String? = null,
    val tlsCertSha256Hex: String? = null,
    val tlsSpkiSha256Hex: String? = null,
    val desktopFingerprintHex: String? = null
) {
    private val expectedCertSha256Bytes: ByteArray? = tlsCertSha256Hex
        ?.trim()
        ?.takeIf { it.isNotEmpty() }
        ?.let { raw ->
            MeshWireValidator.decodeHexOrNull(raw, 32)
                ?: throw IllegalArgumentException("Malformed 64-hex tlsCertSha256Hex pin")
        }

    private val expectedSpkiSha256Bytes: ByteArray? = tlsSpkiSha256Hex
        ?.trim()
        ?.takeIf { it.isNotEmpty() }
        ?.let { raw ->
            MeshWireValidator.decodeHexOrNull(raw, 32)
                ?: throw IllegalArgumentException("Malformed 64-hex tlsSpkiSha256Hex pin")
        }

    private val expectedDesktopFingerprintBytes: ByteArray? = desktopFingerprintHex
        ?.trim()
        ?.takeIf { it.isNotEmpty() }
        ?.let { raw ->
            MeshWireValidator.decodeHexOrNull(raw, 32)
                ?: throw IllegalArgumentException("Malformed 64-hex desktopFingerprintHex pin")
        }

    private val expectedEd25519SpkiBytes: ByteArray? = desktopPubkeyHex
        ?.trim()
        ?.takeIf { it.isNotEmpty() }
        ?.let { raw ->
            val pk32 = MeshWireValidator.decodeHexOrNull(raw, 32)
                ?: throw IllegalArgumentException("Malformed 64-hex desktopPubkeyHex pin")
            val spkiPrefix = byteArrayOf(
                0x30, 0x2A, 0x30, 0x05, 0x06, 0x03, 0x2B, 0x65, 0x70, 0x03, 0x21, 0x00
            )
            spkiPrefix + pk32
        }

    val isConfigured: Boolean
        get() = expectedCertSha256Bytes != null ||
            expectedSpkiSha256Bytes != null ||
            expectedDesktopFingerprintBytes != null ||
            expectedEd25519SpkiBytes != null

    fun verifyServerCertificateChainOrThrow(chain: Array<out X509Certificate>?) {
        if (!isConfigured) {
            throw CertificateException("Refusing unpinned LAN TLS handshake: no cert/SPKI/fingerprint/Ed25519 pin configured.")
        }
        if (chain == null || chain.isEmpty()) {
            throw CertificateException("LAN TLS server presented an empty X.509 certificate chain.")
        }
        val leaf = chain[0]
        leaf.checkValidity()
        val certDer = leaf.encoded
            ?: throw CertificateException("LAN TLS leaf certificate encoded DER is null.")
        val spkiDer = leaf.publicKey?.encoded
            ?: throw CertificateException("LAN TLS leaf certificate SubjectPublicKeyInfo DER is null.")

        val actualCertSha = MessageDigest.getInstance("SHA-256").digest(certDer)
        val actualSpkiSha = MessageDigest.getInstance("SHA-256").digest(spkiDer)

        if (expectedCertSha256Bytes != null) {
            if (!MessageDigest.isEqual(expectedCertSha256Bytes, actualCertSha)) {
                throw CertificateException("Pinned LAN TLS leaf certificate SHA-256 mismatch.")
            }
        }
        if (expectedSpkiSha256Bytes != null) {
            if (!MessageDigest.isEqual(expectedSpkiSha256Bytes, actualSpkiSha)) {
                throw CertificateException("Pinned LAN TLS SubjectPublicKeyInfo SHA-256 mismatch.")
            }
        }
        if (expectedCertSha256Bytes == null && expectedSpkiSha256Bytes == null) {
            val matchesEd25519Spki = expectedEd25519SpkiBytes?.let { edSpki ->
                val expectedEdSpkiSha = MessageDigest.getInstance("SHA-256").digest(edSpki)
                val rawEqual = MessageDigest.isEqual(edSpki, spkiDer)
                val shaEqual = MessageDigest.isEqual(expectedEdSpkiSha, actualSpkiSha)
                rawEqual && shaEqual
            } ?: false

            val matchesDesktopFingerprint = expectedDesktopFingerprintBytes?.let { fp32 ->
                val certMatch = MessageDigest.isEqual(fp32, actualCertSha)
                val spkiMatch = MessageDigest.isEqual(fp32, actualSpkiSha)
                certMatch || spkiMatch
            } ?: false

            if (!matchesEd25519Spki && !matchesDesktopFingerprint) {
                throw CertificateException(
                    "Pinned LAN TLS certificate/SPKI SHA-256 did not match QR-pinned desktopFingerprintHex or desktop Ed25519 public key."
                )
            }
        }
    }

    fun matchesCertificateChain(chain: Array<out X509Certificate>?): Boolean =
        runCatching { verifyServerCertificateChainOrThrow(chain) }.isSuccess

    companion object {
        fun fromCertificateDer(certDer: ByteArray, desktopPubkeyHex: String? = null): LanTlsServerPin =
            LanTlsServerPin(
                desktopPubkeyHex = desktopPubkeyHex,
                tlsCertSha256Hex = SovereignLanChannelValidator.sha256Hex(certDer)
            )

        fun fromSpkiDer(spkiDer: ByteArray, desktopPubkeyHex: String? = null): LanTlsServerPin =
            LanTlsServerPin(
                desktopPubkeyHex = desktopPubkeyHex,
                tlsSpkiSha256Hex = SovereignLanChannelValidator.sha256Hex(spkiDer)
            )

        fun fromDesktopFingerprint(
            desktopFingerprintHex: String,
            desktopPubkeyHex: String? = null
        ): LanTlsServerPin = LanTlsServerPin(
            desktopPubkeyHex = desktopPubkeyHex,
            desktopFingerprintHex = desktopFingerprintHex
        )
    }
}

/**
 * Custom [X509ExtendedTrustManager] + pinned [HostnameVerifier] strictly enforcing QR-pinned
 * desktop certificate / SPKI identity on Sovereign LAN `HttpsURLConnection`s (`P1 #6`).
 * Rejects all unpinned certificates (including public CA certs that don't match [pin]).
 */
class PinnedLanServerTrustManager(
    private val pin: LanTlsServerPin,
    private val expectedHost: String? = null
) : X509ExtendedTrustManager() {

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        throw CertificateException("Client certificate trust checks are unsupported on mobile LAN client.")
    }

    override fun checkClientTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
        socket: Socket?
    ) {
        throw CertificateException("Client certificate trust checks are unsupported on mobile LAN client.")
    }

    override fun checkClientTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
        engine: SSLEngine?
    ) {
        throw CertificateException("Client certificate trust checks are unsupported on mobile LAN client.")
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        if (authType.isNullOrBlank()) {
            throw CertificateException("Missing TLS authType.")
        }
        pin.verifyServerCertificateChainOrThrow(chain)
        if (!expectedHost.isNullOrBlank() && !chain.isNullOrEmpty()) {
            if (!matchesExpectedHostOrSan(expectedHost, chain[0])) {
                throw CertificateException("Pinned LAN TLS certificate SAN/CN mismatch for host '$expectedHost'.")
            }
        }
    }

    override fun checkServerTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
        socket: Socket?
    ) {
        checkServerTrusted(chain, authType)
    }

    override fun checkServerTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
        engine: SSLEngine?
    ) {
        checkServerTrusted(chain, authType)
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()

    companion object {
        fun buildSslContext(pin: LanTlsServerPin, expectedHost: String? = null): SSLContext {
            require(pin.isConfigured) {
                "Cannot build PinnedLanServerTrustManager SSLContext with empty LanTlsServerPin"
            }
            val ctx = SSLContext.getInstance("TLS")
            ctx.init(null, arrayOf<TrustManager>(PinnedLanServerTrustManager(pin, expectedHost)), SecureRandom())
            return ctx
        }

        fun buildPinnedHostnameVerifier(expectedHost: String, pin: LanTlsServerPin): HostnameVerifier {
            val cleanExpected = AirGapNetworkController.stripIpv6Brackets(expectedHost).trim()
            return HostnameVerifier { requestedHost, session ->
                if (cleanExpected.isEmpty() || !pin.isConfigured) return@HostnameVerifier false
                val cleanRequested = AirGapNetworkController.stripIpv6Brackets(requestedHost.orEmpty()).trim()
                if (cleanRequested.isNotEmpty() && !cleanRequested.equals(cleanExpected, ignoreCase = true)) {
                    return@HostnameVerifier false
                }
                val peerCerts = try {
                    session.peerCertificates
                } catch (_: SSLPeerUnverifiedException) {
                    return@HostnameVerifier false
                }
                val x509Chain = peerCerts.filterIsInstance<X509Certificate>().toTypedArray()
                if (x509Chain.isEmpty() || !pin.matchesCertificateChain(x509Chain)) {
                    return@HostnameVerifier false
                }
                matchesExpectedHostOrSan(cleanExpected, x509Chain[0])
            }
        }

        internal fun matchesExpectedHostOrSan(expectedHost: String, leaf: X509Certificate): Boolean {
            val cleanHost = AirGapNetworkController.stripIpv6Brackets(expectedHost).trim().lowercase(Locale.US)
            if (cleanHost.isEmpty()) return false
            val expectedIp = AirGapNetworkController.parseStrictIpLiteralOrNull(cleanHost)
            val sans = runCatching { leaf.subjectAlternativeNames }.getOrNull()
            if (!sans.isNullOrEmpty()) {
                for (entry in sans) {
                    if (entry == null || entry.size < 2) continue
                    val type = entry[0] as? Int ?: continue
                    val rawVal = entry[1] ?: continue
                    if (expectedIp != null && type == 7) {
                        val sanIp = when (rawVal) {
                            is String -> AirGapNetworkController.parseStrictIpLiteralOrNull(rawVal)
                                ?: runCatching { InetAddress.getByName(rawVal) }.getOrNull()
                            is ByteArray -> runCatching { InetAddress.getByAddress(rawVal) }.getOrNull()
                            else -> null
                        }
                        if (sanIp != null && sanIp.address.contentEquals(expectedIp.address)) {
                            return true
                        }
                    } else if (expectedIp == null && type == 2 && rawVal is String) {
                        val pattern = rawVal.trim().lowercase(Locale.US)
                        if (matchesDnsSanPattern(cleanHost, pattern)) {
                            return true
                        }
                    }
                }
                return false
            }
            // No SAN extension present on self-signed LAN leaf certificate: if CN is present, ensure it does not conflict.
            val dn = leaf.subjectX500Principal?.name.orEmpty()
            val cn = extractCommonNameOrNull(dn)?.trim()?.lowercase(Locale.US)
            if (cn.isNullOrEmpty()) {
                return true
            }
            if (expectedIp != null) {
                val cnIp = AirGapNetworkController.parseStrictIpLiteralOrNull(cn)
                return if (cnIp != null) {
                    cnIp.address.contentEquals(expectedIp.address)
                } else {
                    // Self-signed LAN cert with descriptive CN (e.g. "selfware-desktop-hub") + verified cryptographic pin
                    !cn.contains('.') || cn == cleanHost
                }
            }
            return matchesDnsSanPattern(cleanHost, cn) || !cn.contains('.')
        }

        private fun matchesDnsSanPattern(host: String, pattern: String): Boolean {
            if (host == pattern) return true
            if (pattern.startsWith("*.") && pattern.length > 2) {
                val suffix = pattern.substring(1) // ".example.local"
                if (host.endsWith(suffix) && host.length > suffix.length) {
                    val leftLabel = host.substring(0, host.length - suffix.length)
                    return !leftLabel.contains('.')
                }
            }
            return false
        }

        private fun extractCommonNameOrNull(dn: String): String? {
            for (part in dn.split(',')) {
                val trimmed = part.trim()
                if (trimmed.startsWith("CN=", ignoreCase = true)) {
                    return trimmed.substring(3).trim()
                }
            }
            return null
        }

        fun installPinnedTlsOnConnection(
            conn: HttpsURLConnection,
            originalHost: String,
            pinnedAddress: InetAddress,
            allowedResolvedAddresses: List<InetAddress> = listOf(pinnedAddress),
            pin: LanTlsServerPin,
            connectTimeoutMs: Int = 10_000
        ) {
            val cleanHost = AirGapNetworkController.stripIpv6Brackets(originalHost).trim()
            val sslContext = buildSslContext(pin = pin, expectedHost = cleanHost)
            val pinnedVerifier = buildPinnedHostnameVerifier(expectedHost = cleanHost, pin = pin)
            PinnedInetAddressSslSocketFactory.installOnConnection(
                conn = conn,
                originalHost = cleanHost,
                pinnedAddress = pinnedAddress,
                allowedResolvedAddresses = allowedResolvedAddresses,
                connectTimeoutMs = connectTimeoutMs,
                baseFactory = sslContext.socketFactory,
                hostnameVerifier = pinnedVerifier
            )
        }
    }
}

/**
 * SSLSocketFactory connecting TCP directly to a DNS-validated [pinnedAddress] while passing the
 * original [originalHost] to `delegate.createSocket(rawSocket, originalHost, port, true)`,
 * configuring `SNIHostName(originalHost)`, and enforcing
 * [hostnameVerifier] (`HttpsURLConnection.getDefaultHostnameVerifier()` for WAN downloads or
 * [PinnedLanServerTrustManager.buildPinnedHostnameVerifier] for QR-pinned LAN HTTPS) (`P1 #5`, `P1 #6`).
 *
 * This preserves TLS SNI and X.509 certificate hostname/pin verification without ever replacing the
 * hostname in an `https://` [URL] with a raw IP literal!
 */
internal class PinnedInetAddressSslSocketFactory(
    private val delegate: SSLSocketFactory,
    private val originalHost: String,
    private val pinnedAddress: InetAddress,
    private val allowedResolvedAddresses: List<InetAddress> = listOf(pinnedAddress),
    private val connectTimeoutMs: Int = 10_000,
    private val hostnameVerifier: HostnameVerifier = HttpsURLConnection.getDefaultHostnameVerifier()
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
                val verified = hostnameVerifier.verify(cleanHost, wrapped.session)
                if (!verified) {
                    runCatching { wrapped.close() }
                    throw SSLPeerUnverifiedException(
                        "TLS X.509 certificate hostname/pin verification failed for '$cleanHost'"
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
            baseFactory: SSLSocketFactory = HttpsURLConnection.getDefaultSSLSocketFactory(),
            hostnameVerifier: HostnameVerifier = HttpsURLConnection.getDefaultHostnameVerifier()
        ) {
            val cleanHost = AirGapNetworkController.stripIpv6Brackets(originalHost).trim()
            conn.sslSocketFactory = PinnedInetAddressSslSocketFactory(
                delegate = baseFactory,
                originalHost = cleanHost,
                pinnedAddress = pinnedAddress,
                allowedResolvedAddresses = allowedResolvedAddresses.ifEmpty { listOf(pinnedAddress) },
                connectTimeoutMs = connectTimeoutMs,
                hostnameVerifier = hostnameVerifier
            )
            conn.setHostnameVerifier { _, session ->
                hostnameVerifier.verify(cleanHost, session)
            }
        }
    }
}

/**
 * QR-pinned TLS [SSLSocketFactory] trusting a self-signed desktop `https://<lan-ip>:<port>` certificate
 * strictly when its SHA-256 certificate or `SubjectPublicKeyInfo` fingerprint matches the QR-pinned
 * `desktopFingerprintHex` / [LanTlsServerPin], without requiring any public system CA (`B-P2-17`).
 */
class PinnedTlsSocketFactory(
    val pin: LanTlsServerPin,
    private val expectedHost: String? = null,
    private val pinnedAddress: InetAddress? = null,
    private val allowedResolvedAddresses: List<InetAddress> = listOfNotNull(pinnedAddress),
    private val connectTimeoutMs: Int = 10_000
) : SSLSocketFactory() {

    constructor(
        desktopFingerprintHex: String,
        expectedHost: String? = null,
        pinnedAddress: InetAddress? = null,
        allowedResolvedAddresses: List<InetAddress> = listOfNotNull(pinnedAddress),
        connectTimeoutMs: Int = 10_000
    ) : this(
        pin = LanTlsServerPin.fromDesktopFingerprint(desktopFingerprintHex),
        expectedHost = expectedHost,
        pinnedAddress = pinnedAddress,
        allowedResolvedAddresses = allowedResolvedAddresses,
        connectTimeoutMs = connectTimeoutMs
    )

    private val cleanExpectedHost: String? =
        expectedHost?.let { AirGapNetworkController.stripIpv6Brackets(it).trim() }?.takeIf { it.isNotEmpty() }

    private val sslContext: SSLContext = PinnedLanServerTrustManager.buildSslContext(
        pin = pin,
        expectedHost = cleanExpectedHost
    )

    val hostnameVerifier: HostnameVerifier = if (cleanExpectedHost != null) {
        PinnedLanServerTrustManager.buildPinnedHostnameVerifier(cleanExpectedHost, pin)
    } else {
        HostnameVerifier { _, session ->
            val peerCerts = try {
                session.peerCertificates
            } catch (_: SSLPeerUnverifiedException) {
                return@HostnameVerifier false
            }
            val x509Chain = peerCerts.filterIsInstance<X509Certificate>().toTypedArray()
            x509Chain.isNotEmpty() && pin.matchesCertificateChain(x509Chain)
        }
    }

    override fun getDefaultCipherSuites(): Array<String> = sslContext.socketFactory.defaultCipherSuites
    override fun getSupportedCipherSuites(): Array<String> = sslContext.socketFactory.supportedCipherSuites

    private fun finalizeHandshake(raw: Socket): Socket {
        if (raw is SSLSocket) {
            try {
                val hostForSni = cleanExpectedHost
                if (hostForSni != null && PinnedInetAddressSslSocketFactory.isDnsHostnameForSni(hostForSni)) {
                    val params = raw.sslParameters
                    params.serverNames = listOf(SNIHostName(hostForSni))
                    raw.sslParameters = params
                }
                raw.startHandshake()
                val hostToVerify = cleanExpectedHost ?: raw.inetAddress?.hostAddress.orEmpty()
                if (!hostnameVerifier.verify(hostToVerify, raw.session)) {
                    runCatching { raw.close() }
                    throw SSLPeerUnverifiedException(
                        "PinnedTlsSocketFactory certificate/SAN verification failed for '$hostToVerify'"
                    )
                }
            } catch (err: Throwable) {
                runCatching { raw.close() }
                throw err
            }
        }
        return raw
    }

    private fun connectRawTcp(targetAddr: InetAddress, port: Int, localAddr: InetAddress?, localPort: Int): Socket {
        val raw = Socket()
        try {
            if (localAddr != null || localPort > 0) {
                raw.bind(InetSocketAddress(localAddr, localPort))
            }
            raw.connect(InetSocketAddress(targetAddr, port), connectTimeoutMs.coerceAtLeast(1_000))
            return raw
        } catch (err: Throwable) {
            runCatching { raw.close() }
            throw err
        }
    }

    override fun createSocket(s: Socket?, host: String?, port: Int, autoClose: Boolean): Socket {
        if (pinnedAddress != null) {
            return PinnedInetAddressSslSocketFactory(
                delegate = sslContext.socketFactory,
                originalHost = cleanExpectedHost ?: host.orEmpty(),
                pinnedAddress = pinnedAddress,
                allowedResolvedAddresses = allowedResolvedAddresses.ifEmpty { listOf(pinnedAddress) },
                connectTimeoutMs = connectTimeoutMs,
                hostnameVerifier = hostnameVerifier
            ).createSocket(s, host, port, autoClose)
        }
        val peerHost = cleanExpectedHost ?: AirGapNetworkController.stripIpv6Brackets(host.orEmpty()).trim()
        val wrapped = sslContext.socketFactory.createSocket(s, peerHost, port, autoClose)
        return finalizeHandshake(wrapped)
    }

    override fun createSocket(host: String?, port: Int): Socket {
        val target = pinnedAddress ?: InetAddress.getByName(host)
        val raw = connectRawTcp(target, port, null, 0)
        val peerHost = cleanExpectedHost ?: AirGapNetworkController.stripIpv6Brackets(host.orEmpty()).trim()
        return finalizeHandshake(sslContext.socketFactory.createSocket(raw, peerHost, port, true))
    }

    override fun createSocket(host: String?, port: Int, localHost: InetAddress?, localPort: Int): Socket {
        val target = pinnedAddress ?: InetAddress.getByName(host)
        val raw = connectRawTcp(target, port, localHost, localPort)
        val peerHost = cleanExpectedHost ?: AirGapNetworkController.stripIpv6Brackets(host.orEmpty()).trim()
        return finalizeHandshake(sslContext.socketFactory.createSocket(raw, peerHost, port, true))
    }

    override fun createSocket(host: InetAddress?, port: Int): Socket {
        val target = pinnedAddress ?: requireNotNull(host) { "Target InetAddress is required" }
        val raw = connectRawTcp(target, port, null, 0)
        val peerHost = cleanExpectedHost ?: target.hostAddress.orEmpty()
        return finalizeHandshake(sslContext.socketFactory.createSocket(raw, peerHost, port, true))
    }

    override fun createSocket(address: InetAddress?, port: Int, localAddress: InetAddress?, localPort: Int): Socket {
        val target = pinnedAddress ?: requireNotNull(address) { "Target InetAddress is required" }
        val raw = connectRawTcp(target, port, localAddress, localPort)
        val peerHost = cleanExpectedHost ?: target.hostAddress.orEmpty()
        return finalizeHandshake(sslContext.socketFactory.createSocket(raw, peerHost, port, true))
    }

    fun installOnConnection(conn: HttpsURLConnection) {
        conn.sslSocketFactory = this
        conn.hostnameVerifier = hostnameVerifier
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
    private val connectionOpener: (URL) -> HttpURLConnection = { url -> url.openConnection() as HttpURLConnection },
    initiallyVerifiedDownloadUnlocked: Boolean = !initiallyHardLocked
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
        private val cancelEffectsDispatched = AtomicBoolean(false)

        fun attachConnection(conn: HttpURLConnection) {
            connectionRef.set(conn)
            if (cancelledByHardLock.get()) {
                disconnectQuietly(conn)
            }
        }

        internal fun markCancelledForHardLock(): Boolean =
            cancelledByHardLock.compareAndSet(false, true)

        internal fun dispatchCancelEffects() {
            connectionRef.getAndSet(null)?.let { disconnectQuietly(it) }
            if (cancelEffectsDispatched.compareAndSet(false, true)) {
                runCatching { onCancelHook?.invoke() }
                job?.cancel(CancellationException("Cancelled by Air-Gap Hard Lock"))
            }
        }

        internal fun cancelForHardLock(): Boolean {
            val firstCancel = markCancelledForHardLock()
            dispatchCancelEffects()
            return firstCancel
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
    private var modelDownloadTxBytes: Long = 0L
    private var modelDownloadRxBytes: Long = 0L
    private var blockedRequests: Long = 0L
    private var cancelledTasks: Long = 0L
    private var ledgerDegraded: Boolean = false
    private var ledgerDegradedReason: String? = null
    private var verifiedDownloadWindowUnlocked: Boolean = !initiallyHardLocked && initiallyVerifiedDownloadUnlocked

    private var boundMeshBridge: MeshCoreBridge? = null
    private var outcomeListener: ((NetworkSocketOutcome) -> Unit)? = null

    private val _telemetryFlow = MutableStateFlow(
        AirGapSocketTelemetry(hardLocked = initiallyHardLocked)
    )
    val telemetryFlow: StateFlow<AirGapSocketTelemetry> = _telemetryFlow.asStateFlow()

    val isHardLocked: Boolean
        get() = stateLock.withLock { hardLocked }

    val activeTaskCount: Int
        get() = stateLock.withLock { activeTasks.size }

    val telemetrySnapshot: AirGapSocketTelemetry
        get() = stateLock.withLock { snapshotLocked() }

    val hasCoreBridgeBound: Boolean
        get() = stateLock.withLock { boundMeshBridge != null }

    val isLedgerDegraded: Boolean
        get() = stateLock.withLock { ledgerDegraded }

    val currentLedgerDegradedReason: String?
        get() = stateLock.withLock { ledgerDegradedReason }

    val isVerifiedDownloadWindowUnlocked: Boolean
        get() = stateLock.withLock { !hardLocked && verifiedDownloadWindowUnlocked }

    fun resolveDnsAddresses(host: String): Array<InetAddress> = dnsResolver(host)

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

    /**
     * Synchronously updates Air-Gap Hard Lock state. When `locked == true`, atomically disconnects
     * and cancels every active download & mesh HTTP task and invokes `cancelOperation(0L)` on the native bridge.
     */
    fun setHardLocked(locked: Boolean) {
        val tasksToCancel: List<ManagedTaskHandle>
        val bridgeToCancel: MeshCoreBridge?
        stateLock.withLock {
            hardLocked = locked
            if (locked) {
                verifiedDownloadWindowUnlocked = false
                bridgeToCancel = boundMeshBridge
                tasksToCancel = activeTasks.values.toList()
                val newlyCancelled = tasksToCancel.count { it.markCancelledForHardLock() }
                cancelledTasks += newlyCancelled.toLong()
            } else {
                bridgeToCancel = null
                tasksToCancel = emptyList()
            }
            publishSnapshotLocked()
        }

        if (locked) {
            runCatching { bridgeToCancel?.cancelOperation(0L) }
            tasksToCancel.forEach { it.dispatchCancelEffects() }
            emitOutcome(
                NetworkSocketOutcome(
                    purpose = "air_gap_hard_lock",
                    url = "selfware://airgap/lock",
                    method = "LOCK",
                    blocked = false,
                    hardLocked = true,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                )
            )
        }
    }

    fun unlockPrivateLanWindow() {
        stateLock.withLock {
            hardLocked = false
            publishSnapshotLocked()
        }
    }

    fun lockVerifiedDownloadWindow() {
        stateLock.withLock {
            verifiedDownloadWindowUnlocked = false
            publishSnapshotLocked()
        }
    }

    fun unlockVerifiedDownloadWindow() {
        stateLock.withLock {
            hardLocked = false
            verifiedDownloadWindowUnlocked = true
            publishSnapshotLocked()
        }
    }

    fun setScopedNetworkConsent(
        hardLocked: Boolean,
        allowPublicDownloads: Boolean
    ) {
        if (hardLocked) {
            setHardLocked(true)
            return
        }
        stateLock.withLock {
            this.hardLocked = false
            this.verifiedDownloadWindowUnlocked = allowPublicDownloads
            publishSnapshotLocked()
        }
    }

    /**
     * Atomically engages Air-Gap Hard Lock, cancels all active download & mesh tasks, invokes
     * `cancelOperation(0L)`, and suspends until `activeTaskCount == 0` (`P0 #4`).
     */
    suspend fun engageHardLock() {
        setHardLocked(true)
        awaitQuiescence()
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
                    blocked = true,
                    blockReason = "air_gap_hard_locked",
                    hardLocked = true,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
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
    fun resolveAndPinMeshUrl(rawUrl: String): PinnedMeshEndpoint {
        val uri = try {
            URI(rawUrl.trim())
        } catch (err: Exception) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, err.message ?: "Malformed URI")
        }
        val scheme = uri.scheme?.lowercase(Locale.US)
            ?: throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Missing scheme")
        val rawHost = uri.host
            ?: throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Missing host")
        if (scheme != "https" && !(scheme == "http" && SelfwareCoreJni.isStrictLoopbackHost(rawHost))) {
            throw AirGapNetworkException.InvalidEndpointUrl(
                rawUrl,
                "Cleartext HTTP forbidden outside strict local loopback (127.0.0.1, ::1, localhost); scheme must be https"
            )
        }
        if (uri.rawUserInfo != null || uri.userInfo != null) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Embedded credentials forbidden")
        }
        if (uri.rawFragment != null) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "URI fragments forbidden")
        }
        if (uri.port > 65535 || uri.port == 0) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Invalid port ${uri.port}")
        }

        val cleanHost = stripIpv6Brackets(rawHost).trim()
        if (cleanHost.isEmpty()) {
            throw AirGapNetworkException.InvalidEndpointUrl(rawUrl, "Empty host")
        }

        val formattedOriginalHost = if (cleanHost.contains(':')) "[$cleanHost]" else cleanHost
        val hostHeader = if (uri.port > 0) "$formattedOriginalHost:${uri.port}" else formattedOriginalHost

        // Check whether cleanHost is already an IP literal or an allowed sovereign hostname.
        val literalAddr = parseStrictIpLiteralOrNull(cleanHost)
        val resolvedAddresses: Array<InetAddress> = if (literalAddr != null) {
            if (!isAllowedSovereignMeshAddress(literalAddr)) {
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
            if (scheme == "http" && !SovereignLanChannelValidator.isLoopbackAddress(addr)) {
                val ipStr = formatCanonicalIpLiteral(addr)
                throw AirGapNetworkException.DisallowedResolvedIp(cleanHost, ipStr)
            }
        }

        val primaryAddr = resolvedAddresses[0]
        val primaryIp = formatCanonicalIpLiteral(primaryAddr)
        // NEVER replace the hostname in an HTTPS URL with a raw IP literal (`P1 #5` & `P1 #6`);
        // preserve `formattedOriginalHost` in HTTPS URLs and pin TCP + TLS via PinnedLanServerTrustManager.
        // On strict loopback `http://`, pin directly to the verified loopback IP literal.
        val urlHost = if (scheme == "http") {
            if (primaryIp.contains(':')) "[$primaryIp]" else primaryIp
        } else {
            formattedOriginalHost
        }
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
        lanTlsPin: LanTlsServerPin? = null,
        deferCoreBridgeOutcomeForCaller: Boolean = false
    ): AirGapHttpResponse {
        val currentJob = currentCoroutineContext()[Job]
        if (isHardLocked) {
            recordBlockedOutcome(purpose, url, method, "air_gap_hard_locked", hardLocked = true)
            throw AirGapNetworkException.HardLockEngaged()
        }

        val pinned = try {
            withContext(ioDispatcher) { resolveAndPinMeshUrl(url) }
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

                if (conn is HttpsURLConnection && pinned.pinnedAddress != null) {
                    val activePin = lanTlsPin ?: throw SSLPeerUnverifiedException(
                        "Refusing unpinned LAN HTTPS connection to '${pinned.originalHost}'; QR-pinned LanTlsServerPin required."
                    )
                    PinnedLanServerTrustManager.installPinnedTlsOnConnection(
                        conn = conn,
                        originalHost = pinned.originalHost,
                        pinnedAddress = pinned.pinnedAddress,
                        allowedResolvedAddresses = pinned.allResolvedAddresses,
                        pin = activePin,
                        connectTimeoutMs = connectTimeoutMs
                    )
                }

                val effectiveRequestHeaders = LinkedHashMap<String, String>().apply {
                    put("Host", pinned.hostHeader)
                    put("Accept", "application/json")
                    putAll(headers)
                    if (bodyBytes != null) {
                        put("Content-Type", "application/json; charset=utf-8")
                    }
                }
                val headerEstimate = estimateHttpRequestTxBytes(
                    method = method,
                    url = URL(url),
                    headers = effectiveRequestHeaders,
                    bodyBytesLen = 0L
                ).coerceAtLeast(1L)
                var estimatedHeaderTx = 0L
                var measuredBodyTx = 0L
                var outcomeEmitted = false

                fun emitSingleSocketOutcome(
                    statusCode: Int? = null,
                    rxBytes: Long = 0L,
                    blocked: Boolean = false,
                    blockReason: String? = null,
                    hardLockedFlag: Boolean = false,
                    forwardToCoreBridge: Boolean = true
                ) {
                    if (outcomeEmitted) return
                    outcomeEmitted = true
                    val totalTx = estimatedHeaderTx + measuredBodyTx
                    val basis = if (blocked && totalTx == 0L) {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                    } else {
                        NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    }
                    emitOutcome(
                        outcome = NetworkSocketOutcome(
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
                        ),
                        forwardToCoreBridge = forwardToCoreBridge
                    )
                }

                try {
                    if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                        throw AirGapNetworkException.CancelledByHardLock()
                    }
                    // Account for transmitted HTTP request headers BEFORE outputStream / responseCode
                    // so failed/4xx/5xx/disconnected HTTP attempts still credit header TX bytes.
                    estimatedHeaderTx = headerEstimate

                    if (bodyBytes != null) {
                        conn.doOutput = true
                        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                        conn.setFixedLengthStreamingMode(bodyBytes.size)
                        conn.outputStream.use { out ->
                            out.write(bodyBytes)
                            out.flush()
                        }
                        measuredBodyTx = bodyBytes.size.toLong()
                    }

                    if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                        throw AirGapNetworkException.CancelledByHardLock()
                    }

                    val statusCode = conn.responseCode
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
                    emitSingleSocketOutcome(
                        statusCode = statusCode,
                        rxBytes = responseBytes.size.toLong(),
                        blocked = false,
                        hardLockedFlag = false,
                        forwardToCoreBridge = !(deferCoreBridgeOutcomeForCaller && statusCode == 200)
                    )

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
        if (!isVerifiedDownloadWindowUnlocked) {
            recordBlockedOutcome(
                "verified_model_download",
                downloadUrl,
                "GET",
                "public_download_consent_required",
                hardLocked = false
            )
            throw AirGapNetworkException.HardLockEngaged(
                "Public WAN model download blocked: explicit download consent is required (LAN pairing does not unlock WAN downloads)"
            )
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
            finalUrlForOutcome: String? = null,
            statusCode: Int? = null,
            blocked: Boolean = false,
            blockReason: String? = null,
            hardLockedFlag: Boolean = false
        ) {
            if (outcomeEmitted) return
            outcomeEmitted = true
            val basis = if (blocked && estimatedHeaderTx == 0L) {
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
            } else {
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
            }
            val authorizedPinnedDownload = !blocked &&
                !hardLockedFlag &&
                isAllowedModelDownloadUrl(downloadUrl)
            emitOutcome(
                NetworkSocketOutcome(
                    purpose = "verified_model_download",
                    url = downloadUrl,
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
                    txAccountingBasis = basis,
                    unlockVerifiedDownloadWindow = authorizedPinnedDownload,
                    finalUrl = finalUrlForOutcome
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
                                finalUrlForOutcome = currentTargetUrl.toString(),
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
                                finalUrlForOutcome = currentTargetUrl.toString(),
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

                        val hopHeaders = LinkedHashMap<String, String>().apply {
                            put("User-Agent", "SelfwareSubstrateAndroid/1.0")
                            putAll(activeHeaders)
                            if (existingBytes > 0L) {
                                put("Range", "bytes=$existingBytes-")
                            }
                        }
                        // Compute estimatedHeaderTx BEFORE opened.responseCode so failed/4xx/5xx/disconnected
                        // HTTP attempts still account for transmitted request headers.
                        estimatedHeaderTx += estimateHttpRequestTxBytes(
                            method = "GET",
                            url = currentTargetUrl,
                            headers = hopHeaders
                        )
                        val code = opened.responseCode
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
                                    finalUrlForOutcome = currentTargetUrl.toString(),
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
                                    finalUrlForOutcome = location,
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "malformed_redirect_location"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            if (!isAllowedHuggingFaceCdnRedirectUrl(resolvedRedirect)) {
                                bumpBlockedCounter()
                                emitSingleDownloadOutcome(
                                    finalUrlForOutcome = resolvedRedirect,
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
                        finalUrlForOutcome = currentTargetUrl.toString(),
                        statusCode = code,
                        blocked = false,
                        hardLockedFlag = false
                    )
                } catch (err: Throwable) {
                    if (taskHandle.cancelledByHardLock.get() || isHardLocked || err is AirGapNetworkException.CancelledByHardLock) {
                        emitSingleDownloadOutcome(
                            finalUrlForOutcome = currentTargetUrl.toString(),
                            blocked = true,
                            blockReason = "cancelled_by_hard_lock",
                            hardLockedFlag = true
                        )
                        throw AirGapNetworkException.CancelledByHardLock()
                    }
                    if (!outcomeEmitted && err !is AirGapNetworkException) {
                        emitSingleDownloadOutcome(
                            finalUrlForOutcome = currentTargetUrl.toString(),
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

    internal fun markControllerLedgerDegraded(reason: String, bridge: MeshCoreBridge? = null) {
        val clean = reason.trim().ifEmpty { "recordNetworkOutcome_failed" }
        stateLock.withLock {
            ledgerDegraded = true
            ledgerDegradedReason = clean
            publishSnapshotLocked()
        }
        if (bridge is SelfwareSubstrateClient) {
            bridge.markLedgerDegraded(clean)
        }
    }

    fun clearLedgerDegradedForTesting() {
        stateLock.withLock {
            ledgerDegraded = false
            ledgerDegradedReason = null
            publishSnapshotLocked()
        }
    }

    val currentBoundCoreBridge: MeshCoreBridge?
        get() = stateLock.withLock { boundMeshBridge }

    /**
     * Records [outcome] into the controller and bound [MeshCoreBridge] without swallowing
     * [MeshProtocolVerificationException] or serde/FFI failures (`P0 #1`, `P1 #4`).
     * Any FFI error marks `ledgerDegraded = true` and fails closed by throwing [SecurityException].
     */
    fun emitOutcomeFailClosed(
        outcome: NetworkSocketOutcome,
        forwardToCoreBridge: Boolean = true
    ): PrivacyLedger? {
        val bridge: MeshCoreBridge?
        val listener: ((NetworkSocketOutcome) -> Unit)?
        stateLock.withLock {
            bridge = boundMeshBridge
            listener = outcomeListener
            val isMesh = outcome.isLanTransferPurpose
            if (!outcome.blocked) {
                if (isMesh) {
                    lanTxBytes += outcome.txBytes.coerceAtLeast(0L)
                    lanRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                } else if (outcome.purpose.startsWith("verified_model_download")) {
                    modelDownloadTxBytes += outcome.txBytes.coerceAtLeast(0L)
                    modelDownloadRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                }
            }
            publishSnapshotLocked()
        }

        runCatching { listener?.invoke(outcome) }

        val activeBridge = bridge
        if (!forwardToCoreBridge || activeBridge == null) {
            return null
        }
        val updatedLedger = try {
            activeBridge.recordNetworkOutcome(outcome)
        } catch (protocolErr: MeshProtocolVerificationException) {
            throw SecurityException(
                protocolErr.message ?: "Mesh protocol verification rejected by native core (${protocolErr.errorCode})",
                protocolErr
            )
        } catch (err: Throwable) {
            markControllerLedgerDegraded(err.message ?: err.javaClass.simpleName, activeBridge)
            throw SecurityException(
                "Privacy ledger FFI recordNetworkOutcome failed closed: ${err.message ?: err.javaClass.simpleName}",
                err
            )
        }
        if (updatedLedger != null && (updatedLedger.isFailClosedBlocked || updatedLedger.ledgerDegraded)) {
            val reason = updatedLedger.ledgerDegradedReason ?: "recordNetworkOutcome returned degraded ledger"
            markControllerLedgerDegraded(reason, activeBridge)
            throw SecurityException("Privacy ledger degraded during outcome verification: $reason")
        }
        if (activeBridge is SelfwareSubstrateClient && updatedLedger == null) {
            markControllerLedgerDegraded("recordNetworkOutcome returned null ledger", activeBridge)
            throw SecurityException("Native recordNetworkOutcome returned null ledger; failing closed")
        }
        if (!outcome.decideResponseJson.isNullOrBlank()) {
            val requiresDecideVerify = (activeBridge is SelfwareSubstrateClient && activeBridge.hasNativeRecordNetworkOutcome) ||
                updatedLedger?.decideAckVerified != null
            if (requiresDecideVerify && updatedLedger?.decideAckVerified != true) {
                throw SecurityException("Native sw_mobile_record_network_outcome did not confirm decide_ack_verified == true")
            }
        }
        return updatedLedger
    }

    fun emitOutcome(
        outcome: NetworkSocketOutcome,
        forwardToCoreBridge: Boolean = true
    ) {
        val bridge: MeshCoreBridge?
        val listener: ((NetworkSocketOutcome) -> Unit)?
        stateLock.withLock {
            bridge = boundMeshBridge
            listener = outcomeListener
            val isMesh = outcome.isLanTransferPurpose
            if (!outcome.blocked) {
                if (isMesh) {
                    lanTxBytes += outcome.txBytes.coerceAtLeast(0L)
                    lanRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                } else if (outcome.purpose.startsWith("verified_model_download")) {
                    modelDownloadTxBytes += outcome.txBytes.coerceAtLeast(0L)
                    modelDownloadRxBytes += outcome.rxBytes.coerceAtLeast(0L)
                }
            }
            publishSnapshotLocked()
        }

        val activeBridge = bridge
        if (forwardToCoreBridge && activeBridge != null) {
            try {
                val updatedLedger = activeBridge.recordNetworkOutcome(outcome)
                if (updatedLedger == null || updatedLedger.isFailClosedBlocked || updatedLedger.ledgerDegraded) {
                    val reason = updatedLedger?.ledgerDegradedReason
                        ?: "recordNetworkOutcome returned null or degraded ledger"
                    markControllerLedgerDegraded(reason, activeBridge)
                }
            } catch (_: MeshProtocolVerificationException) {
                // Protocol-level ack/signature rejection (e.g. desktop_paired_ack_unverified with ledger_degraded=false)
                // rolls back the unverified pairing/request without degrading the vault privacy ledger (`P1 #6`).
            } catch (err: Throwable) {
                markControllerLedgerDegraded(err.message ?: err.javaClass.simpleName, activeBridge)
            }
        }
        runCatching { listener?.invoke(outcome) }
    }

    private fun bumpBlockedCounter() {
        stateLock.withLock {
            blockedRequests += 1L
            publishSnapshotLocked()
        }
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
                txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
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
        modelDownloadTxBytes = modelDownloadTxBytes,
        ledgerDegraded = ledgerDegraded,
        ledgerDegradedReason = ledgerDegradedReason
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

        /**
         * Deterministically estimates wire HTTP/1.1 request header + body TX bytes (`P1 #5` & `AGENTS.md` Rule 4)
         * under `tx_accounting_basis = "estimated_headers_measured_body"`.
         */
        fun estimateHttpRequestTxBytes(
            method: String = "GET",
            url: URL,
            headers: Map<String, String> = emptyMap(),
            bodyBytesLen: Long = 0L
        ): Long {
            val cleanMethod = method.trim().uppercase(Locale.US).ifEmpty { "GET" }
            val pathPart = url.path?.takeIf { it.isNotEmpty() } ?: "/"
            val targetPathWithQuery = if (!url.query.isNullOrEmpty()) "$pathPart?${url.query}" else pathPart
            val hostAuthority = buildString {
                append(url.host.orEmpty())
                if (url.port > 0 && url.port != url.defaultPort) {
                    append(':').append(url.port)
                }
            }
            // Request line: "<METHOD> <PATH?QUERY> HTTP/1.1\r\n"
            var headerBytes = (cleanMethod.toByteArray(StandardCharsets.UTF_8).size +
                1 +
                targetPathWithQuery.toByteArray(StandardCharsets.UTF_8).size +
                " HTTP/1.1\r\n".length).toLong()
            val hasExplicitHost = headers.keys.any { it.equals("Host", ignoreCase = true) }
            if (!hasExplicitHost && hostAuthority.isNotEmpty()) {
                headerBytes += ("Host: ".length + hostAuthority.toByteArray(StandardCharsets.UTF_8).size + 2).toLong()
            }
            for ((k, v) in headers) {
                headerBytes += (k.toByteArray(StandardCharsets.UTF_8).size +
                    2 + // ": "
                    v.toByteArray(StandardCharsets.UTF_8).size +
                    2).toLong() // "\r\n"
            }
            // Connection & Accept-Encoding standard HttpURLConnection headers + terminating "\r\n"
            headerBytes += "Accept-Encoding: identity\r\nConnection: Keep-Alive\r\n\r\n".length.toLong()
            return (headerBytes + bodyBytesLen.coerceAtLeast(0L)).coerceAtLeast(1L)
        }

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
            is Inet6Address -> if (SovereignLanChannelValidator.isLoopbackAddress(addr)) {
                "::1"
            } else {
                (addr.hostAddress ?: "::1").substringBefore('%')
            }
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

/** Pending QR-pinned LAN pairing session carrying the QR-pinned `desktopPubkeyHex` and TLS pin (`P1 #5`, `P1 #6`). */
data class QrPinnedPendingMeshSession(
    val pairingUri: String,
    val endpoint: String,
    val deviceId: String,
    val desktopPubkeyHex: String,
    val desktopFingerprintPrefixHex: String? = null,
    val stagedAtMs: Long = System.currentTimeMillis(),
    val tlsCertSha256Hex: String? = null,
    val tlsSpkiSha256Hex: String? = null
) {
    val hasValidPinnedDesktopPubkey: Boolean
        get() = (endpoint.startsWith("https://", ignoreCase = true) ||
            (endpoint.startsWith("http://", ignoreCase = true) &&
                runCatching { URI(endpoint).host }.getOrNull()?.let { SelfwareCoreJni.isStrictLoopbackHost(it) } == true)) &&
            MeshWireValidator.isValidHex(desktopPubkeyHex, 32)

    val lanTlsPin: LanTlsServerPin
        get() = LanTlsServerPin(
            desktopPubkeyHex = desktopPubkeyHex,
            tlsCertSha256Hex = tlsCertSha256Hex,
            tlsSpkiSha256Hex = tlsSpkiSha256Hex,
            desktopFingerprintHex = desktopFingerprintPrefixHex?.takeIf { MeshWireValidator.isValidHex(it, 32) }
        )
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
    val tlsCertSha256Hex: String? = null,
    val tlsSpkiSha256Hex: String? = null
) {
    val hasQrPinnedDesktopPubkey: Boolean
        get() = (endpoint.startsWith("https://", ignoreCase = true) ||
            (endpoint.startsWith("http://", ignoreCase = true) &&
                runCatching { URI(endpoint).host }.getOrNull()?.let { SelfwareCoreJni.isStrictLoopbackHost(it) } == true)) &&
            MeshWireValidator.isValidHex(desktopPublicKeyHex, 32) &&
            MeshWireValidator.isValidHex(qrPinnedDesktopPubkeyHex, 32) &&
            desktopPublicKeyHex.equals(qrPinnedDesktopPubkeyHex, ignoreCase = true) &&
            MeshWireValidator.isValidHex(desktopSignatureHex, 64)

    val lanTlsPin: LanTlsServerPin
        get() = LanTlsServerPin(
            desktopPubkeyHex = qrPinnedDesktopPubkeyHex,
            tlsCertSha256Hex = tlsCertSha256Hex,
            tlsSpkiSha256Hex = tlsSpkiSha256Hex,
            desktopFingerprintHex = desktopFingerprintHex.takeIf { MeshWireValidator.isValidHex(it, 32) }
        )
}

data class HardwareBiometricSignedAssertion(
    val provenance: StrongBoxKeystoreManager.KeyProvenance,
    val biometricModality: String,
    val p256PublicKeyX963Hex: String,
    val p256PublicKeyDerHex: String,
    val signatureDerHex: String,
    val attestationChainDerBase64: List<String> = emptyList()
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
        val cleanNonce = challengeNonceHex.trim().lowercase(Locale.US)
        val challengeSha256 = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = cleanNonce
        )
        val enrolled = enrollOrLoadHardwareBiometricKey(
            deviceId = deviceId,
            attestationChallenge = challengeSha256
        )
        return if (enrolled.challengeNonceHex.isBlank() || enrolled.deviceId.isBlank()) {
            enrolled.copy(
                challengeNonceHex = enrolled.challengeNonceHex.ifBlank { cleanNonce },
                deviceId = enrolled.deviceId.ifBlank { deviceId.trim() }
            )
        } else {
            enrolled
        }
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
    val errorMessage: String? = null,
    val verifiedDeviceId: String? = null,
    val verifiedDesktopPublicKeyHex: String? = null,
    val reconciledViaSignedPoll: Boolean = false,
    val reconciledTerminalState: String? = null,
    val reconciledRemainingApprovals: List<MeshRemoteApprovalCard>? = null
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
class DeviceMeshHubClient(
    private val coreBridge: MeshCoreBridge,
    private val networkController: AirGapNetworkController,
    private val biometricProvider: MeshBiometricHardwareProvider,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
    private val challengeNonceGenerator: () -> String = { generateFreshChallengeNonceHex() }
) {
    @Volatile
    var pendingQrSession: QrPinnedPendingMeshSession? = null
        private set

    @Volatile
    var activePairedSession: PairedMeshSession? = null
        private set

    fun clearPairedSession() {
        pendingQrSession = null
        activePairedSession = null
    }

    internal fun restoreVerifiedSessionSnapshot(session: PairedMeshSession) {
        require(session.hasQrPinnedDesktopPubkey && session.desktopSignatureHex.isNotBlank()) {
            "Refusing to restore unverified mesh session snapshot"
        }
        pendingQrSession = null
        activePairedSession = session
    }

    /**
     * Stages a QR-pinned pending session from a `selfware://mesh/pair?...&pk=<64-hex>` QR URI (`P1 #5`).
     * Refuses bare HTTP endpoints or pairing URIs without a valid 32-byte `desktopPubkeyHex`.
     */
    fun stageQrPinnedPendingSession(
        pairingUri: String,
        deviceId: String
    ): QrPinnedPendingMeshSession {
        val staged = parseQrPinnedPendingSessionOrThrow(
            pairingUri = pairingUri,
            deviceId = deviceId,
            stagedAtMs = clockMs()
        )
        pendingQrSession = staged
        return staged
    }

    /**
     * Verifies a desktop `POST /api/mesh/pair` ack strictly against the active QR-pinned pending
     * session's `desktopPubkeyHex` (`P1 #5`). Refuses any pairing ack when no QR-pinned pending
     * session exists or if `desktop_public_key_hex` diverges from the QR-pinned key.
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
        try {
            val tsMs = clockMs()
            val challengeNonceHex = challengeNonceGenerator().trim().lowercase(Locale.US)
            val rawBioKey = biometricProvider.enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                deviceId = cleanDeviceId,
                challengeNonceHex = challengeNonceHex
            )
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
                provenance = rawBioKey.provenance,
                userAuthEnforcedByHardware = rawBioKey.userAuthEnforcedByHardware,
                attestationChainSize = rawBioKey.x509ChainDerHex.size,
                attestationSecurityLevel = rawBioKey.attestationSecurityLevel
            )
            check(rawBioKey.x509ChainDerHex.size >= 2) {
                "Hardware X.509 key attestation certificate chain requires >= 2 certificates; refusing LAN pairing"
            }
            val effectiveChallengeNonce = rawBioKey.challengeNonceHex.ifBlank { challengeNonceHex }.trim().lowercase(Locale.US)
            val bioKey = rawBioKey.copy(
                challengeNonceHex = effectiveChallengeNonce,
                deviceId = rawBioKey.deviceId.ifBlank { cleanDeviceId },
                attestationFormat = StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1
            )
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = bioKey.x509ChainDerHex,
                expectedEnrolledP256UncompressedHex = bioKey.publicKeySec1UncompressedHex,
                deviceId = cleanDeviceId,
                challengeNonceHex = effectiveChallengeNonce,
                biometricEnrollmentSignatureHex = bioKey.biometricEnrollmentSignatureHex,
                requireEnrollmentSignature = true
            )

            val handshake = coreBridge.pairLanNode(
                pairingUri = pairingUri.trim(),
                deviceId = cleanDeviceId,
                deviceName = deviceName,
                platform = platform,
                timestampMs = tsMs,
                biometricKeyMaterial = bioKey
            )
            val pairUrl = handshake.pairUrl.ifBlank { "${handshake.endpoint.trimEnd('/')}/api/mesh/pair" }
            val httpResp = networkController.performMeshRequest(
                url = pairUrl,
                method = "POST",
                bodyUtf8 = handshake.requestBodyJson,
                purpose = "mesh_lan_pair",
                lanTlsPin = stagedQr.lanTlsPin,
                deferCoreBridgeOutcomeForCaller = true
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

            val verifiedAck = try {
                verifyDesktopPairingAck(
                    ackJson = httpResp.bodyUtf8,
                    expectedHandshake = handshake
                )
            } catch (ackErr: Throwable) {
                // P0 #1 & P1 #6: HTTP 200 with forged/unverified ack — record wire TX/RX once AND trigger native pairing rollback
                // without silently swallowing serde/FFI failures!
                try {
                    coreBridge.recordNetworkOutcome(
                        NetworkSocketOutcome(
                            purpose = "mesh_lan_pair",
                            url = pairUrl,
                            resolvedIp = httpResp.resolvedIp,
                            method = "POST",
                            statusCode = httpResp.statusCode,
                            txBytes = httpResp.txBytes,
                            rxBytes = httpResp.rxBytes,
                            blocked = false,
                            hardLocked = false,
                            estimatedHeaderTxBytes = httpResp.estimatedHeaderTxBytes,
                            measuredBodyTxBytes = httpResp.measuredBodyTxBytes,
                            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                        )
                    )
                } catch (_: MeshProtocolVerificationException) {
                    // Expected native pairing ack rejection
                } catch (recordErr: Throwable) {
                    networkController.markControllerLedgerDegraded(
                        recordErr.message ?: recordErr.javaClass.simpleName,
                        coreBridge
                    )
                    ackErr.addSuppressed(recordErr)
                }
                throw ackErr
            }

            // Authoritative single-source byte accounting + desktop pairing signature verification via `sw_mobile_record_network_outcome`.
            val ackLedger = try {
                coreBridge.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_pair_ack_verified",
                        url = pairUrl,
                        resolvedIp = httpResp.resolvedIp,
                        method = "POST",
                        statusCode = httpResp.statusCode,
                        txBytes = httpResp.txBytes,
                        rxBytes = httpResp.rxBytes,
                        blocked = false,
                        hardLocked = false,
                        deviceId = handshake.deviceId,
                        devicePublicKeyHex = handshake.devicePublicKeyHex,
                        timestampMs = handshake.timestampMs,
                        desktopPublicKeyHex = verifiedAck.desktopPublicKeyHex,
                        desktopFingerprintHex = verifiedAck.desktopFingerprintHex,
                        desktopSignatureHex = verifiedAck.desktopSignatureHex,
                        estimatedHeaderTxBytes = httpResp.estimatedHeaderTxBytes,
                        measuredBodyTxBytes = httpResp.measuredBodyTxBytes,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    )
                )
            } catch (protocolErr: MeshProtocolVerificationException) {
                throw protocolErr
            } catch (recordErr: Throwable) {
                networkController.markControllerLedgerDegraded(
                    recordErr.message ?: recordErr.javaClass.simpleName,
                    coreBridge
                )
                throw recordErr
            }
            if (ackLedger != null && (ackLedger.ledgerDegraded || ackLedger.isFailClosedBlocked)) {
                val reason = ackLedger.ledgerDegradedReason ?: "privacy ledger degraded during pairing ack verification"
                networkController.markControllerLedgerDegraded(reason, coreBridge)
                throw SecurityException("Privacy ledger degraded during pairing ack verification: $reason")
            }
            if (coreBridge is SelfwareSubstrateClient && ackLedger == null) {
                networkController.markControllerLedgerDegraded("recordNetworkOutcome returned null ledger during pairing", coreBridge)
                throw SecurityException("Native sw_mobile_record_network_outcome returned null ledger during pairing")
            }
            val requiresNativePairAck = (coreBridge is SelfwareSubstrateClient && coreBridge.hasNativeRecordNetworkOutcome) ||
                ackLedger?.pairedAckVerified != null
            if (requiresNativePairAck && ackLedger?.pairedAckVerified != true) {
                throw SecurityException(
                    "Native sw_mobile_record_network_outcome did not confirm paired_ack_verified == true"
                )
            }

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
                tlsCertSha256Hex = stagedQr.tlsCertSha256Hex,
                tlsSpkiSha256Hex = stagedQr.tlsSpkiSha256Hex
            )
            activePairedSession = session
            return session
        } finally {
            pendingQrSession = null
        }
    }

    /**
     * Executes signed `GET {endpoint}/api/mesh/approvals` attaching `x-selfware-mesh-device`,
     * `x-selfware-mesh-ts`, and `x-selfware-mesh-sig`, verifies the desktop Ed25519 poll-ack
     * signature in Kotlin AND delegates `poll_response_json` + `expected_poll_request_timestamp_ms`
     * to `sw_mobile_record_network_outcome` (`P0 #2`, `P0 #3` & `P1 #5`).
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
        if (networkController.isHardLocked) {
            throw AirGapNetworkException.HardLockEngaged()
        }
        val tsMs = clockMs()
        val signedHeaders = coreBridge.signMeshPollHeaders(
            endpoint = active.endpoint,
            deviceId = active.deviceId,
            timestampMs = tsMs
        )
        val pollUrl = "${active.endpoint.trimEnd('/')}/api/mesh/approvals"
        val httpResp = networkController.performMeshRequest(
            url = pollUrl,
            method = "GET",
            headers = signedHeaders.httpHeaders,
            purpose = "mesh_poll_approvals",
            lanTlsPin = active.lanTlsPin,
            deferCoreBridgeOutcomeForCaller = true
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
        val verifyNowMs = clockMs()
        val envelope = try {
            SelfwareJsonParser.parseAndVerifyMeshPollApprovalsEnvelope(
                json = httpResp.bodyUtf8,
                expectedDeviceId = signedHeaders.deviceId,
                requestTimestampMs = signedHeaders.timestampMs,
                expectedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex,
                nowUnixMs = verifyNowMs
            )
        } catch (pollErr: Throwable) {
            try {
                coreBridge.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_poll_approvals",
                        url = pollUrl,
                        resolvedIp = httpResp.resolvedIp,
                        method = "GET",
                        statusCode = httpResp.statusCode,
                        txBytes = httpResp.txBytes,
                        rxBytes = httpResp.rxBytes,
                        blocked = false,
                        hardLocked = false,
                        deviceId = signedHeaders.deviceId,
                        estimatedHeaderTxBytes = httpResp.estimatedHeaderTxBytes,
                        measuredBodyTxBytes = httpResp.measuredBodyTxBytes,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                        clientNowUnixMs = verifyNowMs,
                        pollResponseJson = httpResp.bodyUtf8,
                        expectedPollRequestTimestampMs = signedHeaders.timestampMs
                    )
                )
            } catch (_: MeshProtocolVerificationException) {
                // Expected native poll ack rejection
            } catch (recordErr: Throwable) {
                networkController.markControllerLedgerDegraded(
                    recordErr.message ?: recordErr.javaClass.simpleName,
                    coreBridge
                )
                pollErr.addSuppressed(recordErr)
            }
            throw pollErr
        }
        val pollLedger = try {
            coreBridge.recordNetworkOutcome(
                NetworkSocketOutcome(
                    purpose = "mesh_poll_approvals",
                    url = pollUrl,
                    resolvedIp = httpResp.resolvedIp,
                    method = "GET",
                    statusCode = httpResp.statusCode,
                    txBytes = httpResp.txBytes,
                    rxBytes = httpResp.rxBytes,
                    blocked = false,
                    hardLocked = false,
                    deviceId = signedHeaders.deviceId,
                    desktopPublicKeyHex = envelope.desktopPublicKeyHex,
                    desktopFingerprintHex = envelope.desktopFingerprintHex,
                    desktopSignatureHex = envelope.desktopSignatureHex,
                    estimatedHeaderTxBytes = httpResp.estimatedHeaderTxBytes,
                    measuredBodyTxBytes = httpResp.measuredBodyTxBytes,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                    clientNowUnixMs = verifyNowMs,
                    pollResponseJson = httpResp.bodyUtf8,
                    expectedPollRequestTimestampMs = signedHeaders.timestampMs
                )
            )
        } catch (protocolErr: MeshProtocolVerificationException) {
            throw protocolErr
        } catch (recordErr: Throwable) {
            networkController.markControllerLedgerDegraded(
                recordErr.message ?: recordErr.javaClass.simpleName,
                coreBridge
            )
            throw recordErr
        }
        if (pollLedger != null && (pollLedger.ledgerDegraded || pollLedger.isFailClosedBlocked)) {
            val reason = pollLedger.ledgerDegradedReason ?: "privacy ledger degraded during approvals poll verification"
            networkController.markControllerLedgerDegraded(reason, coreBridge)
            throw SecurityException("Privacy ledger degraded during approvals poll verification: $reason")
        }
        if (coreBridge is SelfwareSubstrateClient && pollLedger == null) {
            networkController.markControllerLedgerDegraded("recordNetworkOutcome returned null ledger during poll", coreBridge)
            throw SecurityException("Native sw_mobile_record_network_outcome returned null ledger during poll")
        }
        val requiresNativePollAck = (coreBridge is SelfwareSubstrateClient && coreBridge.hasNativeRecordNetworkOutcome) ||
            pollLedger?.pollAckVerified != null
        if (requiresNativePollAck && pollLedger?.pollAckVerified != true) {
            throw SecurityException(
                "Native sw_mobile_record_network_outcome did not confirm poll_ack_verified == true"
            )
        }
        return envelope.approvals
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
        if (networkController.isHardLocked) {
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
                p256SignatureDerHex = signedAssertion.signatureDerHex
            )

            val decideUrl = "${active.endpoint.trimEnd('/')}/api/mesh/approvals/${card.approvalId}/decide"
            val httpResp = networkController.performMeshRequest(
                url = decideUrl,
                method = "POST",
                bodyUtf8 = decisionBundle.requestBodyJson,
                purpose = "mesh_decide_approval",
                lanTlsPin = active.lanTlsPin,
                deferCoreBridgeOutcomeForCaller = true
            )
            if (httpResp.statusCode != 200) {
                val detail = runCatching {
                    val obj = JSONObject(httpResp.bodyUtf8)
                    obj.optString("detail").ifBlank { obj.optString("error") }
                }.getOrDefault("")
                if (httpResp.statusCode in setOf(404, 409, 410)) {
                    val signedPollRemaining = runCatching { pollPendingApprovals(active) }.getOrNull()
                    if (signedPollRemaining != null && signedPollRemaining.none { it.approvalId == card.approvalId }) {
                        val terminalState = if (
                            httpResp.statusCode == 410 ||
                            detail.contains("expired", ignoreCase = true) ||
                            clockMs() >= card.expiresAtUnixMs
                        ) {
                            "EXPIRED"
                        } else {
                            "ALREADY_DECIDED"
                        }
                        return TransactionalDecisionOutcome(
                            committed = false,
                            keepPending = false,
                            approvalId = card.approvalId,
                            errorCode = if (terminalState == "EXPIRED") "reconciled_expired" else "reconciled_already_decided",
                            errorMessage = "Reconciled via desktop-signed poll ($terminalState): approval '${card.approvalId}' is no longer pending.",
                            verifiedDeviceId = active.deviceId,
                            verifiedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex,
                            reconciledViaSignedPoll = true,
                            reconciledTerminalState = terminalState,
                            reconciledRemainingApprovals = signedPollRemaining
                        )
                    }
                }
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
                    expectedDeviceId = active.deviceId,
                    expectedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex,
                    requireDesktopSignature = true
                )
            } catch (decideErr: Throwable) {
                try {
                    coreBridge.recordNetworkOutcome(
                        NetworkSocketOutcome(
                            purpose = "mesh_decide_approval",
                            url = decideUrl,
                            resolvedIp = httpResp.resolvedIp,
                            method = "POST",
                            statusCode = httpResp.statusCode,
                            txBytes = httpResp.txBytes,
                            rxBytes = httpResp.rxBytes,
                            blocked = false,
                            hardLocked = false,
                            deviceId = active.deviceId,
                            estimatedHeaderTxBytes = httpResp.estimatedHeaderTxBytes,
                            measuredBodyTxBytes = httpResp.measuredBodyTxBytes,
                            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                            decideResponseJson = httpResp.bodyUtf8,
                            expectedApprovalId = card.approvalId,
                            expectedDecision = canonicalDecision,
                            expectedPayloadSha256 = card.payloadSha256,
                            expectedApprovalExpiresAtMs = card.expiresAtUnixMs,
                            clientNowUnixMs = verifyNowMs
                        )
                    )
                } catch (_: MeshProtocolVerificationException) {
                    // Expected native decide ack rejection
                } catch (recordErr: Throwable) {
                    networkController.markControllerLedgerDegraded(
                        recordErr.message ?: recordErr.javaClass.simpleName,
                        coreBridge
                    )
                    decideErr.addSuppressed(recordErr)
                }
                throw decideErr
            }

            val decideLedger = try {
                coreBridge.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_decide_approval",
                        url = decideUrl,
                        resolvedIp = httpResp.resolvedIp,
                        method = "POST",
                        statusCode = httpResp.statusCode,
                        txBytes = httpResp.txBytes,
                        rxBytes = httpResp.rxBytes,
                        blocked = false,
                        hardLocked = false,
                        deviceId = active.deviceId,
                        desktopPublicKeyHex = serverAck.desktopPublicKeyHex,
                        desktopFingerprintHex = serverAck.desktopFingerprintHex,
                        desktopSignatureHex = serverAck.desktopSignatureHex,
                        estimatedHeaderTxBytes = httpResp.estimatedHeaderTxBytes,
                        measuredBodyTxBytes = httpResp.measuredBodyTxBytes,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                        decideResponseJson = httpResp.bodyUtf8,
                        expectedApprovalId = card.approvalId,
                        expectedDecision = canonicalDecision,
                        expectedPayloadSha256 = card.payloadSha256,
                        expectedApprovalExpiresAtMs = card.expiresAtUnixMs,
                        clientNowUnixMs = verifyNowMs
                    )
                )
            } catch (protocolErr: MeshProtocolVerificationException) {
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = protocolErr.errorCode.ifBlank { "approval_decide_response_unverified" },
                    errorMessage = protocolErr.message
                        ?: "Native sw_mobile_record_network_outcome rejected decide_response_json; approval kept pending."
                )
            } catch (recordErr: Throwable) {
                networkController.markControllerLedgerDegraded(
                    recordErr.message ?: recordErr.javaClass.simpleName,
                    coreBridge
                )
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "privacy_ledger_degraded",
                    errorMessage = "Privacy ledger FFI recordNetworkOutcome failed (${recordErr.message ?: recordErr.javaClass.simpleName}); approval kept pending."
                )
            }
            if (decideLedger != null && (decideLedger.ledgerDegraded || decideLedger.isFailClosedBlocked)) {
                val reason = decideLedger.ledgerDegradedReason ?: "privacy ledger degraded during decide ack verification"
                networkController.markControllerLedgerDegraded(reason, coreBridge)
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "privacy_ledger_degraded",
                    errorMessage = "Privacy ledger degraded during decide ack verification ($reason); approval kept pending."
                )
            }
            if (coreBridge is SelfwareSubstrateClient && decideLedger == null) {
                networkController.markControllerLedgerDegraded("recordNetworkOutcome returned null ledger during decide", coreBridge)
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "privacy_ledger_degraded",
                    errorMessage = "Native sw_mobile_record_network_outcome returned null ledger; approval kept pending."
                )
            }
            val requiresNativeDecideAck = (coreBridge is SelfwareSubstrateClient && coreBridge.hasNativeRecordNetworkOutcome) ||
                decideLedger?.decideAckVerified != null
            if (requiresNativeDecideAck && decideLedger?.decideAckVerified != true) {
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "approval_decide_response_unverified",
                    errorMessage = "Native sw_mobile_record_network_outcome did not confirm decide_ack_verified == true; approval kept pending."
                )
            }

            if (canonicalDecision == "once" && !serverAck.toctouVerified) {
                return TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = card.approvalId,
                    errorCode = "toctou_unverified",
                    errorMessage = "Desktop hub reported toctou_verified == false for 'once' decision; approval kept pending."
                )
            }

            if (serverAck.idempotentReplay) {
                val signedPollRemaining = runCatching { pollPendingApprovals(active) }.getOrNull()
                if (signedPollRemaining == null || signedPollRemaining.any { it.approvalId == card.approvalId }) {
                    return TransactionalDecisionOutcome.keepPendingFailure(
                        approvalId = card.approvalId,
                        errorCode = "idempotent_replay_unconfirmed",
                        errorMessage = "Desktop reported idempotent_replay == true, but desktop-signed poll failed or still showed '${card.approvalId}' pending; kept pending."
                    )
                }
                return TransactionalDecisionOutcome(
                    committed = true,
                    keepPending = false,
                    approvalId = card.approvalId,
                    decision = canonicalDecision,
                    serverAck = serverAck,
                    verifiedDeviceId = active.deviceId,
                    verifiedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex,
                    reconciledViaSignedPoll = true,
                    reconciledTerminalState = "ALREADY_DECIDED",
                    reconciledRemainingApprovals = signedPollRemaining
                )
            }

            TransactionalDecisionOutcome(
                committed = true,
                keepPending = false,
                approvalId = card.approvalId,
                decision = canonicalDecision,
                serverAck = serverAck,
                verifiedDeviceId = active.deviceId,
                verifiedDesktopPublicKeyHex = active.qrPinnedDesktopPubkeyHex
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

    companion object {
        fun generateFreshChallengeNonceHex(): String {
            val bytes = ByteArray(32)
            SecureRandom().nextBytes(bytes)
            return MeshWireValidator.encodeHex(bytes)
        }

        fun parseQrPinnedPendingSessionOrThrow(
            pairingUri: String,
            deviceId: String,
            stagedAtMs: Long = System.currentTimeMillis()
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
                uri.scheme.equals("https", ignoreCase = true) -> {
                    val portPart = if (uri.port > 0) ":${uri.port}" else ""
                    "https://${uri.host}$portPart"
                }
                uri.scheme.equals("http", ignoreCase = true) &&
                    !uri.host.isNullOrBlank() &&
                    SelfwareCoreJni.isStrictLoopbackHost(uri.host) -> {
                    val portPart = if (uri.port > 0) ":${uri.port}" else ""
                    "http://${uri.host}$portPart"
                }
                else -> ""
            }
            if (endpoint.isBlank()) {
                throw IllegalStateException("QR-pinned pairing URI missing LAN endpoint ('ep=').")
            }
            val parsedEndpointUri = try {
                URI(endpoint)
            } catch (err: Exception) {
                throw IllegalStateException("Malformed LAN endpoint '$endpoint' in QR pairing URI: ${err.message}", err)
            }
            val endpointScheme = parsedEndpointUri.scheme?.lowercase(Locale.US)
            val endpointHost = parsedEndpointUri.host
            val validEndpointScheme = !endpointHost.isNullOrBlank() &&
                (endpointScheme == "https" ||
                    (endpointScheme == "http" && SelfwareCoreJni.isStrictLoopbackHost(endpointHost)))
            if (!validEndpointScheme) {
                throw IllegalStateException(
                    "Cleartext HTTP or non-HTTPS LAN pairing endpoint forbidden outside strict local loopback; https:// required: '$endpoint'"
                )
            }
            val tlsCertPinRaw = (
                params["tls_cert_sha256"]
                    ?: params["cert_sha256"]
                    ?: params["tls_sha256"]
                )?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() }
            if (tlsCertPinRaw != null && !MeshWireValidator.isValidHex(tlsCertPinRaw, 32)) {
                throw IllegalStateException("QR-pinned pairing URI contained malformed 64-hex tls_cert_sha256 pin.")
            }
            val tlsSpkiPinRaw = (
                params["spki_sha256"]
                    ?: params["tls_spki_sha256"]
                )?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() }
            if (tlsSpkiPinRaw != null && !MeshWireValidator.isValidHex(tlsSpkiPinRaw, 32)) {
                throw IllegalStateException("QR-pinned pairing URI contained malformed 64-hex spki_sha256 pin.")
            }
            val fpPrefix = (
                params["fp"]
                    ?: params["desktop_fingerprint_hex"]
                    ?: params["fingerprint"]
                )?.trim()?.lowercase(Locale.US)?.takeIf {
                it.length in 8..64 && it.all { ch -> ch in '0'..'9' || ch in 'a'..'f' }
            }
            return QrPinnedPendingMeshSession(
                pairingUri = trimmed,
                endpoint = endpoint,
                deviceId = deviceId.trim(),
                desktopPubkeyHex = desktopPubkeyHex,
                desktopFingerprintPrefixHex = fpPrefix,
                stagedAtMs = stagedAtMs,
                tlsCertSha256Hex = tlsCertPinRaw,
                tlsSpkiSha256Hex = tlsSpkiPinRaw
            )
        }
    }
}

// ============================================================================
// P1-2: Sacred-Space Disclaimer, Vault Migration & Deep Assistant JNI Parsers
// ============================================================================

data class SacredSpaceDisclaimerPromiseModel(
    val id: String,
    val title: String,
    val summary: String,
    val technicalGuarantee: String
)

data class SacredSpaceDisclaimerBridgeModel(
    val headline: String,
    val promises: List<SacredSpaceDisclaimerPromiseModel>,
    val nonAdvisoryNotice: String,
    val airGapDefault: Boolean,
    val fullDisclaimerText: String,
    val cloudEgressBytes: Long = DeepAssistantAndMigrationsConstants.STRICT_CLOUD_EGRESS_BYTES,
    val verifiedViaRustJni: Boolean = false
) {
    companion object {
        fun deterministicFallback(): SacredSpaceDisclaimerBridgeModel = SacredSpaceDisclaimerBridgeModel(
            headline = "Your space stays sacred — private by default on your phone",
            promises = listOf(
                SacredSpaceDisclaimerPromiseModel(
                    id = "zero-cloud-egress",
                    title = "Zero cloud uploads after setup",
                    summary = "After optional verified local AI model downloads, your voice, notes, health logs, and Micro-Apps stay on your phone with 0\u00A0B sent to cloud servers.",
                    technicalGuarantee = "0\u00A0B post-download cloud egress in strict Air-Gap mode"
                ),
                SacredSpaceDisclaimerPromiseModel(
                    id = "sacred-space-human-governed",
                    title = "Making sure space stays sacred",
                    summary = "Phi is a calm, human-governed local instrument — never an autonomous background agent.",
                    technicalGuarantee = "Foreground-only sensitive sensors and fail-closed policy gating"
                ),
                SacredSpaceDisclaimerPromiseModel(
                    id = "sandbox-and-hardware-boundaries",
                    title = "Safe sandbox play with explicit real-world approval",
                    summary = "Creative exploration runs inside an AES-256-GCM encrypted declarative Micro-App sandbox; real-world actions require explicit confirmation.",
                    technicalGuarantee = "Declarative sandbox isolation and deny-by-default hardware policy"
                )
            ),
            nonAdvisoryNotice = DeepAssistantAndMigrationsConstants.SACRED_SPACE_NON_ADVISORY_NOTICE,
            airGapDefault = true,
            fullDisclaimerText = DeepAssistantAndMigrationsConstants.SACRED_SPACE_NON_ADVISORY_NOTICE,
            cloudEgressBytes = 0L,
            verifiedViaRustJni = false
        )
    }
}

data class AssistantThreadSummaryBridgeModel(
    val threadId: String,
    val mode: AssistantThreadMode,
    val schemaVersion: Int,
    val turnCount: Int,
    val createdAtUnix: Long,
    val updatedAtUnix: Long,
    val activeAppId: String? = null,
    val activeWorkspaceId: String? = null,
    val scopeId: String? = null,
    val persistedToVault: Boolean
)

data class AssistantThreadBridgeResult(
    val ok: Boolean,
    val op: String,
    val threads: List<AssistantThreadSummaryBridgeModel> = emptyList(),
    val thread: AssistantThreadState? = null,
    val deleted: Boolean = false,
    val cloudEgressBytes: Long = 0L
)

internal object SelfwareDeepAssistantJniParser {

    fun parseSacredSpaceDisclaimer(rawJson: String): SacredSpaceDisclaimerBridgeModel {
        val root = JSONObject(rawJson)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_sacred_space_disclaimer_json failed"))
        }
        val disc = root.optJSONObject("disclaimer") ?: root
        val promisesArr = disc.optJSONArray("promises") ?: JSONArray()
        val promises = buildList {
            for (i in 0 until promisesArr.length()) {
                val item = promisesArr.optJSONObject(i) ?: continue
                add(
                    SacredSpaceDisclaimerPromiseModel(
                        id = item.optString("id", "pledge-$i"),
                        title = item.optString("title", ""),
                        summary = item.optString("summary", ""),
                        technicalGuarantee = item.optString("technical_guarantee", "")
                    )
                )
            }
        }
        return SacredSpaceDisclaimerBridgeModel(
            headline = disc.optString("headline", "Your space stays sacred — private by default on your phone"),
            promises = promises.ifEmpty { SacredSpaceDisclaimerBridgeModel.deterministicFallback().promises },
            nonAdvisoryNotice = disc.optString(
                "non_advisory_notice",
                DeepAssistantAndMigrationsConstants.SACRED_SPACE_NON_ADVISORY_NOTICE
            ),
            airGapDefault = disc.optBoolean("air_gap_default", true),
            fullDisclaimerText = disc.optString("full_disclaimer_text", ""),
            cloudEgressBytes = root.optLong("cloud_egress_bytes", 0L),
            verifiedViaRustJni = true
        )
    }

    private fun mapAvailabilityLabelToStatus(label: String): PermissionAvailabilityStatus {
        val lower = label.lowercase(Locale.US)
        return when {
            lower.contains("paused by air-gap") || lower.contains("air-gap") ->
                PermissionAvailabilityStatus.PAUSED_BY_AIR_GAP
            lower.contains("turned off") || lower.contains("disabled") ->
                PermissionAvailabilityStatus.TURNED_OFF
            lower.contains("not available") || lower.contains("absent") ->
                PermissionAvailabilityStatus.NOT_AVAILABLE
            lower.contains("permission") ->
                PermissionAvailabilityStatus.NEEDS_PERMISSION
            else -> PermissionAvailabilityStatus.READY
        }
    }

    private fun mergeRustCardWithBaseline(
        cardObj: JSONObject,
        baselineByKey: Map<String, PlainLanguagePermissionGuideEntry>,
        fallbackIndex: Int
    ): PlainLanguagePermissionGuideEntry {
        val key = cardObj.optString("interface_key", "").trim()
        val baseline = baselineByKey[key]
        val availLabel = cardObj.optString("availability_label", "")
        val mappedAvail = if (availLabel.isNotBlank()) {
            mapAvailabilityLabelToStatus(availLabel)
        } else {
            baseline?.availabilityStatus ?: PermissionAvailabilityStatus.NEEDS_PERMISSION
        }
        val displayTitle = cardObj.optString("display_name", "").replace('_', ' ').ifBlank {
            baseline?.displayTitle ?: "Local Device Capability"
        }
        val whatReads = cardObj.optString("why_needed", "").replace('_', ' ').ifBlank {
            baseline?.whatItReads ?: "Reads foreground device signals strictly on your phone."
        }
        val localBound = cardObj.optString("what_stays_local", "").replace('_', ' ').ifBlank {
            baseline?.localBoundary ?: "Stays strictly on your phone (0\u00A0B cloud egress)."
        }.replace("0 B", "0\u00A0B")
        val fallback = cardObj.optString("if_denied_fallback", "").replace('_', ' ').ifBlank {
            baseline?.ifDeniedFallback ?: "Use manual input or local sandbox simulation."
        }
        val grantDuration = cardObj.optString("grant_scope_explanation", "").replace('_', ' ').ifBlank {
            baseline?.grantDurationLabel ?: "While open: active only while you are using this Micro-App on screen."
        }
        val summary = cardObj.optString("plain_status_summary", "").replace('_', ' ').ifBlank {
            baseline?.plainStatusSummary ?: "$displayTitle runs locally with 0\u00A0B cloud egress."
        }.replace("0 B", "0\u00A0B")

        return PlainLanguagePermissionGuideEntry(
            index = baseline?.index ?: fallbackIndex,
            internalKey = key.ifBlank { "hardware_$fallbackIndex" },
            category = baseline?.category ?: PermissionGuideCategory.HARDWARE_SENSOR,
            displayTitle = if (baseline != null && key == "biometric_hsm") baseline.displayTitle else displayTitle,
            whatItReads = whatReads,
            localBoundary = localBound,
            ifDeniedFallback = fallback,
            revokePath = baseline?.revokePath ?: "Privacy Controls -> Hardware Toggles (instant 1-tap kill-switch).",
            availabilityStatus = mappedAvail,
            grantDurationLabel = grantDuration,
            requiresForeground = cardObj.optBoolean("requires_foreground", baseline?.requiresForeground ?: true),
            plainStatusSummary = summary
        )
    }

    fun parsePermissionGuideEntries(
        rawJson: String,
        isSeekerDevice: Boolean,
        airGapLocked: Boolean
    ): List<PlainLanguagePermissionGuideEntry> {
        val root = JSONObject(rawJson)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_permission_guide_json failed"))
        }
        val baseline = PlainLanguagePermissionCatalog.all16Guides(
            isSeekerDevice = isSeekerDevice,
            airGapLocked = airGapLocked
        ).associateBy { it.internalKey }
        val guideObj = root.optJSONObject("guide") ?: root
        val cardsArr = guideObj.optJSONArray("cards") ?: JSONArray()
        return buildList {
            for (i in 0 until cardsArr.length()) {
                val cardObj = cardsArr.optJSONObject(i) ?: continue
                add(mergeRustCardWithBaseline(cardObj, baseline, i + 1))
            }
        }
    }

    fun parseMerged16PermissionGuides(
        rawJson: String,
        isSeekerDevice: Boolean,
        airGapLocked: Boolean
    ): List<PlainLanguagePermissionGuideEntry> {
        val root = JSONObject(rawJson)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_permission_cards_json failed"))
        }
        val baselineList = PlainLanguagePermissionCatalog.all16Guides(
            isSeekerDevice = isSeekerDevice,
            airGapLocked = airGapLocked
        )
        val baselineByKey = baselineList.associateBy { it.internalKey }
        val rustByKey = mutableMapOf<String, PlainLanguagePermissionGuideEntry>()
        val cardsArr = root.optJSONArray("cards") ?: JSONArray()
        for (i in 0 until cardsArr.length()) {
            val cardObj = cardsArr.optJSONObject(i) ?: continue
            val merged = mergeRustCardWithBaseline(cardObj, baselineByKey, i + 1)
            rustByKey[merged.internalKey] = merged
        }
        return baselineList.map { base -> rustByKey[base.internalKey] ?: base }
    }

    private fun parseMigrationPhase(raw: String): VaultMigrationPhase = when (raw.lowercase(Locale.US)) {
        "preparing" -> VaultMigrationPhase.PREPARING
        "backed_up" -> VaultMigrationPhase.BACKED_UP
        "staged" -> VaultMigrationPhase.STAGED
        "swapping" -> VaultMigrationPhase.SWAPPING
        "committed" -> VaultMigrationPhase.COMMITTED
        "rolled_back" -> VaultMigrationPhase.ROLLED_BACK
        "failed" -> VaultMigrationPhase.FAILED
        else -> VaultMigrationPhase.COMMITTED
    }

    private fun parseQuarantinedArtifacts(
        arr: JSONArray?,
        existingResolvedByPath: Map<String, Boolean>
    ): List<QuarantinedArtifactModel> {
        if (arr == null) return emptyList()
        return buildList {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val qPath = item.optString("quarantine_rel_path", "")
                add(
                    QuarantinedArtifactModel(
                        originalRelPath = item.optString("original_rel_path", ""),
                        quarantineRelPath = qPath,
                        reason = item.optString("reason", ""),
                        quarantinedAtUnix = item.optLong(
                            "quarantined_at_unix",
                            DeepAssistantAndMigrationsConstants.DEFAULT_DETERMINISTIC_UNIX_SECS
                        ),
                        resolvedByUser = existingResolvedByPath[qPath] ?: false
                    )
                )
            }
        }
    }

    fun parseVaultMigrationStatus(
        rawJson: String,
        baseState: VaultMigrationAndRotationState,
        strongBoxBacked: Boolean
    ): VaultMigrationAndRotationState {
        val root = JSONObject(rawJson)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_vault_migration_status_json failed"))
        }
        val healthObj = root.optJSONObject("health") ?: JSONObject()
        val reportObj = root.optJSONObject("migration_report")
        val existingResolved = baseState.health.quarantinedFiles.associate { it.quarantineRelPath to it.resolvedByUser }

        val healthQuarantined = parseQuarantinedArtifacts(
            healthObj.optJSONArray("quarantined_files"),
            existingResolved
        )
        val topQuarantined = parseQuarantinedArtifacts(
            root.optJSONArray("quarantined_files"),
            existingResolved
        )
        val mergedQuarantined = (healthQuarantined + topQuarantined)
            .distinctBy { it.quarantineRelPath.ifBlank { it.originalRelPath } }

        val unreadableArr = healthObj.optJSONArray("unreadable_stores") ?: JSONArray()
        val unreadableStores = buildList {
            for (i in 0 until unreadableArr.length()) {
                val p = unreadableArr.optString(i, "").trim()
                if (p.isNotEmpty()) add(p)
            }
        }

        val currentSchema = healthObj.optInt(
            "current_vault_schema",
            DeepAssistantAndMigrationsConstants.CURRENT_VAULT_SCHEMA_VERSION
        )
        val detectedSchema = healthObj.optInt("detected_vault_schema", currentSchema)
        val keyEpoch = healthObj.optLong("key_epoch", baseState.manifest.keyEpoch).coerceAtLeast(1L)
        val manifestPresent = healthObj.optBoolean("manifest_present", true)
        val needsMigration = healthObj.optBoolean("needs_migration", false)
        val downgradeBlocked = healthObj.optBoolean("downgrade_blocked", false)
        val downgradeDetail = healthObj.optString("downgrade_detail", "").takeIf {
            it.isNotBlank() && !healthObj.isNull("downgrade_detail")
        }
        val interruptedMig = healthObj.optBoolean("interrupted_migration_present", false)
        val interruptedRot = healthObj.optBoolean("interrupted_key_rotation_present", false)

        val liveReceiptObj = reportObj?.optJSONObject("receipt")
        val liveReceipts = if (liveReceiptObj != null) {
            val itemsArr = liveReceiptObj.optJSONArray("migrated_artifacts") ?: JSONArray()
            val items = buildList {
                for (i in 0 until itemsArr.length()) {
                    val s = itemsArr.optString(i, "").trim()
                    if (s.isNotEmpty()) add(s)
                }
            }
            listOf(
                MigrationReceiptModel(
                    txId = liveReceiptObj.optString("tx_id", "tx_live"),
                    fromVersion = liveReceiptObj.optInt("from_version", 1),
                    toVersion = liveReceiptObj.optInt("to_version", currentSchema),
                    migratedArtifacts = items,
                    checksumBefore = liveReceiptObj.optString("checksum_before", ""),
                    checksumAfter = liveReceiptObj.optString("checksum_after", ""),
                    executedAtUnix = liveReceiptObj.optLong(
                        "executed_at_unix",
                        DeepAssistantAndMigrationsConstants.DEFAULT_DETERMINISTIC_UNIX_SECS
                    ),
                    status = parseMigrationPhase(liveReceiptObj.optString("status", "committed"))
                )
            )
        } else {
            baseState.manifest.migrationHistory
        }

        val updatedHealth = VaultHealthStatusModel(
            currentVaultSchema = currentSchema,
            detectedVaultSchema = detectedSchema,
            manifestPresent = manifestPresent,
            keyEpoch = keyEpoch,
            needsMigration = needsMigration,
            downgradeBlocked = downgradeBlocked,
            downgradeDetail = downgradeDetail,
            interruptedMigrationPresent = interruptedMig,
            interruptedKeyRotationPresent = interruptedRot,
            quarantinedFiles = mergedQuarantined,
            unreadableStores = unreadableStores,
            cloudEgressBytes = 0L
        )
        val updatedManifest = baseState.manifest.copy(
            vaultSchemaVersion = detectedSchema,
            keyEpoch = keyEpoch,
            migrationHistory = liveReceipts
        )
        val notice = when {
            downgradeBlocked -> "Live Rust Vault guard: ${downgradeDetail ?: "schema v$detectedSchema > v$currentSchema"}."
            interruptedRot -> "Live Rust Vault detected interrupted key-rotation journal; recovery required."
            needsMigration -> "Live Rust Vault detected schema v$detectedSchema -> v$currentSchema pending migration."
            else -> "Live Rust VaultManifest v$detectedSchema verified at Epoch #$keyEpoch (${mergedQuarantined.size} quarantined, 0\u00A0B cloud)."
        }
        return baseState.copy(
            manifest = updatedManifest,
            health = updatedHealth,
            rotationStage = if (interruptedRot) KeyRotationStage.INTERRUPTED_NEEDS_RECOVERY else baseState.rotationStage,
            strongBoxHardwareBacked = strongBoxBacked,
            recoveryNotice = notice,
            cloudEgressBytes = 0L
        )
    }

    fun encodeAssistantTurnRequestJson(request: AssistantTurnRequest): String =
        JSONObject().apply {
            put("thread_id", request.threadId)
            put("mode", request.mode.wireValue)
            put("prompt", request.prompt)
            request.activeAppId?.takeIf { it.isNotBlank() }?.let { put("active_app_id", it) }
            request.activeWorkspaceId?.takeIf { it.isNotBlank() }?.let { put("active_workspace_id", it) }
            request.scopeId?.takeIf { it.isNotBlank() }?.let { put("scope_id", it) }
            put("user_confirmed", request.userConfirmed)
            put("in_sandbox", request.inSandbox)
            if (request.nowUnix > 0L) {
                put("now_unix", request.nowUnix)
            }
        }.toString()

    private fun parseThreadMode(raw: String): AssistantThreadMode =
        if (raw.equals("burnable", ignoreCase = true)) {
            AssistantThreadMode.BURNABLE
        } else {
            AssistantThreadMode.ENCRYPTED_VAULT
        }

    private fun parseRiskLevel(raw: String): PolicyRiskLevel = when (raw.lowercase(Locale.US)) {
        "critical" -> PolicyRiskLevel.CRITICAL
        "high" -> PolicyRiskLevel.HIGH
        "medium" -> PolicyRiskLevel.MEDIUM
        else -> PolicyRiskLevel.LOW
    }

    private fun parseBestIntentionsCategory(raw: String): BestIntentionsCategory? =
        BestIntentionsCategory.entries.firstOrNull { it.wireValue.equals(raw, ignoreCase = true) }

    private fun parseThreadState(obj: JSONObject): AssistantThreadState {
        val mode = parseThreadMode(obj.optString("mode", "encrypted_vault"))
        val turnsArr = obj.optJSONArray("turns") ?: JSONArray()
        val turns = buildList {
            for (i in 0 until turnsArr.length()) {
                val t = turnsArr.optJSONObject(i) ?: continue
                val roleStr = t.optString("role", "assistant")
                val role = AssistantTurnRole.entries.firstOrNull {
                    it.wireValue.equals(roleStr, ignoreCase = true)
                } ?: AssistantTurnRole.ASSISTANT
                val citesArr = t.optJSONArray("citations") ?: JSONArray()
                val cites = buildList {
                    for (ci in 0 until citesArr.length()) {
                        val c = citesArr.optString(ci, "").trim()
                        if (c.isNotEmpty()) add(c)
                    }
                }
                val posture = t.optString("inference_mode", "").takeIf { it.isNotBlank() }?.let { im ->
                    if (im.equals("neural_live", ignoreCase = true)) {
                        AssistantInferencePosture.NEURAL_LIVE
                    } else {
                        AssistantInferencePosture.DETERMINISTIC_FALLBACK
                    }
                }
                add(
                    AssistantTurnRecord(
                        turnIndex = t.optLong("turn_index", (i + 1).toLong()),
                        role = role,
                        content = t.optString("content", ""),
                        timestampUnix = t.optLong(
                            "timestamp_unix",
                            DeepAssistantAndMigrationsConstants.DEFAULT_DETERMINISTIC_UNIX_SECS
                        ),
                        taintedUntrusted = t.optBoolean("tainted_untrusted", false),
                        trustBadge = t.optString("trust_badge", "").takeIf {
                            it.isNotBlank() && !t.isNull("trust_badge")
                        },
                        citations = cites,
                        inferencePosture = posture
                    )
                )
            }
        }
        val persisted = mode == AssistantThreadMode.ENCRYPTED_VAULT
        val approxBytes = if (persisted && turns.isNotEmpty()) {
            turns.sumOf { it.content.toByteArray(StandardCharsets.UTF_8).size.toLong() + 96L }
        } else {
            0L
        }
        return AssistantThreadState(
            schemaVersion = obj.optInt(
                "schema_version",
                DeepAssistantAndMigrationsConstants.ASSISTANT_THREAD_SCHEMA_VERSION
            ),
            threadId = obj.optString("thread_id", DeepAssistantAndMigrationsConstants.DEFAULT_ENCRYPTED_THREAD_ID),
            mode = mode,
            activeAppId = obj.optString("active_app_id", "").takeIf { it.isNotBlank() && !obj.isNull("active_app_id") },
            activeWorkspaceId = obj.optString("active_workspace_id", "").takeIf {
                it.isNotBlank() && !obj.isNull("active_workspace_id")
            },
            scopeId = obj.optString("scope_id", "").takeIf { it.isNotBlank() && !obj.isNull("scope_id") },
            createdAtUnix = obj.optLong(
                "created_at_unix",
                DeepAssistantAndMigrationsConstants.DEFAULT_DETERMINISTIC_UNIX_SECS
            ),
            updatedAtUnix = obj.optLong(
                "updated_at_unix",
                DeepAssistantAndMigrationsConstants.DEFAULT_DETERMINISTIC_UNIX_SECS
            ),
            turns = turns,
            persistedToVault = persisted,
            diskBytesWritten = approxBytes
        )
    }

    fun parseAssistantThreadResponse(rawJson: String): AssistantThreadBridgeResult {
        val root = JSONObject(rawJson)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_assistant_thread_json failed"))
        }
        val threadsArr = root.optJSONArray("threads") ?: JSONArray()
        val summaries = buildList {
            for (i in 0 until threadsArr.length()) {
                val s = threadsArr.optJSONObject(i) ?: continue
                add(
                    AssistantThreadSummaryBridgeModel(
                        threadId = s.optString("thread_id", ""),
                        mode = parseThreadMode(s.optString("mode", "encrypted_vault")),
                        schemaVersion = s.optInt("schema_version", 1),
                        turnCount = s.optInt("turn_count", 0),
                        createdAtUnix = s.optLong("created_at_unix", 0L),
                        updatedAtUnix = s.optLong("updated_at_unix", 0L),
                        activeAppId = s.optString("active_app_id", "").takeIf {
                            it.isNotBlank() && !s.isNull("active_app_id")
                        },
                        activeWorkspaceId = s.optString("active_workspace_id", "").takeIf {
                            it.isNotBlank() && !s.isNull("active_workspace_id")
                        },
                        scopeId = s.optString("scope_id", "").takeIf { it.isNotBlank() && !s.isNull("scope_id") },
                        persistedToVault = s.optBoolean("persisted_to_vault", false)
                    )
                )
            }
        }
        val fullThread = root.optJSONObject("thread")?.let(::parseThreadState)
        return AssistantThreadBridgeResult(
            ok = root.optBoolean("ok", true),
            op = root.optString("op", "list"),
            threads = summaries,
            thread = fullThread,
            deleted = root.optBoolean("deleted", false),
            cloudEgressBytes = root.optLong("cloud_egress_bytes", 0L)
        )
    }

    fun parseAssistantBurnReceipt(rawJson: String): AssistantBurnReceipt {
        val root = JSONObject(rawJson)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            throw IllegalStateException(root.optString("error", "sw_mobile_assistant_burn_thread_json failed"))
        }
        return AssistantBurnReceipt(
            ok = root.optBoolean("ok", true),
            threadId = root.optString("thread_id", "").takeIf { it.isNotBlank() && !root.isNull("thread_id") },
            burned = root.optBoolean("burned", true),
            burnedThreads = root.optInt("burned_threads", 0),
            ramTurnsZeroized = root.optInt("ram_turns_zeroized", 0),
            vaultFileWiped = root.optBoolean("vault_file_wiped", false),
            kvZeroized = root.optBoolean("kv_zeroized", true),
            cloudEgressBytes = root.optLong("cloud_egress_bytes", 0L)
        )
    }

    fun parseAssistantTurnOutcome(
        rawJson: String,
        request: AssistantTurnRequest,
        session: DeepAssistantSessionState
    ): AssistantTurnOutcome {
        val root = JSONObject(rawJson)
        // Boundary/validation errors return {"ok": false, "error": "..."} without best_intentions
        if (!root.optBoolean("ok", true) && !root.has("best_intentions")) {
            val errMsg = root.optString("error", "Deep Assistant turn rejected")
            val lower = errMsg.lowercase(Locale.US)
            val typedErr = when {
                lower.contains("empty") -> AssistantTurnError.EmptyPrompt
                lower.contains("maximum allowed size") || lower.contains("exceeds") ->
                    AssistantTurnError.PromptTooLarge(
                        bytes = request.prompt.toByteArray(StandardCharsets.UTF_8).size,
                        maxBytes = DeepAssistantAndMigrationsConstants.MAX_ASSISTANT_PROMPT_BYTES
                    )
                lower.contains("ephemeral") -> AssistantTurnError.EphemeralPersistenceForbidden(request.threadId)
                lower.contains("shadow") || lower.contains("already exists in") ->
                    AssistantTurnError.ThreadShadowingForbidden(
                        threadId = request.threadId,
                        existingMode = if (request.mode == AssistantThreadMode.BURNABLE) {
                            AssistantThreadMode.ENCRYPTED_VAULT
                        } else {
                            AssistantThreadMode.BURNABLE
                        },
                        requestedMode = request.mode
                    )
                else -> AssistantTurnError.InvalidScopeId("thread_id", request.threadId)
            }
            return AssistantTurnOutcome.Rejected(error = typedErr, message = errMsg)
        }

        val ok = root.optBoolean("ok", false)
        val threadId = root.optString("thread_id", request.threadId)
        val mode = parseThreadMode(root.optString("mode", request.mode.wireValue))
        val turnIndex = root.optLong("turn_index", 0L)
        val reply = root.optString("reply", "")
        val posture = if (root.optString("inference_mode", "").equals("neural_live", ignoreCase = true)) {
            AssistantInferencePosture.NEURAL_LIVE
        } else {
            AssistantInferencePosture.DETERMINISTIC_FALLBACK
        }
        val gvObj = root.optJSONObject("grounded_verification")
        val trustBadge = gvObj?.optString("trust_badge", "")?.takeIf { it.isNotBlank() }
            ?: root.optString("trust_badge", DeepAssistantAndMigrationsConstants.TRUST_BADGE_NO_EVIDENCE_FOUND)

        val biObj = root.optJSONObject("best_intentions") ?: JSONObject()
        val biRisk = parseRiskLevel(biObj.optString("risk_level", "low"))
        val flagsArr = biObj.optJSONArray("flags") ?: JSONArray()
        val biFlags = buildList {
            for (i in 0 until flagsArr.length()) {
                parseBestIntentionsCategory(flagsArr.optString(i, ""))?.let(::add)
            }
        }.ifEmpty { listOf(BestIntentionsCategory.GOAL_ALIGNED) }

        val escObj = biObj.optJSONObject("urgent_escalation")
        val escalation = escObj?.let { eo ->
            val gArr = eo.optJSONArray("guidance") ?: JSONArray()
            val steps = buildList {
                for (i in 0 until gArr.length()) {
                    val s = gArr.optString(i, "").trim()
                    if (s.isNotEmpty()) add(s)
                }
            }
            UrgentEscalationBanner(
                triggered = eo.optBoolean("triggered", steps.isNotEmpty()),
                banner = eo.optString("banner", "Urgent Safety Escalation"),
                guidance = steps
            )
        }
        val bestIntentions = BestIntentionsAssessment(
            aligned = biObj.optBoolean("aligned", ok),
            blocked = biObj.optBoolean("blocked", !ok),
            requiresExplicitConfirmation = biObj.optBoolean("requires_explicit_confirmation", false),
            confirmationReason = biObj.optString("confirmation_reason", "").takeIf {
                it.isNotBlank() && !biObj.isNull("confirmation_reason")
            },
            riskLevel = biRisk,
            flags = biFlags,
            nonAdvisoryNotice = biObj.optString("non_advisory_notice", "").takeIf {
                it.isNotBlank() && !biObj.isNull("non_advisory_notice")
            },
            urgentEscalation = escalation,
            antiManipulationNote = biObj.optString("anti_manipulation_note", "").takeIf {
                it.isNotBlank() && !biObj.isNull("anti_manipulation_note")
            },
            safeAlternative = biObj.optString("safe_alternative", "").takeIf {
                it.isNotBlank() && !biObj.isNull("safe_alternative")
            }
        )

        val prObj = root.optJSONObject("policy_report") ?: JSONObject()
        val decNode = prObj.opt("decision")
        val (decKind, decRisk) = when (decNode) {
            is JSONObject -> {
                val tag = decNode.optString("decision", "allow_sandbox").lowercase(Locale.US)
                val kind = SafePolicyDecisionKind.entries.firstOrNull { it.wireValue == tag }
                    ?: SafePolicyDecisionKind.ALLOW_SANDBOX
                val risk = if (decNode.has("risk_level")) {
                    parseRiskLevel(decNode.optString("risk_level", biRisk.wireValue))
                } else {
                    biRisk
                }
                kind to risk
            }
            is String -> {
                val kind = SafePolicyDecisionKind.entries.firstOrNull {
                    it.wireValue.equals(decNode, ignoreCase = true)
                } ?: SafePolicyDecisionKind.ALLOW_SANDBOX
                kind to biRisk
            }
            else -> SafePolicyDecisionKind.ALLOW_SANDBOX to biRisk
        }
        val policySummary = SacredSpacePolicySummary(
            decision = decKind,
            riskLevel = decRisk,
            sandboxAllowed = prObj.optBoolean("sandbox_allowed", !bestIntentions.blocked),
            policyRationale = prObj.optString("policy_rationale", "Evaluated by live Rust Sacred-Space policy gate."),
            safeSandboxAlternative = prObj.optString("safe_sandbox_alternative", "").takeIf {
                it.isNotBlank() && !prObj.isNull("safe_sandbox_alternative")
            },
            cloudEgressBytes = prObj.optLong("cloud_egress_bytes", 0L)
        )

        val cbObj = root.optJSONObject("context_budget") ?: JSONObject()
        val zoneStr = cbObj.optString("zone", "lfm3_sweet_spot")
        val zone = AssistantContextBudgetZone.entries.firstOrNull {
            it.wireValue.equals(zoneStr, ignoreCase = true)
        } ?: AssistantContextBudgetZone.LFM3_SWEET_SPOT
        val taintStr = cbObj.optString("combined_taint", "trusted")
        val taint = if (taintStr.equals("untrusted", ignoreCase = true)) {
            AssistantTaintLevel.UNTRUSTED
        } else {
            AssistantTaintLevel.TRUSTED
        }
        val srcArr = cbObj.optJSONArray("included_sources") ?: JSONArray()
        val sources = buildList {
            for (i in 0 until srcArr.length()) {
                val s = srcArr.optString(i, "").trim()
                if (s.isNotEmpty()) add(s)
            }
        }
        val sweetSpotTok = cbObj.optInt(
            "sweet_spot_tokens",
            DeepAssistantAndMigrationsConstants.WORKING_MEMORY_LFM3_SWEET_SPOT_TOKENS
        )
        val usedTok = cbObj.optInt("used_tokens", 0)
        val contextBudget = MeasuredContextSummary(
            sweetSpotTokens = sweetSpotTok,
            globalCeilingTokens = cbObj.optInt(
                "global_ceiling_tokens",
                DeepAssistantAndMigrationsConstants.WORKING_MEMORY_GLOBAL_CEILING_TOKENS
            ),
            usedTokens = usedTok,
            zone = zone,
            withinLfm3SweetSpot = cbObj.optBoolean("within_lfm3_sweet_spot", usedTok <= sweetSpotTok),
            combinedTaint = taint,
            includedSources = sources,
            excludedUntrustedBlocks = cbObj.optInt("excluded_untrusted_blocks", 0),
            excludedEphemeralSources = cbObj.optInt("excluded_ephemeral_sources", 0),
            excludedDeniedSecrets = cbObj.optInt("excluded_denied_secrets", 0),
            prefWireTag = cbObj.optString("pref_wire_tag", session.prefWireTag)
        )

        val citesArr = root.optJSONArray("citations") ?: JSONArray()
        val citations = buildList {
            for (i in 0 until citesArr.length()) {
                val c = citesArr.optJSONObject(i) ?: continue
                add(
                    AssistantCitation(
                        citeId = c.optString("cite_id", "c${i + 1}"),
                        virtualPath = c.optString("virtual_path", ""),
                        lineOrPage = c.optString("line_or_page", ""),
                        excerpt = c.optString("excerpt", ""),
                        untrusted = c.optBoolean("untrusted", false)
                    )
                )
            }
        }

        val jepaArr = root.optJSONArray("jepa_suggestions") ?: JSONArray()
        val jepaChips = buildList {
            for (i in 0 until jepaArr.length()) {
                when (val item = jepaArr.opt(i)) {
                    is JSONObject -> {
                        val label = item.optString("voice_prompt", "").ifBlank {
                            item.optString("chip_label", "")
                        }.trim()
                        if (label.isNotEmpty()) add(label)
                    }
                    is String -> if (item.isNotBlank()) add(item.trim())
                }
            }
        }

        val permGuideCards = root.optJSONObject("permission_guide")?.let { pgObj ->
            val wrapped = JSONObject().put("ok", true).put("guide", pgObj).toString()
            runCatching {
                parsePermissionGuideEntries(wrapped, isSeekerDevice = false, airGapLocked = true)
            }.getOrDefault(emptyList())
        }.orEmpty()

        val toolsDisabled = root.optBoolean("tools_disabled", bestIntentions.blocked)
        val persistedToVault = root.optBoolean(
            "persisted_to_vault",
            !bestIntentions.blocked && mode == AssistantThreadMode.ENCRYPTED_VAULT
        )
        val cloudEgress = root.optLong("cloud_egress_bytes", 0L)
        val diskBytes = if (persistedToVault) {
            (request.prompt.toByteArray(StandardCharsets.UTF_8).size +
                reply.toByteArray(StandardCharsets.UTF_8).size + 192).toLong()
        } else {
            0L
        }

        val stageTrace = listOf(
            AssistantStageTrace(
                stage = AssistantPipelineStage.INGRESS_FIREWALL,
                passed = true,
                summary = if (toolsDisabled && !bestIntentions.blocked) {
                    "Untrusted input isolated (tools_disabled=true)."
                } else {
                    "Validated scope & UTF-8 bounds via Rust FFI."
                }
            ),
            AssistantStageTrace(
                stage = AssistantPipelineStage.SACRED_SPACE_POLICY,
                passed = policySummary.decision != SafePolicyDecisionKind.BLOCK_DESTRUCTIVE &&
                    policySummary.decision != SafePolicyDecisionKind.BLOCK_CLOUD_EGRESS,
                summary = "${policySummary.decision.displayLabel} (${policySummary.riskLevel.displayLabel})."
            ),
            AssistantStageTrace(
                stage = AssistantPipelineStage.BEST_INTENTIONS,
                passed = !bestIntentions.blocked,
                summary = biFlags.joinToString(", ") { it.plainLabel }
            ),
            AssistantStageTrace(
                stage = AssistantPipelineStage.MEASURED_CONTEXT,
                passed = contextBudget.withinLfm3SweetSpot,
                summary = "${contextBudget.usedTokens} / ${contextBudget.sweetSpotTokens} tok (${contextBudget.zone.badgeLabel})."
            ),
            AssistantStageTrace(
                stage = AssistantPipelineStage.INTENT_ROUTING_SYNTHESIS,
                passed = !bestIntentions.blocked,
                summary = posture.badgeLabel
            ),
            AssistantStageTrace(
                stage = AssistantPipelineStage.GROUNDING_VERIFICATION,
                passed = !bestIntentions.blocked,
                summary = "Badge: $trustBadge (${citations.size} local citation(s))."
            ),
            AssistantStageTrace(
                stage = AssistantPipelineStage.THREAD_STORAGE_ISOLATION,
                passed = true,
                summary = if (mode == AssistantThreadMode.BURNABLE) {
                    "Burnable RAM-only store (0 B disk)."
                } else if (persistedToVault) {
                    "Encrypted SWMV v1 thread persisted."
                } else {
                    "Blocked turn left vault untouched (0 B disk)."
                }
            ),
            AssistantStageTrace(
                stage = AssistantPipelineStage.ENVELOPE_RETURN,
                passed = cloudEgress == 0L,
                summary = "Zero-egress envelope verified (${cloudEgress} B cloud)."
            )
        )

        val envelope = AssistantResponseEnvelope(
            ok = ok,
            threadId = threadId,
            mode = mode,
            turnIndex = turnIndex,
            reply = reply,
            inferencePosture = posture,
            trustBadge = trustBadge,
            policyReport = policySummary,
            bestIntentions = bestIntentions,
            stageTrace = stageTrace,
            citations = citations,
            permissionGuideCards = permGuideCards,
            jepaSuggestions = jepaChips,
            contextBudget = contextBudget,
            toolsDisabled = toolsDisabled,
            persistedToVault = persistedToVault,
            diskBytesWritten = diskBytes,
            cloudEgressBytes = cloudEgress
        )

        val updatedSession = if (bestIntentions.blocked) {
            session.copy(
                activeMode = mode,
                lastEnvelope = envelope,
                lastError = null,
                cloudEgressBytes = cloudEgress
            )
        } else {
            val existing = when (mode) {
                AssistantThreadMode.ENCRYPTED_VAULT -> session.encryptedThreads[threadId]
                AssistantThreadMode.BURNABLE -> session.burnableThreads[threadId]
            }
            val prevTurns = existing?.turns.orEmpty()
            val userIdx = (prevTurns.lastOrNull()?.turnIndex ?: 0L) + 1L
            val assistantIdx = if (turnIndex > userIdx) turnIndex else userIdx + 1L
            val nextTurns = prevTurns + listOf(
                AssistantTurnRecord(
                    turnIndex = userIdx,
                    role = AssistantTurnRole.USER,
                    content = request.prompt,
                    timestampUnix = request.nowUnix,
                    taintedUntrusted = toolsDisabled
                ),
                AssistantTurnRecord(
                    turnIndex = assistantIdx,
                    role = AssistantTurnRole.ASSISTANT,
                    content = reply,
                    timestampUnix = request.nowUnix,
                    trustBadge = trustBadge,
                    citations = citations.map { it.citeId },
                    inferencePosture = posture
                )
            )
            val nextThread = AssistantThreadState(
                threadId = threadId,
                mode = mode,
                activeAppId = request.activeAppId,
                activeWorkspaceId = request.activeWorkspaceId,
                scopeId = request.scopeId,
                createdAtUnix = existing?.createdAtUnix ?: request.nowUnix,
                updatedAtUnix = request.nowUnix,
                turns = nextTurns,
                persistedToVault = persistedToVault,
                diskBytesWritten = if (mode == AssistantThreadMode.BURNABLE) {
                    0L
                } else {
                    (existing?.diskBytesWritten ?: 0L) + diskBytes
                }
            )
            when (mode) {
                AssistantThreadMode.ENCRYPTED_VAULT -> session.copy(
                    activeMode = mode,
                    activeEncryptedThreadId = threadId,
                    encryptedThreads = session.encryptedThreads + (threadId to nextThread),
                    lastEnvelope = envelope,
                    lastError = null,
                    cloudEgressBytes = cloudEgress
                )
                AssistantThreadMode.BURNABLE -> session.copy(
                    activeMode = mode,
                    activeBurnableThreadId = threadId,
                    burnableThreads = session.burnableThreads + (threadId to nextThread),
                    lastEnvelope = envelope,
                    lastError = null,
                    cloudEgressBytes = cloudEgress
                )
            }
        }
        return AssistantTurnOutcome.Success(envelope = envelope, updatedSession = updatedSession)
    }
}

