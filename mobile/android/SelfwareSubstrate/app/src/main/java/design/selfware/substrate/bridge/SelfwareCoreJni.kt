package design.selfware.substrate.bridge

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

    /** Maps to `sw_mobile_destroy(SwMobileHandle* handle)`. */
    @JvmStatic
    external fun nativeDestroy(handle: Long)
}

/**
 * Thread-safe high-level Kotlin client managing the lifetime of a native `SwMobileHandle*`.
 */
class SelfwareSubstrateClient(
    val modelsDir: File,
    val vaultDir: File,
    keystoreManager: StrongBoxKeystoreManager,
    val privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
    val maxContext: Int = 4096,
    val kvPrecision: KvPrecision = KvPrecision.ROTATED_Q4_0
) : Closeable {

    private val lock = ReentrantLock()
    private var handle: Long = 0L

    val strongBoxBacked: Boolean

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
    ): VoiceCommandResult = withHandle { h ->
        val callback = onToken?.let { cb -> TokenStreamCallback { token -> cb(token) } }
        val json = SelfwareCoreJni.nativeVoiceCommand(
            handle = h,
            transcriptUtf8 = transcript,
            activeAppIdUtf8 = activeAppId?.takeIf { it.isNotEmpty() },
            callback = callback
        ) ?: error("sw_mobile_voice_command returned null")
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
    ): ActionDispatchResult = withHandle { h ->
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
    ): MicroAppBundle = withHandle { h ->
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

    fun rollbackMicroApp(appId: String, targetVersion: Long = 0L): MicroAppBundle = withHandle { h ->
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

    override fun close() {
        lock.withLock {
            if (handle != 0L) {
                SelfwareCoreJni.nativeDestroy(handle)
                handle = 0L
            }
        }
    }

    private inline fun <T> withHandle(block: (Long) -> T): T = lock.withLock {
        check(handle != 0L) { "SelfwareSubstrateClient handle is already closed." }
        block(handle)
    }
}
