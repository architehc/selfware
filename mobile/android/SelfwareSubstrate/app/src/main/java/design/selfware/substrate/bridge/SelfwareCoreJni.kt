package design.selfware.substrate.bridge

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
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.locks.ReentrantLock
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory
import kotlin.concurrent.withLock
import kotlin.coroutines.Continuation
import kotlin.coroutines.resume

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

    /** Maps to `sw_mobile_voice_command_v2(handle, transcript_utf8, active_app_id_utf8, on_token_v2, user_data)`. */
    @JvmStatic
    external fun nativeVoiceCommandV2(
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

    /** Maps to `sw_mobile_build_widget_action_json(request_json_utf8)`. */
    @JvmStatic
    external fun nativeBuildWidgetActionJson(requestJson: String): String?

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

    /** Maps to `sw_mobile_record_network_outcome(SwMobileHandle* handle, const char* outcome_json_utf8)`. */
    @JvmStatic
    external fun nativeRecordNetworkOutcome(handle: Long, outcomeJson: String): String?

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

    /** Maps to `sw_mobile_destroy(SwMobileHandle* handle)`. */
    @JvmStatic
    external fun nativeDestroy(handle: Long)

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
            } else if (kind == "approve" && (amount < 0L || amount > maxSafe)) {
                findings.add(
                    PreflightFinding(
                        code = "excessive_delegate_allowance",
                        severity = "block",
                        instructionIndex = i,
                        programId = prog.ifEmpty { null },
                        summary = "Blocked excessive SPL token Approve delegate allowance"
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
     */
    fun meshParsePairingUri(uri: String, unixMs: Long = 0L): MeshParsedPairingUri {
        if (isLoaded) {
            val raw = nativeMeshParsePairingUri(uri, unixMs)
                ?: error("sw_mobile_mesh_parse_pairing_uri returned null")
            return SelfwareJsonParser.parseMeshPairingUriReport(raw)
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
        p256SignatureDerHex: String? = null,
        attestationChainDerBase64: List<String> = emptyList(),
        ed25519BiometricPubkeyHex: String? = null,
        ed25519AssertionSigHex: String? = null
    ): MeshApprovalDecisionBundle

    fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger?
}

/**
 * Thread-safe high-level Kotlin client managing the lifetime of a native `SwMobileHandle*`.
 * Uses non-blocking reader refcounting so lock-free `cancelOperation` and lifecycle background/memory
 * notifications never block the Android UI thread behind active GGUF synthesis (`P1 #5`).
 */
class SelfwareSubstrateClient(
    val modelsDir: File,
    val vaultDir: File,
    keystoreManager: StrongBoxKeystoreManager,
    val privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
    val maxContext: Int = 4096,
    val kvPrecision: KvPrecision = KvPrecision.ROTATED_Q4_0
) : Closeable, MeshCoreBridge {

    private val handleLock = ReentrantLock()
    private val handleReleasedCondition = handleLock.newCondition()
    private var handle: Long = 0L
    private var activeCalls: Int = 0
    private var isDestroying: Boolean = false

    private val nextOpSeq = AtomicLong(1L)
    private val activeCallbacks = ConcurrentHashMap<Long, AtomicBoolean>()

    val keystoreSecurityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel
    val keyProvenance: StrongBoxKeystoreManager.KeyProvenance
    val strongBoxBacked: Boolean

    init {
        modelsDir.mkdirs()
        vaultDir.mkdirs()

        check(SelfwareCoreJni.isLoaded) {
            "Native Rust core libselfware_mobile.so is not loaded: ${SelfwareCoreJni.loadError}"
        }

        val provisioned = keystoreManager.loadOrCreateVaultKey32()
        keystoreSecurityLevel = provisioned.securityLevel
        keyProvenance = provisioned.provenance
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

    /**
     * Lock-free cancellation of in-flight native V2 synthesis/voice turns (`operationId == 0L` cancels all active operations).
     */
    override fun cancelOperation(operationId: Long): Int {
        if (operationId <= 0L) {
            activeCallbacks.values.forEach { it.set(true) }
        } else {
            activeCallbacks[operationId]?.set(true)
        }
        val h = tryAcquireHandleOrZero()
        if (h == 0L) return -1
        return try {
            SelfwareCoreJni.nativeCancelOperation(h, operationId.coerceAtLeast(0L))
        } finally {
            releaseHandle()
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

    /** Runs the full cancellable on-device Voice Morph loop via `sw_mobile_voice_command_v2`. */
    fun voiceCommand(
        transcript: String,
        activeAppId: String? = null,
        onToken: ((String) -> Boolean)? = null
    ): VoiceCommandResult = withHandle { h ->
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
    ): ActionDispatchResult = withHandle { h ->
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
        val result = SelfwareJsonParser.parseActionDispatchResult(json)
        if (!result.ok && !result.error.isNullOrEmpty()) {
            throw IllegalStateException(result.error)
        }
        if (result.appId.isNotEmpty() && result.appId != fence.appId) {
            throw IllegalStateException(
                "Action dispatch app_id mismatch: expected '${fence.appId}', got '${result.appId}'"
            )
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
        expectedVersion: Int = 1,
        opGeneration: Long = 1L,
        widgetKind: String? = null
    ): ActionDispatchResult = dispatchFencedWidgetAction(
        fence = WidgetOperationFence(
            opGeneration = opGeneration.coerceAtLeast(1L),
            appId = appId,
            expectedVersion = expectedVersion.coerceAtLeast(1)
        ),
        actionId = actionId,
        widgetKind = widgetKind,
        inputs = inputs,
        searchQuery = searchQuery,
        activeTab = activeTab
    )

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
            SelfwareJsonParser.parseMicroAppBundle(json)
        } finally {
            activeCallbacks.remove(opToken)
        }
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

    /** Records actual socket TX/RX/blocked/paired-ack telemetry via `sw_mobile_record_network_outcome`. */
    override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? = withHandle { h ->
        val json = SelfwareCoreJni.nativeRecordNetworkOutcome(h, outcome.toJsonString())
            ?: error("sw_mobile_record_network_outcome returned null")
        val root = JSONObject(json)
        if (root.has("ok") && !root.optBoolean("ok", true)) {
            val err = root.optString("error", "sw_mobile_record_network_outcome failed")
            val detail = root.optString("detail", "")
            throw IllegalStateException(if (detail.isNotBlank() && detail != err) "$err: $detail" else err)
        }
        if (root.has("ledger") || root.has("privacy_mode") || root.has("cloud_bytes_sent")) {
            SelfwareJsonParser.parsePrivacyLedger(json)
        } else {
            null
        }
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
    ): MeshPairHandshakeBundle = withHandle { h ->
        if (biometricKeyMaterial != null) {
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(biometricKeyMaterial.provenance)
        }
        val payload = JSONObject().apply {
            put("pairing_uri", pairingUri)
            put("device_id", deviceId)
            put("device_name", deviceName)
            put("platform", platform)
            if (timestampMs > 0L) put("timestamp_ms", timestampMs)
            if (biometricKeyMaterial != null) {
                put("biometric_key_algorithm", "p256_ecdsa_sha256")
                put("biometric_p256_pubkey_hex", biometricKeyMaterial.publicKeySec1UncompressedHex)
                put("p256_public_key_hex", biometricKeyMaterial.publicKeySec1UncompressedHex)
                put("biometric_p256_spki_hex", biometricKeyMaterial.publicKeySpkiDerHex)
                put("hardware_attestation_format", "android_keystore_x509_p256_v1")
                put("key_provenance", biometricKeyMaterial.provenance.wireValue)
                put("hardware_backed", biometricKeyMaterial.provenance.allowedForRemoteApprovalRelease)
                put("biometric_modality", biometricKeyMaterial.biometricModality)
                biometricKeyMaterial.attestationRootPubkeyHex?.takeIf { it.isNotBlank() }?.let {
                    put("attestation_root_pubkey_hex", it)
                }
                biometricKeyMaterial.attestationCertSignatureHex?.takeIf { it.isNotBlank() }?.let {
                    put("attestation_cert_signature_hex", it)
                }
                val chainArr = JSONArray()
                biometricKeyMaterial.attestationChainDerBase64.forEach { chainArr.put(it) }
                put("attestation_chain_der_base64", chainArr)
                biometricKeyMaterial.attestationChainDerBase64.firstOrNull()?.let { leafB64 ->
                    val leafBytes = Base64.getDecoder().decode(leafB64)
                    val leafHex = MeshWireValidator.encodeHex(leafBytes)
                    put("hardware_attestation_proof_hex", leafHex)
                    put("biometric_attestation_proof_hex", leafHex)
                }
            }
        }.toString()
        val json = SelfwareCoreJni.nativePairLanNode(h, payload)
            ?: error("sw_mobile_pair_lan_node returned null")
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
                put("biometric_p256_pubkey_hex", p256PublicKeyX963Hex)
                put("p256_public_key_hex", p256PublicKeyX963Hex)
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
        }.toString()
        val json = SelfwareCoreJni.nativeDecideRemoteApproval(h, payload)
            ?: error("sw_mobile_decide_remote_approval returned null")
        SelfwareJsonParser.parseMeshApprovalDecisionBundle(json)
    }

    /**
     * Synchronous lifecycle notification (call from background/IO threads).
     * Cancels active generation immediately on `BACKGROUND` or `MEMORY_WARNING`.
     */
    fun onLifecycleEvent(event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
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

    override fun close() {
        activeCallbacks.values.forEach { it.set(true) }
        val handleToDestroy: Long
        handleLock.withLock {
            if (isDestroying || handle == 0L) return
            isDestroying = true
            val current = handle
            runCatching { SelfwareCoreJni.nativeCancelOperation(current, 0L) }
            while (activeCalls > 0) {
                handleReleasedCondition.await()
            }
            handleToDestroy = handle
            handle = 0L
        }
        if (handleToDestroy != 0L) {
            SelfwareCoreJni.nativeDestroy(handleToDestroy)
        }
    }

    private fun tryAcquireHandleOrZero(): Long = handleLock.withLock {
        if (isDestroying || handle == 0L) return 0L
        activeCalls += 1
        handle
    }

    private fun acquireHandleOrThrow(): Long = handleLock.withLock {
        check(!isDestroying && handle != 0L) { "SelfwareSubstrateClient handle is already closed." }
        activeCalls += 1
        handle
    }

    private fun releaseHandle() {
        handleLock.withLock {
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
    val hardLocked: Boolean = true
)

data class AirGapHttpResponse(
    val statusCode: Int,
    val headers: Map<String, String>,
    val bodyBytes: ByteArray,
    val resolvedIp: String,
    val txBytes: Long,
    val rxBytes: Long
) {
    val bodyUtf8: String
        get() = String(bodyBytes, StandardCharsets.UTF_8)
}

data class PinnedMeshEndpoint(
    val pinnedUrl: URL,
    val originalHost: String,
    val hostHeader: String,
    val resolvedIp: String
)

/**
 * SSLSocketFactory wrapper preserving TLS SNI (`originalHost`) when connecting TCP directly
 * to a verified literal LAN/Tailscale IP address (`P0 #4`).
 */
private class SniPinnedSslSocketFactory(
    private val delegate: SSLSocketFactory,
    private val sniHostname: String
) : SSLSocketFactory() {
    override fun getDefaultCipherSuites(): Array<String> = delegate.defaultCipherSuites
    override fun getSupportedCipherSuites(): Array<String> = delegate.supportedCipherSuites

    override fun createSocket(s: Socket?, host: String?, port: Int, autoClose: Boolean): Socket =
        configureSni(delegate.createSocket(s, sniHostname, port, autoClose))

    override fun createSocket(host: String?, port: Int): Socket =
        configureSni(delegate.createSocket(host, port))

    override fun createSocket(host: String?, port: Int, localHost: InetAddress?, localPort: Int): Socket =
        configureSni(delegate.createSocket(host, port, localHost, localPort))

    override fun createSocket(host: InetAddress?, port: Int): Socket =
        configureSni(delegate.createSocket(host, port))

    override fun createSocket(address: InetAddress?, port: Int, localAddress: InetAddress?, localPort: Int): Socket =
        configureSni(delegate.createSocket(address, port, localAddress, localPort))

    private fun configureSni(socket: Socket): Socket {
        if (socket is SSLSocket && !sniHostname.contains(':') && !isLiteralIpv4Syntax(sniHostname)) {
            runCatching {
                val params: SSLParameters = socket.sslParameters
                params.serverNames = listOf(SNIHostName(sniHostname))
                socket.sslParameters = params
            }
        }
        return socket
    }

    private fun isLiteralIpv4Syntax(host: String): Boolean {
        val parts = host.split('.')
        return parts.size == 4 && parts.all { seg -> seg.isNotEmpty() && seg.all { it in '0'..'9' } }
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
            emitOutcome(
                NetworkSocketOutcome(
                    purpose = "air_gap_hard_lock",
                    url = "selfware://airgap/lock",
                    method = "LOCK",
                    blocked = false,
                    hardLocked = true
                )
            )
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
                    hardLocked = true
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
        }

        val primaryIp = formatCanonicalIpLiteral(resolvedAddresses[0])
        val pinnedHostLiteral = if (primaryIp.contains(':')) "[$primaryIp]" else primaryIp
        val pinnedUri = URI(
            scheme,
            null,
            pinnedHostLiteral,
            uri.port,
            uri.rawPath?.ifEmpty { "/" } ?: "/",
            uri.rawQuery,
            null
        )
        return PinnedMeshEndpoint(
            pinnedUrl = URL(pinnedUri.toASCIIString()),
            originalHost = cleanHost,
            hostHeader = hostHeader,
            resolvedIp = primaryIp
        )
    }

    /**
     * Executes a sovereign mesh HTTP request (`POST /api/mesh/pair`, `GET /api/mesh/approvals`,
     * `POST /api/mesh/approvals/{id}/decide`) pinned to the verified literal IP, with `0` redirects
     * permitted, a strict `1 MiB` response cap, and automatic Hard-Lock cancellation.
     */
    suspend fun performMeshRequest(
        url: String,
        method: String,
        headers: Map<String, String> = emptyMap(),
        bodyUtf8: String? = null,
        purpose: String,
        connectTimeoutMs: Int = 5_000,
        readTimeoutMs: Int = 12_000,
        maxResponseBytes: Int = MAX_MESH_RESPONSE_BYTES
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

                if (conn is HttpsURLConnection) {
                    val defaultFactory = HttpsURLConnection.getDefaultSSLSocketFactory()
                    conn.sslSocketFactory = SniPinnedSslSocketFactory(defaultFactory, pinned.originalHost)
                    val defaultVerifier = HttpsURLConnection.getDefaultHostnameVerifier()
                    conn.setHostnameVerifier { _, session ->
                        defaultVerifier.verify(pinned.originalHost, session)
                    }
                }

                val headerEstimate = headers.entries.sumOf { it.key.length + it.value.length + 4 } +
                    pinned.hostHeader.length + 64
                val txBytes = (bodyBytes?.size ?: 0).toLong() + headerEstimate.toLong()

                try {
                    if (bodyBytes != null) {
                        conn.doOutput = true
                        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                        conn.setFixedLengthStreamingMode(bodyBytes.size)
                        conn.outputStream.use { out ->
                            out.write(bodyBytes)
                            out.flush()
                        }
                    }

                    if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                        throw AirGapNetworkException.CancelledByHardLock()
                    }

                    val statusCode = conn.responseCode
                    if (statusCode in 300..399) {
                        emitOutcome(
                            NetworkSocketOutcome(
                                purpose = purpose,
                                url = url,
                                resolvedIp = pinned.resolvedIp,
                                method = method,
                                statusCode = statusCode,
                                txBytes = txBytes,
                                rxBytes = 0L,
                                blocked = true,
                                blockReason = "redirect_blocked_$statusCode",
                                hardLocked = false
                            )
                        )
                        bumpBlockedCounter()
                        throw AirGapNetworkException.RedirectBlocked(statusCode)
                    }

                    val contentLen = conn.contentLengthLong
                    if (contentLen > effectiveCap.toLong()) {
                        emitOutcome(
                            NetworkSocketOutcome(
                                purpose = purpose,
                                url = url,
                                resolvedIp = pinned.resolvedIp,
                                method = method,
                                statusCode = statusCode,
                                txBytes = txBytes,
                                rxBytes = 0L,
                                blocked = true,
                                blockReason = "mesh_response_exceeded_1mib_cap",
                                hardLocked = false
                            )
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
                                    emitOutcome(
                                        NetworkSocketOutcome(
                                            purpose = purpose,
                                            url = url,
                                            resolvedIp = pinned.resolvedIp,
                                            method = method,
                                            statusCode = statusCode,
                                            txBytes = txBytes,
                                            rxBytes = outBuf.size().toLong(),
                                            blocked = true,
                                            blockReason = "mesh_response_exceeded_1mib_cap",
                                            hardLocked = false
                                        )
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

                    emitOutcome(
                        NetworkSocketOutcome(
                            purpose = purpose,
                            url = url,
                            resolvedIp = pinned.resolvedIp,
                            method = method,
                            statusCode = statusCode,
                            txBytes = txBytes,
                            rxBytes = responseBytes.size.toLong(),
                            blocked = false,
                            hardLocked = false
                        )
                    )

                    AirGapHttpResponse(
                        statusCode = statusCode,
                        headers = respHeaders,
                        bodyBytes = responseBytes,
                        resolvedIp = pinned.resolvedIp,
                        txBytes = txBytes,
                        rxBytes = responseBytes.size.toLong()
                    )
                } catch (err: Throwable) {
                    if (taskHandle.cancelledByHardLock.get() || isHardLocked || err is AirGapNetworkException.CancelledByHardLock) {
                        emitOutcome(
                            NetworkSocketOutcome(
                                purpose = purpose,
                                url = url,
                                resolvedIp = pinned.resolvedIp,
                                method = method,
                                txBytes = txBytes,
                                rxBytes = 0L,
                                blocked = true,
                                blockReason = "cancelled_by_hard_lock",
                                hardLocked = true
                            )
                        )
                        throw AirGapNetworkException.CancelledByHardLock()
                    }
                    if (err !is AirGapNetworkException) {
                        emitOutcome(
                            NetworkSocketOutcome(
                                purpose = purpose,
                                url = url,
                                resolvedIp = pinned.resolvedIp,
                                method = method,
                                txBytes = txBytes,
                                rxBytes = 0L,
                                blocked = false,
                                blockReason = err.message ?: "socket_io_error",
                                hardLocked = false
                            )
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
     * Streams a pinned HTTPS HuggingFace `.gguf` download with HTTP Range resume, `0` redirects
     * allowed when unpinned/disallowed, and immediate disconnection + quiescence when Air-Gap Hard Lock turns ON (`P0 #4`).
     */
    suspend fun downloadPinnedModelToFile(
        modelId: String,
        downloadUrl: String,
        partFile: File,
        fallbackApproxBytes: Long,
        allowControlledHuggingFaceCdnRedirect: Boolean = false,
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
        try {
            withContext(ioDispatcher) {
                currentCoroutineContext().ensureActive()
                val existingBytes = if (partFile.exists()) partFile.length() else 0L
                var currentTargetUrl = URL(downloadUrl)
                var hops = 0
                var conn: HttpURLConnection? = null
                try {
                    while (true) {
                        if (taskHandle.cancelledByHardLock.get() || isHardLocked) {
                            throw AirGapNetworkException.CancelledByHardLock()
                        }
                        val opened = connectionOpener(currentTargetUrl)
                        conn = opened
                        taskHandle.attachConnection(opened)
                        opened.instanceFollowRedirects = false
                        opened.connectTimeout = 15_000
                        opened.readTimeout = 30_000
                        opened.requestMethod = "GET"
                        opened.setRequestProperty("User-Agent", "SelfwareSubstrateAndroid/1.0")
                        if (existingBytes > 0L) {
                            opened.setRequestProperty("Range", "bytes=$existingBytes-")
                        }

                        val code = opened.responseCode
                        if (code in 300..399) {
                            val location = opened.getHeaderField("Location")
                            ManagedTaskHandle.disconnectQuietly(opened)
                            if (!allowControlledHuggingFaceCdnRedirect || location.isNullOrBlank() || hops >= 2) {
                                bumpBlockedCounter()
                                emitOutcome(
                                    NetworkSocketOutcome(
                                        purpose = "verified_model_download",
                                        url = downloadUrl,
                                        method = "GET",
                                        statusCode = code,
                                        blocked = true,
                                        blockReason = "redirect_blocked_$code",
                                        hardLocked = false
                                    )
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            val resolvedRedirect = currentTargetUrl.toURI().resolve(location).toString()
                            if (!isAllowedHuggingFaceCdnRedirectUrl(resolvedRedirect)) {
                                bumpBlockedCounter()
                                emitOutcome(
                                    NetworkSocketOutcome(
                                        purpose = "verified_model_download",
                                        url = resolvedRedirect,
                                        method = "GET",
                                        statusCode = code,
                                        blocked = true,
                                        blockReason = "untrusted_redirect_host",
                                        hardLocked = false
                                    )
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            currentTargetUrl = URL(resolvedRedirect)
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
                        val contentLen = activeConn.contentLengthLong.takeIf { it > 0L } ?: fallbackApproxBytes
                        val totalBytes = if (append) existingBytes + contentLen else contentLen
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
                                    out.write(buf, 0, n)
                                    written += n
                                    rxThisSession += n
                                    onProgress(written, totalBytes)
                                }
                                out.fd.sync()
                            }
                        }
                    }

                    emitOutcome(
                        NetworkSocketOutcome(
                            purpose = "verified_model_download",
                            url = downloadUrl,
                            method = "GET",
                            statusCode = code,
                            txBytes = 256L,
                            rxBytes = rxThisSession,
                            blocked = false,
                            hardLocked = false
                        )
                    )
                } catch (err: Throwable) {
                    if (taskHandle.cancelledByHardLock.get() || isHardLocked || err is AirGapNetworkException.CancelledByHardLock) {
                        emitOutcome(
                            NetworkSocketOutcome(
                                purpose = "verified_model_download",
                                url = downloadUrl,
                                method = "GET",
                                rxBytes = rxThisSession,
                                blocked = true,
                                blockReason = "cancelled_by_hard_lock",
                                hardLocked = true
                            )
                        )
                        throw AirGapNetworkException.CancelledByHardLock()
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

        runCatching { bridge?.recordNetworkOutcome(outcome) }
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
                hardLocked = hardLocked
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
        hardLocked = hardLocked
    )

    private fun publishSnapshotLocked() {
        _telemetryFlow.value = snapshotLocked()
    }

    companion object {
        const val MAX_MESH_RESPONSE_BYTES: Int = 1_048_576
        const val PINNED_HUGGING_FACE_HOST: String = "huggingface.co"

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
            val host = uri.host?.lowercase(Locale.US) ?: return false
            if (host != PINNED_HUGGING_FACE_HOST) return false
            val path = uri.rawPath ?: return false
            return path.endsWith(".gguf") && !path.contains("..")
        }

        private fun isAllowedHuggingFaceCdnRedirectUrl(rawUrl: String): Boolean {
            val uri = runCatching { URI(rawUrl.trim()) }.getOrNull() ?: return false
            if (!uri.scheme.equals("https", ignoreCase = true)) return false
            if (uri.rawUserInfo != null || uri.userInfo != null) return false
            val host = uri.host?.lowercase(Locale.US) ?: return false
            return host == PINNED_HUGGING_FACE_HOST ||
                host.endsWith(".huggingface.co") ||
                host.endsWith(".hf.co")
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
    val pairedAtMs: Long = System.currentTimeMillis()
)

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
class DeviceMeshHubClient(
    private val coreBridge: MeshCoreBridge,
    private val networkController: AirGapNetworkController,
    private val biometricProvider: MeshBiometricHardwareProvider,
    private val clockMs: () -> Long = { System.currentTimeMillis() }
) {
    @Volatile
    var activePairedSession: PairedMeshSession? = null
        private set

    fun clearPairedSession() {
        activePairedSession = null
    }

    /**
     * Executes `POST {endpoint}/api/mesh/pair` with a hardware-backed StrongBox/TEE EC P-256
     * biometric key + X.509 attestation chain, verifies HTTP `200`, `status == "paired"`,
     * `cloud_bytes_sent == 0`, and `desktop_signature_hex`, records the verified ack via
     * `recordNetworkOutcome`, and ONLY THEN commits [activePairedSession] (`P0 #2`).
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
        val tsMs = clockMs()
        val challengeBytes = "selfware-android-p256-attest:v1:${deviceId.trim()}:$tsMs"
            .toByteArray(StandardCharsets.UTF_8)
        val bioKey = biometricProvider.enrollOrLoadHardwareBiometricKey(
            deviceId = deviceId.trim(),
            attestationChallenge = challengeBytes
        )
        StrongBoxKeystoreManager.requireHardwareApprovalProvenance(bioKey.provenance)
        check(bioKey.attestationChainDerBase64.isNotEmpty()) {
            "Hardware X.509 key attestation certificate chain is missing; refusing LAN pairing"
        }

        val handshake = coreBridge.pairLanNode(
            pairingUri = pairingUri.trim(),
            deviceId = deviceId.trim(),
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
            purpose = "mesh_lan_pair"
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

        val verifiedAck = SelfwareJsonParser.parseAndVerifyMeshPairServerAck(
            json = httpResp.bodyUtf8,
            expectedHandshake = handshake,
            requireJcaSignatureIfNoNative = !SelfwareCoreJni.isLoaded
        )

        // Record verified desktop pairing signature into Rust PrivacyLedger & paired session store!
        coreBridge.recordNetworkOutcome(
            NetworkSocketOutcome(
                purpose = "mesh_pair_ack_verified",
                url = pairUrl,
                resolvedIp = httpResp.resolvedIp,
                method = "POST",
                statusCode = httpResp.statusCode,
                txBytes = 0L,
                rxBytes = 0L,
                blocked = false,
                hardLocked = false,
                deviceId = handshake.deviceId,
                devicePublicKeyHex = handshake.devicePublicKeyHex,
                timestampMs = handshake.timestampMs,
                desktopPublicKeyHex = verifiedAck.desktopPublicKeyHex,
                desktopFingerprintHex = verifiedAck.desktopFingerprintHex,
                desktopSignatureHex = verifiedAck.desktopSignatureHex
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
            pairedAtMs = tsMs
        )
        activePairedSession = session
        return session
    }

    /**
     * Executes signed `GET {endpoint}/api/mesh/approvals` attaching `x-selfware-mesh-device`,
     * `x-selfware-mesh-ts`, and `x-selfware-mesh-sig`, and decodes `{ approvals, count, cloud_bytes_sent: 0 }` (`P0 #2`).
     */
    suspend fun pollPendingApprovals(
        session: PairedMeshSession? = activePairedSession
    ): List<MeshRemoteApprovalCard> {
        val active = session ?: throw IllegalStateException("No verified desktop LAN node is paired")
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
            purpose = "mesh_poll_approvals"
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
        val envelope = SelfwareJsonParser.parseMeshPollApprovalsEnvelope(httpResp.bodyUtf8)
        return envelope.approvals
    }

    /**
     * Transactionally signs and submits `POST {endpoint}/api/mesh/approvals/{id}/decide` (`P0 #2` & `P0 #3`):
     * - Signs `selfware-mesh-biometric-assertion:v1:{device_id}:{approval_id}:{biometric_challenge_nonce}:{payload_sha256}:{decision}:{ts}:{modality}`
     *   with a fresh hardware-backed StrongBox/TEE ECDSA signature
     * - Keeps the approval pending on EVERY failure (`null` signature, legacy/software key provenance,
     *   missing `hardware_attestation_verified` on `"once"`, DNS/redirect block, network failure, or non-200 HTTP)
     * - Commits (`committed == true`, `keepPending == false`) ONLY after verified desktop `{"status":"decided"}` acknowledgment!
     */
    suspend fun submitTransactionalDecision(
        card: MeshRemoteApprovalCard,
        decision: String,
        session: PairedMeshSession? = activePairedSession
    ): TransactionalDecisionOutcome {
        val active = session ?: return TransactionalDecisionOutcome.keepPendingFailure(
            approvalId = card.approvalId,
            errorCode = "endpoint_unpaired",
            errorMessage = "No verified desktop LAN node is paired; approval kept pending."
        )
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
        if (!active.biometricKeyProvenance.allowedForRemoteApprovalRelease) {
            return TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "untrusted_key_provenance",
                errorMessage = "Refused '${active.biometricKeyProvenance.wireValue}' key; StrongBox/TEE hardware attestation required."
            )
        }

        val tsMs = clockMs()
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
                ed25519AssertionSigHex = signedAssertion.ed25519AssertionSigHex
            )

            val decideUrl = "${active.endpoint.trimEnd('/')}/api/mesh/approvals/${card.approvalId}/decide"
            val httpResp = networkController.performMeshRequest(
                url = decideUrl,
                method = "POST",
                bodyUtf8 = decisionBundle.requestBodyJson,
                purpose = "mesh_decide_approval"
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

            val serverAck = SelfwareJsonParser.parseAndVerifyMeshDecisionServerAck(
                json = httpResp.bodyUtf8,
                expectedApprovalId = card.approvalId,
                expectedPayloadSha256 = card.payloadSha256,
                requestedDecision = canonicalDecision
            )

            TransactionalDecisionOutcome(
                committed = true,
                keepPending = false,
                approvalId = card.approvalId,
                decision = canonicalDecision,
                serverAck = serverAck
            )
        } catch (err: Throwable) {
            TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = card.approvalId,
                errorCode = "decision_commit_failed",
                errorMessage = err.message ?: "Remote approval commit failed; approval kept pending."
            )
        }
    }
}
