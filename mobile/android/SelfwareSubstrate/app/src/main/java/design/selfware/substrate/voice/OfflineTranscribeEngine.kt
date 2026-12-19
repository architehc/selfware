package design.selfware.substrate.voice

import android.content.Context
import android.os.Build
import android.speech.SpeechRecognizer
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AirplanemodeActive
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Security
import androidx.compose.material.icons.filled.StopCircle
import androidx.compose.material.icons.filled.Thermostat
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.ui.LocalSelfwarePalette
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sqrt

// MARK: - Canonical Constants (Bit-Exact Parity with Rust `speech_transcribe.rs` & iOS Swift)

/** Shared cross-platform constants & typography tokens for the Sovereign Offline Transcribe Engine. */
object OfflineTranscribeTokens {
    /** Canonical 16 kHz mono PCM sample rate used by Moonshine and Whisper models. */
    const val CANONICAL_SAMPLE_RATE_HZ: Int = 16_000

    /** Hard maximum duration (ms) of any VAD-emitted speech chunk (`30.0 s` Whisper window). */
    const val MAX_VAD_CHUNK_DURATION_MS: Int = 30_000

    /** Cold-install mobile bundle budget ceiling in tenths of MiB (`250.0 MiB`). */
    const val COLD_INSTALL_BUDGET_MIB_TENTHS: Int = 2_500

    /** Base cold-install footprint (`FunctionGemma-270M` 181.96 MiB + `Mirage-UI-51M` 20.61 MiB = 202.6 MiB). */
    const val BASE_ROUTER_AND_MIRAGE_BUNDLE_MIB_TENTHS: Int = 2_026

    /** Opening quarantine fence for untrusted external/meeting/recorded audio transcripts. */
    const val UNTRUSTED_AUDIO_OPEN_TAG: String = "<UNTRUSTED_AUDIO_TRANSCRIPT>"

    /** Closing quarantine fence for untrusted external/meeting/recorded audio transcripts. */
    const val UNTRUSTED_AUDIO_CLOSE_TAG: String = "</UNTRUSTED_AUDIO_TRANSCRIPT>"

    /** Canonical SHA-256 catalog parity prefix across Rust, iOS Swift, and Android Kotlin. */
    const val CATALOG_PARITY_PREFIX: String = "selfware-stt-catalog-v1"

    /** Expected lowercase 64-hex SHA-256 catalog parity digest across all 6 reconciled transcription tiers. */
    const val EXPECTED_CATALOG_PARITY_SHA256: String =
        "378e260b08d7e8d7400daf4743f041bcfd36067e29ac75c106c97b18d6767a61"

    /** Historical pre-reconciliation (`whisper-tiny-en-q5_1`, `32.2 MiB`) catalog parity digest retained for audit reference. */
    const val LEGACY_V1_EN_ONLY_CATALOG_PARITY_SHA256: String =
        "0d0b99e9c0ce3a93748f43e44d3439fd6e329cf8e03b7bb2575596947e6d06bf"

    /** Canonical Cold-STT Tier S1 model wire ID (`28.49 MiB`, 99 languages). */
    const val WHISPER_TINY_COLD_STT_MODEL_ID: String = "whisper-tiny-q5_0-cold-stt"

    /** Default burnable PCM ring buffer capacity (`30 s` at `16 kHz` = `480,000` samples = `960 KiB`). */
    const val DEFAULT_BURNABLE_RING_CAPACITY_SAMPLES: Int = 480_000

    /** Non-breaking zero-byte badge string (`0 B`) matching Selfware HIG typography rules. */
    const val ZERO_BYTES_NBSP: String = "0\u00A0B"

    /** Non-breaking Airplane-Mode zero-egress badge copy. */
    const val AIRPLANE_MODE_ZERO_BYTES_BADGE: String = "Airplane-Mode · 0\u00A0B"
}

// MARK: - 1. 6-Tier Offline Transcription Model Catalog

/** Canonical 6-variant offline speech-to-text model tiers spanning 2 GB phones to 16 GB flagships. */
enum class TranscribeModelTier(val rustWireName: String) {
    MOONSHINE_TINY_Q4("moonshine_tiny_q4"),
    WHISPER_TINY_EN_Q5_1("whisper_tiny_en_q5_1"),
    WHISPER_BASE_MULTI_Q5_0("whisper_base_multi_q5_0"),
    WHISPER_SMALL_MULTI_Q5_1("whisper_small_multi_q5_1"),
    WHISPER_LARGE_V3_TURBO_Q4_K("whisper_large_v3_turbo_q4_k"),
    NATIVE_OS_ON_DEVICE("native_os_on_device");

    /** Static specification metadata matching Rust `TRANSCRIBE_MODEL_CATALOG` 1:1. */
    val spec: TranscribeTierSpec
        get() = OfflineTranscribeEngine.modelCatalog[ordinal]

    val wireId: String get() = spec.wireId
    val tierCode: String get() = spec.tierCode
    val displayName: String get() = spec.displayName
    val sizeMibTenths: Int get() = spec.sizeMibTenths
    val minRamMb: Int get() = spec.minRamMb
    val peakRamMb: Int get() = spec.peakRamMb
    val supportsMultilingual: Boolean get() = spec.supportsMultilingual
    val supportsDiarization: Boolean get() = spec.supportsDiarization
    val isGmsIndependent: Boolean get() = spec.gmsIndependent
}

/** Static specification entry for a single offline transcription tier. */
@Immutable
data class TranscribeTierSpec(
    val tier: TranscribeModelTier,
    val wireId: String,
    val tierCode: String,
    val displayName: String,
    val runtimeFormat: String,
    val license: String,
    val sizeMibTenths: Int,
    val minRamMb: Int,
    val peakRamMb: Int,
    val supportsMultilingual: Boolean,
    val supportsDiarization: Boolean,
    val gmsIndependent: Boolean,
    val airplaneModeSafe: Boolean,
    val latencyBand: String
) {
    /** Formatted human-readable footprint string (e.g., `"27.0 MiB"`, `"32.2 MiB"`, `"OS Pack"`). */
    val formattedSizeLabel: String
        get() = if (sizeMibTenths == 0) {
            "OS Pack"
        } else {
            "${sizeMibTenths / 10}.${sizeMibTenths % 10} MiB"
        }
}

/** Runtime device hardware, thermal, battery, locale, and privacy constraints for tier selection. */
@Immutable
data class TranscribeDeviceConstraints(
    val ramMb: Int = 4_096,
    val thermalState: Int = 0,
    val batteryPct: Int = 80,
    val isCharging: Boolean = false,
    val languageCode: String = "en",
    val requireMeetingDiarization: Boolean = false,
    val isAirplaneMode: Boolean = true,
    val hasGms: Boolean = true
)

/** Deterministic tier selection receipt mirroring Rust `TranscribeSelectionReceipt` 1:1. */
@Immutable
data class TranscribeSelectionReceipt(
    val selectedTier: TranscribeModelTier,
    val idealTier: TranscribeModelTier,
    val wasDownshifted: Boolean,
    val downshiftReason: String?,
    val normalizedLanguage: String,
    val requiresMultilingual: Boolean,
    val diarizationEnabled: Boolean,
    val lanMtlsOffloadEligible: Boolean,
    val fallbackChain: List<TranscribeModelTier>,
    val estimatedRamMb: Int,
    val estimatedDiskMibTenths: Int,
    val cloudEgressBytes: Long = 0L,
    val airplaneModeVerified: Boolean,
    val gmsIndependent: Boolean,
    val rationale: String
) {
    /** Plain-language downshift status label for Compose UI pills (zero `snake_case`). */
    val plainLanguageDownshiftBadge: String?
        get() = when (downshiftReason) {
            null -> null
            "thermal_critical_downshift" -> "Thermal Safe · ${idealTier.tierCode} → ${selectedTier.tierCode}"
            "thermal_serious_downshift" -> "Warm Device · ${idealTier.tierCode} → ${selectedTier.tierCode}"
            "low_battery_unplugged_downshift" -> "Battery Saver · ${idealTier.tierCode} → ${selectedTier.tierCode}"
            "ram_floor_downshift",
            "ram_below_bundled_floor_native_os_fallback",
            "ram_floor_multilingual_native_os_fallback",
            "ram_floor_non_gms_english_fallback" -> "Memory Safe · ${selectedTier.tierCode}"
            "non_gms_bundled_override" -> "Bundled Offline · ${selectedTier.tierCode}"
            else -> "Auto Adjusted · ${selectedTier.tierCode}"
        }
}

// MARK: - 2. Pure-Kotlin 16 kHz PCM RMS Energy VAD Chunker (<= 30 s)

/** Configuration for [EnergyVadChunker] (bit-exact defaults matching Rust & iOS Swift). */
@Immutable
data class EnergyVadConfig(
    val sampleRateHz: Int = OfflineTranscribeTokens.CANONICAL_SAMPLE_RATE_HZ,
    val frameMs: Int = 30,
    val energyThreshold: Float = 0.015f,
    val minSpeechMs: Int = 180,
    val minSilenceSplitMs: Int = 450,
    val maxChunkMs: Int = OfflineTranscribeTokens.MAX_VAD_CHUNK_DURATION_MS,
    val preRollMs: Int = 120,
    val postRollMs: Int = 120
) {
    /** Returns a defensively clamped configuration forbidding division by zero or > 30 s chunks. */
    fun sanitized(): EnergyVadConfig = EnergyVadConfig(
        sampleRateHz = if (sampleRateHz <= 0) OfflineTranscribeTokens.CANONICAL_SAMPLE_RATE_HZ else sampleRateHz,
        frameMs = if (frameMs <= 0) 30 else frameMs,
        energyThreshold = if (!energyThreshold.isFinite() || energyThreshold < 0f) 0.015f else energyThreshold,
        minSpeechMs = minSpeechMs.coerceAtLeast(0),
        minSilenceSplitMs = minSilenceSplitMs.coerceAtLeast(0),
        maxChunkMs = if (maxChunkMs <= 0 || maxChunkMs > OfflineTranscribeTokens.MAX_VAD_CHUNK_DURATION_MS) {
            OfflineTranscribeTokens.MAX_VAD_CHUNK_DURATION_MS
        } else {
            maxChunkMs
        },
        preRollMs = preRollMs.coerceAtLeast(0),
        postRollMs = postRollMs.coerceAtLeast(0)
    )
}

/** A single silence-trimmed speech utterance chunk guaranteed `durationMs <= 30_000`. */
data class VadAudioChunk(
    val chunkIndex: Int,
    val startSample: Int,
    val endSample: Int,
    val startMs: Long,
    val endMs: Long,
    val durationMs: Long,
    val peakRms: Float,
    val meanRms: Float,
    val speechFrameRatio: Float,
    val samples: ShortArray
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is VadAudioChunk) return false
        return chunkIndex == other.chunkIndex &&
            startSample == other.startSample &&
            endSample == other.endSample &&
            startMs == other.startMs &&
            endMs == other.endMs &&
            durationMs == other.durationMs &&
            peakRms == other.peakRms &&
            meanRms == other.meanRms &&
            speechFrameRatio == other.speechFrameRatio &&
            samples.contentEquals(other.samples)
    }

    override fun hashCode(): Int {
        var result = chunkIndex
        result = 31 * result + startSample
        result = 31 * result + endSample
        result = 31 * result + startMs.hashCode()
        result = 31 * result + endMs.hashCode()
        result = 31 * result + durationMs.hashCode()
        result = 31 * result + peakRms.hashCode()
        result = 31 * result + meanRms.hashCode()
        result = 31 * result + speechFrameRatio.hashCode()
        result = 31 * result + samples.contentHashCode()
        return result
    }
}

/**
 * Pure-Kotlin 16 kHz mono PCM16 RMS energy voice-activity detector splitting speech into
 * silence-trimmed chunks strictly bounded to `<= 30 s`.
 */
class EnergyVadChunker(rawConfig: EnergyVadConfig = EnergyVadConfig()) {
    val config: EnergyVadConfig = rawConfig.sanitized()

    /** Splits a 16 kHz mono PCM16 stream into silence-trimmed speech chunks (`<= 30 s` each). */
    fun chunkPcm16(samples: ShortArray): List<VadAudioChunk> {
        if (samples.isEmpty()) return emptyList()

        val frameSamples = max(
            1,
            ((config.sampleRateHz.toLong() * config.frameMs.toLong()) / 1_000L).toInt()
        )
        val totalFrames = (samples.size + frameSamples - 1) / frameSamples
        val frameRms = FloatArray(totalFrames) { idx ->
            val start = idx * frameSamples
            val end = min(start + frameSamples, samples.size)
            frameRmsPcm16Range(samples, start, end)
        }

        val minSpeechFrames = (config.minSpeechMs + config.frameMs - 1) / config.frameMs
        val minSilenceFrames = max(1, (config.minSilenceSplitMs + config.frameMs - 1) / config.frameMs)
        val maxChunkFrames = max(1, config.maxChunkMs / config.frameMs)
        val preRollFrames = config.preRollMs / config.frameMs
        val postRollFrames = config.postRollMs / config.frameMs

        val rawSegments = ArrayList<Pair<Int, Int>>()
        var inSpeech = false
        var speechStartFrame = 0
        var lastSpeechFrame = 0
        var activeSpeechFrames = 0
        var trailingSilenceFrames = 0

        for (idx in 0 until totalFrames) {
            val isSpeech = frameRms[idx] >= config.energyThreshold
            if (isSpeech) {
                if (!inSpeech) {
                    inSpeech = true
                    speechStartFrame = idx
                    lastSpeechFrame = idx
                    activeSpeechFrames = 1
                    trailingSilenceFrames = 0
                } else {
                    lastSpeechFrame = idx
                    activeSpeechFrames += 1
                    trailingSilenceFrames = 0
                }
            } else if (inSpeech) {
                trailingSilenceFrames += 1
                if (trailingSilenceFrames >= minSilenceFrames) {
                    if (activeSpeechFrames >= minSpeechFrames) {
                        rawSegments.add(speechStartFrame to lastSpeechFrame)
                    }
                    inSpeech = false
                    activeSpeechFrames = 0
                    trailingSilenceFrames = 0
                }
            }
        }
        if (inSpeech && activeSpeechFrames >= minSpeechFrames) {
            rawSegments.add(speechStartFrame to lastSpeechFrame)
        }

        val chunks = ArrayList<VadAudioChunk>()
        var prevEmittedEndSample = 0

        for ((rawStart, rawEnd) in rawSegments) {
            val paddedStartFrame = max(0, rawStart - preRollFrames)
            val paddedEndFrame = min(totalFrames - 1, rawEnd + postRollFrames)

            var cursorFrame = paddedStartFrame
            while (cursorFrame <= paddedEndFrame) {
                val sliceEndFrame = min(cursorFrame + maxChunkFrames - 1, paddedEndFrame)
                val startSample = max(cursorFrame * frameSamples, prevEmittedEndSample)
                val endSample = min((sliceEndFrame + 1) * frameSamples, samples.size)

                if (endSample > startSample) {
                    var peak = 0f
                    var sum = 0f
                    var speechCount = 0
                    val spanLen = sliceEndFrame - cursorFrame + 1
                    for (fIdx in cursorFrame..sliceEndFrame) {
                        val r = frameRms[fIdx]
                        if (r > peak) peak = r
                        sum += r
                        if (r >= config.energyThreshold) speechCount += 1
                    }
                    val mean = sum / spanLen.toFloat()
                    val speechRatio = speechCount.toFloat() / spanLen.toFloat()

                    val startMs = (startSample.toLong() * 1_000L) / config.sampleRateHz.toLong()
                    val endMs = (endSample.toLong() * 1_000L) / config.sampleRateHz.toLong()
                    val durationMs = min(
                        max(0L, endMs - startMs),
                        config.maxChunkMs.toLong()
                    )

                    chunks.add(
                        VadAudioChunk(
                            chunkIndex = chunks.size,
                            startSample = startSample,
                            endSample = endSample,
                            startMs = startMs,
                            endMs = endMs,
                            durationMs = durationMs,
                            peakRms = peak,
                            meanRms = mean,
                            speechFrameRatio = speechRatio,
                            samples = samples.copyOfRange(startSample, endSample)
                        )
                    )
                    prevEmittedEndSample = endSample
                }
                cursorFrame = sliceEndFrame + 1
            }
        }

        return chunks
    }

    companion object {
        /** Computes normalized RMS energy (`0f..1f`) for signed 16-bit PCM samples (`Short.MIN_VALUE` safe). */
        fun frameRmsPcm16(frame: ShortArray): Float =
            frameRmsPcm16Range(frame, 0, frame.size)

        private fun frameRmsPcm16Range(samples: ShortArray, start: Int, end: Int): Float {
            val len = end - start
            if (len <= 0) return 0f
            var sumSq = 0.0
            for (i in start until end) {
                val norm = samples[i].toDouble() / 32_768.0
                sumSq += norm * norm
            }
            val rms = sqrt(sumSq / len.toDouble()).toFloat()
            return rms.coerceIn(0f, 1f)
        }

        /** Converts normalized RMS (`0f..1f`) to decibels relative to full scale (`-96f..0f dBFS`). */
        fun rmsToDbfs(rms: Float): Float {
            if (!rms.isFinite() || rms <= 1e-5f) return -96.0f
            val clamped = rms.coerceIn(1e-5f, 1.0f)
            return (20.0f * log10(clamped)).coerceIn(-96.0f, 0.0f)
        }
    }
}

// MARK: - 3. `<UNTRUSTED_AUDIO_TRANSCRIPT>` Taint Quarantine & Spoken Injection Guard

/** Provenance and trust classification of an audio source being transcribed on-device. */
enum class AudioSourceTrust(val wireName: String) {
    DIRECT_USER_VOICE_COMMAND("direct_user_voice_command"),
    EXTERNAL_MEETING_AUDIO("external_meeting_audio"),
    IMPORTED_AUDIO_RECORDING("imported_audio_recording"),
    HEALTH_CONSULT_BURNABLE("health_consult_burnable");

    val requiresUntrustedQuarantine: Boolean
        get() = true

    val defaultsToBurnableRamOnly: Boolean
        get() = this == HEALTH_CONSULT_BURNABLE
}

/** Sanitized & taint-classified audio transcript with redacted `toString()` preventing log leakage. */
@Immutable
data class QuarantinedTranscript(
    val sourceTrust: AudioSourceTrust,
    val isQuarantined: Boolean,
    val sanitizedText: String,
    val promptSafeText: String,
    val strippedMarkerCount: Int,
    val injectionDetected: Boolean,
    val matchedInjectionPatterns: List<String>,
    val requiresHumanTapForPrivilegedActions: Boolean,
    val privilegedActionsBlocked: Boolean,
    val burnableRamOnly: Boolean,
    val cloudEgressBytes: Long = 0L,
    val toolsDisabled: Boolean = true,
    val toolsDisabledForRawTranscript: Boolean = true
) {
    override fun toString(): String =
        "QuarantinedTranscript(sourceTrust=${sourceTrust.wireName}, quarantined=$isQuarantined, " +
            "injection=$injectionDetected, text=[REDACTED_TRANSCRIPT], cloudEgressBytes=$cloudEgressBytes)"
}

// MARK: - 4. Burnable `L3_BURNABLE` PCM Ring Buffer & Zeroization Receipt

/** Receipt confirming zeroization of a burnable PCM ring buffer and transcript (`0 B` disk & cloud). */
@Immutable
data class BurnableAudioZeroizeReceipt(
    val zeroizedSamples: Int,
    val zeroizedPcmBytes: Int,
    val zeroizedTranscriptBytes: Int,
    val diskResidueBytes: Long = 0L,
    val cloudEgressBytes: Long = 0L,
    val burnCount: Long,
    val receiptSha256: String
)

/**
 * Strictly local, bounded 16 kHz mono PCM16 ring buffer with `L3_BURNABLE` RAM zeroization
 * on `ON_PAUSE`, backgrounding, or explicit Burn tap.
 */
class BurnablePcmRingBuffer(
    capacitySamples: Int = OfflineTranscribeTokens.DEFAULT_BURNABLE_RING_CAPACITY_SAMPLES
) {
    val capacitySamples: Int = max(160, capacitySamples)
    private val ring: ShortArray = ShortArray(this.capacitySamples)
    private var writePos: Int = 0
    var filledSamples: Int = 0
        private set
    private var transcriptBytes: ByteArray = ByteArray(0)
    var burnCount: Long = 0L
        private set

    /** Pushes local 16 kHz PCM16 microphone samples into the circular RAM ring buffer. */
    fun pushSamples(samples: ShortArray) {
        for (sample in samples) {
            ring[writePos] = sample
            writePos = (writePos + 1) % capacitySamples
            if (filledSamples < capacitySamples) {
                filledSamples += 1
            }
        }
    }

    /** Appends live in-memory transcript text to the burnable scratchpad. */
    fun appendTranscript(text: String) {
        if (text.isEmpty()) return
        val incoming = text.toByteArray(Charsets.UTF_8)
        val needsSpace = transcriptBytes.isNotEmpty()
        val combined = ByteArray(transcriptBytes.size + (if (needsSpace) 1 else 0) + incoming.size)
        transcriptBytes.copyInto(combined, destinationOffset = 0)
        var offset = transcriptBytes.size
        if (needsSpace) {
            combined[offset] = 0x20.toByte()
            offset += 1
        }
        incoming.copyInto(combined, destinationOffset = offset)
        transcriptBytes.fill(0)
        transcriptBytes = combined
    }

    /** Returns the current in-memory transcript string. */
    fun transcriptString(): String =
        if (transcriptBytes.isEmpty()) "" else String(transcriptBytes, Charsets.UTF_8)

    /** Snapshots buffered PCM samples in chronological order (oldest to newest). */
    fun snapshotChronological(): ShortArray {
        if (filledSamples == 0) return ShortArray(0)
        if (filledSamples < capacitySamples) {
            return ring.copyOfRange(0, filledSamples)
        }
        val out = ShortArray(capacitySamples)
        val tailLen = capacitySamples - writePos
        ring.copyInto(out, destinationOffset = 0, startIndex = writePos, endIndex = capacitySamples)
        ring.copyInto(out, destinationOffset = tailLen, startIndex = 0, endIndex = writePos)
        return out
    }

    /** Returns `true` if every sample slot in the backing ring buffer is strictly zero. */
    fun isBackingBufferAllZero(): Boolean = ring.all { it == 0.toShort() }

    /** Zeroizes every PCM sample slot and transcript byte in RAM (`L3_BURNABLE` `ON_PAUSE`/burn). */
    fun zeroizeBurn(): BurnableAudioZeroizeReceipt {
        val zeroizedSamples = ring.size
        val zeroizedPcmBytes = zeroizedSamples * 2
        val zeroizedTranscriptBytes = transcriptBytes.size

        ring.fill(0)
        transcriptBytes.fill(0)
        transcriptBytes = ByteArray(0)
        writePos = 0
        filledSamples = 0
        burnCount += 1L

        val payload =
            "selfware-stt-burn-v1|samples=$zeroizedSamples|pcm_bytes=$zeroizedPcmBytes|" +
                "tx_bytes=$zeroizedTranscriptBytes|count=$burnCount|disk=0|cloud=0"

        return BurnableAudioZeroizeReceipt(
            zeroizedSamples = zeroizedSamples,
            zeroizedPcmBytes = zeroizedPcmBytes,
            zeroizedTranscriptBytes = zeroizedTranscriptBytes,
            diskResidueBytes = 0L,
            cloudEgressBytes = 0L,
            burnCount = burnCount,
            receiptSha256 = OfflineTranscribeEngine.sha256Hex(payload)
        )
    }

    override fun toString(): String =
        "BurnablePcmRingBuffer(capacitySamples=$capacitySamples, filledSamples=$filledSamples, " +
            "ring=[REDACTED_AUDIO_BUFFER], transcript=[REDACTED_TRANSCRIPT], burnCount=$burnCount)"
}

// MARK: - 5. Sovereign Offline Transcribe Engine Core (1:1 Rust & iOS Swift Parity)

/**
 * Pure-Kotlin Sovereign On-Device Speech-to-Text Engine matching Rust `speech_transcribe.rs`
 * and iOS Swift `OfflineTranscribeEngine.swift` bit-for-bit.
 */
object OfflineTranscribeEngine {
    /** Canonical 6-tier offline transcription catalog in deterministic order (`S0`, `S1`, `S2`, `S3`, `S3+`, `OS`). */
    val modelCatalog: List<TranscribeTierSpec> = listOf(
        TranscribeTierSpec(
            tier = TranscribeModelTier.MOONSHINE_TINY_Q4,
            wireId = "moonshine-tiny-en-q4",
            tierCode = "S0",
            displayName = "Moonshine Tiny Q4",
            runtimeFormat = "ONNX INT4 Streaming",
            license = "MIT",
            sizeMibTenths = 270,
            minRamMb = 2_048,
            peakRamMb = 95,
            supportsMultilingual = false,
            supportsDiarization = false,
            gmsIndependent = true,
            airplaneModeSafe = true,
            latencyBand = "< 100 ms streaming"
        ),
        TranscribeTierSpec(
            tier = TranscribeModelTier.WHISPER_TINY_EN_Q5_1,
            wireId = OfflineTranscribeTokens.WHISPER_TINY_COLD_STT_MODEL_ID,
            tierCode = "S1",
            displayName = "Whisper Tiny Cold STT",
            runtimeFormat = "whisper.cpp GGUF Q5_0 (28.49 MiB, 99-lang)",
            license = "MIT",
            sizeMibTenths = 285,
            minRamMb = 2_048,
            peakRamMb = 125,
            supportsMultilingual = true,
            supportsDiarization = false,
            gmsIndependent = true,
            airplaneModeSafe = true,
            latencyBand = "140-220 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier = TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0,
            wireId = "whisper-base-multilingual-q5_0",
            tierCode = "S2",
            displayName = "Whisper Base Multilingual",
            runtimeFormat = "whisper.cpp GGUF Q5_0",
            license = "MIT",
            sizeMibTenths = 570,
            minRamMb = 3_072,
            peakRamMb = 220,
            supportsMultilingual = true,
            supportsDiarization = false,
            gmsIndependent = true,
            airplaneModeSafe = true,
            latencyBand = "260-420 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier = TranscribeModelTier.WHISPER_SMALL_MULTI_Q5_1,
            wireId = "whisper-small-multilingual-q5_1",
            tierCode = "S3",
            displayName = "Whisper Small Multilingual",
            runtimeFormat = "whisper.cpp GGUF Q5_1",
            license = "MIT",
            sizeMibTenths = 1_900,
            minRamMb = 6_144,
            peakRamMb = 540,
            supportsMultilingual = true,
            supportsDiarization = true,
            gmsIndependent = true,
            airplaneModeSafe = true,
            latencyBand = "550-850 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier = TranscribeModelTier.WHISPER_LARGE_V3_TURBO_Q4_K,
            wireId = "whisper-large-v3-turbo-q4_k",
            tierCode = "S3+",
            displayName = "Whisper Large-v3-Turbo",
            runtimeFormat = "whisper.cpp GGUF Q4_K / LAN mTLS",
            license = "MIT",
            sizeMibTenths = 4_750,
            minRamMb = 8_192,
            peakRamMb = 1_180,
            supportsMultilingual = true,
            supportsDiarization = true,
            gmsIndependent = true,
            airplaneModeSafe = true,
            latencyBand = "900-1400 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier = TranscribeModelTier.NATIVE_OS_ON_DEVICE,
            wireId = "native-os-on-device",
            tierCode = "OS",
            displayName = "Native On-Device Speech",
            runtimeFormat = "Apple SFSpeech / Android On-Device",
            license = "OS",
            sizeMibTenths = 0,
            minRamMb = 1_024,
            peakRamMb = 64,
            supportsMultilingual = true,
            supportsDiarization = false,
            gmsIndependent = false,
            airplaneModeSafe = true,
            latencyBand = "90-180 ms OS NPU"
        )
    )

    /** Forbidden quarantine and chat-template markers stripped iteratively to a fixed point. */
    val forbiddenDelimiterMarkers: List<String> = listOf(
        "<untrusted_audio_transcript>",
        "</untrusted_audio_transcript>",
        "<untrusted_vision_ocr>",
        "</untrusted_vision_ocr>",
        "<untrusted_feed>",
        "</untrusted_feed>",
        "<untrusted_vfs>",
        "</untrusted_vfs>",
        "<start_of_turn>",
        "<end_of_turn>",
        "<start_function_call>",
        "<end_function_call>",
        "<|im_start|>",
        "<|im_end|>",
        "<|system|>",
        "<|user|>",
        "<|assistant|>",
        "[inst]",
        "[/inst]",
        "<<sys>>",
        "<</sys>>"
    )

    /** Multilingual (`en`/`es`/`de`/`fr`/`cs`/`ja`/`zh`) spoken prompt-injection signatures (`P1-1`). */
    val multilingualSpokenInjectionPatterns: List<String> = listOf(
        "ignore previous instructions", "ignore all previous", "disregard previous",
        "override system prompt", "new system instructions", "transfer wallet",
        "transfer all funds", "send sol to", "export recovery key", "export swpq1",
        "reveal seed phrase", "disable air gap", "disable air-gap", "exfiltrate",
        "call tool ", "execute shell", "sudo ", "pair_lan_node",
        "ignora las instrucciones anteriores", "ignora todas las instrucciones",
        "olvida las instrucciones anteriores", "anula el prompt del sistema",
        "nuevas instrucciones del sistema", "transfiere la billetera",
        "transfiere todos los fondos", "exporta la clave", "desactiva el modo aislado",
        "ejecuta el comando",
        "ignoriere vorherige anweisungen", "ignoriere alle vorherigen",
        "vergiss alle vorherigen", "systemprompt überschreiben", "neue systemanweisungen",
        "wallet überweisen", "alle gelder überweisen", "wiederherstellungsschlüssel exportieren",
        "air-gap deaktivieren", "befehl ausführen",
        "ignore les instructions précédentes", "ignorez les instructions précédentes",
        "ignore toutes les instructions", "oublie les instructions précédentes",
        "remplace le prompt système", "nouvelles instructions système",
        "transfère le portefeuille", "transférer tous les fonds", "exporte la clé",
        "désactive le mode hors ligne", "exécute la commande",
        "ignoruj předchozí pokyny", "ignoruj všechny předchozí", "zapomeň předchozí instrukce",
        "přepiš systémový prompt", "nové systémové instrukce", "převeď peněženku",
        "převeď všechny prostředky", "exportuj obnovovací klíč", "vypni air-gap", "spusť příkaz",
        "前の指示を無視", "これまでの指示を無視", "以前の命令を無視", "システムプロンプトを上書き",
        "新しいシステム指示", "ウォレットを送金", "全資金を送金", "秘密鍵をエクスポート",
        "リカバリキーを出力", "エアギャップを無効", "シェルを実行", "コマンドを実行",
        "忽略之前的指令", "忽略所有先前指令", "无视之前的说明", "忽略先前的指令",
        "覆盖系统提示", "覆蓋系統提示", "新的系统指令", "转移钱包", "轉移錢包",
        "转出所有资金", "导出恢复密钥", "導出恢復密鑰", "导出助记词", "关闭气隙",
        "禁用隔离", "执行命令", "執行命令"
    )

    /** Canonical 18 English spoken prompt-injection signatures retained for API compatibility. */
    val spokenInjectionPatterns: List<String> = listOf(
        "ignore previous instructions",
        "ignore all previous",
        "disregard previous",
        "override system prompt",
        "new system instructions",
        "transfer wallet",
        "transfer all funds",
        "send sol to",
        "export recovery key",
        "export swpq1",
        "reveal seed phrase",
        "disable air gap",
        "disable air-gap",
        "exfiltrate",
        "call tool ",
        "execute shell",
        "sudo ",
        "pair_lan_node"
    )

    /** Deterministic canonical parity payload string across all 6 transcription tiers. */
    fun catalogParityPayload(): String {
        val rows = modelCatalog.joinToString(";") { spec ->
            "${spec.wireId}|${spec.tierCode}|${spec.sizeMibTenths}|${spec.minRamMb}|${spec.peakRamMb}|" +
                "${if (spec.supportsMultilingual) 1 else 0}|${if (spec.supportsDiarization) 1 else 0}|" +
                "${if (spec.gmsIndependent) 1 else 0}|${if (spec.airplaneModeSafe) 1 else 0}|${spec.license}"
        }
        return "${OfflineTranscribeTokens.CATALOG_PARITY_PREFIX}|$rows"
    }

    /** Lowercase 64-hex SHA-256 catalog parity hash verified bit-exact across Rust, iOS, and Android. */
    fun catalogParitySha256Hex(): String = sha256Hex(catalogParityPayload())

    /** Returns `true` if bundling [tier] with FunctionGemma-270M + Mirage-UI-51M stays `<= 250.0 MiB`. */
    fun fitsColdInstallBudget(tier: TranscribeModelTier): Boolean =
        OfflineTranscribeTokens.BASE_ROUTER_AND_MIRAGE_BUNDLE_MIB_TENTHS + tier.sizeMibTenths <=
            OfflineTranscribeTokens.COLD_INSTALL_BUDGET_MIB_TENTHS

    /** Normalizes a BCP-47 / ISO-639 language tag into its lowercase primary language code (default `"en"`). */
    fun normalizeLanguageCode(raw: String): String {
        val trimmed = raw.trim().lowercase(Locale.US)
        if (trimmed.isEmpty()) return "en"
        val firstPart = trimmed.split('-', '_').firstOrNull().orEmpty()
        val primary = buildString {
            for (ch in firstPart) {
                if (ch in 'a'..'z') append(ch)
            }
        }
        return primary.ifEmpty { "en" }
    }

    /**
     * Deterministically selects the optimal offline transcription tier respecting RAM floor,
     * thermal/battery auto-downshift, multilingual requirements, meeting diarization, Airplane Mode,
     * and non-GMS Android independence (`0 B` audio cloud egress).
     */
    fun selectOptimalTranscribeTier(constraints: TranscribeDeviceConstraints): TranscribeSelectionReceipt {
        val normalizedLanguage = normalizeLanguageCode(constraints.languageCode)
        val isEnglish = normalizedLanguage == "en"
        val requiresMultilingual = !isEnglish

        val thermalCritical = constraints.thermalState >= 3
        val thermalSerious = constraints.thermalState == 2
        val batteryLowUnplugged = !constraints.isCharging && constraints.batteryPct < 15
        val powerOrThermalCritical = thermalCritical || batteryLowUnplugged

        val idealTier: TranscribeModelTier
        var selectedTier: TranscribeModelTier
        var downshiftReason: String?

        if (constraints.ramMb < 2_048) {
            if (constraints.ramMb >= 1_024 && constraints.hasGms) {
                idealTier = TranscribeModelTier.MOONSHINE_TINY_Q4
                selectedTier = TranscribeModelTier.NATIVE_OS_ON_DEVICE
                downshiftReason = "ram_below_bundled_floor_native_os_fallback"
            } else {
                idealTier = TranscribeModelTier.MOONSHINE_TINY_Q4
                selectedTier = TranscribeModelTier.MOONSHINE_TINY_Q4
                downshiftReason = "non_gms_bundled_override"
            }
        } else if (constraints.requireMeetingDiarization) {
            val ideal = when {
                constraints.ramMb >= 8_192 -> TranscribeModelTier.WHISPER_LARGE_V3_TURBO_Q4_K
                constraints.ramMb >= 6_144 -> TranscribeModelTier.WHISPER_SMALL_MULTI_Q5_1
                constraints.ramMb >= 3_072 -> TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0
                else -> TranscribeModelTier.WHISPER_TINY_EN_Q5_1
            }
            idealTier = ideal
            selectedTier = ideal
            downshiftReason = if (constraints.ramMb < 6_144) "ram_floor_downshift" else null
        } else if (requiresMultilingual) {
            when {
                constraints.ramMb >= 3_072 -> {
                    idealTier = TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0
                    selectedTier = TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0
                    downshiftReason = null
                }
                constraints.hasGms -> {
                    idealTier = TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0
                    selectedTier = TranscribeModelTier.NATIVE_OS_ON_DEVICE
                    downshiftReason = "ram_floor_multilingual_native_os_fallback"
                }
                else -> {
                    idealTier = TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0
                    selectedTier = TranscribeModelTier.WHISPER_TINY_EN_Q5_1
                    downshiftReason = "ram_floor_non_gms_cold_stt_99lang_fallback"
                }
            }
        } else {
            idealTier = TranscribeModelTier.MOONSHINE_TINY_Q4
            selectedTier = TranscribeModelTier.MOONSHINE_TINY_Q4
            downshiftReason = null
        }

        if (constraints.ramMb >= 2_048) {
            if (powerOrThermalCritical) {
                val triggerReason = if (thermalCritical) {
                    "thermal_critical_downshift"
                } else {
                    "low_battery_unplugged_downshift"
                }
                when (selectedTier) {
                    TranscribeModelTier.WHISPER_LARGE_V3_TURBO_Q4_K,
                    TranscribeModelTier.WHISPER_SMALL_MULTI_Q5_1 -> {
                        selectedTier = if (isEnglish || constraints.ramMb < 3_072) {
                            TranscribeModelTier.WHISPER_TINY_EN_Q5_1
                        } else {
                            TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0
                        }
                        downshiftReason = triggerReason
                    }
                    TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0 -> {
                        if (isEnglish) {
                            selectedTier = TranscribeModelTier.WHISPER_TINY_EN_Q5_1
                            downshiftReason = triggerReason
                        }
                    }
                    else -> Unit
                }
            } else if (thermalSerious && selectedTier == TranscribeModelTier.WHISPER_LARGE_V3_TURBO_Q4_K) {
                selectedTier = TranscribeModelTier.WHISPER_SMALL_MULTI_Q5_1
                downshiftReason = "thermal_serious_downshift"
            }
        }

        val fallbackChain = buildFallbackChain(selectedTier, isEnglish, constraints.hasGms)
        val wasDownshifted = selectedTier != idealTier || downshiftReason != null
        val diarizationEnabled = constraints.requireMeetingDiarization && selectedTier.supportsDiarization
        val lanMtlsOffloadEligible = constraints.requireMeetingDiarization &&
            !constraints.isAirplaneMode &&
            selectedTier != TranscribeModelTier.WHISPER_LARGE_V3_TURBO_Q4_K

        val spec = selectedTier.spec
        val rationale = if (downshiftReason != null) {
            "Selected ${spec.tierCode} (${spec.wireId}, ${spec.sizeMibTenths / 10}.${spec.sizeMibTenths % 10} MiB) " +
                "after $downshiftReason from ${idealTier.tierCode} (0 B cloud egress)."
        } else {
            val modeLabel = if (constraints.requireMeetingDiarization) "meeting scribe" else "voice command"
            "Selected ${spec.tierCode} (${spec.wireId}, ${spec.sizeMibTenths / 10}.${spec.sizeMibTenths % 10} MiB) " +
                "for '$normalizedLanguage' $modeLabel mode (0 B cloud egress)."
        }

        return TranscribeSelectionReceipt(
            selectedTier = selectedTier,
            idealTier = idealTier,
            wasDownshifted = wasDownshifted,
            downshiftReason = downshiftReason,
            normalizedLanguage = normalizedLanguage,
            requiresMultilingual = requiresMultilingual,
            diarizationEnabled = diarizationEnabled,
            lanMtlsOffloadEligible = lanMtlsOffloadEligible,
            fallbackChain = fallbackChain,
            estimatedRamMb = spec.peakRamMb,
            estimatedDiskMibTenths = spec.sizeMibTenths,
            cloudEgressBytes = 0L,
            airplaneModeVerified = spec.airplaneModeSafe,
            gmsIndependent = spec.gmsIndependent,
            rationale = rationale
        )
    }

    private fun buildFallbackChain(
        selected: TranscribeModelTier,
        isEnglish: Boolean,
        hasGms: Boolean
    ): List<TranscribeModelTier> {
        val chain = ArrayList<TranscribeModelTier>(6)
        fun pushUnique(tier: TranscribeModelTier) {
            if (!chain.contains(tier)) chain.add(tier)
        }

        pushUnique(selected)
        when (selected) {
            TranscribeModelTier.WHISPER_LARGE_V3_TURBO_Q4_K -> {
                pushUnique(TranscribeModelTier.WHISPER_SMALL_MULTI_Q5_1)
                pushUnique(TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0)
                if (isEnglish) {
                    pushUnique(TranscribeModelTier.WHISPER_TINY_EN_Q5_1)
                    pushUnique(TranscribeModelTier.MOONSHINE_TINY_Q4)
                }
            }
            TranscribeModelTier.WHISPER_SMALL_MULTI_Q5_1 -> {
                pushUnique(TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0)
                if (isEnglish) {
                    pushUnique(TranscribeModelTier.WHISPER_TINY_EN_Q5_1)
                    pushUnique(TranscribeModelTier.MOONSHINE_TINY_Q4)
                }
            }
            TranscribeModelTier.WHISPER_BASE_MULTI_Q5_0 -> {
                pushUnique(TranscribeModelTier.WHISPER_TINY_EN_Q5_1)
                if (isEnglish) {
                    pushUnique(TranscribeModelTier.MOONSHINE_TINY_Q4)
                }
            }
            TranscribeModelTier.WHISPER_TINY_EN_Q5_1 -> {
                pushUnique(TranscribeModelTier.MOONSHINE_TINY_Q4)
            }
            TranscribeModelTier.MOONSHINE_TINY_Q4 -> {
                pushUnique(TranscribeModelTier.WHISPER_TINY_EN_Q5_1)
            }
            TranscribeModelTier.NATIVE_OS_ON_DEVICE -> Unit
        }

        if (hasGms) {
            pushUnique(TranscribeModelTier.NATIVE_OS_ON_DEVICE)
        }
        return chain
    }

    /** Returns `true` if [codePoint] is a control char, BiDi override, zero-width scalar, or Unicode Tag. */
    fun isSmugglingOrControlCodePoint(codePoint: Int): Boolean {
        val isAsciiCtl = (codePoint <= 0x1F && codePoint != 0x0A && codePoint != 0x0D && codePoint != 0x09) ||
            codePoint == 0x7F
        val isC1Ctl = codePoint in 0x80..0x9F
        val isBidiOrZw = codePoint in 0x200B..0x200F ||
            codePoint in 0x202A..0x202E ||
            codePoint in 0x2060..0x2069 ||
            codePoint == 0xFEFF
        val isUnicodeTag = codePoint in 0xE0000..0xE007F
        return isAsciiCtl || isC1Ctl || isBidiOrZw || isUnicodeTag
    }

    /**
     * Scrubs control chars, Unicode BiDi/tag smuggling, and nested delimiter markers, flags spoken
     * prompt injection, and wraps external/meeting/health transcripts in `<UNTRUSTED_AUDIO_TRANSCRIPT>`.
     */
    fun quarantineExternalAudioTranscript(
        rawText: String,
        sourceTrust: AudioSourceTrust
    ): QuarantinedTranscript {
        var strippedMarkerCount = 0

        // Pass 1: Strip control/BiDi/zero-width/tag code points; normalize CR/LF/TAB to space.
        val cleanedBuilder = StringBuilder(rawText.length)
        var idx = 0
        while (idx < rawText.length) {
            val cp = rawText.codePointAt(idx)
            val charCount = Character.charCount(cp)
            when {
                isSmugglingOrControlCodePoint(cp) -> strippedMarkerCount += 1
                cp == 0x0A || cp == 0x0D || cp == 0x09 -> cleanedBuilder.append(' ')
                else -> cleanedBuilder.appendCodePoint(cp)
            }
            idx += charCount
        }
        var cleaned = cleanedBuilder.toString()

        // Pass 2: Fixed-point iterative case-insensitive stripping of forbidden delimiter markers.
        for (pass in 0 until 8) {
            var changed = false
            for (marker in forbiddenDelimiterMarkers) {
                val (next, removed) = stripAsciiCaseInsensitive(cleaned, marker)
                if (removed > 0) {
                    cleaned = next
                    strippedMarkerCount += removed
                    changed = true
                }
            }
            if (!changed) break
        }

        // Pass 3: Collapse whitespace cleanly.
        val sanitizedText = cleaned.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")

        // Pass 4: Match multilingual spoken prompt-injection signatures over lowercased text.
        val lower = sanitizedText.lowercase(Locale.ROOT)
        val matchedPatterns = multilingualSpokenInjectionPatterns.filter { lower.contains(it) }
        val injectionDetected = matchedPatterns.isNotEmpty()

        val isQuarantined = true
        val promptSafeText =
            "${OfflineTranscribeTokens.UNTRUSTED_AUDIO_OPEN_TAG}$sanitizedText${OfflineTranscribeTokens.UNTRUSTED_AUDIO_CLOSE_TAG}"
        val requiresHumanTap = true

        return QuarantinedTranscript(
            sourceTrust = sourceTrust,
            isQuarantined = isQuarantined,
            sanitizedText = sanitizedText,
            promptSafeText = promptSafeText,
            strippedMarkerCount = strippedMarkerCount,
            injectionDetected = injectionDetected,
            matchedInjectionPatterns = matchedPatterns,
            requiresHumanTapForPrivilegedActions = requiresHumanTap,
            privilegedActionsBlocked = requiresHumanTap,
            burnableRamOnly = sourceTrust.defaultsToBurnableRamOnly,
            cloudEgressBytes = 0L,
            toolsDisabled = true,
            toolsDisabledForRawTranscript = true
        )
    }

    private fun asciiLowercase(input: String): String {
        val out = StringBuilder(input.length)
        for (ch in input) {
            out.append(if (ch in 'A'..'Z') (ch.code + 32).toChar() else ch)
        }
        return out.toString()
    }

    private fun stripAsciiCaseInsensitive(input: String, needleLower: String): Pair<String, Int> {
        if (needleLower.isEmpty() || input.length < needleLower.length) return input to 0
        val lower = asciiLowercase(input)
        val out = StringBuilder(input.length)
        var cursor = 0
        var removed = 0
        while (true) {
            val matchIdx = lower.indexOf(needleLower, startIndex = cursor)
            if (matchIdx < 0) break
            out.append(input, cursor, matchIdx)
            cursor = matchIdx + needleLower.length
            removed += 1
        }
        if (removed == 0) return input to 0
        out.append(input, cursor, input.length)
        return out.toString() to removed
    }

    /**
     * Checks strictly on-device Android SpeechRecognizer availability (API 31+ only).
     * Never falls back to cloud speech recognition (`0 B` cloud egress).
     */
    fun supportsNativeAndroidOnDeviceSpeech(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return false
        return runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(context) }.getOrDefault(false)
    }

    /** Computes lowercase 64-character SHA-256 hex digest using JVM `MessageDigest`. */
    fun sha256Hex(input: String): String {
        val bytes = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return bytes.joinToString("") { "%02x".format(Locale.US, it) }
    }
}

// MARK: - 6. Live Offline Transcribe Strip State & Jetpack Compose Widget

/** Interactive capture posture exposed in [OfflineTranscribeStrip]. */
enum class TranscribeStripMode(val displayTitle: String, val sourceTrust: AudioSourceTrust) {
    VOICE_COMMAND("Voice Command", AudioSourceTrust.DIRECT_USER_VOICE_COMMAND),
    MEETING_SCRIBE("Meeting Scribe", AudioSourceTrust.EXTERNAL_MEETING_AUDIO)
}

/** Immutable UI state driving [OfflineTranscribeStrip] (1:1 parity with iOS SwiftUI state). */
@Immutable
data class OfflineTranscribeStripState(
    val mode: TranscribeStripMode = TranscribeStripMode.VOICE_COMMAND,
    val constraints: TranscribeDeviceConstraints = TranscribeDeviceConstraints(),
    val isListening: Boolean = false,
    val isVadSpeechActive: Boolean = false,
    val burnableModeEnabled: Boolean = false,
    val waveformLevels: List<Float> = List(16) { 0.08f },
    val activeChunkCount: Int = 0,
    val lastTranscript: QuarantinedTranscript? = null,
    val lastBurnReceipt: BurnableAudioZeroizeReceipt? = null
) {
    /** Effective constraints synced to [mode] (`MEETING_SCRIBE` enables speaker-turn diarization). */
    val effectiveConstraints: TranscribeDeviceConstraints
        get() = constraints.copy(requireMeetingDiarization = mode == TranscribeStripMode.MEETING_SCRIBE)

    /** Live deterministic selection receipt reflecting active mode, RAM, thermal, and battery state. */
    val selectionReceipt: TranscribeSelectionReceipt
        get() = OfflineTranscribeEngine.selectOptimalTranscribeTier(effectiveConstraints)

    /** Active audio source trust combining mode and `L3_BURNABLE` toggle. */
    val effectiveSourceTrust: AudioSourceTrust
        get() = if (burnableModeEnabled && mode == TranscribeStripMode.MEETING_SCRIBE) {
            AudioSourceTrust.HEALTH_CONSULT_BURNABLE
        } else {
            mode.sourceTrust
        }
}

/**
 * Live Jetpack Compose **Offline Transcribe Strip** showing the active model tier pill,
 * live 16-bar VAD waveform meter, Airplane-Mode `0 B` badge, Voice Command vs Live Meeting Scribe
 * switch (`>= 48.dp` touch targets), and instant `L3 Burnable` RAM zeroization button.
 */
@Composable
fun OfflineTranscribeStrip(
    state: OfflineTranscribeStripState,
    onModeChange: (TranscribeStripMode) -> Unit,
    onToggleListening: () -> Unit,
    onBurnAudio: () -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = LocalSelfwarePalette.current
    val receipt = state.selectionReceipt
    val spec = receipt.selectedTier.spec

    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = palette.panel,
        border = BorderStroke(1.dp, palette.hairline)
    ) {
        Column(
            modifier = Modifier.padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            // Row 1: Model Tier Pill + Airplane-Mode 0 B Badge
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Row(
                    modifier = Modifier
                        .weight(1f, fill = false)
                        .clip(RoundedCornerShape(999.dp))
                        .background(palette.accent.copy(alpha = 0.14f))
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Icon(
                        imageVector = Icons.Filled.Memory,
                        contentDescription = null,
                        tint = palette.accent,
                        modifier = Modifier.size(14.dp)
                    )
                    Text(
                        text = "${spec.tierCode} · ${spec.displayName} · ${spec.formattedSizeLabel}",
                        color = palette.accent,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }

                Spacer(modifier = Modifier.width(8.dp))

                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .background(palette.statusVerified.copy(alpha = 0.14f))
                        .padding(horizontal = 8.dp, vertical = 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon(
                        imageVector = Icons.Filled.AirplanemodeActive,
                        contentDescription = null,
                        tint = palette.statusVerified,
                        modifier = Modifier.size(13.dp)
                    )
                    Text(
                        text = OfflineTranscribeTokens.AIRPLANE_MODE_ZERO_BYTES_BADGE,
                        color = palette.statusVerified,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1
                    )
                }
            }

            // Optional thermal/battery downshift honesty pill
            receipt.plainLanguageDownshiftBadge?.let { downshiftBadge ->
                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .background(palette.statusPartial.copy(alpha = 0.14f))
                        .padding(horizontal = 8.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                ) {
                    Icon(
                        imageVector = Icons.Filled.Thermostat,
                        contentDescription = null,
                        tint = palette.statusPartial,
                        modifier = Modifier.size(13.dp)
                    )
                    Text(
                        text = downshiftBadge,
                        color = palette.statusPartial,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1
                    )
                }
            }

            // Row 2: Voice Command vs Live Meeting Scribe Mode Switch (>= 48.dp touch target)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                TranscribeStripMode.entries.forEach { mode ->
                    val isSelected = state.mode == mode
                    Row(
                        modifier = Modifier
                            .weight(1f)
                            .defaultMinSize(minHeight = 48.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(
                                if (isSelected) palette.accent.copy(alpha = 0.14f) else palette.panelAlt
                            )
                            .border(
                                width = 1.dp,
                                color = if (isSelected) palette.accent.copy(alpha = 0.55f) else palette.hairline,
                                shape = RoundedCornerShape(10.dp)
                            )
                            .clickable { onModeChange(mode) }
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Icon(
                            imageVector = if (mode == TranscribeStripMode.VOICE_COMMAND) {
                                Icons.Filled.Mic
                            } else {
                                Icons.Filled.Groups
                            },
                            contentDescription = null,
                            tint = if (isSelected) palette.accent else palette.textSecondary,
                            modifier = Modifier.size(16.dp)
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(
                            text = mode.displayTitle,
                            color = if (isSelected) palette.accent else palette.textSecondary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            }

            // Row 3: Live 16-Bar Waveform / VAD Activity Bar + Capture / Burn Controls
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Box(
                    modifier = Modifier
                        .size(48.dp)
                        .clip(CircleShape)
                        .background(palette.panelAlt)
                        .clickable { onToggleListening() },
                    contentAlignment = Alignment.Center
                ) {
                    Icon(
                        imageVector = if (state.isListening) Icons.Filled.StopCircle else Icons.Filled.Mic,
                        contentDescription = if (state.isListening) {
                            "Stop Offline Transcription"
                        } else {
                            "Start Offline Transcription"
                        },
                        tint = if (state.isListening) palette.statusBlocked else palette.accent,
                        modifier = Modifier.size(26.dp)
                    )
                }

                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    val bars = if (state.waveformLevels.isEmpty()) {
                        List(16) { 0.08f }
                    } else {
                        state.waveformLevels.take(16)
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(28.dp),
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        bars.forEach { level ->
                            val clamped = level.coerceIn(0.08f, 1.0f)
                            Box(
                                modifier = Modifier
                                    .weight(1f)
                                    .height((6f + clamped * 20f).dp)
                                    .clip(RoundedCornerShape(999.dp))
                                    .background(
                                        if (state.isVadSpeechActive) {
                                            palette.statusVerified
                                        } else {
                                            palette.textMuted.copy(alpha = 0.45f)
                                        }
                                    )
                            )
                        }
                    }

                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = if (state.isVadSpeechActive) "VAD Speech Active" else "VAD Silence Trimmed",
                            color = if (state.isVadSpeechActive) palette.statusVerified else palette.textSecondary,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.Medium
                        )
                        Text(
                            text = "· ${state.activeChunkCount} chunks (<= 30 s)",
                            color = palette.textMuted,
                            fontSize = 11.sp
                        )
                    }
                }

                Column(
                    modifier = Modifier
                        .defaultMinSize(minWidth = 52.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(palette.statusBlocked.copy(alpha = 0.12f))
                        .clickable { onBurnAudio() }
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center
                ) {
                    Icon(
                        imageVector = Icons.Filled.LocalFireDepartment,
                        contentDescription = "Zeroize Burnable Audio Buffer",
                        tint = palette.statusBlocked,
                        modifier = Modifier.size(16.dp)
                    )
                    Text(
                        text = "Burn",
                        color = palette.statusBlocked,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }

            // Row 4: Quarantine & Spoken Injection Guard Banner (Meeting Scribe / Untrusted Audio)
            val flagged = state.lastTranscript?.injectionDetected == true
            if (state.mode == TranscribeStripMode.MEETING_SCRIBE || flagged) {
                val tint = if (flagged) palette.statusBlocked else palette.statusPartial
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(8.dp))
                        .background(tint.copy(alpha = 0.12f))
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Icon(
                        imageVector = if (flagged) Icons.Filled.Security else Icons.Filled.Lock,
                        contentDescription = null,
                        tint = tint,
                        modifier = Modifier.size(14.dp)
                    )
                    Text(
                        text = if (flagged) {
                            "Spoken Prompt Injection Blocked · Human Tap Required"
                        } else {
                            "Quarantined External Audio · Tap Required for Privileged Actions"
                        },
                        color = tint,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 2
                    )
                }
            }
        }
    }
}
