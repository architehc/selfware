package design.selfware.substrate.bridge

import android.content.Context
import android.os.Looper
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.io.File
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.URI
import java.net.URL
import java.net.URLDecoder
import java.nio.ByteBuffer
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.util.Locale
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.ReentrantLock
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlin.concurrent.withLock

/**
 * Callback interface invoked from native Rust `sw_mobile_build_or_edit_micro_app` and
 * `sw_mobile_voice_command` for each streamed UTF-8 token. Return `false` to cancel generation early.
 */
fun interface TokenStreamCallback {
    fun onToken(tokenUtf8: String): Boolean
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
    ): Boolean = notifyLifecycleUrgent(
        handle = handle,
        lifecycleCode = event.wireValue.toInt().coerceIn(0, 3),
        thermalCode = thermalLevel.wireValue.toInt().coerceIn(0, 3)
    )

    /**
     * Parses and validates a `selfware://mesh/pair?...` URI against RFC 6238 TOTP, SHA-256 public-key
     * fingerprint, and [SovereignLanChannelValidator] syntactic + DNS-resolved IP pinning (`P0 #4`).
     */
    fun meshParsePairingUri(
        uri: String,
        unixMs: Long = 0L,
        dnsResolver: (String) -> Array<InetAddress> = SovereignLanChannelValidator.defaultDnsResolver
    ): MeshParsedPairingUri {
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
        val rawEp = params["ep"] ?: params["endpoint"] ?: error("Missing 'ep'")
        val ep = URLDecoder.decode(rawEp, StandardCharsets.UTF_8.name()).trimEnd('/')

        val pinned = SovereignLanChannelValidator.resolveAndPinEndpoint(ep, dnsResolver)

        val pkHex = (params["pk"] ?: error("Missing 'pk'")).lowercase(Locale.US)
        val secHex = params["sec"] ?: error("Missing 'sec'")
        val fpHex = (params["fp"] ?: error("Missing 'fp'")).lowercase(Locale.US)
        val pkBytes = SovereignLanChannelValidator.decodeHexExact(pkHex, 32)
        val secBytes = SovereignLanChannelValidator.decodeHex(secHex)
        require(secBytes.size in 16..64 && secBytes.any { it.toInt() != 0 }) { "Invalid pairing secret" }
        val fullFp = SovereignLanChannelValidator.sha256Hex(pkBytes)
        require(fpHex.length in 16..64 && fullFp.startsWith(fpHex)) {
            "Public key SHA-256 fingerprint mismatch"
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
            privacyTier = if (pinned.isLoopback) "sovereign_loopback" else "private_lan_compute",
            totpCode = totp,
            timestampMs = effectiveMs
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
 * Thread-safe high-level Kotlin client managing the lifetime of a native `SwMobileHandle*`.
 */
class SelfwareSubstrateClient(
    val modelsDir: File,
    val vaultDir: File,
    private val keystoreManager: StrongBoxKeystoreManager,
    val privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
    val maxContext: Int = 4096,
    val kvPrecision: KvPrecision = KvPrecision.ROTATED_Q4_0
) : Closeable {

    private val lock = ReentrantLock()
    private var handle: Long = 0L

    @Volatile
    private var urgentRawHandle: Long = 0L

    private var activePersonaFallback: PersonaId = SelfwarePersonaFallback.DEFAULT_PERSONA
    private var modelsLoadedAttempted: Boolean = false
    private var lastLoadedModelsDir: File = modelsDir

    @Volatile
    var vaultWipedPendingReinit: Boolean = false
        private set

    var strongBoxBacked: Boolean
        private set

    var keyProvenance: StrongBoxKeystoreManager.KeyProvenance
        private set

    var keystoreSecurityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel
        private set

    init {
        modelsDir.mkdirs()
        vaultDir.mkdirs()

        check(SelfwareCoreJni.isLoaded) {
            "Native Rust core libselfware_mobile.so is not loaded: ${SelfwareCoreJni.loadError}"
        }

        val provisioned = keystoreManager.loadOrCreateVaultKey32()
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
            check(handle != 0L) { "sw_mobile_init returned null handle (0)." }
            urgentRawHandle = handle
            AirGapTransferPolicyController.global.registerNativeHandle(handle)
        } finally {
            // Immediately scrub transient key bytes from JVM heap.
            provisioned.zeroize()
        }
    }

    fun probeDevice(): DeviceProbeReport = withHandle { h ->
        val json = SelfwareCoreJni.nativeProbeDeviceJson(h)
            ?: error("sw_mobile_probe_device_json returned null")
        SelfwareJsonParser.parseDeviceProbeReport(json)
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

    /** Runs the full on-device Voice Morph loop via `sw_mobile_voice_command`. */
    fun voiceCommand(
        transcript: String,
        activeAppId: String? = null,
        onToken: ((String) -> Boolean)? = null
    ): VoiceCommandResult = voiceCommandWithContext(
        transcript = transcript,
        activeAppId = activeAppId,
        activeWorkspaceId = null,
        uxContextJson = null,
        visionDigestJson = null,
        onToken = onToken
    )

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
        val callback = onToken?.let { cb -> TokenStreamCallback { token -> cb(token) } }
        val json = SelfwareCoreJni.nativeVoiceCommandWithContext(
            handle = h,
            transcriptUtf8 = transcript,
            activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
            activeWsIdUtf8 = activeWorkspaceId?.takeIf { it.isNotEmpty() },
            uxContextJsonUtf8 = uxContextJson?.takeIf { it.isNotEmpty() },
            visionDigestJsonUtf8 = visionDigestJson?.takeIf { it.isNotEmpty() },
            callback = callback
        ) ?: error("sw_mobile_voice_command_with_context returned null")
        val result = SelfwareJsonParser.parseVoiceCommandResult(json)
        if (!result.ok && !result.error.isNullOrEmpty()) {
            throw IllegalStateException(result.error)
        }
        result
    }

    /** Dispatches an interactive widget action via `sw_mobile_dispatch_action` and returns live `RenderedAppState`. */
    fun dispatchAction(
        appId: String,
        actionId: String,
        inputs: Map<String, Any?> = emptyMap(),
        searchQuery: String? = null,
        activeTab: String? = null
    ): ActionDispatchResult = ensureVaultProvisionedForWriteLocked(
        isSuccess = { it.ok }
    ) { h ->
        val payloadJson = SelfwareJsonParser.encodeActionPayload(
            actionId = actionId,
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        )
        val json = SelfwareCoreJni.nativeDispatchAction(h, appId, payloadJson)
            ?: error("sw_mobile_dispatch_action returned null")
        val result = SelfwareJsonParser.parseActionDispatchResult(json)
        if (!result.ok && !result.error.isNullOrEmpty()) {
            throw IllegalStateException(result.error)
        }
        result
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
        val json = SelfwareCoreJni.nativeBuildOrEditMicroApp(
            handle = h,
            promptUtf8 = voiceInstruction,
            targetAppIdUtf8 = appId.ifEmpty { null },
            neuralBundleJsonUtf8 = null,
            callback = TokenStreamCallback { token -> onToken(token) }
        ) ?: error("sw_mobile_build_or_edit_micro_app returned null")
        SelfwareJsonParser.parseMicroAppBundle(json)
    }

    fun listMicroApps(): List<MicroAppBundle> = withHandle { h ->
        val json = SelfwareCoreJni.nativeListMicroAppsJson(h)
            ?: error("sw_mobile_list_micro_apps_json returned null")
        val summaries = SelfwareJsonParser.parseMicroAppList(json)
        summaries.map { summary ->
            if (summary.ui.id.startsWith("placeholder-")) {
                runCatching {
                    val detailJson = SelfwareCoreJni.nativeGetMicroAppJson(h, summary.appId)
                    if (detailJson != null) SelfwareJsonParser.parseMicroAppBundle(detailJson) else summary
                }.getOrDefault(summary)
            } else {
                summary
            }
        }
    }

    fun getMicroApp(appId: String): MicroAppBundle = withHandle { h ->
        val json = SelfwareCoreJni.nativeGetMicroAppJson(h, appId)
            ?: error("sw_mobile_get_micro_app_json returned null")
        SelfwareJsonParser.parseMicroAppBundle(json)
    }

    fun rollbackMicroApp(appId: String, targetVersion: Long = 0L): MicroAppBundle =
        ensureVaultProvisionedForWriteLocked { h ->
            val json = SelfwareCoreJni.nativeRollbackMicroApp(h, appId, targetVersion)
                ?: error("sw_mobile_rollback_micro_app returned null")
            SelfwareJsonParser.parseMicroAppBundle(json)
        }

    fun privacyLedger(): PrivacyLedger = withHandle { h ->
        val json = SelfwareCoreJni.nativePrivacyLedgerJson(h)
            ?: error("sw_mobile_privacy_ledger_json returned null")
        SelfwareJsonParser.parsePrivacyLedger(json)
    }

    /** Fail-closed privacy ledger snapshot decode (`P1 #8`): missing mandatory fields yield `UnknownBlocked`. */
    fun privacyLedgerFailClosed(): PrivacyDecodeState = withHandle { h ->
        val json = SelfwareCoreJni.nativePrivacyLedgerJson(h)
        StrictPrivacySnapshotParser.parseFailClosed(json)
    }

    /** Lock-free cancellation of an active long-running native operation (`P1 #5`). */
    fun cancelActiveOperation(): Boolean {
        val h = urgentRawHandle
        return if (h != 0L) SelfwareCoreJni.cancelActiveOperation(h) else false
    }

    /** Lock-free urgent lifecycle / thermal pressure notification bypassing the client mutex (`P1 #5`). */
    fun notifyLifecycleUrgent(
        event: MobileLifecycleEvent,
        thermalLevel: MobileThermalLevel
    ): Boolean {
        val h = urgentRawHandle
        return if (h != 0L) SelfwareCoreJni.notifyLifecycleUrgent(h, event, thermalLevel) else false
    }

    fun onLifecycleEvent(event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        notifyLifecycleUrgent(event, thermalLevel)
        if (lock.tryLock()) {
            try {
                if (handle != 0L) {
                    SelfwareCoreJni.nativeOnLifecycleEvent(handle, event.wireValue.toInt())
                }
            } finally {
                lock.unlock()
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
            keystoreManager.deleteSocialByoToken()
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
    fun wipeAllHealthRecords(): HealthWipeResult = withHandle { h ->
        val raw = SelfwareCoreJni.nativeHealthWipeAllJson(h)
            ?: error("sw_mobile_health_wipe_all_json returned null")
        val parsed = HealthJsonParser.parseWipeResult(raw)
        val platformKeyDeleted = if (parsed.ok && parsed.requiresPlatformKeyDelete) {
            keystoreManager.deleteAllHardwareKeys()
        } else {
            false
        }
        if (parsed.ok && parsed.keyZeroized) {
            vaultWipedPendingReinit = true
        }
        parsed.copy(platformKeyDeleted = platformKeyDeleted)
    }

    /**
     * Atomically re-provisions a persisted Android StrongBox/TEE vault key and recreates the
     * native `SwMobileHandle` bound to that exact 32-byte key after a cryptographic panic-wipe.
     */
    fun reinitializeAfterWipe(
        vaultDir: File = this.vaultDir,
        modelsDir: File = this.modelsDir
    ): Boolean = lock.withLock {
        reinitializeAfterWipeLocked(vaultDir = vaultDir, modelsDir = modelsDir)
    }

    private fun reinitializeAfterWipeLocked(
        vaultDir: File = this.vaultDir,
        modelsDir: File = this.modelsDir
    ): Boolean {
        modelsDir.mkdirs()
        vaultDir.mkdirs()

        val provisioned = keystoreManager.loadOrCreateVaultKey32()
        try {
            require(provisioned.key32.size == StrongBoxKeystoreManager.VAULT_KEY_BYTES) {
                "Vault key must be 32 bytes."
            }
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
        runCatching { keystoreManager.deleteVaultKey() }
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

    /** Export offline user-held BIP-350 Bech32m recovery key (`swpq1...`, `0 B` cloud escrow). */
    fun exportPqRecoveryKey(): JSONObject = withHandle { h ->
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

    /** 1-tap cryptographic key shred of local PQ identity, Social Airlock, and optional AndroidKeyStore keys. */
    fun shredPqIdentity(alsoDeleteHardwareKeys: Boolean = false): JSONObject = withHandle { h ->
        val raw = SelfwareCoreJni.nativePqShredIdentityJson(h)
            ?: error("sw_mobile_pq_shred_identity_json returned null")
        val obj = JSONObject(raw)
        if (alsoDeleteHardwareKeys) {
            obj.put("platform_hardware_keys_deleted", keystoreManager.deleteAllHardwareKeys())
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

    /** Install a built-in v1 default phone app scaffold into the encrypted vault. */
    fun installDefaultAppScaffoldJson(
        scaffoldId: String,
        seedDemoData: Boolean = true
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

    /** Split the device's `R_pq` sovereign identity into `M`-of-`N` `swpqs1...` Shamir shares (`0 B` egress). */
    fun pqSplitShamirJson(thresholdM: Int, totalN: Int): JSONObject = withHandle { h ->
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
        return JSONObject(raw)
    }

    override fun close() {
        val hToCancel = urgentRawHandle
        if (hToCancel != 0L) {
            SelfwareCoreJni.cancelActiveOperation(hToCancel)
        }
        lock.withLock {
            if (handle != 0L) {
                AirGapTransferPolicyController.global.unregisterNativeHandle(handle)
                urgentRawHandle = 0L
                SelfwareCoreJni.nativeDestroy(handle)
                handle = 0L
            }
            vaultWipedPendingReinit = false
            modelsLoadedAttempted = false
            lastLoadedModelsDir = modelsDir
        }
    }

    private inline fun <T> ensureVaultProvisionedForWriteLocked(
        shouldProvision: Boolean = true,
        isSuccess: (T) -> Boolean = { true },
        block: (Long) -> T
    ): T = lock.withLock {
        check(handle != 0L) { "SelfwareSubstrateClient handle is already closed." }
        val needsLazyProvision = shouldProvision && vaultWipedPendingReinit
        if (needsLazyProvision) {
            reinitializeAfterWipeLocked()
        }
        try {
            val result = block(handle)
            if (needsLazyProvision && !isSuccess(result)) {
                rollbackWipedReinitLocked()
            }
            result
        } catch (err: Throwable) {
            if (needsLazyProvision) {
                rollbackWipedReinitLocked()
            }
            throw err
        }
    }

    private inline fun <T> withHandle(block: (Long) -> T): T = lock.withLock {
        check(handle != 0L) { "SelfwareSubstrateClient handle is already closed." }
        block(handle)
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
        get() = transfer.isCancelled || !controller.isTransferEpochValid(policyEpoch)

    fun attachConnection(conn: HttpURLConnection) {
        transfer.connection = conn
        if (isCancelled) {
            runCatching { conn.disconnect() }
            throw SecurityException("Transfer '$purpose' aborted by Air-Gap Hard Lock.")
        }
    }

    fun attachJob(job: Job) {
        transfer.job = job
        if (isCancelled) {
            job.cancel(CancellationException("Aborted by Air-Gap Hard Lock"))
            throw SecurityException("Transfer '$purpose' aborted by Air-Gap Hard Lock.")
        }
    }

    fun ensurePermittedOrThrow() {
        if (isCancelled) {
            transfer.cancelNow()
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
        val nextEpoch = policyEpoch.incrementAndGet()
        downloadWindowUnlocked.set(false)
        hardLocked.set(true)

        var cancelledCount = 0
        val snapshot = activeTransfers.entries.toList()
        for ((id, transfer) in snapshot) {
            if (transfer.cancelNow()) {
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
        val pinnedUrl = "$scheme://$pinnedLiteral:$effectivePort$pathWithQuery"
        val hostForHeader = if (isBracketedIpv6) rawHost else lookupHost.lowercase(Locale.US)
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

            // Gate 3: Connect strictly to pinned literal IP URL with redirects disabled.
            val conn = connectionFactory(URL(pinned.pinnedUrl))
            tx.attachConnection(conn)
            conn.instanceFollowRedirects = false
            conn.connectTimeout = connectTimeoutMs
            conn.readTimeout = readTimeoutMs
            conn.requestMethod = cleanMethod
            conn.setRequestProperty("Host", pinned.hostHeader)
            conn.setRequestProperty(HEADER_REQUEST_NONCE, cleanNonce)
            conn.setRequestProperty("Accept", "application/json")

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
