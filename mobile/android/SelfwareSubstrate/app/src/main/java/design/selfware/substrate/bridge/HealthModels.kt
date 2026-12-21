package design.selfware.substrate.bridge

import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/** First-interaction privacy persistence choice (`F1.1`). */
enum class HealthPersistenceMode(
    val wireValue: String,
    val displayTitle: String,
    val subtitle: String
) {
    EPHEMERAL_BURN(
        wireValue = "ephemeral_burn",
        displayTitle = "Ephemeral Burn",
        subtitle = "Zero disk storage · RAM, calibration & KV zeroized on completion or burn"
    ),
    ENCRYPTED_LOCAL_TIMELINE(
        wireValue = "encrypted_local_timeline",
        displayTitle = "Encrypted Local Timeline",
        subtitle = "AES-256-GCM StrongBox/TEE vault · deterministic historical overviews"
    );

    companion object {
        fun parseStrict(raw: String): HealthPersistenceMode = when (raw) {
            EPHEMERAL_BURN.wireValue -> EPHEMERAL_BURN
            ENCRYPTED_LOCAL_TIMELINE.wireValue -> ENCRYPTED_LOCAL_TIMELINE
            else -> throw IllegalArgumentException(
                "Invalid persistence_mode '$raw': expected 'ephemeral_burn' or 'encrypted_local_timeline'"
            )
        }

        fun fromWire(raw: String?): HealthPersistenceMode = when (raw?.trim()) {
            ENCRYPTED_LOCAL_TIMELINE.wireValue -> ENCRYPTED_LOCAL_TIMELINE
            else -> EPHEMERAL_BURN
        }
    }
}

/** Honest MedGemma 2 4B (E4B) inference mode emitted by `sw_mobile_health_*` endpoints. */
enum class HealthInferenceMode(
    val wireValue: String,
    val displayLabel: String
) {
    NEURAL_LIVE("neural_live", "Neural Live (MedGemma 2 E4B)"),
    DETERMINISTIC_FALLBACK("deterministic_fallback", "Deterministic Fallback");

    companion object {
        fun fromWire(raw: String?): HealthInferenceMode = when (raw?.trim()?.lowercase(Locale.US)) {
            "neural_live", "neurallive" -> NEURAL_LIVE
            else -> DETERMINISTIC_FALLBACK
        }
    }
}

/** Biomedical evidence regulatory tier (`F4.4`, `AGENTS.md` Rule 3). */
enum class EvidenceRegulatoryStatus(
    val wireValue: String,
    val displayBadge: String
) {
    FDA_APPROVED("fda_approved", "FDA-APPROVED"),
    CLINICAL_TRIAL_PHASE("clinical_trial_phase", "CLINICAL TRIAL"),
    PRECLINICAL_ONLY("preclinical_only", "PRECLINICAL ONLY"),
    UNVERIFIED("unverified", "UNVERIFIED");

    fun requiresCitation(): Boolean =
        this == FDA_APPROVED || this == CLINICAL_TRIAL_PHASE || this == PRECLINICAL_ONLY

    companion object {
        fun fromWire(raw: String?): EvidenceRegulatoryStatus = when (raw?.trim()?.lowercase(Locale.US)) {
            "fda_approved" -> FDA_APPROVED
            "clinical_trial_phase" -> CLINICAL_TRIAL_PHASE
            "preclinical_only" -> PRECLINICAL_ONLY
            else -> UNVERIFIED
        }
    }
}

/** Closed allowlists and display labels matching `crates/selfware-mobile/src/health_diagnostics.rs`. */
object HealthCalibrationCatalog {
    data class ChipOption(val wireValue: String, val label: String)

    val AGE_GROUPS = listOf(
        ChipOption("18-29", "18–29"),
        ChipOption("30-44", "30–44"),
        ChipOption("45-59", "45–59"),
        ChipOption("60-74", "60–74"),
        ChipOption("75+", "75+"),
        ChipOption("pediatric_caregiver", "Pediatric / Caregiver (under 18)")
    )

    val PHYSIO_CONTEXTS = listOf(
        ChipOption("female", "Female"),
        ChipOption("male", "Male"),
        ChipOption("pregnant_postpartum", "Pregnant / Postpartum")
    )

    val PRIMARY_GOALS = listOf(
        ChipOption("new_symptom_check", "New symptom check"),
        ChipOption("explain_lab_report", "Explain lab report / PDF"),
        ChipOption("medication_interaction_review", "Medication / interaction review"),
        ChipOption("track_recurring_timeline", "Track recurring timeline"),
        ChipOption("photo_skin_image_check", "Photo / skin / image check"),
        ChipOption("preventive_wellness", "Preventive / wellness")
    )

    val URGENCY_LEVELS = listOf(
        ChipOption("calm_routine", "Calm / routine"),
        ChipOption("worsening_hours_days", "Worsening over hours or days"),
        ChipOption("urgent_warning_signs", "Urgent / severe warning signs")
    )

    val BASELINE_CONTEXTS = listOf(
        ChipOption("no_chronic_conditions", "No chronic conditions / meds"),
        ChipOption("cardiovascular_bp", "Cardiovascular / BP"),
        ChipOption("metabolic_diabetes", "Metabolic / Diabetes"),
        ChipOption("respiratory_asthma", "Respiratory / Asthma"),
        ChipOption("migraine_neuro", "Migraine / Neuro"),
        ChipOption("allergies_other", "Allergies / Other")
    )

    val VALID_AGE_GROUP_WIRES = AGE_GROUPS.map { it.wireValue }.toSet()
    val VALID_PHYSIO_WIRES = PHYSIO_CONTEXTS.map { it.wireValue }.toSet()
    val VALID_PRIMARY_GOAL_WIRES = PRIMARY_GOALS.map { it.wireValue }.toSet()
    val VALID_URGENCY_WIRES = URGENCY_LEVELS.map { it.wireValue }.toSet()
    val VALID_BASELINE_WIRES = BASELINE_CONTEXTS.map { it.wireValue }.toSet()

    val VALID_IMAGE_SOFT_TOKENS = listOf(70, 140, 280, 560, 1120)
    const val REQUIRED_AUDIO_SAMPLE_RATE_HZ = 16_000
    const val MAX_AUDIO_DURATION_MS = 30_000
    const val URGENT_WARNING_SIGNS_WIRE = "urgent_warning_signs"
    const val PQ_PROVIDER_PREFIX = "pq-recovery-trait-v1"
}

/** Optional zero-typing multiple-choice calibration interview (`F1.2`, `F1.4`). */
data class CalibrationProfile(
    val skippedAll: Boolean = false,
    val ageGroup: String? = null,
    val physiologicalContext: String? = null,
    val primaryGoals: List<String> = emptyList(),
    val urgency: String? = null,
    val baselineContext: List<String> = emptyList()
) {
    /**
     * Validates all selected chips against closed allowlists, deduplicates & canonically sorts
     * multi-select lists, and clears demographic/goal/baseline fields when `skippedAll == true`
     * while preserving `urgent_warning_signs` for safety.
     */
    fun normalizeAndValidate(): CalibrationProfile {
        ageGroup?.let {
            require(it in HealthCalibrationCatalog.VALID_AGE_GROUP_WIRES) {
                "Invalid age_group chip '$it'"
            }
        }
        physiologicalContext?.let {
            require(it in HealthCalibrationCatalog.VALID_PHYSIO_WIRES) {
                "Invalid physiological_context chip '$it'"
            }
        }
        urgency?.let {
            require(it in HealthCalibrationCatalog.VALID_URGENCY_WIRES) {
                "Invalid urgency chip '$it'"
            }
        }
        val cleanGoals = primaryGoals.map { goal ->
            require(goal in HealthCalibrationCatalog.VALID_PRIMARY_GOAL_WIRES) {
                "Invalid primary_goal chip '$goal'"
            }
            goal
        }.distinct().sorted()

        val cleanBaseline = baselineContext.map { ctx ->
            require(ctx in HealthCalibrationCatalog.VALID_BASELINE_WIRES) {
                "Invalid baseline_context chip '$ctx'"
            }
            ctx
        }.distinct().sorted()

        if (skippedAll) {
            val preservedUrgency = urgency?.takeIf {
                it == HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE
            }
            return CalibrationProfile(
                skippedAll = true,
                ageGroup = null,
                physiologicalContext = null,
                primaryGoals = emptyList(),
                urgency = preservedUrgency,
                baselineContext = emptyList()
            )
        }

        return CalibrationProfile(
            skippedAll = false,
            ageGroup = ageGroup,
            physiologicalContext = physiologicalContext,
            primaryGoals = cleanGoals,
            urgency = urgency,
            baselineContext = cleanBaseline
        )
    }

    fun toJson(): JSONObject {
        val normalized = normalizeAndValidate()
        return JSONObject().apply {
            put("skipped_all", normalized.skippedAll)
            put("age_group", normalized.ageGroup ?: JSONObject.NULL)
            put("physiological_context", normalized.physiologicalContext ?: JSONObject.NULL)
            put("primary_goals", JSONArray(normalized.primaryGoals))
            put("urgency", normalized.urgency ?: JSONObject.NULL)
            put("baseline_context", JSONArray(normalized.baselineContext))
        }
    }

    companion object {
        fun skippedDefault(preserveUrgent: Boolean = false): CalibrationProfile = CalibrationProfile(
            skippedAll = true,
            urgency = if (preserveUrgent) HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE else null
        )

        fun fromJson(obj: JSONObject?): CalibrationProfile {
            if (obj == null) return skippedDefault()
            return CalibrationProfile(
                skippedAll = obj.optBoolean("skipped_all", false),
                ageGroup = obj.optNullableString("age_group"),
                physiologicalContext = obj.optNullableString("physiological_context"),
                primaryGoals = obj.optJSONArray("primary_goals").toStringList(),
                urgency = obj.optNullableString("urgency"),
                baselineContext = obj.optJSONArray("baseline_context").toStringList()
            )
        }
    }
}

/** Offline urgent escalation banner and guidance (`F1.3`). */
data class UrgentEscalation(
    val triggered: Boolean,
    val banner: String,
    val guidance: List<String>
) {
    companion object {
        val NONE = UrgentEscalation(triggered = false, banner = "", guidance = emptyList())

        fun offlineImmediateRedFlag(): UrgentEscalation = UrgentEscalation(
            triggered = true,
            banner = "Urgent warning signs detected — please seek immediate emergency medical care.",
            guidance = listOf(
                "Call your local emergency number (such as 911 or 112) or have someone take you to the nearest emergency department immediately.",
                "If experiencing suicidal thoughts or self-harm distress, contact 988 (US/Canada) or your local crisis emergency service right away.",
                "This on-device assistant provides preliminary educational information only and cannot diagnose or treat acute emergencies."
            )
        )
    }
}

/** Citation-grounded biomedical evidence entry (`F4.4`). */
data class BiomedicalEvidenceItem(
    val claim: String,
    val regulatoryStatus: EvidenceRegulatoryStatus,
    val pmid: String? = null,
    val nctId: String? = null,
    val guidelineCitation: String? = null,
    val educationalDiscussionNote: String
)

/** Request payload for `sw_mobile_health_interact_json`. */
data class HealthInteractRequest(
    val persistenceMode: HealthPersistenceMode,
    val calibration: CalibrationProfile? = null,
    val prompt: String,
    val hasImage: Boolean = false,
    val imageSoftTokensCount: Int? = null,
    val audioSampleRateHz: Int? = null,
    val audioDurationMs: Int? = null,
    val enableThinking: Boolean = false
) {
    fun toJsonString(): String {
        MultimodalAttachmentValidator.validateRequestParams(
            hasImage = hasImage,
            imageSoftTokensCount = imageSoftTokensCount,
            audioSampleRateHz = audioSampleRateHz,
            audioDurationMs = audioDurationMs
        )
        return JSONObject().apply {
            put("persistence_mode", persistenceMode.wireValue)
            put("calibration", calibration?.toJson() ?: JSONObject.NULL)
            put("prompt", prompt)
            put("has_image", hasImage)
            put("image_soft_tokens_count", imageSoftTokensCount ?: JSONObject.NULL)
            put("audio_sample_rate_hz", audioSampleRateHz ?: JSONObject.NULL)
            put("audio_duration_ms", audioDurationMs ?: JSONObject.NULL)
            put("enable_thinking", enableThinking)
        }.toString()
    }
}

/** Response from `sw_mobile_health_capability_json`. */
data class HealthCapabilityReport(
    val ok: Boolean,
    val medgemmaE4bSupported: Boolean,
    val reason: String,
    val residencyPolicy: String,
    val totalRamMb: Long,
    val availableRamMb: Long,
    val inferenceMode: HealthInferenceMode,
    val haiDefNotice: String,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Response from `sw_mobile_health_interact_json`. */
data class HealthInteractResult(
    val ok: Boolean,
    val interactionId: String,
    val persistenceMode: HealthPersistenceMode,
    val inferenceMode: HealthInferenceMode,
    val urgentEscalation: UrgentEscalation,
    val haiDefDisclaimer: String,
    val canonicalHeader: String,
    val responseText: String,
    val evidenceItems: List<BiomedicalEvidenceItem>,
    val burned: Boolean,
    val kvZeroized: Boolean,
    val recordId: String?,
    val prefillTps: Double,
    val decodeTps: Double,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Response from `sw_mobile_health_burn_ephemeral_json`. */
data class HealthBurnResult(
    val ok: Boolean,
    val burned: Boolean,
    val kvZeroized: Boolean,
    val vaultEntriesRemaining: Long,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Compact deterministic record from `sw_mobile_health_list_records_json`. */
data class HealthTimelineRecord(
    val recordId: String,
    val seq: Long,
    val canonicalHeader: String,
    val promptSummary: String,
    val responseSummary: String,
    val urgentTriggered: Boolean,
    val evidenceItems: List<BiomedicalEvidenceItem>,
    val inputSha256: String
)

/** Response from `sw_mobile_health_list_records_json`. */
data class HealthTimelineListResult(
    val ok: Boolean,
    val records: List<HealthTimelineRecord>,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Response from `sw_mobile_health_delete_record_json`. */
data class HealthDeleteResult(
    val ok: Boolean,
    val deleted: Boolean,
    val remainingCount: Int,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Response from `sw_mobile_health_regenerate_overview_json`. */
data class HealthOverviewResult(
    val ok: Boolean,
    val overviewText: String,
    val evidenceItems: List<BiomedicalEvidenceItem>,
    val recordIdsIncluded: List<String>,
    val canonicalInputSha256: String,
    val inferenceMode: HealthInferenceMode,
    val prefillTps: Double,
    val decodeTps: Double,
    val latencyMs: Double,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Response from `sw_mobile_health_wipe_all_json` reconciled fail-closed with Android Keystore & residual artifact checks. */
data class HealthWipeResult(
    val ok: Boolean,
    val filesWiped: Int,
    val keyZeroized: Boolean,
    val kvZeroized: Boolean,
    val requiresPlatformKeyDelete: Boolean,
    val offlinePqKeyNotice: String,
    val egressCloudBytes: Long,
    val platformKeyDeleted: Boolean = false,
    val keystoreVerifiedEmpty: Boolean = false,
    val residualArtifacts: Int = -1,
    val failedSubsystems: List<String> = emptyList(),
    val biometricVerified: Boolean = false,
    val error: String? = null
) {
    /**
     * Strict fail-closed erasure gate (`AGENTS.md` Rule 3): green `"Cryptographic Wipe Complete"`
     * may ONLY render when native zeroization, full hardware keystore alias deletion, and zero
     * residual vault/key/cache artifacts are all confirmed.
     */
    val isCompleteVerifiedErasure: Boolean
        get() = ok &&
            keyZeroized &&
            platformKeyDeleted &&
            keystoreVerifiedEmpty &&
            residualArtifacts == 0 &&
            failedSubsystems.isEmpty()

    val failureBannerTitle: String
        get() = when {
            isCompleteVerifiedErasure -> "Cryptographic Wipe Complete"
            !error.isNullOrBlank() && error.startsWith("Wipe ", ignoreCase = true) -> error
            failedSubsystems.isNotEmpty() -> "Wipe Incomplete: ${failedSubsystems.joinToString("; ")}"
            !keystoreVerifiedEmpty || !platformKeyDeleted -> "Wipe Incomplete: Hardware Keystore Deletion Failed"
            residualArtifacts != 0 -> "Wipe Incomplete: Residual Vault Artifacts Remain ($residualArtifacts)"
            else -> error ?: "Wipe Incomplete: Cryptographic Erasure Verification Failed"
        }
}

/** Response from `sw_mobile_health_export_snapshot_json`. */
data class HealthSnapshotExportResult(
    val ok: Boolean,
    val providerDescriptor: String,
    val cloudEscrow: Boolean,
    val recordCount: Int,
    val snapshot: String,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Response from `sw_mobile_health_restore_snapshot_json`. */
data class HealthSnapshotRestoreResult(
    val ok: Boolean,
    val restoredCount: Int,
    val canonicalInputSha256: String,
    val egressCloudBytes: Long,
    val error: String? = null
)

/** Parsed metadata from a supplied RIFF/WAVE audio file (no ambient recording). */
data class WavAudioMetadata(
    val sampleRateHz: Int,
    val channels: Int,
    val bitsPerSample: Int,
    val audioFormat: Int,
    val dataBytes: Long,
    val durationMs: Int
)

/** Pure-Kotlin RIFF/WAVE header parser enforcing Gemma 4 E4B `16 kHz <= 30 s` supplied audio constraints. */
object WavHeaderParser {
    fun parseAndValidate(bytes: ByteArray): WavAudioMetadata {
        val meta = parse(bytes)
        MultimodalAttachmentValidator.validateAudioParams(
            sampleRateHz = meta.sampleRateHz,
            durationMs = meta.durationMs
        )
        return meta
    }

    fun parse(bytes: ByteArray): WavAudioMetadata {
        require(bytes.size >= 44) { "WAV file too small (${bytes.size} bytes, need >= 44)." }
        require(
            bytes[0] == 'R'.code.toByte() &&
                bytes[1] == 'I'.code.toByte() &&
                bytes[2] == 'F'.code.toByte() &&
                bytes[3] == 'F'.code.toByte()
        ) { "Invalid WAV header: missing RIFF signature." }
        require(
            bytes[8] == 'W'.code.toByte() &&
                bytes[9] == 'A'.code.toByte() &&
                bytes[10] == 'V'.code.toByte() &&
                bytes[11] == 'E'.code.toByte()
        ) { "Invalid WAV header: missing WAVE format tag." }

        var audioFormat = -1
        var channels = -1
        var sampleRateHz = -1
        var byteRate = -1L
        var bitsPerSample = -1
        var dataBytes = -1L

        var offset = 12
        while (offset + 8 <= bytes.size) {
            val chunkId = String(bytes, offset, 4, Charsets.US_ASCII)
            val chunkSize = readUInt32LE(bytes, offset + 4)
            val payloadOffset = offset + 8
            val available = (bytes.size - payloadOffset).toLong().coerceAtLeast(0L)
            val effectiveSize = chunkSize.coerceAtMost(available)

            when (chunkId) {
                "fmt " -> {
                    require(effectiveSize >= 16L) { "Truncated WAV fmt chunk." }
                    audioFormat = readUInt16LE(bytes, payloadOffset)
                    channels = readUInt16LE(bytes, payloadOffset + 2)
                    sampleRateHz = readUInt32LE(bytes, payloadOffset + 4).toInt()
                    byteRate = readUInt32LE(bytes, payloadOffset + 8)
                    bitsPerSample = readUInt16LE(bytes, payloadOffset + 14)
                }
                "data" -> {
                    dataBytes = effectiveSize
                }
            }

            val paddedSize = chunkSize + (chunkSize and 1L)
            val nextOffsetLong = payloadOffset.toLong() + paddedSize
            if (nextOffsetLong <= offset.toLong() || nextOffsetLong > bytes.size.toLong()) {
                break
            }
            offset = nextOffsetLong.toInt()
        }

        require(audioFormat == 1) {
            "Unsupported WAV audio format ($audioFormat); expected uncompressed PCM (1)."
        }
        require(channels > 0 && sampleRateHz > 0 && bitsPerSample > 0 && bitsPerSample % 8 == 0) {
            "Missing or invalid WAV fmt metadata."
        }
        require(dataBytes > 0L) { "WAV file contains empty audio data chunk." }

        val expectedByteRate = sampleRateHz.toLong() * channels.toLong() * (bitsPerSample.toLong() / 8L)
        require(expectedByteRate > 0L) { "Invalid WAV expected PCM byte rate." }
        require(byteRate == expectedByteRate) {
            "WAV fmt byteRate ($byteRate) does not match computed PCM rate ($expectedByteRate)."
        }

        val durationMsLong = ((dataBytes * 1000L) + expectedByteRate - 1L) / expectedByteRate
        val durationMs = durationMsLong.coerceIn(1L, Int.MAX_VALUE.toLong()).toInt()

        return WavAudioMetadata(
            sampleRateHz = sampleRateHz,
            channels = channels,
            bitsPerSample = bitsPerSample,
            audioFormat = audioFormat,
            dataBytes = dataBytes,
            durationMs = durationMs
        )
    }

    private fun readUInt16LE(buf: ByteArray, off: Int): Int =
        (buf[off].toInt() and 0xFF) or ((buf[off + 1].toInt() and 0xFF) shl 8)

    private fun readUInt32LE(buf: ByteArray, off: Int): Long =
        (buf[off].toLong() and 0xFFL) or
            ((buf[off + 1].toLong() and 0xFFL) shl 8) or
            ((buf[off + 2].toLong() and 0xFFL) shl 16) or
            ((buf[off + 3].toLong() and 0xFFL) shl 24)
}

/** Validates multimodal attachment budgets and offline PQ recovery keys cleanly on JVM/Android. */
object MultimodalAttachmentValidator {
    fun validateRequestParams(
        hasImage: Boolean,
        imageSoftTokensCount: Int?,
        audioSampleRateHz: Int?,
        audioDurationMs: Int?
    ) {
        if (hasImage) {
            require(
                imageSoftTokensCount != null &&
                    imageSoftTokensCount in HealthCalibrationCatalog.VALID_IMAGE_SOFT_TOKENS
            ) {
                "image_soft_tokens_count must be one of ${HealthCalibrationCatalog.VALID_IMAGE_SOFT_TOKENS} when has_image is true"
            }
        } else {
            require(imageSoftTokensCount == null) {
                "image_soft_tokens_count must be null when has_image is false"
            }
        }

        val srSet = audioSampleRateHz != null
        val durSet = audioDurationMs != null
        if (srSet || durSet) {
            validateAudioParams(audioSampleRateHz, audioDurationMs)
        }
    }

    fun validateAudioParams(sampleRateHz: Int?, durationMs: Int?) {
        require(sampleRateHz == HealthCalibrationCatalog.REQUIRED_AUDIO_SAMPLE_RATE_HZ) {
            "Supplied audio sample rate must be ${HealthCalibrationCatalog.REQUIRED_AUDIO_SAMPLE_RATE_HZ} Hz, got $sampleRateHz"
        }
        require(
            durationMs != null &&
                durationMs in 1..HealthCalibrationCatalog.MAX_AUDIO_DURATION_MS
        ) {
            "Supplied audio duration must be in 1..${HealthCalibrationCatalog.MAX_AUDIO_DURATION_MS} ms, got $durationMs"
        }
    }

    fun validateRecoveryKeyHex(rawHex: String): String {
        val cleaned = rawHex.trim()
        require(cleaned.length >= 64) {
            "Offline Post-Quantum Recovery Key must be at least 64 hex characters (256-bit)."
        }
        require(cleaned.length % 2 == 0) {
            "Offline Post-Quantum Recovery Key hex length must be even."
        }
        require(cleaned.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) {
            "Offline Post-Quantum Recovery Key must contain hexadecimal characters only."
        }
        require(cleaned.any { it != '0' }) {
            "Offline Post-Quantum Recovery Key must not be all zeros."
        }
        return cleaned.lowercase(Locale.US)
    }
}

/** `org.json` parser for all 9 `sw_mobile_health_*` endpoints. */
object HealthJsonParser {
    fun parseCapabilityReport(rawJson: String): HealthCapabilityReport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return HealthCapabilityReport(
            ok = obj.optBoolean("ok", false),
            medgemmaE4bSupported = obj.optBoolean("medgemma_e4b_supported", false),
            reason = obj.optString("reason", ""),
            residencyPolicy = obj.optString("residency_policy", "UnsupportedInsufficientRam"),
            totalRamMb = obj.optLong("total_ram_mb", 0L),
            availableRamMb = obj.optLong("available_ram_mb", 0L),
            inferenceMode = HealthInferenceMode.fromWire(obj.optNullableString("inference_mode")),
            haiDefNotice = obj.optString("hai_def_notice", ""),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseInteractResult(rawJson: String): HealthInteractResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val ok = obj.optBoolean("ok", false)
        return HealthInteractResult(
            ok = ok,
            interactionId = obj.optString("interaction_id", ""),
            persistenceMode = HealthPersistenceMode.fromWire(obj.optNullableString("persistence_mode")),
            inferenceMode = HealthInferenceMode.fromWire(obj.optNullableString("inference_mode")),
            urgentEscalation = parseUrgentEscalation(obj.optJSONObject("urgent_escalation")),
            haiDefDisclaimer = obj.optString("hai_def_disclaimer", ""),
            canonicalHeader = obj.optString("canonical_header", ""),
            responseText = obj.optString("response_text", ""),
            evidenceItems = parseEvidenceList(obj.optJSONArray("evidence_items")),
            burned = obj.optBoolean("burned", false),
            kvZeroized = obj.optBoolean("kv_zeroized", false),
            recordId = obj.optNullableString("record_id"),
            prefillTps = obj.optDouble("prefill_tps", 0.0),
            decodeTps = obj.optDouble("decode_tps", 0.0),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseBurnResult(rawJson: String): HealthBurnResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return HealthBurnResult(
            ok = obj.optBoolean("ok", false),
            burned = obj.optBoolean("burned", false),
            kvZeroized = obj.optBoolean("kv_zeroized", false),
            vaultEntriesRemaining = obj.optLong("vault_entries_remaining", 0L),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseTimelineListResult(rawJson: String): HealthTimelineListResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val arr = obj.optJSONArray("records") ?: JSONArray()
        val records = buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val rec = arr.optJSONObject(i) ?: continue
                add(
                    HealthTimelineRecord(
                        recordId = rec.optString("record_id", ""),
                        seq = rec.optLong("seq", 0L),
                        canonicalHeader = rec.optString("canonical_header", ""),
                        promptSummary = rec.optString("prompt_summary", ""),
                        responseSummary = rec.optString("response_summary", ""),
                        urgentTriggered = rec.optBoolean("urgent_triggered", false),
                        evidenceItems = parseEvidenceList(rec.optJSONArray("evidence_items")),
                        inputSha256 = rec.optString("input_sha256", "")
                    )
                )
            }
        }
        return HealthTimelineListResult(
            ok = obj.optBoolean("ok", false),
            records = records,
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseDeleteResult(rawJson: String): HealthDeleteResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return HealthDeleteResult(
            ok = obj.optBoolean("ok", false),
            deleted = obj.optBoolean("deleted", false),
            remainingCount = obj.optInt("remaining_count", 0),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseOverviewResult(rawJson: String): HealthOverviewResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return HealthOverviewResult(
            ok = obj.optBoolean("ok", false),
            overviewText = obj.optString("overview_text", ""),
            evidenceItems = parseEvidenceList(obj.optJSONArray("evidence_items")),
            recordIdsIncluded = obj.optJSONArray("record_ids_included").toStringList(),
            canonicalInputSha256 = obj.optString("canonical_input_sha256", ""),
            inferenceMode = HealthInferenceMode.fromWire(obj.optNullableString("inference_mode")),
            prefillTps = obj.optDouble("prefill_tps", 0.0),
            decodeTps = obj.optDouble("decode_tps", 0.0),
            latencyMs = obj.optDouble("latency_ms", 0.0),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseWipeResult(rawJson: String): HealthWipeResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return HealthWipeResult(
            ok = obj.optBoolean("ok", false),
            filesWiped = obj.optInt("files_wiped", 0),
            keyZeroized = obj.optBoolean("key_zeroized", false),
            kvZeroized = obj.optBoolean("kv_zeroized", false),
            requiresPlatformKeyDelete = obj.optBoolean("requires_platform_key_delete", false),
            offlinePqKeyNotice = obj.optString("offline_pq_key_notice", ""),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseSnapshotExportResult(rawJson: String): HealthSnapshotExportResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return HealthSnapshotExportResult(
            ok = obj.optBoolean("ok", false),
            providerDescriptor = obj.optString("provider_descriptor", ""),
            cloudEscrow = obj.optBoolean("cloud_escrow", false),
            recordCount = obj.optInt("record_count", 0),
            snapshot = obj.optString("snapshot", ""),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    fun parseSnapshotRestoreResult(rawJson: String): HealthSnapshotRestoreResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return HealthSnapshotRestoreResult(
            ok = obj.optBoolean("ok", false),
            restoredCount = obj.optInt("restored_count", 0),
            canonicalInputSha256 = obj.optString("canonical_input_sha256", ""),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", 0L),
            error = obj.optNullableString("error")
        )
    }

    private fun parseUrgentEscalation(obj: JSONObject?): UrgentEscalation {
        if (obj == null) return UrgentEscalation.NONE
        return UrgentEscalation(
            triggered = obj.optBoolean("triggered", false),
            banner = obj.optString("banner", ""),
            guidance = obj.optJSONArray("guidance").toStringList()
        )
    }

    private fun parseEvidenceList(arr: JSONArray?): List<BiomedicalEvidenceItem> {
        if (arr == null) return emptyList()
        return buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                add(
                    BiomedicalEvidenceItem(
                        claim = item.optString("claim", ""),
                        regulatoryStatus = EvidenceRegulatoryStatus.fromWire(
                            item.optNullableString("regulatory_status")
                        ),
                        pmid = item.optNullableString("pmid"),
                        nctId = item.optNullableString("nct_id"),
                        guidelineCitation = item.optNullableString("guideline_citation"),
                        educationalDiscussionNote = item.optString("educational_discussion_note", "")
                    )
                )
            }
        }
    }
}

private fun JSONObject.optNullableString(key: String): String? {
    if (!has(key) || isNull(key)) return null
    val raw = optString(key, "")
    return raw.takeIf { it.isNotEmpty() && !it.equals("null", ignoreCase = true) }
}

private fun JSONArray?.toStringList(): List<String> {
    if (this == null) return emptyList()
    return buildList(length()) {
        for (i in 0 until length()) {
            val v = optString(i, "")
            if (v.isNotEmpty() && !v.equals("null", ignoreCase = true)) {
                add(v)
            }
        }
    }
}
