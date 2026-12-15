package design.selfware.substrate.bridge

import android.content.Context
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.io.File
import java.util.concurrent.locks.ReentrantLock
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

    /** Maps to `sw_mobile_destroy(SwMobileHandle* handle)`. */
    @JvmStatic
    external fun nativeDestroy(handle: Long)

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
    private var activePersonaFallback: PersonaId = SelfwarePersonaFallback.DEFAULT_PERSONA
    private var modelsLoadedAttempted: Boolean = false
    private var lastLoadedModelsDir: File = modelsDir

    @Volatile
    var vaultWipedPendingReinit: Boolean = false
        private set

    var strongBoxBacked: Boolean
        private set

    init {
        modelsDir.mkdirs()
        vaultDir.mkdirs()

        check(SelfwareCoreJni.isLoaded) {
            "Native Rust core libselfware_mobile.so is not loaded: ${SelfwareCoreJni.loadError}"
        }

        val provisioned = keystoreManager.loadOrCreateVaultKey32()
        strongBoxBacked = provisioned.strongBoxBacked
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

    fun onLifecycleEvent(event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        lock.withLock {
            if (handle != 0L) {
                SelfwareCoreJni.nativeOnLifecycleEvent(handle, event.wireValue.toInt())
            }
        }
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
            if (handle != 0L) {
                SelfwareCoreJni.nativeDestroy(handle)
            }
            handle = nextHandle
            strongBoxBacked = provisioned.strongBoxBacked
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
        lock.withLock {
            if (handle != 0L) {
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
