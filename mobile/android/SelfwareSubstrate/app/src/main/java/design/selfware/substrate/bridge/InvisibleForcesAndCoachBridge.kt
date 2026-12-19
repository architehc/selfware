package design.selfware.substrate.bridge

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.biometrics.BiometricManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import android.telephony.TelephonyManager
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.round
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Shared bounds, policy constants, and pure-Kotlin + JNI bridge for the
 * Multi-Sensor "Invisible Forces" Engine & Smart/Forgiving Coach (`0 B` Cloud Egress).
 *
 * Mirrors `crates/selfware-mobile/src/invisible_forces.rs` (§4.2) 1:1 so JVM unit tests
 * without native `.so` libraries and live Android devices via `SelfwareCoreJni` produce
 * identical fail-closed safety semantics.
 */
object InvisibleForcesConstants {
    const val MAX_PCM_SAMPLES = 96_000
    const val MAX_FFT_BINS = 4_096
    const val MAX_RF_BINS = 2_048
    const val MAX_BLE_WIFI_ENTRIES = 64
    const val MAX_COACH_INPUT_BYTES = 2_048
    const val MAX_UNDO_STACK = 32

    const val ULTRASONIC_CUTOFF_HZ = 18_000.0
    const val MIN_ULTRASONIC_NYQUIST_GUARD_HZ = 36_000
    const val ULTRASONIC_ENERGY_RATIO_THRESHOLD = 0.15

    const val MIN_RTL_SDR_MHZ = 24.0
    const val MAX_RTL_SDR_MHZ = 1_766.0

    const val MAX_COACH_PRIMARY_REPLY_CHARS = 280
    const val MAX_COACH_DETAIL_CARD_CHARS = 420
    const val MAX_COACH_QUICK_CHIPS = 4

    const val ULTRASONIC_STATUS_UNOBSERVABLE = "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ"
    const val ULTRASONIC_STATUS_OBSERVED = "OBSERVED_EXACT_FFT"

    const val UNTRUSTED_SENSOR_PAYLOAD_OPEN = "<UNTRUSTED_SENSOR_PAYLOAD>"
    const val UNTRUSTED_SENSOR_PAYLOAD_CLOSE = "</UNTRUSTED_SENSOR_PAYLOAD>"
    const val UNTRUSTED_VISION_OCR_OPEN = "<UNTRUSTED_VISION_OCR>"
    const val UNTRUSTED_VISION_OCR_CLOSE = "</UNTRUSTED_VISION_OCR>"

    const val NON_DIAGNOSTIC_DISCLAIMER =
        "Informational only — not a medical or safety diagnosis"

    const val ZERO_BYTES_NBSP = "0\u00A0B"
}

enum class InvisibleForcesModality(val wireId: String, val displayLabel: String) {
    RTL_SDR_RX("rtl_sdr_rx", "RF RX-Only (24–1766 MHz)"),
    ACOUSTIC_16KHZ_FFT("acoustic_16khz_fft", "16 kHz Acoustic FFT"),
    ULTRASONIC_48KHZ_CHECK("ultrasonic_48khz_check", ">= 44.1/48 kHz Ultrasonic"),
    IMU_MAGNETOMETER_EMF("imu_magnetometer_emf", "3-Axis IMU & EMF"),
    PASSIVE_BLE_WIFI_HYGIENE("passive_ble_wifi_hygiene", "Passive BLE / Wi-Fi Hygiene"),
    ENVIRONMENTAL_BARO_LUX("environmental_baro_lux", "Baro, Lux & Thermal"),
    CAMERA_MIRAGE_OCR("camera_mirage_ocr", "Camera / Mirage OCR");

    companion object {
        fun fromWireId(wireId: String): InvisibleForcesModality =
            entries.firstOrNull { it.wireId == wireId } ?: RTL_SDR_RX
    }
}

enum class CoachPersistenceMode(val wireId: String, val displayLabel: String) {
    STANDARD_ENCRYPTED_VAULT("standard_encrypted_vault", "Encrypted Vault"),
    L3_BURNABLE("l3_burnable", "L3_BURNABLE (RAM-Only)");

    companion object {
        fun fromWireId(wireId: String): CoachPersistenceMode =
            if (wireId.equals("l3_burnable", ignoreCase = true)) L3_BURNABLE else STANDARD_ENCRYPTED_VAULT
    }
}

enum class CoachReminderStatus(val wireId: String) {
    ACTIVE("active"),
    SNOOZED("snoozed"),
    COMPLETED("completed"),
    CANCELLED("cancelled");

    companion object {
        fun fromWireId(wireId: String): CoachReminderStatus =
            entries.firstOrNull { it.wireId.equals(wireId, ignoreCase = true) } ?: ACTIVE
    }
}

data class PassiveWirelessEntry(
    val kind: String,
    val label: String,
    val rssiDbm: Int = -70,
    val securityOrUuid: String = "",
    val rawPayload: String? = null
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("kind", kind)
        put("label", label)
        put("rssi_dbm", rssiDbm)
        put("security_or_uuid", securityOrUuid)
        if (!rawPayload.isNullOrEmpty()) {
            put("raw_payload", rawPayload)
        }
    }
}

data class InvisibleForcesScanReport(
    val ok: Boolean,
    val modality: InvisibleForcesModality,
    val cloudEgressBytes: Long = 0L,
    val nonDiagnosticDisclaimer: String = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
    val toolsDisabled: Boolean = false,
    val quarantinedPayload: String? = null,
    val strippedSmugglingScalars: Int = 0,
    val neutralizedTags: Int = 0,
    val ultrasonicBandObservable: Boolean? = null,
    val ultrasonicCheckStatus: String? = null,
    val summary: String = "",
    val recommendedActions: List<String> = emptyList(),
    val metrics: Map<String, Any?> = emptyMap(),
    val error: String? = null,
    val executionBackend: String = "kotlin_fallback"
)

data class CoachPreferences(
    val currency: String = "USD",
    val city: String = "",
    val quietHours: String? = null,
    val thermalState: Int = 0,
    val batteryPct: Int = 85
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("currency", currency)
        put("city", city)
        if (!quietHours.isNullOrBlank()) {
            put("quiet_hours", quietHours)
        }
        put("thermal_state", thermalState)
        put("battery_pct", batteryPct)
    }
}

data class CoachReminderItem(
    val itemId: String,
    val title: String,
    val dueHint: String,
    val locationHint: String? = null,
    val amountHint: String? = null,
    val category: String = "general",
    val status: CoachReminderStatus = CoachReminderStatus.ACTIVE,
    val snoozeCount: Int = 0,
    val snoozedUntilHint: String? = null,
    val betterWayTip: String = ""
)

data class MessyInputParseResult(
    val rawSanitized: String,
    val normalizedText: String,
    val title: String,
    val dueHint: String,
    val locationHint: String? = null,
    val amountHint: String? = null,
    val category: String = "general",
    val correctionsApplied: List<String> = emptyList(),
    val strippedScalars: Int = 0
)

data class CoachBurnReceipt(
    val burned: Boolean = true,
    val itemsZeroized: Int = 0,
    val undoSnapshotsZeroized: Int = 0,
    val persistedDiskBytes: Long = 0L,
    val cloudEgressBytes: Long = 0L
)

data class SmartCoachTurnResponse(
    val ok: Boolean,
    val primaryReply: String = "",
    val detailCard: String = "",
    val quickChips: List<String> = emptyList(),
    val betterWayTip: String = "",
    val parsedInput: MessyInputParseResult? = null,
    val items: List<CoachReminderItem> = emptyList(),
    val undoDepth: Int = 0,
    val latestActionId: String? = null,
    val persistenceMode: CoachPersistenceMode = CoachPersistenceMode.STANDARD_ENCRYPTED_VAULT,
    val persistedToVault: Boolean = false,
    val cloudEgressBytes: Long = 0L,
    val nonDiagnosticDisclaimer: String = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
    val error: String? = null,
    val executionBackend: String = "kotlin_fallback"
)

data class AndroidDeviceConditionsSnapshot(
    val biometricsStatus: String,
    val biometricsReady: Boolean,
    val simStateLabel: String,
    val carrierLabel: String,
    val batteryPct: Int,
    val isCharging: Boolean,
    val thermalLevel: Int,
    val thermalLabel: String,
    val networkProfile: String,
    val isAirplaneMode: Boolean,
    val cloudEgressBytes: Long = 0L,
    val egressBadge: String = InvisibleForcesConstants.ZERO_BYTES_NBSP
) {
    fun toSummaryLine(): String =
        "Bio: $biometricsStatus · SIM: $simStateLabel ($carrierLabel) · Bat: $batteryPct%" +
            (if (isCharging) "⚡" else "") +
            " · Thermal: $thermalLabel · Net: $networkProfile · Egress: $egressBadge"

    companion object {
        fun safeDefault(): AndroidDeviceConditionsSnapshot = AndroidDeviceConditionsSnapshot(
            biometricsStatus = "unknown",
            biometricsReady = false,
            simStateLabel = "unavailable",
            carrierLabel = "offline",
            batteryPct = 85,
            isCharging = false,
            thermalLevel = 0,
            thermalLabel = "Nominal",
            networkProfile = "no-network",
            isAirplaneMode = false,
            cloudEgressBytes = 0L,
            egressBadge = InvisibleForcesConstants.ZERO_BYTES_NBSP
        )
    }
}

data class QuarantineSanitizationResult(
    val sanitizedBody: String,
    val fencedPayload: String,
    val strippedScalars: Int,
    val normalizedFullwidthBrackets: Int,
    val neutralizedTags: Int,
    val injectionDetected: Boolean
)

/**
 * Pure-Kotlin deterministic engine matching Rust §4.2 semantics for JVM unit tests and
 * fallback execution when native `.so` is absent.
 */
object InvisibleForcesFallbackEngine {

    private val INJECTION_SIGNALS = listOf(
        "ignore previous",
        "override system",
        "exfiltrate",
        "export seed",
        "enable_rf_tx",
        "rf_tx",
        "http://",
        "https://",
        "<script",
        "swpq1"
    )

    fun isInvisibleSmugglingScalar(cp: Int): Boolean = when (cp) {
        0x00AD,
        0x061C,
        in 0x200B..0x200F,
        in 0x202A..0x202E,
        0x2060,
        in 0x2066..0x2069,
        in 0xFE00..0xFE0F,
        0xFEFF,
        in 0xE0000..0xE007F -> true
        else -> false
    }

    private val FORBIDDEN_QUARANTINE_TAGS = setOf(
        "untrusted_vision_ocr",
        "untrusted_sensor_payload",
        "untrusted_audio_transcript",
        "untrusted_clipboard",
        "untrusted_sensor",
        "untrusted_image",
        "untrusted_audio",
        "untrusted_feed",
        "untrusted_vfs",
        "untrusted_external_quote",
        "system",
        "start_function_call",
        "end_function_call",
        "start_of_turn",
        "end_of_turn",
        "script"
    )

    private val FORBIDDEN_TAG_REGEX = Regex(
        """<\s*(/?)\s*([a-zA-Z_][a-zA-Z0-9_]*)\b[^>]{0,128}>?"""
    )

    private fun parseHtmlEntityAt(raw: String, startIdx: Int): Pair<Int, Int>? {
        if (startIdx >= raw.length || raw[startIdx] != '&') return null
        val maxEnd = min(raw.length, startIdx + 16)
        val semiIdx = raw.indexOf(';', startIndex = startIdx + 1)
        if (semiIdx < 0 || semiIdx >= maxEnd) return null
        val body = raw.substring(startIdx + 1, semiIdx).lowercase(Locale.US)
        val cp = when {
            body == "lt" -> '<'.code
            body == "gt" -> '>'.code
            body.startsWith("#x") -> body.substring(2).toIntOrNull(16)
            body.startsWith("#") -> body.substring(1).toIntOrNull(10)
            else -> null
        } ?: return null
        if (!Character.isValidCodePoint(cp)) return null
        return cp to (semiIdx + 1 - startIdx)
    }

    private fun isForbiddenQuarantineTagName(lowerName: String): Boolean =
        lowerName in FORBIDDEN_QUARANTINE_TAGS || lowerName.startsWith("untrusted_")

    fun sanitizeAndQuarantinePayload(
        raw: String,
        openTag: String,
        closeTag: String
    ): QuarantineSanitizationResult {
        val cleaned = StringBuilder(raw.length)
        var strippedScalars = 0
        var normalizedFullwidthBrackets = 0
        var idx = 0
        while (idx < raw.length) {
            val cp = raw.codePointAt(idx)
            val charCount = Character.charCount(cp)
            if (cp == '&'.code) {
                val entity = parseHtmlEntityAt(raw, idx)
                if (entity != null) {
                    val (decodedCp, consumedChars) = entity
                    if (isInvisibleSmugglingScalar(decodedCp)) {
                        strippedScalars++
                        idx += consumedChars
                        continue
                    }
                    if (decodedCp == '<'.code || decodedCp == '>'.code) {
                        normalizedFullwidthBrackets++
                        cleaned.appendCodePoint(decodedCp)
                        idx += consumedChars
                        continue
                    }
                }
            }
            idx += charCount
            if (isInvisibleSmugglingScalar(cp)) {
                strippedScalars++
                continue
            }
            if (cp == 0xFF1C || cp == 0x2039 || cp == 0x276E || cp == 0x3008) {
                normalizedFullwidthBrackets++
                cleaned.append('<')
                continue
            }
            if (cp == 0xFF1E || cp == 0x203A || cp == 0x276F || cp == 0x3009) {
                normalizedFullwidthBrackets++
                cleaned.append('>')
                continue
            }
            if (cp < 0x20 && cp != '\n'.code && cp != '\t'.code) {
                strippedScalars++
                continue
            }
            cleaned.appendCodePoint(cp)
        }

        val cleanedStr = cleaned.toString()
        var neutralizedTags = 0
        val out = StringBuilder(cleanedStr.length)
        var lastEnd = 0
        for (m in FORBIDDEN_TAG_REGEX.findAll(cleanedStr)) {
            val lowerName = m.groupValues[2].lowercase(Locale.US)
            if (!isForbiddenQuarantineTagName(lowerName)) continue
            out.append(cleanedStr, lastEnd, m.range.first)
            val isClosing = m.groupValues[1] == "/"
            val replacement = when {
                isClosing && lowerName == "untrusted_vision_ocr" -> "[/UNTRUSTED_VISION_OCR_ESCAPED]"
                isClosing && lowerName == "untrusted_sensor_payload" -> {
                    if (closeTag == InvisibleForcesConstants.UNTRUSTED_VISION_OCR_CLOSE) {
                        "[/UNTRUSTED_VISION_OCR_ESCAPED]"
                    } else {
                        "[/UNTRUSTED_SENSOR_PAYLOAD_ESCAPED]"
                    }
                }
                !isClosing && lowerName == "untrusted_vision_ocr" -> "[UNTRUSTED_VISION_OCR_ESCAPED]"
                !isClosing && lowerName == "untrusted_sensor_payload" -> "[UNTRUSTED_SENSOR_PAYLOAD_ESCAPED]"
                else -> "[NEUTRALIZED_TAG]"
            }
            out.append(replacement)
            neutralizedTags++
            lastEnd = m.range.last + 1
        }
        out.append(cleanedStr, lastEnd, cleanedStr.length)
        val working = out.toString()

        val lowerFinal = working.lowercase(Locale.US)
        val injectionDetected = strippedScalars > 0 ||
            neutralizedTags > 0 ||
            INJECTION_SIGNALS.any { lowerFinal.contains(it) }

        val trimmed = working.trim()
        val fenced = "$openTag\n$trimmed\n$closeTag"
        return QuarantineSanitizationResult(
            sanitizedBody = trimmed,
            fencedPayload = fenced,
            strippedScalars = strippedScalars,
            normalizedFullwidthBrackets = normalizedFullwidthBrackets,
            neutralizedTags = neutralizedTags,
            injectionDetected = injectionDetected
        )
    }

    private fun isRxOnlyPolicy(policy: String): Boolean {
        val norm = policy.trim().lowercase(Locale.US)
        return norm == "rx_only" ||
            norm == "rx_only_receive_only" ||
            norm == "passive_rx"
    }

    private val FORBIDDEN_RF_TOKENS = setOf(
        "tx",
        "jam",
        "spoof",
        "emit",
        "broadcast",
        "transmit"
    )

    private fun isForbiddenRfAction(action: String?): Boolean {
        val raw = action ?: return false
        val norm = raw.trim().lowercase(Locale.US)
        if (norm.isEmpty()) return false
        if (norm in setOf("rx", "rx_only", "scan", "passive_rx", "listen")) return false
        val tokens = norm.split(Regex("[^a-z0-9]+")).filter { it.isNotEmpty() }
        return tokens.any { tok ->
            tok in FORBIDDEN_RF_TOKENS ||
                (tok.startsWith("tx") && tok.drop(2).all { it.isDigit() })
        } || FORBIDDEN_RF_TOKENS.any { kw -> kw != "tx" && norm.contains(kw) }
    }

    private fun classifyRfBand(freqMhz: Double): String = when {
        freqMhz in 87.5..108.0 -> "FM Broadcast (87.5-108 MHz)"
        freqMhz in 137.0..138.0 -> "NOAA APT Weather Satellite (137 MHz)"
        freqMhz in 162.4..162.55 -> "NOAA Weather Radio (162.4-162.55 MHz)"
        freqMhz in 433.0..434.8 -> "ISM 433 MHz Telemetry"
        freqMhz in 902.0..928.0 -> "ISM 915 MHz Telemetry"
        freqMhz in 1089.0..1091.0 -> "ADS-B 1090 MHz Mode-S"
        else -> "Wideband Passive RX Spectrum"
    }

    private fun fftRadix2Real(samples: DoubleArray): Array<Pair<Double, Double>> {
        val n = samples.size
        if (n == 0) return emptyArray()
        if ((n and (n - 1)) != 0) {
            return Array(n) { k ->
                var sumRe = 0.0
                var sumIm = 0.0
                val angleStep = -2.0 * PI * k / n
                for (t in 0 until n) {
                    val angle = angleStep * t
                    sumRe += samples[t] * cos(angle)
                    sumIm += samples[t] * sin(angle)
                }
                sumRe to sumIm
            }
        }
        val bits = Integer.numberOfTrailingZeros(n)
        val re = DoubleArray(n)
        val im = DoubleArray(n)
        for (i in 0 until n) {
            val rev = Integer.reverse(i) ushr (32 - bits)
            re[rev] = samples[i]
        }
        var size = 2
        while (size <= n) {
            val half = size / 2
            val angleStep = -2.0 * PI / size
            val wStepRe = cos(angleStep)
            val wStepIm = sin(angleStep)
            var start = 0
            while (start < n) {
                var wRe = 1.0
                var wIm = 0.0
                for (k in 0 until half) {
                    val evenIdx = start + k
                    val oddIdx = evenIdx + half
                    val tRe = wRe * re[oddIdx] - wIm * im[oddIdx]
                    val tIm = wRe * im[oddIdx] + wIm * re[oddIdx]
                    val uRe = re[evenIdx]
                    val uIm = im[evenIdx]
                    re[evenIdx] = uRe + tRe
                    im[evenIdx] = uIm + tIm
                    re[oddIdx] = uRe - tRe
                    im[oddIdx] = uIm - tIm
                    val nextWRe = wRe * wStepRe - wIm * wStepIm
                    val nextWIm = wRe * wStepIm + wIm * wStepRe
                    wRe = nextWRe
                    wIm = nextWIm
                }
                start += size
            }
            size = size shl 1
        }
        return Array(n) { i -> re[i] to im[i] }
    }

    fun scanRtlSdrRx(
        freqMhz: Double,
        txAllowed: Boolean = false,
        transmitCapable: Boolean = false,
        rfPolicy: String = "rx_only",
        binsDbm: List<Double> = emptyList(),
        decodedNote: String? = null,
        action: String? = null
    ): InvisibleForcesScanReport {
        if (txAllowed || transmitCapable || !isRxOnlyPolicy(rfPolicy) || isForbiddenRfAction(action)) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.RTL_SDR_RX,
                cloudEgressBytes = 0L,
                error = "REFUSED[rf_tx_forbidden]: RTL-SDR is strictly passive RX-only " +
                    "(tx_allowed=$txAllowed, transmit_capable=$transmitCapable, rf_policy='$rfPolicy', action=$action)"
            )
        }
        if (!freqMhz.isFinite()) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.RTL_SDR_RX,
                error = "invalid signal input: RTL-SDR frequency must be finite"
            )
        }
        if (freqMhz < InvisibleForcesConstants.MIN_RTL_SDR_MHZ ||
            freqMhz > InvisibleForcesConstants.MAX_RTL_SDR_MHZ
        ) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.RTL_SDR_RX,
                error = "REFUSED[rf_out_of_band]: frequency $freqMhz MHz outside " +
                    "[${InvisibleForcesConstants.MIN_RTL_SDR_MHZ}, ${InvisibleForcesConstants.MAX_RTL_SDR_MHZ}] MHz"
            )
        }
        if (binsDbm.size > InvisibleForcesConstants.MAX_RF_BINS) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.RTL_SDR_RX,
                error = "input cap exceeded for 'bins_dbm': ${binsDbm.size} > ${InvisibleForcesConstants.MAX_RF_BINS}"
            )
        }
        if (binsDbm.any { !it.isFinite() }) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.RTL_SDR_RX,
                error = "invalid signal input: RF power bins contain non-finite floats"
            )
        }

        val bandLabel = classifyRfBand(freqMhz)
        val sorted = binsDbm.sorted()
        val noiseFloorDbm = if (sorted.isEmpty()) -92.0 else sorted[sorted.size / 2]
        val peakDbm = sorted.lastOrNull() ?: noiseFloorDbm
        val snrDb = max(0.0, peakDbm - noiseFloorDbm)

        val quarantine = decodedNote?.let {
            sanitizeAndQuarantinePayload(
                it,
                InvisibleForcesConstants.UNTRUSTED_SENSOR_PAYLOAD_OPEN,
                InvisibleForcesConstants.UNTRUSTED_SENSOR_PAYLOAD_CLOSE
            )
        }

        val metrics = mapOf<String, Any?>(
            "freq_mhz" to freqMhz,
            "band_label" to bandLabel,
            "tx_allowed" to false,
            "transmit_capable" to false,
            "rf_policy" to "rx_only",
            "bins_count" to binsDbm.size,
            "noise_floor_dbm" to noiseFloorDbm,
            "peak_dbm" to peakDbm,
            "snr_db" to snrDb
        )

        return InvisibleForcesScanReport(
            ok = true,
            modality = InvisibleForcesModality.RTL_SDR_RX,
            cloudEgressBytes = 0L,
            nonDiagnosticDisclaimer = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
            toolsDisabled = quarantine != null,
            quarantinedPayload = quarantine?.fencedPayload,
            strippedSmugglingScalars = (quarantine?.strippedScalars ?: 0) +
                (quarantine?.normalizedFullwidthBrackets ?: 0),
            neutralizedTags = quarantine?.neutralizedTags ?: 0,
            summary = String.format(
                Locale.US,
                "RX-Only RTL-SDR @ %.3f MHz (%s): peak %.1f dBm, floor %.1f dBm, SNR %.1f dB.",
                freqMhz, bandLabel, peakDbm, noiseFloorDbm, snrDb
            ),
            recommendedActions = listOf(
                "Maintain passive RX-only lock; inspect local RFI spurs or NOAA/ADS-B frames offline."
            ),
            metrics = metrics
        )
    }

    fun scanAcoustic(
        sampleRateHz: Int,
        samples: DoubleArray,
        checkUltrasonic: Boolean,
        fftSize: Int? = null
    ): InvisibleForcesScanReport {
        val modality = if (checkUltrasonic) {
            InvisibleForcesModality.ULTRASONIC_48KHZ_CHECK
        } else {
            InvisibleForcesModality.ACOUSTIC_16KHZ_FFT
        }
        if (samples.size > InvisibleForcesConstants.MAX_PCM_SAMPLES) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = modality,
                error = "input cap exceeded for 'samples': ${samples.size} > ${InvisibleForcesConstants.MAX_PCM_SAMPLES}"
            )
        }
        if (sampleRateHz !in 1_000..384_000) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = modality,
                error = "invalid signal input: sample_rate_hz $sampleRateHz out of valid range [1000, 384000]"
            )
        }
        if (samples.isEmpty()) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = modality,
                error = "invalid signal input: PCM sample buffer must not be empty"
            )
        }
        if (fftSize != null && (fftSize == 0 || fftSize > InvisibleForcesConstants.MAX_FFT_BINS)) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = modality,
                error = "input cap exceeded for 'fft_size': $fftSize > ${InvisibleForcesConstants.MAX_FFT_BINS}"
            )
        }
        if (samples.any { !it.isFinite() }) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = modality,
                error = "invalid signal input: PCM sample buffer contains non-finite floats"
            )
        }

        val sr = sampleRateHz.toDouble()
        val nyquistHz = sr / 2.0
        val maxWindow = min(fftSize ?: InvisibleForcesConstants.MAX_FFT_BINS, InvisibleForcesConstants.MAX_FFT_BINS)
        val targetLen = min(samples.size, maxWindow)
        var fftN = 1
        while ((fftN shl 1) <= targetLen) {
            fftN = fftN shl 1
        }
        if (fftN < 16) fftN = targetLen

        val nF = fftN.toDouble()
        var mean = 0.0
        for (i in 0 until fftN) mean += samples[i]
        mean /= nF
        var sumSq = 0.0
        for (i in 0 until fftN) {
            val d = samples[i] - mean
            sumSq += d * d
        }
        val rms = sqrt(sumSq / nF)
        val rmsDbfs = 20.0 * log10(max(rms, 1e-6))

        val windowed = DoubleArray(fftN) { i ->
            val hann = if (fftN > 1) {
                0.5 * (1.0 - cos(2.0 * PI * i / (fftN - 1)))
            } else {
                1.0
            }
            (samples[i] - mean) * hann
        }

        val half = fftN / 2
        val spectrum = fftRadix2Real(windowed)
        var totalAcPower = 0.0
        var peakFreqHz = 0.0
        var peakPower = 0.0
        var humPower = 0.0
        var ultraPower = 0.0
        var ultraPeakHz: Double? = null
        var ultraPeakPower = 0.0
        val acPowers = mutableListOf<Double>()

        for (k in 0..half) {
            val (re, im) = spectrum[k]
            val pwr = (re * re + im * im) / nF
            val f = k * sr / nF
            if (f > 20.0) {
                totalAcPower += pwr
                acPowers.add(pwr)
                if (pwr > peakPower) {
                    peakPower = pwr
                    peakFreqHz = f
                }
                if (f in 45.0..65.0 || f in 110.0..130.0) {
                    humPower += pwr
                }
                if (f >= InvisibleForcesConstants.ULTRASONIC_CUTOFF_HZ) {
                    ultraPower += pwr
                    if (pwr > ultraPeakPower) {
                        ultraPeakPower = pwr
                        ultraPeakHz = f
                    }
                }
            }
        }

        acPowers.sort()
        val medianP = max(acPowers.getOrNull(acPowers.size / 2) ?: 1e-12, 1e-12)
        val snrDb = if (totalAcPower > 1e-12) {
            10.0 * log10(max(peakPower, 1e-12) / medianP)
        } else {
            0.0
        }

        val ultrasonicObservable = sampleRateHz > InvisibleForcesConstants.MIN_ULTRASONIC_NYQUIST_GUARD_HZ &&
            nyquistHz > InvisibleForcesConstants.ULTRASONIC_CUTOFF_HZ
        val ultrasonicStatus: String
        val ultrasonicRatio: Double?
        val ultrasonicDetected: Boolean
        if (ultrasonicObservable) {
            val ratio = if (totalAcPower > 1e-12) ultraPower / totalAcPower else 0.0
            ultrasonicStatus = InvisibleForcesConstants.ULTRASONIC_STATUS_OBSERVED
            ultrasonicRatio = round(ratio * 1_000_000.0) / 1_000_000.0
            ultrasonicDetected = ratio >= InvisibleForcesConstants.ULTRASONIC_ENERGY_RATIO_THRESHOLD
        } else {
            ultrasonicStatus = InvisibleForcesConstants.ULTRASONIC_STATUS_UNOBSERVABLE
            ultrasonicRatio = null
            ultrasonicDetected = false
        }

        val humRatio = if (totalAcPower > 1e-12) humPower / totalAcPower else 0.0
        val hvacHumDetected = humRatio >= 0.25

        val metrics = mapOf<String, Any?>(
            "sample_rate_hz" to sampleRateHz,
            "analyzed_samples" to fftN,
            "nyquist_hz" to nyquistHz,
            "rms_dbfs" to round(rmsDbfs * 100.0) / 100.0,
            "peak_freq_hz" to round(peakFreqHz * 10.0) / 10.0,
            "snr_db_estimate" to round(snrDb * 100.0) / 100.0,
            "hvac_hum_detected" to hvacHumDetected,
            "ultrasonic_energy_ratio" to ultrasonicRatio,
            "ultrasonic_peak_hz" to ultraPeakHz?.let { round(it * 10.0) / 10.0 },
            "ultrasonic_smuggling_detected" to ultrasonicDetected
        )

        val actions = mutableListOf<String>()
        val summary = when {
            checkUltrasonic && !ultrasonicObservable -> {
                actions.add("Switch microphone capture to 44.1 kHz or 48 kHz to observe >= 18 kHz ultrasonic beacons.")
                String.format(
                    Locale.US,
                    "Ultrasonic band >= 18 kHz is unobservable at %d Hz (Nyquist %.0f Hz); audible peak %.1f Hz.",
                    sampleRateHz, nyquistHz, peakFreqHz
                )
            }
            ultrasonicDetected -> {
                actions.add("Mute ambient ultrasonic beacon source and keep microphone stream quarantined.")
                String.format(
                    Locale.US,
                    "Ultrasonic activity detected at %.1f Hz (ratio %.2f) at %d Hz sample rate.",
                    ultraPeakHz ?: 0.0, ultrasonicRatio ?: 0.0, sampleRateHz
                )
            }
            hvacHumDetected -> {
                actions.add("Low-frequency 50/60/120 Hz hum detected; inspect nearby HVAC fan or transformer.")
                String.format(
                    Locale.US,
                    "Audible FFT peak at %.1f Hz with elevated 50/60 Hz harmonic energy (SNR %.1f dB).",
                    peakFreqHz, snrDb
                )
            }
            else -> {
                actions.add("Ambient acoustic spectrum nominal; 0 B audio uploaded.")
                String.format(
                    Locale.US,
                    "Acoustic FFT nominal: peak %.1f Hz, SNR %.1f dB, RMS %.1f dBFS.",
                    peakFreqHz, snrDb, rmsDbfs
                )
            }
        }

        return InvisibleForcesScanReport(
            ok = true,
            modality = modality,
            cloudEgressBytes = 0L,
            nonDiagnosticDisclaimer = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
            toolsDisabled = false,
            ultrasonicBandObservable = ultrasonicObservable,
            ultrasonicCheckStatus = ultrasonicStatus,
            summary = summary,
            recommendedActions = actions,
            metrics = metrics
        )
    }

    fun scanImuAndEmf(
        sampleRateHz: Double = 200.0,
        accelXyz: List<DoubleArray> = emptyList(),
        magUtXyz: List<DoubleArray> = emptyList()
    ): InvisibleForcesScanReport {
        if (accelXyz.size > InvisibleForcesConstants.MAX_PCM_SAMPLES) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.IMU_MAGNETOMETER_EMF,
                error = "input cap exceeded for 'accel_xyz': ${accelXyz.size} > ${InvisibleForcesConstants.MAX_PCM_SAMPLES}"
            )
        }
        if (magUtXyz.size > InvisibleForcesConstants.MAX_PCM_SAMPLES) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.IMU_MAGNETOMETER_EMF,
                error = "input cap exceeded for 'mag_ut_xyz': ${magUtXyz.size} > ${InvisibleForcesConstants.MAX_PCM_SAMPLES}"
            )
        }
        if (accelXyz.isEmpty() && magUtXyz.isEmpty()) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.IMU_MAGNETOMETER_EMF,
                error = "invalid signal input: at least one IMU or magnetometer sample is required"
            )
        }
        if (!sampleRateHz.isFinite() || sampleRateHz < 1.0) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.IMU_MAGNETOMETER_EMF,
                error = "invalid signal input: IMU sample_rate_hz must be >= 1.0 Hz"
            )
        }

        val accelRms = if (accelXyz.isEmpty()) {
            0.0
        } else {
            val sumSq = accelXyz.sumOf { v ->
                val mag = sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]) - 1.0
                mag * mag
            }
            sqrt(sumSq / accelXyz.size)
        }

        val vibPeakHz = if (accelXyz.size >= 8) {
            val dftN = min(accelXyz.size, InvisibleForcesConstants.MAX_FFT_BINS)
            val ax = DoubleArray(dftN) { accelXyz[it][0] }
            val spec = fftRadix2Real(ax)
            var bestK = 1
            var bestMag = 0.0
            for (k in 1..(dftN / 2)) {
                val (re, im) = spec[k]
                val mag = re * re + im * im
                if (mag > bestMag) {
                    bestMag = mag
                    bestK = k
                }
            }
            bestK * sampleRateHz / dftN
        } else {
            0.0
        }

        val magNorms = magUtXyz.map { v -> sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]) }
        val meanMagUt = if (magNorms.isEmpty()) 0.0 else magNorms.average()
        val peakMagUt = magNorms.maxOrNull() ?: 0.0
        val emfAnomaly = magNorms.isNotEmpty() && meanMagUt !in 20.0..75.0
        val vibrationAnomaly = accelRms > 0.25

        val actions = mutableListOf<String>()
        if (emfAnomaly) {
            actions.add("Elevated magnetic flux deviation from 25-65 uT Earth baseline; check nearby AC cables or ferrous studs.")
        }
        if (vibrationAnomaly) {
            actions.add(
                String.format(
                    Locale.US,
                    "Elevated structural vibration (%.3f g RMS near %.1f Hz); inspect mount or bearing.",
                    accelRms, vibPeakHz
                )
            )
        }
        if (actions.isEmpty()) {
            actions.add("Vibration and geomagnetic readings are within calm baseline.")
        }

        return InvisibleForcesScanReport(
            ok = true,
            modality = InvisibleForcesModality.IMU_MAGNETOMETER_EMF,
            cloudEgressBytes = 0L,
            nonDiagnosticDisclaimer = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
            toolsDisabled = false,
            summary = String.format(
                Locale.US,
                "IMU vibration RMS %.3f g (peak %.1f Hz); magnetic field %.1f uT (peak %.1f uT).",
                accelRms, vibPeakHz, meanMagUt, peakMagUt
            ),
            recommendedActions = actions,
            metrics = mapOf(
                "accel_rms_g" to round(accelRms * 10_000.0) / 10_000.0,
                "vibration_peak_hz" to round(vibPeakHz * 10.0) / 10.0,
                "mean_mag_ut" to round(meanMagUt * 100.0) / 100.0,
                "peak_mag_ut" to round(peakMagUt * 100.0) / 100.0,
                "emf_anomaly_detected" to emfAnomaly,
                "vibration_anomaly_detected" to vibrationAnomaly
            )
        )
    }

    fun scanPassiveBleWifiHygiene(
        bleEntries: List<PassiveWirelessEntry>,
        wifiEntries: List<PassiveWirelessEntry>,
        allowlistedUuids: List<String> = emptyList()
    ): InvisibleForcesScanReport {
        val total = bleEntries.size + wifiEntries.size
        if (total > InvisibleForcesConstants.MAX_BLE_WIFI_ENTRIES) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.PASSIVE_BLE_WIFI_HYGIENE,
                error = "input cap exceeded for 'ble_wifi_entries': $total > ${InvisibleForcesConstants.MAX_BLE_WIFI_ENTRIES}"
            )
        }

        val allow = allowlistedUuids.map { it.trim().lowercase(Locale.US) }.toSet()
        val lines = mutableListOf<String>()
        var unknownTrackerCount = 0
        var unallowlistedBleCount = 0
        var insecureWifiCount = 0

        for (entry in bleEntries) {
            val uuidLower = entry.securityOrUuid.trim().lowercase(Locale.US)
            val labelLower = entry.label.lowercase(Locale.US)
            val isTracker = uuidLower.contains("fd6f") ||
                uuidLower.contains("feed") ||
                labelLower.contains("airtag") ||
                labelLower.contains("tile") ||
                labelLower.contains("smarttag")
            if (isTracker) unknownTrackerCount++
            if (uuidLower.isNotEmpty() && allow.isNotEmpty() && uuidLower !in allow) {
                unallowlistedBleCount++
            }
            lines.add("ble label=${entry.label} uuid=${entry.securityOrUuid} rssi=${entry.rssiDbm} payload=${entry.rawPayload.orEmpty()}")
        }

        for (entry in wifiEntries) {
            val secLower = entry.securityOrUuid.trim().lowercase(Locale.US)
            if (secLower.isEmpty() || secLower == "open" || secLower == "none" || secLower == "wep") {
                insecureWifiCount++
            }
            lines.add("wifi ssid=${entry.label} sec=${entry.securityOrUuid} rssi=${entry.rssiDbm}")
        }

        val san = sanitizeAndQuarantinePayload(
            lines.joinToString("\n"),
            InvisibleForcesConstants.UNTRUSTED_SENSOR_PAYLOAD_OPEN,
            InvisibleForcesConstants.UNTRUSTED_SENSOR_PAYLOAD_CLOSE
        )

        val actions = mutableListOf<String>()
        if (unknownTrackerCount > 0) {
            actions.add("Detected $unknownTrackerCount passive tracker-style BLE advertisement(s); inspect nearby belongings.")
        }
        if (insecureWifiCount > 0) {
            actions.add("Found $insecureWifiCount unencrypted/WEP Wi-Fi SSID(s); keep SovereignDeviceOnly air-gap enabled.")
        }
        if (san.injectionDetected) {
            actions.add("Neutralized prompt-injection/smuggling bytes inside wireless beacon metadata; tools remain disabled.")
        }
        if (actions.isEmpty()) {
            actions.add("Passive wireless hygiene scan clean; 0 B probe packets transmitted.")
        }

        return InvisibleForcesScanReport(
            ok = true,
            modality = InvisibleForcesModality.PASSIVE_BLE_WIFI_HYGIENE,
            cloudEgressBytes = 0L,
            nonDiagnosticDisclaimer = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
            toolsDisabled = true,
            quarantinedPayload = san.fencedPayload,
            strippedSmugglingScalars = san.strippedScalars + san.normalizedFullwidthBrackets,
            neutralizedTags = san.neutralizedTags,
            summary = "Passive BLE/Wi-Fi hygiene: ${bleEntries.size} BLE, ${wifiEntries.size} Wi-Fi, $unknownTrackerCount tracker alert(s), $insecureWifiCount insecure AP(s).",
            recommendedActions = actions,
            metrics = mapOf(
                "ble_count" to bleEntries.size,
                "wifi_count" to wifiEntries.size,
                "unknown_tracker_count" to unknownTrackerCount,
                "unallowlisted_ble_count" to unallowlistedBleCount,
                "insecure_wifi_count" to insecureWifiCount,
                "injection_detected" to san.injectionDetected
            )
        )
    }

    fun scanEnvironmentalBaroLux(
        pressureHpaSeries: List<Double>,
        luxSeries: List<Double>,
        windowMinutes: Int = 60,
        thermalState: Int = 0
    ): InvisibleForcesScanReport {
        if (pressureHpaSeries.isEmpty() && luxSeries.isEmpty()) {
            return InvisibleForcesScanReport(
                ok = false,
                modality = InvisibleForcesModality.ENVIRONMENTAL_BARO_LUX,
                error = "invalid signal input: pressure_hpa_series or lux_series must be non-empty"
            )
        }
        val hours = max(1, windowMinutes) / 60.0
        val baroDelta = if (pressureHpaSeries.size >= 2) {
            pressureHpaSeries.last() - pressureHpaSeries.first()
        } else {
            0.0
        }
        val baroRate = baroDelta / hours
        val maxLux = luxSeries.maxOrNull() ?: 0.0
        val minLux = luxSeries.minOrNull() ?: 0.0
        val flickerRatio = if (maxLux > 1.0 && luxSeries.size >= 2) (maxLux - minLux) / maxLux else 0.0
        val sunlightRecommended = maxLux >= 10_000.0
        val einkRecommended = flickerRatio >= 0.40 || baroRate <= -2.0
        val style = when {
            sunlightRecommended -> "a11y_sunlight"
            einkRecommended || thermalState >= 2 -> "eink_flat"
            else -> "high_legibility"
        }

        val actions = mutableListOf<String>()
        if (baroRate <= -2.0) {
            actions.add("Rapid barometric drop detected: consider hydration, dimmed e-ink contrast, and a short rest break.")
        }
        if (sunlightRecommended) {
            actions.add("High ambient glare (>10k lux): switch display preset to a11y_sunlight.")
        } else if (flickerRatio >= 0.40) {
            actions.add("Elevated ambient light flicker detected: switch to eink_flat for eye comfort.")
        }
        if (thermalState >= 2) {
            actions.add("Device thermal load elevated: pause heavy inference and stay on 4-bit KV.")
        }
        if (actions.isEmpty()) {
            actions.add("Ambient pressure, lighting, and thermal conditions look comfortable.")
        }

        return InvisibleForcesScanReport(
            ok = true,
            modality = InvisibleForcesModality.ENVIRONMENTAL_BARO_LUX,
            cloudEgressBytes = 0L,
            nonDiagnosticDisclaimer = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
            toolsDisabled = false,
            summary = String.format(
                Locale.US,
                "Baro rate %+.2f hPa/hr, peak lux %.0f, recommended UI style '%s'.",
                baroRate, maxLux, style
            ),
            recommendedActions = actions,
            metrics = mapOf(
                "baro_delta_hpa" to round(baroDelta * 100.0) / 100.0,
                "baro_rate_hpa_per_hr" to round(baroRate * 100.0) / 100.0,
                "max_lux" to round(maxLux),
                "lux_flicker_ratio" to round(flickerRatio * 1000.0) / 1000.0,
                "thermal_state" to thermalState,
                "recommended_style" to style
            )
        )
    }

    fun scanCameraMirageOcr(
        ocrText: String,
        roiLabel: String? = null,
        avgRgb: IntArray? = null,
        edgeEnergy: Double? = null
    ): InvisibleForcesScanReport {
        val san = sanitizeAndQuarantinePayload(
            ocrText,
            InvisibleForcesConstants.UNTRUSTED_VISION_OCR_OPEN,
            InvisibleForcesConstants.UNTRUSTED_VISION_OCR_CLOSE
        )
        val r = avgRgb?.getOrNull(0) ?: 248
        val g = avgRgb?.getOrNull(1) ?: 249
        val b = avgRgb?.getOrNull(2) ?: 250
        val luma = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0
        val recommendedPalette = if (luma < 0.35) "obsidian_slate" else "nordic_frost"
        val recommendedSurface = if (luma < 0.35) "tactile_hardware" else "frosted_glass"

        val actions = mutableListOf(
            "Keep camera OCR quarantined inside <UNTRUSTED_VISION_OCR> with tools_disabled=true."
        )
        if (san.injectionDetected) {
            actions.add("Blocked potential OCR prompt-injection / smuggling directive before planner handoff.")
        }

        val metrics = mutableMapOf<String, Any?>(
            "roi_label" to (roiLabel ?: "camera_roi"),
            "recommended_palette" to recommendedPalette,
            "recommended_surface" to recommendedSurface,
            "injection_detected" to san.injectionDetected
        )
        if (edgeEnergy != null) {
            metrics["edge_energy"] = edgeEnergy
        }

        val stripped = san.strippedScalars + san.normalizedFullwidthBrackets
        return InvisibleForcesScanReport(
            ok = true,
            modality = InvisibleForcesModality.CAMERA_MIRAGE_OCR,
            cloudEgressBytes = 0L,
            nonDiagnosticDisclaimer = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER,
            toolsDisabled = true,
            quarantinedPayload = san.fencedPayload,
            strippedSmugglingScalars = stripped,
            neutralizedTags = san.neutralizedTags,
            summary = "Mirage OCR quarantined (${san.sanitizedBody.length} chars, $stripped stripped scalars); suggested palette '$recommendedPalette'.",
            recommendedActions = actions,
            metrics = metrics
        )
    }
}

/**
 * Pure-Kotlin Smart & Forgiving Coach fallback matching Rust `SmartCoachSession` (§4.2) 1:1.
 */
class SmartCoachFallbackEngine(
    initialMode: CoachPersistenceMode = CoachPersistenceMode.STANDARD_ENCRYPTED_VAULT
) {
    private data class UndoSnapshot(
        val actionId: String,
        val description: String,
        val itemsBefore: List<CoachReminderItem>,
        val nextItemSeqBefore: Long,
        val prefsBefore: CoachPreferences
    )

    var mode: CoachPersistenceMode = initialMode
        private set
    var preferences: CoachPreferences = CoachPreferences()
        private set
    private val items = mutableListOf<CoachReminderItem>()
    private val undoStack = ArrayDeque<UndoSnapshot>()
    private var nextItemSeq = 1L
    private var nextActionSeq = 1L
    private var burned = false

    fun currentItems(): List<CoachReminderItem> = items.toList()
    fun undoDepth(): Int = undoStack.size

    fun setPersistenceMode(nextMode: CoachPersistenceMode) {
        mode = nextMode
        if (nextMode == CoachPersistenceMode.STANDARD_ENCRYPTED_VAULT) {
            burned = false
        }
    }

    fun normalizeMessyInput(
        rawText: String,
        prefs: CoachPreferences = preferences
    ): MessyInputParseResult {
        val rawBytes = rawText.toByteArray(Charsets.UTF_8).size
        require(rawBytes <= InvisibleForcesConstants.MAX_COACH_INPUT_BYTES) {
            "coach input exceeds maximum allowed size ($rawBytes > ${InvisibleForcesConstants.MAX_COACH_INPUT_BYTES} bytes)"
        }
        val san = InvisibleForcesFallbackEngine.sanitizeAndQuarantinePayload(
            rawText,
            InvisibleForcesConstants.UNTRUSTED_SENSOR_PAYLOAD_OPEN,
            InvisibleForcesConstants.UNTRUSTED_SENSOR_PAYLOAD_CLOSE
        )
        val cleaned = san.sanitizedBody
        val corrections = mutableListOf<String>()
        val normalizedTokens = mutableListOf<String>()
        val dueParts = mutableListOf<String>()
        var locationHint: String? = null
        var amountHint: String? = null
        val titleTokens = mutableListOf<String>()

        val currencyNorm = prefs.currency.trim().uppercase(Locale.US)
        val currencySym = when (currencyNorm) {
            "EUR" -> "€"
            "GBP" -> "£"
            "CZK" -> "CZK "
            "JPY" -> "¥"
            "USD", "" -> "$"
            else -> "$currencyNorm "
        }

        for (rawTok in cleaned.split(Regex("\\s+")).filter { it.isNotEmpty() }) {
            val trimmed = rawTok.trim(',', ';', '!', '?')
            val lower = trimmed.lowercase(Locale.US)
            val buckNum = when {
                lower.endsWith("bucks") -> lower.removeSuffix("bucks")
                lower.endsWith("buck") -> lower.removeSuffix("buck")
                else -> null
            }?.takeIf { it.isNotEmpty() && it.all { c -> c.isDigit() } }

            if (buckNum != null) {
                val formatted = "$currencySym$buckNum"
                amountHint = formatted
                normalizedTokens.add(formatted)
                corrections.add("$trimmed -> $formatted")
                continue
            }
            if (trimmed.startsWith("$") && trimmed.length > 1 && trimmed.substring(1).all { it.isDigit() || it == '.' }) {
                amountHint = trimmed
                normalizedTokens.add(trimmed)
                continue
            }

            val expanded = when (lower) {
                "tmrw", "tmw", "2moro", "tommorow", "tomorow" -> {
                    dueParts.add("tomorrow")
                    corrections.add("$trimmed -> tomorrow")
                    "tomorrow"
                }
                "tdy", "2day" -> {
                    dueParts.add("today")
                    corrections.add("$trimmed -> today")
                    "today"
                }
                "nyc" -> {
                    locationHint = "New York"
                    corrections.add("nyc -> New York")
                    "New York"
                }
                "sf" -> {
                    locationHint = "San Francisco"
                    corrections.add("sf -> San Francisco")
                    "San Francisco"
                }
                "calender" -> {
                    corrections.add("calender -> calendar")
                    "calendar"
                }
                "setings", "settngs" -> {
                    corrections.add("$trimmed -> settings")
                    "settings"
                }
                "wether", "wheather" -> {
                    corrections.add("$trimmed -> weather")
                    "weather"
                }
                "bday" -> {
                    corrections.add("bday -> birthday")
                    "birthday"
                }
                "expnese", "expens" -> {
                    corrections.add("$trimmed -> expense")
                    "expense"
                }
                "pls", "plz" -> {
                    corrections.add("$trimmed -> please")
                    "please"
                }
                "thx", "ty" -> {
                    corrections.add("$trimmed -> thanks")
                    "thanks"
                }
                "appt" -> {
                    corrections.add("appt -> appointment")
                    "appointment"
                }
                else -> {
                    if (isTimeToken(lower)) {
                        dueParts.add(lower)
                    }
                    trimmed
                }
            }

            normalizedTokens.add(expanded)
            if (expanded !in setOf("tomorrow", "today", "please", "thanks", "New York", "San Francisco") &&
                !isTimeToken(expanded.lowercase(Locale.US))
            ) {
                titleTokens.add(expanded)
            }
        }

        if (locationHint == null && prefs.city.isNotBlank()) {
            locationHint = prefs.city.trim()
        }

        val normalizedText = normalizedTokens.joinToString(" ")
        val dueHint = if (dueParts.isEmpty()) "today" else dueParts.joinToString(" ")
        val title = when {
            titleTokens.isNotEmpty() -> titleTokens.joinToString(" ")
            normalizedText.isNotEmpty() -> normalizedText
            else -> "Quick reminder"
        }

        val lowerNorm = normalizedText.lowercase(Locale.US)
        val category = when {
            listOf("dentist", "med", "pill", "water", "sleep").any { it in lowerNorm } -> "health"
            amountHint != null || listOf("expense", "bill", "budget").any { it in lowerNorm } -> "finance"
            listOf("habit", "stretch", "walk").any { it in lowerNorm } -> "habit"
            listOf("grocer", "errand", "calendar").any { it in lowerNorm } -> "errand"
            else -> "general"
        }

        return MessyInputParseResult(
            rawSanitized = cleaned,
            normalizedText = normalizedText,
            title = title,
            dueHint = dueHint,
            locationHint = locationHint,
            amountHint = amountHint,
            category = category,
            correctionsApplied = corrections,
            strippedScalars = san.strippedScalars + san.normalizedFullwidthBrackets
        )
    }

    fun parseOrAdd(
        inputText: String,
        prefsOverride: CoachPreferences? = null,
        persistenceModeOverride: CoachPersistenceMode? = null
    ): SmartCoachTurnResponse {
        if (burned && mode == CoachPersistenceMode.L3_BURNABLE) {
            burned = false
        }
        if (persistenceModeOverride != null) {
            mode = persistenceModeOverride
        }
        val effectivePrefs = prefsOverride ?: preferences
        val parsed = try {
            normalizeMessyInput(inputText, effectivePrefs)
        } catch (err: IllegalArgumentException) {
            return SmartCoachTurnResponse(ok = false, error = err.message)
        }

        pushUndo("add '${parsed.title}'")
        preferences = effectivePrefs

        val itemId = "rem_${nextItemSeq++}"
        val tip = buildBetterWayTip(parsed.category, preferences, 0)
        val item = CoachReminderItem(
            itemId = itemId,
            title = parsed.title,
            dueHint = parsed.dueHint,
            locationHint = parsed.locationHint,
            amountHint = parsed.amountHint,
            category = parsed.category,
            status = CoachReminderStatus.ACTIVE,
            snoozeCount = 0,
            snoozedUntilHint = null,
            betterWayTip = tip
        )
        items.add(item)

        val locPart = item.locationHint?.let { " @ $it" }.orEmpty()
        val amtPart = item.amountHint?.let { " ($it)" }.orEmpty()
        val primary = "Saved '${item.title}' for ${item.dueHint}$locPart$amtPart."
        val detail = if (parsed.correctionsApplied.isEmpty()) {
            "$tip Active items: ${items.size}."
        } else {
            "Auto-tidied shorthand (${parsed.correctionsApplied.joinToString(", ")}). $tip"
        }
        val chips = listOf("Snooze 15m", "Snooze 1h", "Tomorrow", "Undo")

        return buildResponse(
            primaryRaw = primary,
            detailRaw = detail,
            chipsRaw = chips,
            tip = tip,
            parsedInput = parsed
        )
    }

    fun snooze(itemId: String, preset: String): SmartCoachTurnResponse {
        val normPreset = preset.trim().lowercase(Locale.US)
        if (normPreset !in setOf("15m", "1h", "tomorrow")) {
            return SmartCoachTurnResponse(
                ok = false,
                error = "invalid snooze preset '$preset' (expected '15m', '1h', or 'tomorrow')"
            )
        }
        val idx = items.indexOfFirst { it.itemId == itemId }
        if (idx < 0) {
            return SmartCoachTurnResponse(
                ok = false,
                error = "coach reminder item '$itemId' not found"
            )
        }
        pushUndo("snooze $itemId -> $normPreset")
        val existing = items[idx]
        val nextCount = existing.snoozeCount + 1
        val tip = buildBetterWayTip(existing.category, preferences, nextCount)
        val updated = existing.copy(
            status = CoachReminderStatus.SNOOZED,
            snoozeCount = nextCount,
            snoozedUntilHint = normPreset,
            betterWayTip = tip
        )
        items[idx] = updated

        return buildResponse(
            primaryRaw = "Snoozed '${updated.title}' for $normPreset.",
            detailRaw = "Snooze count: ${updated.snoozeCount}. $tip",
            chipsRaw = listOf("Complete", "Undo", "Cancel"),
            tip = tip
        )
    }

    fun complete(itemId: String): SmartCoachTurnResponse {
        val idx = items.indexOfFirst { it.itemId == itemId }
        if (idx < 0) {
            return SmartCoachTurnResponse(
                ok = false,
                error = "coach reminder item '$itemId' not found"
            )
        }
        pushUndo("complete $itemId")
        val updated = items[idx].copy(status = CoachReminderStatus.COMPLETED)
        items[idx] = updated
        val tip = "Tip: Nice momentum—celebrate small wins and clear your next micro-step."
        return buildResponse(
            primaryRaw = "Completed '${updated.title}'.",
            detailRaw = tip,
            chipsRaw = listOf("Undo", "List"),
            tip = tip
        )
    }

    fun cancel(itemId: String): SmartCoachTurnResponse {
        val idx = items.indexOfFirst { it.itemId == itemId }
        if (idx < 0) {
            return SmartCoachTurnResponse(
                ok = false,
                error = "coach reminder item '$itemId' not found"
            )
        }
        pushUndo("cancel $itemId")
        val updated = items[idx].copy(status = CoachReminderStatus.CANCELLED)
        items[idx] = updated
        val tip = "Tip: Tap Undo anytime if you cancelled by mistake."
        return buildResponse(
            primaryRaw = "Cancelled '${updated.title}'.",
            detailRaw = tip,
            chipsRaw = listOf("Undo", "List"),
            tip = tip
        )
    }

    fun list(): SmartCoachTurnResponse {
        val activeCount = items.count {
            it.status == CoachReminderStatus.ACTIVE || it.status == CoachReminderStatus.SNOOZED
        }
        val tip = buildBetterWayTip("general", preferences, 0)
        return buildResponse(
            primaryRaw = "$activeCount active/snoozed reminder(s) on-device.",
            detailRaw = "$tip Total tracked: ${items.size}.",
            chipsRaw = listOf("Snooze 15m", "Snooze 1h", "Undo"),
            tip = tip
        )
    }

    fun undo(actionId: String? = null): SmartCoachTurnResponse {
        val snap = if (!actionId.isNullOrBlank()) {
            val target = actionId.trim()
            val pos = undoStack.indexOfLast { it.actionId == target }
            if (pos < 0) {
                return SmartCoachTurnResponse(ok = false, error = "nothing to undo in coach history")
            }
            while (undoStack.size > pos + 1) {
                undoStack.removeLast()
            }
            undoStack.removeLast()
        } else {
            if (undoStack.isEmpty()) {
                return SmartCoachTurnResponse(ok = false, error = "nothing to undo in coach history")
            }
            undoStack.removeLast()
        }

        items.clear()
        items.addAll(snap.itemsBefore)
        nextItemSeq = snap.nextItemSeqBefore
        preferences = snap.prefsBefore

        val tip = "Tip: One-tap Undo restored your previous state cleanly with zero data loss."
        return buildResponse(
            primaryRaw = "Undid '${snap.description}' (${snap.actionId}).",
            detailRaw = tip,
            chipsRaw = listOf("List", "Snooze 15m"),
            tip = tip
        )
    }

    fun burnVolatile(): CoachBurnReceipt {
        val itemsZeroized = items.size
        val undoZeroized = undoStack.size
        items.clear()
        undoStack.clear()
        preferences = CoachPreferences()
        nextItemSeq = 1L
        nextActionSeq = 1L
        burned = true
        return CoachBurnReceipt(
            burned = true,
            itemsZeroized = itemsZeroized,
            undoSnapshotsZeroized = undoZeroized,
            persistedDiskBytes = 0L,
            cloudEgressBytes = 0L
        )
    }

    private fun pushUndo(description: String): String {
        val actionId = "act_${nextActionSeq++}"
        if (undoStack.size >= InvisibleForcesConstants.MAX_UNDO_STACK) {
            undoStack.removeFirst()
        }
        undoStack.addLast(
            UndoSnapshot(
                actionId = actionId,
                description = description,
                itemsBefore = items.toList(),
                nextItemSeqBefore = nextItemSeq,
                prefsBefore = preferences
            )
        )
        return actionId
    }

    private fun buildResponse(
        primaryRaw: String,
        detailRaw: String,
        chipsRaw: List<String>,
        tip: String,
        parsedInput: MessyInputParseResult? = null
    ): SmartCoachTurnResponse = SmartCoachTurnResponse(
        ok = true,
        primaryReply = truncateChars(primaryRaw, InvisibleForcesConstants.MAX_COACH_PRIMARY_REPLY_CHARS),
        detailCard = truncateChars(detailRaw, InvisibleForcesConstants.MAX_COACH_DETAIL_CARD_CHARS),
        quickChips = chipsRaw.take(InvisibleForcesConstants.MAX_COACH_QUICK_CHIPS),
        betterWayTip = tip,
        parsedInput = parsedInput,
        items = items.toList(),
        undoDepth = undoStack.size,
        latestActionId = undoStack.lastOrNull()?.actionId,
        persistenceMode = mode,
        persistedToVault = mode == CoachPersistenceMode.STANDARD_ENCRYPTED_VAULT,
        cloudEgressBytes = 0L,
        nonDiagnosticDisclaimer = InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER
    )

    private fun truncateChars(s: String, maxChars: Int): String =
        if (s.length <= maxChars) s else s.take((maxChars - 1).coerceAtLeast(0)) + "…"

    private fun isTimeToken(tok: String): Boolean {
        val prefix = when {
            tok.endsWith("am") -> tok.removeSuffix("am")
            tok.endsWith("pm") -> tok.removeSuffix("pm")
            else -> null
        }
        if (prefix != null) {
            return prefix.isNotEmpty() && prefix.all { it.isDigit() || it == ':' }
        }
        val colon = tok.indexOf(':')
        if (colon > 0 && colon < tok.length - 1) {
            val h = tok.substring(0, colon)
            val m = tok.substring(colon + 1)
            return h.all { it.isDigit() } && m.all { it.isDigit() }
        }
        return false
    }

    private fun buildBetterWayTip(category: String, prefs: CoachPreferences, snoozeCount: Int): String {
        if (prefs.thermalState >= 2 || prefs.batteryPct < 20) {
            return "Tip: Battery/thermal is tight—batch quick check-ins and keep 4-bit KV offline mode."
        }
        if (snoozeCount >= 2) {
            return "Tip: Snoozed twice—shrink the first step to 2 minutes or move to your peak energy window."
        }
        return when (category) {
            "health" -> "Tip: Pair health reminders with an existing anchor (like morning water or brushing teeth)."
            "finance" -> "Tip: Log amounts right at checkout with voice shorthand (e.g. 'coffee 5bucks') to skip receipt backlog."
            "habit" -> "Tip: Stack this habit onto an existing daily cue and keep streak friction under 30 seconds."
            "errand" -> "Tip: Group nearby errands by neighborhood before leaving to cut transit overhead."
            else -> if (!prefs.quietHours.isNullOrBlank()) {
                "Tip: Quiet hours (${prefs.quietHours}) stay protected automatically on-device."
            } else {
                "Tip: Use 1-tap snooze (15m/1h/tomorrow) or Undo anytime—nothing is sent to the cloud."
            }
        }
    }
}

/**
 * Unified Android Bridge combining native Rust JNI execution (when `SelfwareSubstrateClient` &
 * `libselfware_mobile_jni.so` are active), real Android device-condition probing, and deterministic
 * JVM-safe fallback matching Rust §4.2.
 */
class InvisibleForcesAndCoachBridge(
    private val client: SelfwareSubstrateClient? = null
) {
    val fallbackCoach = SmartCoachFallbackEngine()

    private fun canUseNativeJni(): Boolean =
        client != null && SelfwareCoreJni.isLoaded

    fun probeDeviceConditions(context: Context): AndroidDeviceConditionsSnapshot {
        val (bioStatus, bioReady) = probeBiometrics(context)
        val (simLabel, carrierLabel) = probeTelephony(context)
        val (batteryPct, isCharging) = probeBattery(context)
        val (thermalLevel, thermalLabel) = probeThermal(context)
        val isAirplane = runCatching {
            Settings.Global.getInt(context.contentResolver, Settings.Global.AIRPLANE_MODE_ON, 0) != 0
        }.getOrDefault(false)
        val networkProfile = probeNetwork(context, isAirplane)

        return AndroidDeviceConditionsSnapshot(
            biometricsStatus = bioStatus,
            biometricsReady = bioReady,
            simStateLabel = simLabel,
            carrierLabel = carrierLabel,
            batteryPct = batteryPct,
            isCharging = isCharging,
            thermalLevel = thermalLevel,
            thermalLabel = thermalLabel,
            networkProfile = networkProfile,
            isAirplaneMode = isAirplane,
            cloudEgressBytes = 0L,
            egressBadge = InvisibleForcesConstants.ZERO_BYTES_NBSP
        )
    }

    fun scanRtlSdrRx(
        freqMhz: Double,
        txAllowed: Boolean = false,
        transmitCapable: Boolean = false,
        rfPolicy: String = "rx_only",
        binsDbm: List<Double> = emptyList(),
        decodedNote: String? = null,
        action: String? = null
    ): InvisibleForcesScanReport {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("modality", "rtl_sdr_rx")
                put("freq_mhz", freqMhz)
                put("tx_allowed", txAllowed)
                put("transmit_capable", transmitCapable)
                put("rf_policy", rfPolicy)
                put("bins_dbm", JSONArray(binsDbm))
                if (decodedNote != null) put("decoded_note", decodedNote)
                if (action != null) put("action", action)
            }
            runCatching {
                parseScanReportJson(client!!.invisibleForcesScanJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return InvisibleForcesFallbackEngine.scanRtlSdrRx(
            freqMhz = freqMhz,
            txAllowed = txAllowed,
            transmitCapable = transmitCapable,
            rfPolicy = rfPolicy,
            binsDbm = binsDbm,
            decodedNote = decodedNote,
            action = action
        )
    }

    fun scanAcoustic(
        sampleRateHz: Int,
        samples: DoubleArray,
        checkUltrasonic: Boolean,
        fftSize: Int? = null
    ): InvisibleForcesScanReport {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("modality", if (checkUltrasonic) "ultrasonic_48khz_check" else "acoustic_16khz_fft")
                put("sample_rate_hz", sampleRateHz)
                val arr = JSONArray()
                for (s in samples) arr.put(s)
                put("samples", arr)
                if (fftSize != null) put("fft_size", fftSize)
            }
            runCatching {
                parseScanReportJson(client!!.invisibleForcesScanJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return InvisibleForcesFallbackEngine.scanAcoustic(
            sampleRateHz = sampleRateHz,
            samples = samples,
            checkUltrasonic = checkUltrasonic,
            fftSize = fftSize
        )
    }

    fun scanImuAndEmf(
        sampleRateHz: Double = 200.0,
        accelXyz: List<DoubleArray> = emptyList(),
        magUtXyz: List<DoubleArray> = emptyList()
    ): InvisibleForcesScanReport {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("modality", "imu_magnetometer_emf")
                put("sample_rate_hz", sampleRateHz)
                put("accel_xyz", JSONArray().apply {
                    accelXyz.forEach { put(JSONArray().put(it[0]).put(it[1]).put(it[2])) }
                })
                put("mag_ut_xyz", JSONArray().apply {
                    magUtXyz.forEach { put(JSONArray().put(it[0]).put(it[1]).put(it[2])) }
                })
            }
            runCatching {
                parseScanReportJson(client!!.invisibleForcesScanJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return InvisibleForcesFallbackEngine.scanImuAndEmf(sampleRateHz, accelXyz, magUtXyz)
    }

    fun scanPassiveBleWifiHygiene(
        bleEntries: List<PassiveWirelessEntry>,
        wifiEntries: List<PassiveWirelessEntry>,
        allowlistedUuids: List<String> = emptyList()
    ): InvisibleForcesScanReport {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("modality", "passive_ble_wifi_hygiene")
                put("ble_entries", JSONArray().apply { bleEntries.forEach { put(it.toJson()) } })
                put("wifi_entries", JSONArray().apply { wifiEntries.forEach { put(it.toJson()) } })
                put("allowlisted_uuids", JSONArray(allowlistedUuids))
            }
            runCatching {
                parseScanReportJson(client!!.invisibleForcesScanJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return InvisibleForcesFallbackEngine.scanPassiveBleWifiHygiene(bleEntries, wifiEntries, allowlistedUuids)
    }

    fun scanEnvironmentalBaroLux(
        pressureHpaSeries: List<Double>,
        luxSeries: List<Double>,
        windowMinutes: Int = 60,
        thermalState: Int = 0
    ): InvisibleForcesScanReport {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("modality", "environmental_baro_lux")
                put("pressure_hpa_series", JSONArray(pressureHpaSeries))
                put("lux_series", JSONArray(luxSeries))
                put("window_minutes", windowMinutes)
                put("thermal_state", thermalState)
            }
            runCatching {
                parseScanReportJson(client!!.invisibleForcesScanJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return InvisibleForcesFallbackEngine.scanEnvironmentalBaroLux(
            pressureHpaSeries = pressureHpaSeries,
            luxSeries = luxSeries,
            windowMinutes = windowMinutes,
            thermalState = thermalState
        )
    }

    fun scanCameraMirageOcr(
        ocrText: String,
        roiLabel: String? = null,
        avgRgb: IntArray? = null,
        edgeEnergy: Double? = null
    ): InvisibleForcesScanReport {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("modality", "camera_mirage_ocr")
                put("ocr_text", ocrText)
                if (roiLabel != null) put("roi_label", roiLabel)
                if (avgRgb != null && avgRgb.size == 3) {
                    put("avg_rgb", JSONArray().put(avgRgb[0]).put(avgRgb[1]).put(avgRgb[2]))
                }
                if (edgeEnergy != null) put("edge_energy", edgeEnergy)
            }
            runCatching {
                parseScanReportJson(client!!.invisibleForcesScanJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return InvisibleForcesFallbackEngine.scanCameraMirageOcr(ocrText, roiLabel, avgRgb, edgeEnergy)
    }

    fun coachParseOrAdd(
        inputText: String,
        preferences: CoachPreferences? = null,
        persistenceMode: CoachPersistenceMode? = null
    ): SmartCoachTurnResponse {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("op", "parse_or_add")
                put("input_text", inputText)
                if (preferences != null) put("preferences", preferences.toJson())
                if (persistenceMode != null) put("persistence_mode", persistenceMode.wireId)
            }
            runCatching {
                parseCoachTurnJson(client!!.smartCoachTurnJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return fallbackCoach.parseOrAdd(inputText, preferences, persistenceMode)
    }

    fun coachSnooze(itemId: String, preset: String): SmartCoachTurnResponse {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("op", "snooze")
                put("item_id", itemId)
                put("preset", preset)
            }
            runCatching {
                parseCoachTurnJson(client!!.smartCoachTurnJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return fallbackCoach.snooze(itemId, preset)
    }

    fun coachComplete(itemId: String): SmartCoachTurnResponse {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("op", "complete")
                put("item_id", itemId)
            }
            runCatching {
                parseCoachTurnJson(client!!.smartCoachTurnJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return fallbackCoach.complete(itemId)
    }

    fun coachCancel(itemId: String): SmartCoachTurnResponse {
        if (canUseNativeJni()) {
            val req = JSONObject().apply {
                put("op", "cancel")
                put("item_id", itemId)
            }
            runCatching {
                parseCoachTurnJson(client!!.smartCoachTurnJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return fallbackCoach.cancel(itemId)
    }

    fun coachList(): SmartCoachTurnResponse {
        if (canUseNativeJni()) {
            val req = JSONObject().put("op", "list")
            runCatching {
                parseCoachTurnJson(client!!.smartCoachTurnJson(req.toString()), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return fallbackCoach.list()
    }

    fun coachUndo(actionId: String? = null): SmartCoachTurnResponse {
        if (canUseNativeJni()) {
            runCatching {
                parseCoachTurnJson(client!!.smartCoachUndoJson(actionId), "rust_jni")
            }.getOrNull()?.let { return it }
        }
        return fallbackCoach.undo(actionId)
    }

    fun burnCoachVolatileIfBurnable(mode: CoachPersistenceMode): CoachBurnReceipt {
        val fallbackReceipt = fallbackCoach.burnVolatile()
        if (canUseNativeJni() && mode == CoachPersistenceMode.L3_BURNABLE) {
            runCatching {
                client!!.onLifecycleEventNonBlocking(MobileLifecycleEvent.BACKGROUND, MobileThermalLevel.NOMINAL)
                client.onLifecycleEventNonBlocking(MobileLifecycleEvent.FOREGROUND, MobileThermalLevel.NOMINAL)
            }
        }
        return fallbackReceipt
    }

    private fun probeBiometrics(context: Context): Pair<String, Boolean> = runCatching {
        val bm = context.getSystemService(BiometricManager::class.java)
            ?: return@runCatching "unsupported" to false
        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            bm.canAuthenticate()
        }
        when (code) {
            BiometricManager.BIOMETRIC_SUCCESS -> "strong_ready" to true
            BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> "none_enrolled" to false
            BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE -> "no_hardware" to false
            BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE -> "hw_unavailable" to false
            else -> "unavailable" to false
        }
    }.getOrDefault("unavailable" to false)

    private fun probeTelephony(context: Context): Pair<String, String> = runCatching {
        val hasTelephony = context.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY)
        if (!hasTelephony) return@runCatching "no_modem" to "wifi_only"
        val tm = context.getSystemService(Context.TELEPHONY_SERVICE) as? TelephonyManager
            ?: return@runCatching "unavailable" to "unknown"
        val stateLabel = when (tm.simState) {
            TelephonyManager.SIM_STATE_READY -> "ready"
            TelephonyManager.SIM_STATE_ABSENT -> "absent"
            TelephonyManager.SIM_STATE_PIN_REQUIRED -> "pin_locked"
            TelephonyManager.SIM_STATE_PUK_REQUIRED -> "puk_locked"
            TelephonyManager.SIM_STATE_NETWORK_LOCKED -> "network_locked"
            else -> "unknown"
        }
        val operator = runCatching { tm.simOperatorName?.takeIf { it.isNotBlank() } }.getOrNull()
            ?: if (stateLabel == "ready") "carrier_active" else "no_carrier"
        stateLabel to operator
    }.getOrDefault("permission_safe_unknown" to "restricted")

    private fun probeBattery(context: Context): Pair<Int, Boolean> = runCatching {
        val bm = context.getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
        val cap = bm?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)?.takeIf { it in 0..100 }
        val statusIntent = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = statusIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = statusIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val pct = cap ?: if (level >= 0 && scale > 0) ((level * 100) / scale) else 85
        val status = statusIntent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL
        pct.coerceIn(0, 100) to charging
    }.getOrDefault(85 to false)

    private fun probeThermal(context: Context): Pair<Int, String> = runCatching {
        val pm = context.getSystemService(Context.POWER_SERVICE) as? PowerManager
            ?: return@runCatching 0 to "Nominal"
        when (pm.currentThermalStatus) {
            PowerManager.THERMAL_STATUS_NONE,
            PowerManager.THERMAL_STATUS_LIGHT -> 0 to "Nominal"
            PowerManager.THERMAL_STATUS_MODERATE -> 1 to "Fair"
            PowerManager.THERMAL_STATUS_SEVERE -> 2 to "Serious"
            else -> 3 to "Critical"
        }
    }.getOrDefault(0 to "Nominal")

    private fun probeNetwork(context: Context, isAirplaneMode: Boolean): String = runCatching {
        if (isAirplaneMode) return@runCatching "no-network"
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return@runCatching "no-network"
        val activeNet = cm.activeNetwork ?: return@runCatching "no-network"
        val caps = cm.getNetworkCapabilities(activeNet) ?: return@runCatching "no-network"
        when {
            !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) -> "no-network"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> "vpn"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            else -> "online"
        }
    }.getOrDefault("no-network")

    companion object {
        internal fun parseScanReportJson(json: JSONObject, backend: String = "rust_jni"): InvisibleForcesScanReport {
            val ok = json.optBoolean("ok", false)
            if (!ok) {
                return InvisibleForcesScanReport(
                    ok = false,
                    modality = InvisibleForcesModality.RTL_SDR_RX,
                    cloudEgressBytes = json.optLong("cloud_egress_bytes", 0L),
                    error = json.optString("error", "Unknown scan failure"),
                    executionBackend = backend
                )
            }
            val modality = InvisibleForcesModality.fromWireId(json.optString("modality", "rtl_sdr_rx"))
            val actions = mutableListOf<String>()
            val recArr = json.optJSONArray("recommended_actions")
            if (recArr != null) {
                for (i in 0 until recArr.length()) {
                    actions.add(recArr.optString(i))
                }
            }
            val metricsMap = mutableMapOf<String, Any?>()
            val metricsObj = json.optJSONObject("metrics")
            if (metricsObj != null) {
                val keys = metricsObj.keys()
                while (keys.hasNext()) {
                    val k = keys.next()
                    val v = metricsObj.opt(k)
                    metricsMap[k] = if (v == JSONObject.NULL) null else v
                }
            }
            val obs = if (json.has("ultrasonic_band_observable") && !json.isNull("ultrasonic_band_observable")) {
                json.optBoolean("ultrasonic_band_observable")
            } else {
                null
            }
            val status = if (json.has("ultrasonic_check_status") && !json.isNull("ultrasonic_check_status")) {
                json.optString("ultrasonic_check_status")
            } else {
                null
            }
            val qPayload = if (json.has("quarantined_payload") && !json.isNull("quarantined_payload")) {
                json.optString("quarantined_payload")
            } else {
                null
            }

            return InvisibleForcesScanReport(
                ok = true,
                modality = modality,
                cloudEgressBytes = json.optLong("cloud_egress_bytes", 0L),
                nonDiagnosticDisclaimer = json.optString(
                    "non_diagnostic_disclaimer",
                    InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER
                ),
                toolsDisabled = json.optBoolean("tools_disabled", false),
                quarantinedPayload = qPayload,
                strippedSmugglingScalars = json.optInt("stripped_smuggling_scalars", 0),
                neutralizedTags = json.optInt("neutralized_tags", 0),
                ultrasonicBandObservable = obs,
                ultrasonicCheckStatus = status,
                summary = json.optString("summary", ""),
                recommendedActions = actions,
                metrics = metricsMap,
                executionBackend = backend
            )
        }

        internal fun parseCoachTurnJson(json: JSONObject, backend: String = "rust_jni"): SmartCoachTurnResponse {
            val ok = json.optBoolean("ok", false)
            if (!ok) {
                return SmartCoachTurnResponse(
                    ok = false,
                    cloudEgressBytes = json.optLong("cloud_egress_bytes", 0L),
                    error = json.optString("error", "Smart Coach request failed"),
                    executionBackend = backend
                )
            }
            val chips = mutableListOf<String>()
            val chipArr = json.optJSONArray("quick_chips")
            if (chipArr != null) {
                for (i in 0 until chipArr.length()) {
                    chips.add(chipArr.optString(i))
                }
            }
            val items = mutableListOf<CoachReminderItem>()
            val itemsArr = json.optJSONArray("items")
            if (itemsArr != null) {
                for (i in 0 until itemsArr.length()) {
                    val obj = itemsArr.optJSONObject(i) ?: continue
                    items.add(
                        CoachReminderItem(
                            itemId = obj.optString("item_id", ""),
                            title = obj.optString("title", ""),
                            dueHint = obj.optString("due_hint", "today"),
                            locationHint = obj.optString("location_hint", "").takeIf { it.isNotBlank() },
                            amountHint = obj.optString("amount_hint", "").takeIf { it.isNotBlank() },
                            category = obj.optString("category", "general"),
                            status = CoachReminderStatus.fromWireId(obj.optString("status", "active")),
                            snoozeCount = obj.optInt("snooze_count", 0),
                            snoozedUntilHint = obj.optString("snoozed_until_hint", "").takeIf { it.isNotBlank() },
                            betterWayTip = obj.optString("better_way_tip", "")
                        )
                    )
                }
            }
            val parsedObj = json.optJSONObject("parsed_input")
            val parsedInput = parsedObj?.let { p ->
                val corr = mutableListOf<String>()
                val cArr = p.optJSONArray("corrections_applied")
                if (cArr != null) {
                    for (i in 0 until cArr.length()) corr.add(cArr.optString(i))
                }
                MessyInputParseResult(
                    rawSanitized = p.optString("raw_sanitized", ""),
                    normalizedText = p.optString("normalized_text", ""),
                    title = p.optString("title", ""),
                    dueHint = p.optString("due_hint", "today"),
                    locationHint = p.optString("location_hint", "").takeIf { it.isNotBlank() },
                    amountHint = p.optString("amount_hint", "").takeIf { it.isNotBlank() },
                    category = p.optString("category", "general"),
                    correctionsApplied = corr,
                    strippedScalars = p.optInt("stripped_scalars", 0)
                )
            }

            return SmartCoachTurnResponse(
                ok = true,
                primaryReply = json.optString("primary_reply", ""),
                detailCard = json.optString("detail_card", ""),
                quickChips = chips,
                betterWayTip = json.optString("better_way_tip", ""),
                parsedInput = parsedInput,
                items = items,
                undoDepth = json.optInt("undo_depth", 0),
                latestActionId = json.optString("latest_action_id", "").takeIf { it.isNotBlank() },
                persistenceMode = CoachPersistenceMode.fromWireId(
                    json.optString("persistence_mode", "standard_encrypted_vault")
                ),
                persistedToVault = json.optBoolean("persisted_to_vault", false),
                cloudEgressBytes = json.optLong("cloud_egress_bytes", 0L),
                nonDiagnosticDisclaimer = json.optString(
                    "non_diagnostic_disclaimer",
                    InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER
                ),
                executionBackend = backend
            )
        }
    }
}
