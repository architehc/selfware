package design.selfware.substrate.voice

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import androidx.core.content.ContextCompat
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PhiVisemeMapper
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.io.File
import java.util.Locale
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.ln1p
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

enum class VoiceCaptureMode(val label: String) {
    PUSH_TO_TALK("Push-to-Talk"),
    HANDS_FREE("Hands-Free")
}

/** 1-tap quick voice-morph suggestion surfaced inside the live listening panel. */
data class QuickVoiceMorphChip(
    val label: String,
    val instruction: String
)

/** Result of analyzing a mono PCM frame into 16 normalized spectrum bands and normalized RMS. */
data class PcmSpectrumFrame(
    val bands: List<Float>,
    val rms: Float
) {
    companion object {
        val SILENCE = PcmSpectrumFrame(
            bands = List(PcmSpectrumAnalyzer.BAND_COUNT) { 0f },
            rms = 0f
        )
    }
}

/**
 * Pure-Kotlin, zero-dependency 16-band audio spectrum & RMS analyzer over mono PCM frames.
 *
 * Uses a Hann-windowed 512-point radix-2 Cooley-Tukey FFT pooled into 16 contiguous
 * logarithmically spaced speech & harmonic bands (`80 Hz` – `7600 Hz`) so pure tones
 * anywhere in the vocal spectrum resolve cleanly with zero blind spots between bins.
 */
object PcmSpectrumAnalyzer {
    const val BAND_COUNT: Int = 16
    const val TARGET_SAMPLE_RATE: Int = 16_000
    const val FFT_SIZE: Int = 512
    const val MIN_FREQUENCY_HZ: Double = 80.0
    const val MAX_FREQUENCY_HZ: Double = 7_600.0

    val bandEdgesHz: DoubleArray = DoubleArray(BAND_COUNT + 1) { idx ->
        val ratio = MAX_FREQUENCY_HZ / MIN_FREQUENCY_HZ
        MIN_FREQUENCY_HZ * ratio.pow(idx.toDouble() / BAND_COUNT.toDouble())
    }

    /** Analyzes 16-bit signed mono PCM samples into 16 normalized bands (`0f..1f`) and RMS (`0f..1f`). */
    fun analyzePcm16(samples: ShortArray, sampleRate: Int = TARGET_SAMPLE_RATE): PcmSpectrumFrame {
        if (samples.isEmpty() || sampleRate <= 0) return PcmSpectrumFrame.SILENCE
        val floats = FloatArray(samples.size) { idx ->
            (samples[idx].toFloat() / 32768f).coerceIn(-1f, 1f)
        }
        return analyzeFloat(floats, sampleRate)
    }

    /** Analyzes mono float PCM samples (`-1f..1f`) into 16 normalized bands (`0f..1f`) and RMS (`0f..1f`). */
    fun analyzeFloat(samples: FloatArray, sampleRate: Int = TARGET_SAMPLE_RATE): PcmSpectrumFrame {
        if (samples.isEmpty() || sampleRate <= 0) return PcmSpectrumFrame.SILENCE

        val windowCount = min(samples.size, FFT_SIZE)
        val startOffset = samples.size - windowCount

        var sumSquares = 0.0
        val re = DoubleArray(FFT_SIZE)
        val im = DoubleArray(FFT_SIZE)
        var windowSum = 0.0

        for (i in 0 until windowCount) {
            val raw = samples[startOffset + i]
            val s = if (raw.isFinite()) raw.toDouble().coerceIn(-1.0, 1.0) else 0.0
            sumSquares += s * s
            val hann = if (windowCount > 1) {
                0.5 * (1.0 - cos((2.0 * PI * i.toDouble()) / (windowCount - 1).toDouble()))
            } else {
                1.0
            }
            re[i] = s * hann
            windowSum += hann
        }

        val rawRms = sqrt(sumSquares / windowCount.toDouble())
        val normalizedRms = clampUnit(rawRms * 6.0)
        if (rawRms <= 1e-9) {
            return PcmSpectrumFrame.SILENCE
        }

        radix2Fft(re, im)

        val halfBins = FFT_SIZE / 2
        val normDenom = max(1.0, windowSum)
        val magnitudes = DoubleArray(halfBins)
        for (bin in 1 until halfBins) {
            val mag = (2.0 * hypot(re[bin], im[bin])) / normDenom
            magnitudes[bin] = if (mag.isFinite() && mag > 0.0) mag else 0.0
        }

        val binHz = sampleRate.toDouble() / FFT_SIZE.toDouble()
        val nyquistLimit = sampleRate.toDouble() * 0.495
        val logScale = ln1p(6.0)
        val bands = ArrayList<Float>(BAND_COUNT)

        for (bandIdx in 0 until BAND_COUNT) {
            val loHz = bandEdgesHz[bandIdx]
            val hiHz = bandEdgesHz[bandIdx + 1]
            if (loHz >= nyquistLimit) {
                bands.add(0f)
                continue
            }
            val clampedHi = min(hiHz, nyquistLimit)
            val loBin = floor(loHz / binHz).toInt().coerceIn(1, halfBins - 1)
            val hiBin = ceil(clampedHi / binHz).toInt().coerceIn(loBin, halfBins - 1)

            var peakMag = 0.0
            var sumSq = 0.0
            val binCount = hiBin - loBin + 1
            for (bin in loBin..hiBin) {
                val m = magnitudes[bin]
                if (m > peakMag) peakMag = m
                sumSq += m * m
            }
            val rmsMag = sqrt(sumSq / max(1, binCount).toDouble())
            val blended = 0.80 * peakMag + 0.20 * rmsMag
            val perceptual = ln1p(max(0.0, blended) * 6.0) / logScale
            bands.add(clampUnit(perceptual))
        }

        return PcmSpectrumFrame(bands = bands, rms = normalizedRms)
    }

    /**
     * Shapes 16 smooth vocal-contour bands from scalar OS `onRmsChanged` amplitude (`0f..1f`)
     * when Android's on-device `SpeechRecognizer` owns the microphone exclusively.
     */
    fun bandsFromRms(rmsLevel: Float, phase: Float = 0f): List<Float> {
        val level = if (rmsLevel.isFinite()) rmsLevel.coerceIn(0f, 1f) else 0f
        if (level <= 0.001f) return List(BAND_COUNT) { 0f }
        return List(BAND_COUNT) { idx ->
            val t = idx.toFloat() / (BAND_COUNT - 1).toFloat()
            // Broad vocal formant bell centered around speech bands 3..11 with subtle harmonic ripple.
            val speechEnvelope = 0.45f + 0.55f * sin(t * PI.toFloat()).coerceAtLeast(0f)
            val ripple = 0.78f + 0.22f * sin(phase + idx * 0.85f)
            (level * speechEnvelope * ripple).coerceIn(0f, 1f)
        }
    }

    private fun clampUnit(value: Double): Float {
        if (!value.isFinite()) return 0f
        return value.coerceIn(0.0, 1.0).toFloat()
    }

    private fun radix2Fft(re: DoubleArray, im: DoubleArray) {
        val n = re.size
        if (n <= 1) return

        var j = 0
        for (i in 1 until n) {
            var bit = n shr 1
            while (j >= bit) {
                j -= bit
                bit = bit shr 1
            }
            j += bit
            if (i < j) {
                val tmpRe = re[i]; re[i] = re[j]; re[j] = tmpRe
                val tmpIm = im[i]; im[i] = im[j]; im[j] = tmpIm
            }
        }

        var len = 2
        while (len <= n) {
            val halfLen = len shr 1
            val angle = -2.0 * PI / len.toDouble()
            val wLenRe = cos(angle)
            val wLenIm = sin(angle)

            var i = 0
            while (i < n) {
                var wRe = 1.0
                var wIm = 0.0
                for (k in 0 until halfLen) {
                    val uRe = re[i + k]
                    val uIm = im[i + k]
                    val vIdx = i + k + halfLen
                    val vRe = re[vIdx] * wRe - im[vIdx] * wIm
                    val vIm = re[vIdx] * wIm + im[vIdx] * wRe

                    re[i + k] = uRe + vRe
                    im[i + k] = uIm + vIm
                    re[vIdx] = uRe - vRe
                    im[vIdx] = uIm - vIm

                    val nextWRe = wRe * wLenRe - wIm * wLenIm
                    val nextWIm = wRe * wLenIm + wIm * wLenRe
                    wRe = nextWRe
                    wIm = nextWIm
                }
                i += len
            }
            len = len shl 1
        }
    }
}

/** Controls concise background voice progress updates vs. explicit user read requests (F5). */
sealed interface VoiceResponseMode {
    data class BackgroundProgress(val maxWords: Int = VoiceGuideManager.DEFAULT_BACKGROUND_VOICE_MAX_WORDS) :
        VoiceResponseMode

    data object ExplicitUserReadRequest : VoiceResponseMode
}

/** Lightweight, framework-independent offline TTS voice descriptor for deterministic ranking tests. */
data class OfflineVoiceCandidate(
    val name: String,
    val localeTag: String,
    val quality: Int = 300,
    val isNetworkRequired: Boolean = false,
    val notInstalled: Boolean = false
)

/**
 * Honest measured STT/TTS capability, permission, fallback, and utterance lifecycle diagnostics.
 */
data class VoiceCapabilityDiagnostics(
    val localeTag: String,
    val isHeadless: Boolean,
    val isEmulator: Boolean,
    val isOnDeviceRecognitionAvailable: Boolean,
    val hasRecordAudioPermission: Boolean,
    val audioRecordMinBufferBytes: Int,
    val sttMode: String,
    val sttBackend: String,
    val sttLastErrorCode: Int? = null,
    val sttLimitReason: String? = null,
    val ttsStatus: String,
    val ttsInitStatusCode: Int? = null,
    val ttsDefaultEngine: String? = null,
    val offlineTtsVoiceCount: Int,
    val selectedTtsVoiceName: String? = null,
    val selectedTtsVoiceLocale: String? = null,
    val ttsNetworkSynthesisDisabled: Boolean = true,
    val ttsStartedCount: Int = 0,
    val ttsCompletedCount: Int = 0,
    val ttsErrorCount: Int = 0,
    val lastTtsErrorCode: Int? = null,
    val lastVerifiedTtsWavBytes: Long = 0L
)

sealed interface VoiceGuideState {
    data object Idle : VoiceGuideState
    data class Listening(val mode: VoiceCaptureMode, val partialTranscript: String) : VoiceGuideState
    data class RoutingIntent(val transcript: String) : VoiceGuideState
    data class BuildingMicroApp(val instruction: String, val streamedTokens: String) : VoiceGuideState
    data class Speaking(val reply: String) : VoiceGuideState

    /**
     * Fail-closed state: Android device lacks an installed on-device speech recognizer (API 31+).
     * Selfware NEVER falls back to `SpeechRecognizer.createSpeechRecognizer(context)` (cloud Google Speech).
     */
    data class UnavailableOnDevice(val reason: String) : VoiceGuideState
    data class Error(val message: String) : VoiceGuideState
}

/**
 * 100% on-device Android voice engine using:
 * - `SpeechRecognizer.isOnDeviceRecognitionAvailable(context)` +
 *   `SpeechRecognizer.createOnDeviceSpeechRecognizer(context)` (API 31+, NEVER cloud Google Speech)
 * - Universal local 16 kHz mono `PCM_16BIT` `AudioRecord` capture + 16-band live [PcmSpectrumAnalyzer]
 *   whenever offline OS speech packs are not installed (such as AOSP emulators / `TestAVD`),
 *   paired with honest status hints and 1-tap quick voice-morph chips
 * - Offline `TextToSpeech` with `KEY_FEATURE_NETWORK_SYNTHESIS` disabled and strictly local voices
 *   (`!voice.isNetworkConnectionRequired`).
 */
class VoiceGuideManager private constructor(
    private val context: Context?,
    private val locale: Locale,
    private val onTranscriptFinalized: (String) -> Unit,
    @Suppress("UNUSED_PARAMETER") headless: Boolean,
    internal val deferInitializationMs: Long = 0L
) {
    constructor(
        context: Context,
        locale: Locale = Locale.getDefault(),
        deferInitializationMs: Long = 0L,
        onTranscriptFinalized: (String) -> Unit
    ) : this(context as Context?, locale, onTranscriptFinalized, false, deferInitializationMs.coerceAtLeast(0L))

    private val _state = MutableStateFlow<VoiceGuideState>(VoiceGuideState.Idle)
    val state: StateFlow<VoiceGuideState> = _state.asStateFlow()

    private val _captureMode = MutableStateFlow(VoiceCaptureMode.PUSH_TO_TALK)
    val captureMode: StateFlow<VoiceCaptureMode> = _captureMode.asStateFlow()

    private val _currentViseme = MutableStateFlow(PhiViseme.REST)
    val currentViseme: StateFlow<PhiViseme> = _currentViseme.asStateFlow()

    private val _audioLevel = MutableStateFlow(0f)
    val audioLevel: StateFlow<Float> = _audioLevel.asStateFlow()

    private val _audioBands = MutableStateFlow(List(PcmSpectrumAnalyzer.BAND_COUNT) { 0f })
    val audioBands: StateFlow<List<Float>> = _audioBands.asStateFlow()

    private val _isLocalPcmOnly = MutableStateFlow(false)
    val isLocalPcmOnly: StateFlow<Boolean> = _isLocalPcmOnly.asStateFlow()

    private val _localPcmStatusHint = MutableStateFlow<String?>(null)
    val localPcmStatusHint: StateFlow<String?> = _localPcmStatusHint.asStateFlow()

    private val _shouldFocusComposer = MutableStateFlow(false)
    val shouldFocusComposer: StateFlow<Boolean> = _shouldFocusComposer.asStateFlow()

    private val _capabilityDiagnostics = MutableStateFlow(
        initialDiagnostics(locale = locale, isHeadless = context == null)
    )
    val capabilityDiagnostics: StateFlow<VoiceCapabilityDiagnostics> = _capabilityDiagnostics.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var visemeClockJob: Job? = null
    private var pcmCaptureJob: Job? = null
    @Volatile
    private var audioRecord: AudioRecord? = null
    private val ttsUtteranceGeneration = AtomicLong(0L)
    @Volatile
    private var activeUtteranceId: String? = null
    @Volatile
    private var activeFirstUtteranceId: String? = null
    @Volatile
    private var activeFinalUtteranceId: String? = null
    @Volatile
    private var activeUtteranceText: String = ""
    @Volatile
    private var verifyUtteranceId: String? = null
    @Volatile
    private var verifyLatch: CountDownLatch? = null
    private val verifySucceeded = AtomicBoolean(false)

    @Volatile
    var onTurnSpeechCompleted: (() -> Unit)? = null

    val currentTtsUtteranceGeneration: Long
        get() = ttsUtteranceGeneration.get()

    private fun advanceTtsUtteranceGeneration(): Long =
        ttsUtteranceGeneration.incrementAndGet()

    private val pcmLock = Any()
    private val capturedPcmChunks = ArrayDeque<Short>()
    private var rmsContourPhase: Float = 0f

    private val ttsLock = Any()
    private val isShutDown = AtomicBoolean(false)
    private val ttsInitStarted = AtomicBoolean(false)
    private var recognizer: SpeechRecognizer? = null
    @Volatile
    private var tts: TextToSpeech? = null
    @Volatile
    private var ttsReady: Boolean = false
    private var latestPartial: String = ""

    private fun isOnDeviceRecognitionAvailableCompat(ctx: Context): Boolean =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(ctx) }.getOrDefault(false)

    val isOnDeviceSpeechSupported: Boolean
        get() = context?.let { isOnDeviceRecognitionAvailableCompat(it) } ?: false

    /** Thread-safe snapshot of captured 16 kHz mono PCM16 samples ready for local Whisper STT. */
    val capturedPcm16kHz: ShortArray
        get() = synchronized(pcmLock) {
            ShortArray(capturedPcmChunks.size) { idx -> capturedPcmChunks[idx] }
        }

    init {
        if (context == null) {
            refreshDiagnostics()
        } else {
            // Offload Binder/audio diagnostics and TextToSpeech service binding from MainActivity.onCreate
            // so frame-0 cold startup on entry SoCs never stalls on TtsEngines / PackageManager / AudioRecord IPC.
            val appCtx = context
            scope.launch(Dispatchers.IO) {
                if (deferInitializationMs > 0L) {
                    delay(deferInitializationMs)
                }
                if (isShutDown.get()) return@launch
                refreshDiagnostics()
                ensureOfflineTtsInitStarted(appCtx)
            }
        }
    }

    /** Refreshes and returns measured STT/TTS capability diagnostics without cloud egress. */
    fun verifyVoiceCapabilities(): VoiceCapabilityDiagnostics {
        context?.let { ctx ->
            if (!ttsInitStarted.get() && !isShutDown.get()) {
                scope.launch(Dispatchers.IO) {
                    ensureOfflineTtsInitStarted(ctx)
                }
            }
        }
        refreshDiagnostics()
        return _capabilityDiagnostics.value
    }

    fun setCaptureMode(mode: VoiceCaptureMode) {
        _captureMode.value = mode
    }

    fun clearComposerFocusRequest() {
        _shouldFocusComposer.value = false
    }

    /**
     * Must be called on the Android main thread (requirement of `SpeechRecognizer`).
     * Uses strictly on-device `SpeechRecognizer` when installed, or opens honest 16 kHz mono
     * `AudioRecord` PCM capture + quick voice-morph chips when offline OS speech packs are missing.
     * NEVER calls cloud `SpeechRecognizer.createSpeechRecognizer(context)`.
     */
    fun startListening(mode: VoiceCaptureMode = _captureMode.value, seedPrompt: String? = null) {
        advanceTtsUtteranceGeneration()
        stopVisemeClock()
        _captureMode.value = mode
        _shouldFocusComposer.value = false
        clearCapturedPcmBuffer()

        val ctx = context
        if (ctx == null) {
            openQuickVoiceChipsFallback(
                mode = mode,
                hint = DEFAULT_LOCAL_PCM_HINT
            )
            return
        }

        // Strict privacy invariant: NEVER construct cloud SpeechRecognizer.createSpeechRecognizer(ctx).
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S || !SpeechRecognizer.isOnDeviceRecognitionAvailable(ctx)) {
            startLocalPcm16kCapture(ctx, mode)
            return
        }

        stopCaptureInternal()
        _isLocalPcmOnly.value = false
        _localPcmStatusHint.value = null
        updateDiagnostics {
            it.copy(
                isOnDeviceRecognitionAvailable = true,
                sttMode = "on_device_os_stt",
                sttBackend = "android_on_device_speech_recognizer",
                sttLimitReason = null
            )
        }

        val onDeviceRecognizer = SpeechRecognizer.createOnDeviceSpeechRecognizer(ctx)
        onDeviceRecognizer.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) {
                _state.value = VoiceGuideState.Listening(mode, seedPrompt.orEmpty())
            }

            override fun onBeginningOfSpeech() = Unit

            override fun onRmsChanged(rmsdB: Float) {
                val targetLevel = if (rmsdB.isFinite()) {
                    ((rmsdB + 2f) / 12f).coerceIn(0f, 1f)
                } else {
                    0f
                }
                val prevLevel = _audioLevel.value
                val smoothedLevel = prevLevel * 0.35f + targetLevel * 0.65f
                rmsContourPhase = (rmsContourPhase + 0.45f) % (2f * PI.toFloat())
                val targetBands = PcmSpectrumAnalyzer.bandsFromRms(smoothedLevel, rmsContourPhase)
                val prevBands = _audioBands.value
                val smoothedBands = List(PcmSpectrumAnalyzer.BAND_COUNT) { idx ->
                    val prev = prevBands.getOrElse(idx) { 0f }
                    (prev * 0.35f + targetBands[idx] * 0.65f).coerceIn(0f, 1f)
                }
                _audioLevel.value = smoothedLevel
                _audioBands.value = smoothedBands
            }

            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEndOfSpeech() = Unit

            @SuppressLint("InlinedApi")
            override fun onError(error: Int) {
                updateDiagnostics {
                    it.copy(sttLastErrorCode = error)
                }
                when (error) {
                    SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED,
                    SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE,
                    14 -> {
                        // Offline OS language pack missing or unsupported (including ERROR_CANNOT_CHECK_SUPPORT=14):
                        // seamlessly open honest 16 kHz PCM capture + quick chips.
                        updateDiagnostics {
                            it.copy(
                                sttLimitReason = "on_device_speech_error_code_$error"
                            )
                        }
                        stopCaptureInternal()
                        startLocalPcm16kCapture(ctx, mode)
                        return
                    }
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> {
                        updateDiagnostics {
                            it.copy(
                                hasRecordAudioPermission = false,
                                sttLimitReason = "insufficient_record_audio_permission"
                            )
                        }
                        _state.value = VoiceGuideState.Error(
                            "Microphone (RECORD_AUDIO) permission required for local voice capture."
                        )
                    }
                    SpeechRecognizer.ERROR_NO_MATCH ->
                        _state.value = VoiceGuideState.Error("No local speech detected. Try speaking again.")
                    else -> {
                        updateDiagnostics {
                            it.copy(sttLimitReason = "recognizer_error_code_$error")
                        }
                        _state.value = VoiceGuideState.Error("On-device recognizer stopped (code $error).")
                    }
                }
                resetSpectrumState()
            }

            override fun onResults(results: Bundle?) {
                val matches = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                val transcript = matches?.firstOrNull()?.trim().orEmpty().ifEmpty { latestPartial.trim() }
                resetSpectrumState()
                if (transcript.isNotEmpty()) {
                    _state.value = VoiceGuideState.RoutingIntent(transcript)
                    onTranscriptFinalized(transcript)
                } else {
                    _state.value = VoiceGuideState.Idle
                }
            }

            override fun onPartialResults(partialResults: Bundle?) {
                val partial = partialResults
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull()
                    .orEmpty()
                if (partial.isNotEmpty()) {
                    latestPartial = partial
                    _state.value = VoiceGuideState.Listening(mode, partial)
                }
            }

            override fun onEvent(eventType: Int, params: Bundle?) = Unit
        })

        recognizer = onDeviceRecognizer
        latestPartial = seedPrompt.orEmpty()
        _state.value = VoiceGuideState.Listening(mode, latestPartial)

        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_LANGUAGE, locale.toLanguageTag())
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            // Reinforce offline-only recognition in intent extras as defense-in-depth.
            putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
        }
        onDeviceRecognizer.startListening(intent)
    }

    /**
     * Opens the live quick-voice-morph chips panel + composer focus cleanly when microphone
     * permission is denied or no local audio input hardware is attached.
     */
    fun openQuickVoiceChipsFallback(
        mode: VoiceCaptureMode = _captureMode.value,
        hint: String = NO_MIC_FALLBACK_HINT
    ) {
        advanceTtsUtteranceGeneration()
        stopVisemeClock()
        stopCaptureInternal()
        _isLocalPcmOnly.value = true
        _localPcmStatusHint.value = hint
        _shouldFocusComposer.value = true
        latestPartial = ""
        updateDiagnostics {
            it.copy(
                sttMode = if (context == null) "headless" else "quick_chips_fallback",
                sttBackend = "local_16khz_pcm_and_quick_chips",
                sttLimitReason = hint
            )
        }
        _state.value = VoiceGuideState.Listening(mode, "")
    }

    /** Selects a 1-tap quick voice-morph chip, closes listening cleanly, and routes locally. */
    fun selectQuickVoiceChip(chip: QuickVoiceMorphChip) {
        advanceTtsUtteranceGeneration()
        stopVisemeClock()
        stopCaptureInternal()
        clearCapturedPcmBuffer()
        latestPartial = chip.instruction
        _state.value = VoiceGuideState.RoutingIntent(chip.instruction)
        onTranscriptFinalized(chip.instruction)
    }

    fun stopListeningAndCommit(hasLocalWhisperModel: Boolean = false) {
        val wasLocalPcm = _isLocalPcmOnly.value
        if (wasLocalPcm) {
            val capturedSamples = synchronized(pcmLock) { capturedPcmChunks.size }
            stopCaptureInternal()
            val status = resolveLocalPcmFallbackStatus(
                sdkInt = Build.VERSION.SDK_INT,
                hasLocalWhisperModel = hasLocalWhisperModel,
                capturedSamplesCount = capturedSamples
            )
            _localPcmStatusHint.value = status
            _state.value = VoiceGuideState.UnavailableOnDevice(status)
            return
        }
        recognizer?.stopListening()
        resetSpectrumState()
    }

    fun cancel() {
        advanceTtsUtteranceGeneration()
        stopCaptureInternal()
        clearCapturedPcmBuffer()
        stopVisemeClock()
        tts?.stop()
        _state.value = VoiceGuideState.Idle
    }

    /**
     * Deterministic JVM testing hook: ingests 16-bit mono PCM samples into the bounded 16 kHz buffer
     * and synchronously updates [audioBands] and [audioLevel] via [PcmSpectrumAnalyzer].
     */
    fun ingestPcm16ForTesting(
        samples: ShortArray,
        sampleRate: Int = PcmSpectrumAnalyzer.TARGET_SAMPLE_RATE
    ) {
        appendCapturedPcm16(samples, samples.size)
        val frame = PcmSpectrumAnalyzer.analyzePcm16(samples, sampleRate)
        _audioBands.value = frame.bands
        _audioLevel.value = frame.rms
    }

    fun reportBuildingProgress(instruction: String, streamedTokens: String) {
        _state.value = VoiceGuideState.BuildingMicroApp(instruction, streamedTokens)
    }

    /** Breath-paced spoken clause for natural, low-latency offline Android TTS. */
    data class SpokenClause(
        val text: String,
        val pitch: Float,
        val speechRate: Float,
        val pauseBeforeMs: Long
    )

    /**
     * Speaks a crisp speculative acknowledgment immediately (TTFA < 150 ms) while LFM3 streams locally.
     */
    fun speakSpeculativeAcknowledgment(instruction: String) {
        val ack = speculativeAcknowledgment(instruction)
        speakClausesOffline(ack, updateStateToSpeaking = false)
    }

    /**
     * Speaks a concise single-sentence progress update while background work is active (F5).
     */
    fun speakBackgroundProgress(status: String, maxWords: Int = DEFAULT_BACKGROUND_VOICE_MAX_WORDS) {
        val shaped = shapeReplyForMode(status, VoiceResponseMode.BackgroundProgress(maxWords))
        if (shaped.isEmpty()) return
        speakClausesOffline(shaped, updateStateToSpeaking = false)
    }

    /**
     * Speaks a reply strictly offline (`KEY_FEATURE_NETWORK_SYNTHESIS = "false"` and local neural/high-quality
     * voice only), using natural clause-paced prosody and synchronizing [currentViseme] via [PhiVisemeMapper].
     */
    fun speakLocalReply(reply: String) {
        speakLocalReply(reply, VoiceResponseMode.ExplicitUserReadRequest)
    }

    /**
     * Speaks a reply strictly offline while applying [VoiceResponseMode] budget shaping (F5).
     */
    fun speakLocalReply(reply: String, mode: VoiceResponseMode) {
        val text = shapeReplyForMode(reply, mode)
        stopVisemeClock()
        if (text.isEmpty()) {
            advanceTtsUtteranceGeneration()
            _state.value = VoiceGuideState.Idle
            return
        }
        speakClausesOffline(text, updateStateToSpeaking = true)
    }

    /**
     * Verifies offline TTS synthesis into a local WAV file with `KEY_FEATURE_NETWORK_SYNTHESIS = "false"`.
     * Safe no-op returning `false` when headless or when no offline voice is installed.
     */
    fun verifyOfflineTtsToFile(
        outputFile: File,
        sampleText: String = "Phi ready.",
        timeoutMs: Long = 5_000L
    ): Boolean {
        val engine = tts
        if (context != null && engine == null && !ttsInitStarted.get() && !isShutDown.get()) {
            scope.launch(Dispatchers.IO) { ensureOfflineTtsInitStarted(context) }
        }
        if (context == null || engine == null || !ttsReady) {
            return false
        }
        outputFile.parentFile?.mkdirs()
        if (outputFile.exists()) {
            outputFile.delete()
        }
        val uid = "verify_${UUID.randomUUID()}"
        val latch = CountDownLatch(1)
        verifySucceeded.set(false)
        verifyUtteranceId = uid
        verifyLatch = latch

        val params = Bundle().apply {
            putString(TextToSpeech.Engine.KEY_FEATURE_NETWORK_SYNTHESIS, "false")
        }
        val result = engine.synthesizeToFile(sampleText, params, outputFile, uid)
        if (result != TextToSpeech.SUCCESS) {
            verifyUtteranceId = null
            verifyLatch = null
            return false
        }

        val completed = runCatching { latch.await(timeoutMs.coerceAtLeast(250L), TimeUnit.MILLISECONDS) }
            .getOrDefault(false)
        verifyUtteranceId = null
        verifyLatch = null
        val bytes = if (outputFile.exists()) outputFile.length() else 0L
        updateDiagnostics {
            it.copy(lastVerifiedTtsWavBytes = bytes)
        }
        return completed && verifySucceeded.get() && ttsReady && bytes > 44L
    }

    private fun speakClausesOffline(text: String, updateStateToSpeaking: Boolean) {
        val engine = tts
        if (context != null && engine == null && !ttsInitStarted.get() && !isShutDown.get()) {
            scope.launch(Dispatchers.IO) { ensureOfflineTtsInitStarted(context) }
        }
        if (engine == null || !ttsReady) {
            if (updateStateToSpeaking) {
                advanceTtsUtteranceGeneration()
                _state.value = VoiceGuideState.Idle
            }
            return
        }
        val clauses = planNaturalSpeechClauses(text)
        if (clauses.isEmpty()) {
            if (updateStateToSpeaking) {
                advanceTtsUtteranceGeneration()
                _state.value = VoiceGuideState.Idle
            }
            return
        }

        val gen = advanceTtsUtteranceGeneration()
        val batchId = UUID.randomUUID().toString()
        val finalId = formatGeneratedUtteranceId(gen, "final", batchId)
        val firstId = if (clauses.size == 1) {
            finalId
        } else {
            formatGeneratedUtteranceId(gen, "clause_0", batchId)
        }
        activeUtteranceId = finalId
        activeFirstUtteranceId = firstId
        activeFinalUtteranceId = finalId
        activeUtteranceText = text
        if (updateStateToSpeaking) {
            _state.value = VoiceGuideState.Speaking(text)
        }
        val params = Bundle().apply {
            // Explicitly prohibit network TTS synthesis.
            putString(TextToSpeech.Engine.KEY_FEATURE_NETWORK_SYNTHESIS, "false")
        }

        clauses.forEachIndexed { idx, clause ->
            val queueMode = if (idx == 0) TextToSpeech.QUEUE_FLUSH else TextToSpeech.QUEUE_ADD
            if (idx > 0 && clause.pauseBeforeMs > 0L) {
                engine.playSilentUtterance(
                    clause.pauseBeforeMs,
                    TextToSpeech.QUEUE_ADD,
                    formatGeneratedUtteranceId(gen, "pause_$idx", batchId)
                )
            }
            engine.setPitch(clause.pitch)
            engine.setSpeechRate(clause.speechRate)
            val id = if (idx == clauses.lastIndex) {
                finalId
            } else {
                formatGeneratedUtteranceId(gen, "clause_$idx", batchId)
            }
            val queued = engine.speak(clause.text, queueMode, params, id)
            if (idx == 0 && queued != TextToSpeech.ERROR) {
                startVisemeClock(finalId, text)
            } else if (queued == TextToSpeech.ERROR) {
                if (ttsUtteranceGeneration.get() == gen) {
                    stopVisemeClock()
                    if (updateStateToSpeaking) _state.value = VoiceGuideState.Idle
                }
                return
            }
        }
    }

    /**
     * Headless JVM test helper staging a live monotonic TTS utterance generation in [Speaking]
     * state so [handleUtteranceStart], [handleUtteranceDone], [handleUtteranceError], and
     * [handleUtteranceStop] can be verified deterministically without Android Binder IPC.
     */
    internal fun stageGeneratedUtteranceForTesting(
        replyText: String,
        clauseCount: Int = 2
    ): Pair<Long, List<String>> {
        val gen = advanceTtsUtteranceGeneration()
        val batchId = UUID.randomUUID().toString()
        val safeClauses = clauseCount.coerceAtLeast(1)
        val ids = (0 until safeClauses).map { idx ->
            if (idx == safeClauses - 1) {
                formatGeneratedUtteranceId(gen, "final", batchId)
            } else {
                formatGeneratedUtteranceId(gen, "clause_$idx", batchId)
            }
        }
        val finalId = ids.last()
        activeUtteranceId = finalId
        activeFirstUtteranceId = ids.first()
        activeFinalUtteranceId = finalId
        activeUtteranceText = replyText
        _state.value = VoiceGuideState.Speaking(replyText)
        return gen to ids
    }

    internal fun handleUtteranceStart(utteranceId: String?) {
        if (utteranceId != null && utteranceId == verifyUtteranceId) {
            return
        }
        if (isMatchingUtteranceGeneration(utteranceId, ttsUtteranceGeneration.get())) {
            updateDiagnostics { it.copy(ttsStartedCount = it.ttsStartedCount + 1) }
        }
    }

    internal fun handleUtteranceDone(utteranceId: String?) {
        if (utteranceId != null && utteranceId == verifyUtteranceId) {
            verifySucceeded.set(true)
            verifyLatch?.countDown()
            return
        }
        val activeGen = ttsUtteranceGeneration.get()
        if (!isMatchingUtteranceGeneration(utteranceId, activeGen)) {
            // Stale or null callback from a superseded generation -> ignore completely!
            return
        }
        updateDiagnostics { it.copy(ttsCompletedCount = it.ttsCompletedCount + 1) }
        if (utteranceId == activeFinalUtteranceId) {
            stopVisemeClock()
            val wasSpeaking = _state.value is VoiceGuideState.Speaking
            if (wasSpeaking) {
                _state.value = VoiceGuideState.Idle
                onTurnSpeechCompleted?.invoke()
            }
        }
    }

    internal fun handleUtteranceError(utteranceId: String?, errorCode: Int? = null) {
        if (utteranceId != null && utteranceId == verifyUtteranceId) {
            verifySucceeded.set(false)
            verifyLatch?.countDown()
            return
        }
        val activeGen = ttsUtteranceGeneration.get()
        if (!isMatchingUtteranceGeneration(utteranceId, activeGen)) {
            // Stale or null callback from a superseded generation -> never clobber newer speech state!
            return
        }
        updateDiagnostics {
            it.copy(
                ttsErrorCount = it.ttsErrorCount + 1,
                lastTtsErrorCode = errorCode ?: it.lastTtsErrorCode
            )
        }
        stopVisemeClock()
        if (_state.value is VoiceGuideState.Speaking) {
            _state.value = VoiceGuideState.Idle
        }
    }

    internal fun handleUtteranceStop(utteranceId: String?, @Suppress("UNUSED_PARAMETER") interrupted: Boolean) {
        if (utteranceId != null && utteranceId == verifyUtteranceId) {
            verifySucceeded.set(false)
            verifyLatch?.countDown()
            return
        }
        val activeGen = ttsUtteranceGeneration.get()
        if (!isMatchingUtteranceGeneration(utteranceId, activeGen)) {
            return
        }
        if (utteranceId == activeFinalUtteranceId) {
            stopVisemeClock()
            val wasSpeaking = _state.value is VoiceGuideState.Speaking
            if (wasSpeaking) {
                _state.value = VoiceGuideState.Idle
                onTurnSpeechCompleted?.invoke()
            }
        }
    }

    fun shutdown() {
        isShutDown.set(true)
        advanceTtsUtteranceGeneration()
        stopCaptureInternal()
        clearCapturedPcmBuffer()
        stopVisemeClock()
        scope.cancel()
        val toShutdown = synchronized(ttsLock) {
            val prev = tts
            tts = null
            ttsReady = false
            prev
        }
        runCatching { toShutdown?.stop() }
        runCatching { toShutdown?.shutdown() }
    }

    @SuppressLint("MissingPermission")
    private fun startLocalPcm16kCapture(ctx: Context, mode: VoiceCaptureMode) {
        stopCaptureInternal()

        val hasMicPerm = ContextCompat.checkSelfPermission(ctx, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (!hasMicPerm) {
            updateDiagnostics {
                it.copy(
                    hasRecordAudioPermission = false,
                    sttMode = "quick_chips_fallback",
                    sttBackend = "local_16khz_pcm_and_quick_chips",
                    sttLimitReason = "missing_record_audio_permission"
                )
            }
            openQuickVoiceChipsFallback(
                mode = mode,
                hint = "Offline OS speech pack not installed · Grant mic or tap a quick morph / type"
            )
            return
        }

        val minBufBytes = AudioRecord.getMinBufferSize(
            PcmSpectrumAnalyzer.TARGET_SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT
        )
        if (minBufBytes <= 0) {
            updateDiagnostics {
                it.copy(
                    hasRecordAudioPermission = true,
                    audioRecordMinBufferBytes = minBufBytes,
                    sttMode = "quick_chips_fallback",
                    sttBackend = "local_16khz_pcm_and_quick_chips",
                    sttLimitReason = "invalid_audio_record_min_buffer"
                )
            }
            openQuickVoiceChipsFallback(mode = mode, hint = NO_MIC_FALLBACK_HINT)
            return
        }
        val bufferBytes = max(minBufBytes * 2, PcmSpectrumAnalyzer.FFT_SIZE * 4)

        val recorder = try {
            AudioRecord(
                MediaRecorder.AudioSource.MIC,
                PcmSpectrumAnalyzer.TARGET_SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                bufferBytes
            )
        } catch (_: Throwable) {
            null
        }

        if (recorder == null || recorder.state != AudioRecord.STATE_INITIALIZED) {
            runCatching { recorder?.release() }
            openQuickVoiceChipsFallback(mode = mode, hint = NO_MIC_FALLBACK_HINT)
            return
        }

        try {
            recorder.startRecording()
        } catch (_: Throwable) {
            runCatching { recorder.release() }
            openQuickVoiceChipsFallback(mode = mode, hint = NO_MIC_FALLBACK_HINT)
            return
        }

        audioRecord = recorder
        latestPartial = ""
        _isLocalPcmOnly.value = true
        val initialHint = if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            API_BELOW_31_PCM_CAPTURED_NO_WHISPER_MESSAGE
        } else {
            DEFAULT_LOCAL_PCM_HINT
        }
        _localPcmStatusHint.value = initialHint
        updateDiagnostics {
            it.copy(
                hasRecordAudioPermission = true,
                audioRecordMinBufferBytes = minBufBytes,
                sttMode = "local_pcm_16k_only",
                sttBackend = "local_16khz_pcm_and_quick_chips",
                sttLimitReason = it.sttLimitReason ?: if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
                    "api_below_31_without_local_whisper"
                } else {
                    "offline_os_speech_pack_unavailable"
                }
            )
        }
        _state.value = VoiceGuideState.Listening(mode, "")

        pcmCaptureJob = scope.launch(Dispatchers.IO) {
            val chunk = ShortArray(PcmSpectrumAnalyzer.FFT_SIZE)
            try {
                while (isActive && audioRecord === recorder) {
                    val readCount = recorder.read(chunk, 0, chunk.size)
                    if (readCount > 0) {
                        val slice = if (readCount == chunk.size) chunk else chunk.copyOf(readCount)
                        appendCapturedPcm16(slice, readCount)
                        val frame = PcmSpectrumAnalyzer.analyzePcm16(
                            slice,
                            PcmSpectrumAnalyzer.TARGET_SAMPLE_RATE
                        )
                        val prevBands = _audioBands.value
                        val smoothedBands = List(PcmSpectrumAnalyzer.BAND_COUNT) { idx ->
                            val prev = prevBands.getOrElse(idx) { 0f }
                            (prev * 0.30f + frame.bands[idx] * 0.70f).coerceIn(0f, 1f)
                        }
                        _audioBands.value = smoothedBands
                        _audioLevel.value = (_audioLevel.value * 0.30f + frame.rms * 0.70f).coerceIn(0f, 1f)
                    } else if (readCount < 0) {
                        break
                    }
                }
            } catch (_: Throwable) {
                // Gracefully exit capture loop if AudioRecord is stopped or preempted by OS.
            }
        }
    }

    private fun appendCapturedPcm16(samples: ShortArray, count: Int) {
        val safeCount = min(count, samples.size)
        if (safeCount <= 0) return
        synchronized(pcmLock) {
            for (i in 0 until safeCount) {
                capturedPcmChunks.addLast(samples[i])
            }
            while (capturedPcmChunks.size > MAX_CAPTURED_PCM_SAMPLES) {
                capturedPcmChunks.removeFirst()
            }
        }
    }

    private fun clearCapturedPcmBuffer() {
        synchronized(pcmLock) {
            capturedPcmChunks.clear()
        }
    }

    private fun startVisemeClock(utteranceId: String, text: String) {
        visemeClockJob?.cancel()
        val frames = PhiVisemeMapper.mapTextToVisemes(text)
        if (frames.isEmpty()) {
            _currentViseme.value = PhiViseme.REST
            return
        }
        visemeClockJob = scope.launch {
            try {
                for (frame in frames) {
                    if (!isActive || activeUtteranceId != utteranceId) break
                    _currentViseme.value = frame.viseme
                    delay(frame.durationMs.coerceAtLeast(20L))
                }
            } finally {
                if (activeUtteranceId == utteranceId || !isActive) {
                    _currentViseme.value = PhiViseme.REST
                }
            }
        }
    }

    private fun stopVisemeClock() {
        activeUtteranceId = null
        activeFirstUtteranceId = null
        activeFinalUtteranceId = null
        activeUtteranceText = ""
        visemeClockJob?.cancel()
        visemeClockJob = null
        _currentViseme.value = PhiViseme.REST
    }

    private fun ensureOfflineTtsInitStarted(ctx: Context) {
        if (isShutDown.get() || !ttsInitStarted.compareAndSet(false, true)) return
        initOfflineTts(ctx)
    }

    private fun initOfflineTts(ctx: Context) {
        if (isShutDown.get()) return
        val appContext = ctx.applicationContext ?: ctx
        val createAndRegister = {
            if (!isShutDown.get()) {
                val created = TextToSpeech(appContext) { status ->
                    handleTtsInitStatusAsync(status)
                }
                val closedEarly = synchronized(ttsLock) {
                    if (isShutDown.get()) {
                        true
                    } else {
                        tts = created
                        false
                    }
                }
                if (closedEarly) {
                    runCatching { created.shutdown() }
                }
            }
        }
        try {
            createAndRegister()
        } catch (_: RuntimeException) {
            // OEM TTS forks that expect a Looper on construction fall back to a posted main-looper task
            // after frame-0 without blocking onCreate.
            runCatching {
                Handler(Looper.getMainLooper()).post {
                    runCatching { createAndRegister() }.onFailure {
                        ttsReady = false
                        updateDiagnostics { d -> d.copy(ttsStatus = "init_failed") }
                    }
                }
            }
        }
    }

    private fun handleTtsInitStatusAsync(status: Int) {
        if (isShutDown.get()) return
        // Offload engine.voices / engine.voice / engine.defaultEngine Binder IPC off the Main Thread
        // (ServiceConnection.onServiceConnected invokes OnInitListener on the main looper).
        scope.launch(Dispatchers.IO) {
            if (isShutDown.get()) return@launch
            if (status != TextToSpeech.SUCCESS) {
                ttsReady = false
                updateDiagnostics {
                    it.copy(
                        ttsStatus = "init_failed",
                        ttsInitStatusCode = status
                    )
                }
                return@launch
            }
            val engine = synchronized(ttsLock) { tts } ?: return@launch
            val installedLocalVoices = runCatching {
                engine.voices
                    ?.filter { voice ->
                        !voice.isNetworkConnectionRequired &&
                            (voice.features == null || !voice.features.contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED))
                    }
                    .orEmpty()
            }.getOrDefault(emptyList())
            if (isShutDown.get()) return@launch
            val candidates = installedLocalVoices.map { voice ->
                OfflineVoiceCandidate(
                    name = voice.name,
                    localeTag = voice.locale.toLanguageTag(),
                    quality = voice.quality,
                    isNetworkRequired = voice.isNetworkConnectionRequired,
                    notInstalled = voice.features?.contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED) == true
                )
            }
            val selectedCandidate = selectBestOfflineVoice(candidates, locale)
            val offlineVoice = selectedCandidate?.let { picked ->
                installedLocalVoices.firstOrNull {
                    it.name == picked.name && it.locale.toLanguageTag() == picked.localeTag
                }
            }

            if (offlineVoice != null) {
                runCatching { engine.voice = offlineVoice }
                ttsReady = !isShutDown.get()
            } else {
                // Fail closed if only network or excluded novelty voices exist.
                ttsReady = false
            }

            updateDiagnostics {
                it.copy(
                    ttsStatus = if (ttsReady) "ready_offline" else "unavailable_no_offline_voice",
                    ttsInitStatusCode = status,
                    ttsDefaultEngine = runCatching { engine.defaultEngine }.getOrNull(),
                    offlineTtsVoiceCount = installedLocalVoices.size,
                    selectedTtsVoiceName = offlineVoice?.name,
                    selectedTtsVoiceLocale = offlineVoice?.locale?.toLanguageTag()
                )
            }

            runCatching {
                engine.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                    override fun onStart(utteranceId: String?) {
                        handleUtteranceStart(utteranceId)
                    }

                    override fun onDone(utteranceId: String?) {
                        handleUtteranceDone(utteranceId)
                    }

                    @Deprecated("Deprecated in Android API")
                    override fun onError(utteranceId: String?) {
                        handleUtteranceError(utteranceId, errorCode = null)
                    }

                    override fun onError(utteranceId: String?, errorCode: Int) {
                        handleUtteranceError(utteranceId, errorCode = errorCode)
                    }

                    override fun onStop(utteranceId: String?, interrupted: Boolean) {
                        handleUtteranceStop(utteranceId, interrupted = interrupted)
                    }
                })
            }
        }
    }

    private fun refreshDiagnostics() {
        val ctx = context
        if (ctx == null) {
            updateDiagnostics {
                it.copy(
                    localeTag = locale.toLanguageTag(),
                    isHeadless = true,
                    isEmulator = false,
                    isOnDeviceRecognitionAvailable = false,
                    hasRecordAudioPermission = false,
                    audioRecordMinBufferBytes = -1,
                    sttMode = "headless",
                    sttBackend = "local_16khz_pcm_and_quick_chips",
                    ttsStatus = "headless"
                )
            }
            return
        }
        val onDeviceStt = isOnDeviceRecognitionAvailableCompat(ctx)
        val hasMic = ContextCompat.checkSelfPermission(ctx, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        val minBuf = runCatching {
            AudioRecord.getMinBufferSize(
                PcmSpectrumAnalyzer.TARGET_SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT
            )
        }.getOrDefault(-1)
        val isEmu = detectIsEmulator()
        updateDiagnostics { prev ->
            val sttMode = when {
                onDeviceStt -> "on_device_os_stt"
                hasMic && minBuf > 0 -> "local_pcm_16k_only"
                else -> "quick_chips_fallback"
            }
            val limitReason = when {
                onDeviceStt -> null
                isEmu -> "emulator_lacks_offline_speech_recognizer_pack"
                !hasMic -> "missing_record_audio_permission"
                else -> "offline_os_speech_pack_unavailable"
            }
            prev.copy(
                localeTag = locale.toLanguageTag(),
                isHeadless = false,
                isEmulator = isEmu,
                isOnDeviceRecognitionAvailable = onDeviceStt,
                hasRecordAudioPermission = hasMic,
                audioRecordMinBufferBytes = minBuf,
                sttMode = sttMode,
                sttBackend = if (onDeviceStt) {
                    "android_on_device_speech_recognizer"
                } else {
                    "local_16khz_pcm_and_quick_chips"
                },
                sttLimitReason = prev.sttLimitReason ?: limitReason
            )
        }
    }

    private fun updateDiagnostics(transform: (VoiceCapabilityDiagnostics) -> VoiceCapabilityDiagnostics) {
        _capabilityDiagnostics.value = transform(_capabilityDiagnostics.value)
    }

    private fun stopCaptureInternal() {
        pcmCaptureJob?.cancel()
        pcmCaptureJob = null
        val rec = audioRecord
        audioRecord = null
        if (rec != null) {
            runCatching { rec.stop() }
            runCatching { rec.release() }
        }
        recognizer?.cancel()
        recognizer?.destroy()
        recognizer = null
        _isLocalPcmOnly.value = false
        _localPcmStatusHint.value = null
        _shouldFocusComposer.value = false
        resetSpectrumState()
    }

    private fun resetSpectrumState() {
        _audioLevel.value = 0f
        _audioBands.value = List(PcmSpectrumAnalyzer.BAND_COUNT) { 0f }
    }

    companion object {
        const val MAX_CAPTURED_PCM_SAMPLES: Int = PcmSpectrumAnalyzer.TARGET_SAMPLE_RATE * 30

        const val DEFAULT_BACKGROUND_VOICE_MAX_WORDS: Int = 12
        const val UTTERANCE_GENERATION_PREFIX: String = "gen_"

        fun formatGeneratedUtteranceId(generation: Long, role: String, batchId: String): String =
            "${UTTERANCE_GENERATION_PREFIX}${generation}_${role}_$batchId"

        fun parseUtteranceGeneration(utteranceId: String?): Long? {
            if (utteranceId.isNullOrBlank() || !utteranceId.startsWith(UTTERANCE_GENERATION_PREFIX)) {
                return null
            }
            val rest = utteranceId.removePrefix(UTTERANCE_GENERATION_PREFIX)
            val sep = rest.indexOf('_')
            if (sep <= 0) return null
            return rest.substring(0, sep).toLongOrNull()?.takeIf { it > 0L }
        }

        fun isMatchingUtteranceGeneration(utteranceId: String?, activeGeneration: Long): Boolean {
            if (activeGeneration <= 0L) return false
            val parsed = parseUtteranceGeneration(utteranceId) ?: return false
            return parsed == activeGeneration
        }

        const val API_BELOW_31_PCM_CAPTURED_NO_WHISPER_MESSAGE: String =
            "Audio captured (offline STT unavailable on API < 31 without local Whisper model)"

        const val DEFAULT_LOCAL_PCM_HINT: String =
            "Mic live (16 kHz PCM) · Offline OS speech pack not installed — tap a quick morph or type"

        const val NO_MIC_FALLBACK_HINT: String =
            "Offline OS speech pack not installed & mic input unavailable — tap a quick morph or type"

        fun resolveLocalPcmFallbackStatus(
            sdkInt: Int = Build.VERSION.SDK_INT,
            hasLocalWhisperModel: Boolean = false,
            capturedSamplesCount: Int = 0
        ): String = when {
            sdkInt < Build.VERSION_CODES.S && !hasLocalWhisperModel ->
                API_BELOW_31_PCM_CAPTURED_NO_WHISPER_MESSAGE
            !hasLocalWhisperModel && capturedSamplesCount > 0 ->
                "Audio captured ($capturedSamplesCount samples @ 16 kHz PCM; offline OS speech pack unavailable without local Whisper model)"
            else ->
                DEFAULT_LOCAL_PCM_HINT
        }

        val QUICK_VOICE_MORPH_CHIPS: List<QuickVoiceMorphChip> = listOf(
            QuickVoiceMorphChip("Migraine tracker", "Become a private migraine tracker"),
            QuickVoiceMorphChip("Add medication checklist", "Add a medication checklist"),
            QuickVoiceMorphChip("Pomodoro coach", "Become a Pomodoro focus coach"),
            QuickVoiceMorphChip("Budget tracker", "Become a private budget tracker")
        )

        private fun initialDiagnostics(locale: Locale, isHeadless: Boolean): VoiceCapabilityDiagnostics =
            VoiceCapabilityDiagnostics(
                localeTag = locale.toLanguageTag(),
                isHeadless = isHeadless,
                isEmulator = if (isHeadless) false else detectIsEmulator(),
                isOnDeviceRecognitionAvailable = false,
                hasRecordAudioPermission = false,
                audioRecordMinBufferBytes = -1,
                sttMode = if (isHeadless) "headless" else "local_pcm_16k_only",
                sttBackend = "local_16khz_pcm_and_quick_chips",
                ttsStatus = if (isHeadless) "headless" else "initializing",
                offlineTtsVoiceCount = 0
            )

        private fun detectIsEmulator(): Boolean {
            val fp = runCatching { Build.FINGERPRINT.orEmpty() }.getOrDefault("")
            val model = runCatching { Build.MODEL.orEmpty() }.getOrDefault("")
            val hw = runCatching { Build.HARDWARE.orEmpty() }.getOrDefault("")
            return fp.startsWith("generic") ||
                fp.startsWith("unknown") ||
                fp.contains("emu") ||
                model.contains("sdk_gphone") ||
                model.contains("Emulator") ||
                hw.contains("ranchu") ||
                hw.contains("goldfish")
        }

        private fun isZeroWidthOrBidiFormat(cp: Int): Boolean {
            return cp == 0x00AD ||
                cp == 0x034F ||
                cp == 0x061C ||
                cp == 0x115F ||
                cp == 0x1160 ||
                cp in 0x17B4..0x17B5 ||
                cp == 0x180E ||
                cp in 0x200B..0x200F ||
                cp in 0x202A..0x202E ||
                cp in 0x2060..0x206F ||
                cp == 0x3164 ||
                cp in 0xFE00..0xFE0F ||
                cp == 0xFEFF ||
                cp == 0xFFA0 ||
                cp in 0xE0000..0xE007F
        }

        private fun isNbspSeparator(c: Char): Boolean =
            c == '\u00A0' || c == '\u1680' || c in '\u2000'..'\u200A' || c == '\u202F' || c == '\u205F' || c == '\u3000'

        private fun isAsciiAlnum(c: Char): Boolean =
            (c in 'a'..'z') || (c in 'A'..'Z') || (c in '0'..'9')

        private fun isAsciiAlnumCp(cp: Int): Boolean =
            (cp in 'a'.code..'z'.code) || (cp in 'A'.code..'Z'.code) || (cp in '0'.code..'9'.code)

        private val NBSP_COLLAPSE_TARGETS = setOf(
            "read", "reading", "recite", "reciting", "not", "never", "dont", "stop", "quit"
        )

        private val INTACT_READ_WORDS = setOf(
            "already", "ready", "reader", "readers", "readily", "readiness", "readable",
            "readout", "readback", "readme", "thread", "threads", "threaded", "spread",
            "spreads", "spreading", "spreadsheet", "spreadsheets", "bread", "dread",
            "tread", "proofread", "misread", "reread", "unread", "widespread", "instead", "homestead"
        )

        private val F5_ZWC_TARGETS = setOf(
            "read", "reading", "recite", "reciting", "not", "never", "dont", "didnt", "stop", "quit",
            "please", "aloud", "the", "this", "that", "it", "my", "me", "to", "you", "we", "did",
            "can", "could", "would", "should"
        )

        private fun normalizeNbspObfuscation(stripped: String): String {
            if (stripped.none { isNbspSeparator(it) }) return stripped
            val out = StringBuilder(stripped.length)
            var idx = 0
            while (idx < stripped.length) {
                val ch = stripped[idx]
                if (isNbspSeparator(ch)) {
                    out.append(' ')
                    idx += 1
                    continue
                }
                if (isAsciiAlnum(ch)) {
                    val start = idx
                    var end = idx + 1
                    var hasNbsp = false
                    idx += 1
                    while (idx < stripped.length) {
                        val nextCh = stripped[idx]
                        if (isAsciiAlnum(nextCh)) {
                            end = idx + 1
                            idx += 1
                        } else if (isNbspSeparator(nextCh)) {
                            if (idx + 1 < stripped.length && isAsciiAlnum(stripped[idx + 1])) {
                                hasNbsp = true
                                end = idx + 1
                                idx += 1
                            } else {
                                break
                            }
                        } else {
                            break
                        }
                    }
                    val chunk = stripped.substring(start, end)
                    if (!hasNbsp) {
                        out.append(chunk)
                    } else {
                        val pieces = mutableListOf<String>()
                        val curPiece = StringBuilder()
                        for (c in chunk) {
                            if (isNbspSeparator(c)) {
                                if (curPiece.isNotEmpty()) {
                                    pieces.add(curPiece.toString())
                                    curPiece.setLength(0)
                                }
                            } else {
                                curPiece.append(c)
                            }
                        }
                        if (curPiece.isNotEmpty()) {
                            pieces.add(curPiece.toString())
                        }
                        var pIdx = 0
                        while (pIdx < pieces.size) {
                            val maxLen = minOf(pieces.size - pIdx, 12)
                            var matchedLen = 0
                            for (len in maxLen downTo 2) {
                                val joined = pieces.subList(pIdx, pIdx + len).joinToString("")
                                    .lowercase(Locale.US)
                                if (joined in NBSP_COLLAPSE_TARGETS) {
                                    matchedLen = len
                                    break
                                }
                            }
                            if (matchedLen > 0) {
                                for (k in pIdx until pIdx + matchedLen) {
                                    out.append(pieces[k])
                                }
                                pIdx += matchedLen
                            } else {
                                out.append(pieces[pIdx])
                                pIdx += 1
                            }
                            if (pIdx < pieces.size) {
                                out.append(' ')
                            }
                        }
                    }
                } else {
                    out.append(ch)
                    idx += 1
                }
            }
            return out.toString()
        }

        private fun normalizeF5Transcript(raw: String): String {
            val scalars = mutableListOf<Int>()
            var hasZwc = false
            var offset = 0
            while (offset < raw.length) {
                val cp = Character.codePointAt(raw, offset)
                val count = Character.charCount(cp)
                if (isZeroWidthOrBidiFormat(cp)) {
                    hasZwc = true
                }
                scalars.add(cp)
                offset += count
            }
            val zwcNormalized = if (!hasZwc) {
                raw
            } else {
                val out = StringBuilder(raw.length)
                var idx = 0
                while (idx < scalars.size) {
                    val cp = scalars[idx]
                    if (isZeroWidthOrBidiFormat(cp)) {
                        idx += 1
                        continue
                    }
                    if (isAsciiAlnumCp(cp)) {
                        val start = idx
                        var end = idx + 1
                        idx += 1
                        while (idx < scalars.size && (isAsciiAlnumCp(scalars[idx]) || isZeroWidthOrBidiFormat(scalars[idx]))) {
                            if (isAsciiAlnumCp(scalars[idx])) {
                                end = idx + 1
                            }
                            idx += 1
                        }
                        idx = end
                        val pieces = mutableListOf<String>()
                        val cur = StringBuilder()
                        for (k in start until end) {
                            val sc = scalars[k]
                            if (isZeroWidthOrBidiFormat(sc)) {
                                if (cur.isNotEmpty()) {
                                    pieces.add(cur.toString())
                                    cur.setLength(0)
                                }
                            } else {
                                cur.appendCodePoint(sc)
                            }
                        }
                        if (cur.isNotEmpty()) {
                            pieces.add(cur.toString())
                        }
                        if (pieces.size <= 1) {
                            pieces.forEach { out.append(it) }
                        } else {
                            val joinedLower = pieces.joinToString("").lowercase(Locale.US)
                            if (joinedLower in INTACT_READ_WORDS) {
                                pieces.forEach { out.append(it) }
                            } else {
                                var pIdx = 0
                                var lastPieceUnspaced = false
                                while (pIdx < pieces.size) {
                                    val maxLen = minOf(pieces.size - pIdx, 12)
                                    var matchedLen = 0
                                    for (len in maxLen downTo 2) {
                                        val joined = pieces.subList(pIdx, pIdx + len).joinToString("")
                                            .lowercase(Locale.US)
                                        if (joined in F5_ZWC_TARGETS) {
                                            matchedLen = len
                                            break
                                        }
                                    }
                                    if (matchedLen > 0) {
                                        if (lastPieceUnspaced) out.append(' ')
                                        for (k in pIdx until pIdx + matchedLen) {
                                            out.append(pieces[k])
                                        }
                                        pIdx += matchedLen
                                        if (pIdx < pieces.size) out.append(' ')
                                        lastPieceUnspaced = false
                                    } else {
                                        val curLower = pieces[pIdx].lowercase(Locale.US)
                                        val curIsTarget = curLower in F5_ZWC_TARGETS
                                        if (curIsTarget && lastPieceUnspaced) out.append(' ')
                                        out.append(pieces[pIdx])
                                        pIdx += 1
                                        if (curIsTarget) {
                                            if (pIdx < pieces.size) out.append(' ')
                                            lastPieceUnspaced = false
                                        } else {
                                            lastPieceUnspaced = true
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        out.appendCodePoint(cp)
                        idx += 1
                    }
                }
                out.toString()
            }
            return normalizeNbspObfuscation(zwcNormalized)
        }

        private val ADVERBS_BEFORE_READ = setOf(
            "only", "finally", "carefully", "usually", "often", "rarely", "seldom",
            "barely", "hardly", "merely", "simply", "quickly", "slowly", "quietly",
            "silently", "briefly", "already", "just", "even", "ever", "yet",
            "actually", "still", "really", "recently", "previously", "once", "twice"
        )

        private val IMPERATIVE_OR_VOCATIVE_WORDS = setOf(
            "phi", "please", "kindly", "just", "now", "then", "also",
            "first", "simply", "only", "go", "do", "let", "lets", "you", "we"
        )

        private val SUBJECT_DETERMINERS_OR_POSSESSIVES = setOf(
            "the", "a", "an", "this", "that", "these", "those",
            "my", "your", "his", "her", "its", "our", "their",
            "each", "every", "some", "any", "no", "another", "all",
            "one", "two", "three", "many", "most", "few", "several", "both"
        )

        private val CLAUSE_LEAD_CONNECTORS = setOf(
            "then", "also", "later", "earlier", "meanwhile", "however", "actually",
            "eventually", "finally", "yesterday", "today", "soon", "already", "still",
            "first", "next", "suddenly", "apparently", "once",
            "and", "but", "so", "yet", "or", "well",
            "when", "before", "after", "while", "since", "until", "if", "unless", "although", "though", "whenever"
        )

        /**
         * Returns `true` only when [transcript] explicitly asks Phi to read or recite text aloud,
         * avoiding false positives on words such as `"already"`, `"thread"`, `"spread"`, `"ready"`,
         * `"read-only"`, or immediate negations (`"do not read"`).
         */
        fun isExplicitUserReadRequest(transcript: String): Boolean {
            val cleaned = normalizeF5Transcript(transcript)
            val normalized = cleaned.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
                .joinToString(" ").lowercase(Locale.US)
            if (normalized.isEmpty()) return false

            return normalized.split('.', ';', '!', '?', ',')
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .any { isExplicitUserReadClause(it) }
        }

        private fun isExplicitUserReadClause(normalizedClause: String): Boolean {
            val tokens = normalizedClause.split(Regex("[^a-z0-9-]+"))
                .map { it.trim('-') }
                .filter { it.isNotEmpty() }
            if (tokens.isEmpty()) return false

            val negations = listOf(
                "do not read", "don t read", "dont read", "never read", "stop reading",
                "don t you read", "dont you read", "do not you read",
                "don t you dare read", "dont you dare read", "do not dare read",
                "don t ever read", "dont ever read", "do not ever read",
                "could you not read", "would you not read", "can you not read", "will you not read",
                "could we not read", "would we not read", "can we not read", "should we not read", "will we not read",
                "could you please not read", "would you please not read", "can you please not read",
                "could we please not read", "would we please not read", "can we please not read", "should we please not read",
                "do not want you to read", "don t want you to read", "dont want you to read",
                "not want you to read", "never want you to read",
                "would not want you to read", "wouldn t want you to read", "wouldnt want you to read",
                "didn t want you to read", "didnt want you to read",
                "didn t ask you to read", "didnt ask you to read", "did not ask you to read",
                "d rather you not read", "would rather you not read", "rather you not read",
                "no need to read", "don t need you to read", "dont need you to read", "do not need you to read",
                "wasn t asking you to read", "wasnt asking you to read", "was not asking you to read",
                "weren t asking you to read", "werent asking you to read", "were not asking you to read",
                "am not asking you to read", "m not asking you to read",
                "aren t asking you to read", "arent asking you to read", "are not asking you to read",
                "isn t asking you to read", "isnt asking you to read", "is not asking you to read",
                "not asking you to read",
                "wasn t asking to read", "wasnt asking to read", "was not asking to read",
                "weren t asking to read", "werent asking to read", "were not asking to read",
                "not asking to read",
                "wasn t asking phi to read", "wasnt asking phi to read", "was not asking phi to read",
                "weren t asking phi to read", "werent asking phi to read", "were not asking phi to read",
                "isn t asking phi to read", "isnt asking phi to read", "is not asking phi to read",
                "aren t asking phi to read", "arent asking phi to read", "are not asking phi to read",
                "am not asking phi to read", "m not asking phi to read", "not asking phi to read",
                "didn t ask phi to read", "didnt ask phi to read", "did not ask phi to read",
                "wouldn t ask phi to read", "wouldnt ask phi to read", "would not ask phi to read",
                "don t want phi to read", "dont want phi to read", "do not want phi to read",
                "wasn t telling you to read", "wasnt telling you to read", "was not telling you to read",
                "weren t telling you to read", "werent telling you to read", "were not telling you to read", "not telling you to read",
                "wasn t telling phi to read", "weren t telling phi to read", "isn t telling phi to read",
                "aren t telling phi to read", "am not telling phi to read", "not telling phi to read",
                "wouldn t ask you to read", "wouldnt ask you to read", "would not ask you to read",
                "couldn t ask you to read", "couldnt ask you to read", "could not ask you to read",
                "shouldn t ask you to read", "shouldnt ask you to read", "should not ask you to read",
                "won t ask you to read", "wont ask you to read", "will not ask you to read",
                "didn t ask to read", "didnt ask to read", "did not ask to read",
                "didn t tell you to read", "didnt tell you to read", "did not tell you to read",
                "didn t mean for you to read", "did not mean for you to read",
                "didn t mean to read", "didnt mean to read", "did not mean to read",
                "didn t say read", "didnt say read", "did not say read",
                "didn t say to read", "didnt say to read", "did not say to read",
                "never asked you to read", "never told you to read", "never wanted you to read",
                "don t want to read", "dont want to read", "do not want to read",
                "don t need to read", "dont need to read", "do not need to read",
                "d rather not read", "would rather not read", "rather not read",
                "let s not read", "lets not read", "let us not read", "not going to read",
                "do not recite", "don t recite", "dont recite", "never recite", "stop reciting",
                "don t you recite", "dont you recite", "do not you recite",
                "don t you dare recite", "dont you dare recite", "do not dare recite",
                "don t ever recite", "dont ever recite", "do not ever recite",
                "could you not recite", "would you not recite", "can you not recite", "will you not recite",
                "could we not recite", "would we not recite", "can we not recite", "should we not recite", "will we not recite",
                "could you please not recite", "would you please not recite", "can you please not recite",
                "could we please not recite", "would we please not recite", "can we please not recite", "should we please not recite",
                "do not want you to recite", "don t want you to recite", "dont want you to recite",
                "not want you to recite", "never want you to recite",
                "would not want you to recite", "wouldn t want you to recite", "wouldnt want you to recite",
                "didn t want you to recite", "didnt want you to recite",
                "didn t ask you to recite", "didnt ask you to recite", "did not ask you to recite",
                "d rather you not recite", "would rather you not recite", "rather you not recite",
                "no need to recite", "don t need you to recite", "dont need you to recite", "do not need you to recite",
                "wasn t asking you to recite", "wasnt asking you to recite", "was not asking you to recite",
                "weren t asking you to recite", "werent asking you to recite", "were not asking you to recite",
                "am not asking you to recite", "m not asking you to recite",
                "aren t asking you to recite", "arent asking you to recite", "are not asking you to recite",
                "isn t asking you to recite", "isnt asking you to recite", "is not asking you to recite",
                "not asking you to recite",
                "wasn t asking to recite", "wasnt asking to recite", "was not asking to recite",
                "weren t asking to recite", "werent asking to recite", "were not asking to recite",
                "not asking to recite",
                "wasn t asking phi to recite", "wasnt asking phi to recite", "was not asking phi to recite",
                "weren t asking phi to recite", "werent asking phi to recite", "were not asking phi to recite",
                "isn t asking phi to recite", "isnt asking phi to recite", "is not asking phi to recite",
                "aren t asking phi to recite", "arent asking phi to recite", "are not asking phi to recite",
                "am not asking phi to recite", "m not asking phi to recite", "not asking phi to recite",
                "didn t ask phi to recite", "didnt ask phi to recite", "did not ask phi to recite",
                "wouldn t ask phi to recite", "wouldnt ask phi to recite", "would not ask phi to recite",
                "don t want phi to recite", "dont want phi to recite", "do not want phi to recite",
                "wasn t telling you to recite", "wasnt telling you to recite", "was not telling you to recite",
                "weren t telling you to recite", "werent telling you to recite", "were not telling you to recite", "not telling you to recite",
                "wasn t telling phi to recite", "weren t telling phi to recite", "isn t telling phi to recite",
                "aren t telling phi to recite", "am not telling phi to recite", "not telling phi to recite",
                "wouldn t ask you to recite", "wouldnt ask you to recite", "would not ask you to recite",
                "couldn t ask you to recite", "couldnt ask you to recite", "could not ask you to recite",
                "shouldn t ask you to recite", "shouldnt ask you to recite", "should not ask you to recite",
                "won t ask you to recite", "wont ask you to recite", "will not ask you to recite",
                "didn t ask to recite", "didnt ask to recite", "did not ask to recite",
                "didn t tell you to recite", "didnt tell you to recite", "did not tell you to recite",
                "didn t mean for you to recite", "did not mean for you to recite",
                "didn t mean to recite", "didnt mean to recite", "did not mean to recite",
                "didn t say recite", "didnt say recite", "did not say recite",
                "didn t say to recite", "didnt say to recite", "did not say to recite",
                "never asked you to recite", "never told you to recite", "never wanted you to recite",
                "don t want to recite", "dont want to recite", "do not want to recite",
                "don t need to recite", "dont need to recite", "do not need to recite",
                "d rather not recite", "would rather not recite", "rather not recite",
                "let s not recite", "lets not recite", "let us not recite", "not going to recite",
                "stop asking me to read", "stop asking to read", "stop telling me to read",
                "quit asking me to read", "quit asking to read", "quit telling me to read",
                "stop asking me to recite", "stop asking to recite", "stop telling me to recite",
                "quit asking me to recite", "quit asking to recite", "quit telling me to recite"
            )
            if (negations.any { containsTokenPhrase(tokens, it) }) return false

            val hasPastAdverb = containsTokenPhrase(tokens, "yesterday") ||
                containsTokenPhrase(tokens, "last night") ||
                containsTokenPhrase(tokens, "earlier today") ||
                containsTokenPhrase(tokens, "earlier") ||
                containsTokenPhrase(tokens, "last week") ||
                containsTokenPhrase(tokens, "last month") ||
                containsTokenPhrase(tokens, "ago")
            val imperativeStart = if (
                tokens.size >= 2 &&
                tokens[0] in setOf("hey", "ok", "okay", "hi", "hello") &&
                tokens[1] == "phi"
            ) {
                2
            } else if (tokens.firstOrNull() == "phi") {
                1
            } else {
                0
            }
            val startsWithReadImperative = tokens.size >= imperativeStart + 2 &&
                tokens[imperativeStart] == "read" &&
                tokens[imperativeStart + 1] in setOf(
                    "the", "this", "that", "it", "my", "all", "everything", "aloud", "out", "me"
                )
            val hasExplicitImperative = startsWithReadImperative ||
                tokens.contains("please") ||
                tokens.contains("aloud") ||
                tokens.contains("recite") ||
                containsTokenPhrase(tokens, "can you") ||
                containsTokenPhrase(tokens, "could you") ||
                containsTokenPhrase(tokens, "would you") ||
                containsTokenPhrase(tokens, "can we") ||
                containsTokenPhrase(tokens, "could we") ||
                containsTokenPhrase(tokens, "should we") ||
                containsTokenPhrase(tokens, "can t you") ||
                containsTokenPhrase(tokens, "cant you") ||
                containsTokenPhrase(tokens, "couldn t you") ||
                containsTokenPhrase(tokens, "couldnt you") ||
                containsTokenPhrase(tokens, "wouldn t you") ||
                containsTokenPhrase(tokens, "wouldnt you") ||
                containsTokenPhrase(tokens, "can t we") ||
                containsTokenPhrase(tokens, "cant we") ||
                containsTokenPhrase(tokens, "couldn t we") ||
                containsTokenPhrase(tokens, "couldnt we") ||
                containsTokenPhrase(tokens, "shouldn t we") ||
                containsTokenPhrase(tokens, "shouldnt we") ||
                containsTokenPhrase(tokens, "wouldn t we") ||
                containsTokenPhrase(tokens, "wouldnt we") ||
                containsTokenPhrase(tokens, "let s") ||
                containsTokenPhrase(tokens, "lets") ||
                containsTokenPhrase(tokens, "let us") ||
                containsTokenPhrase(tokens, "out loud") ||
                containsTokenPhrase(tokens, "back to me") ||
                containsTokenPhrase(tokens, "read me")
            if (hasPastAdverb && !hasExplicitImperative) return false

            if (tokens.indices.any { idx -> tokens[idx] == "recite" && !isSkippedReadOrReciteOccurrence(tokens, idx) }) {
                return true
            }
            if (containsTokenPhrase(tokens, "speak the full") || containsTokenPhrase(tokens, "tell me the whole")) {
                return true
            }

            val readPrefixedPhrases = listOf(
                "read aloud", "read out loud", "read it aloud", "read this aloud", "read that aloud",
                "read it to me", "read that to me", "read this to me", "read back", "read that back",
                "read it back", "read this back", "read that out", "read the full", "read the whole",
                "read everything", "read all of", "read the summary", "read the note", "read the notes",
                "read the disclaimer", "read the text", "read the report", "read the guide",
                "read the response", "read the message", "read the messages",
                "read the log", "read the logs"
            )

            for (i in tokens.indices) {
                if (tokens[i] != "read") continue
                if (isSkippedReadOrReciteOccurrence(tokens, i)) continue

                val rest = tokens.subList(i, tokens.size)
                if (readPrefixedPhrases.any { phrase ->
                        val needle = phrase.split(' ')
                        rest.size >= needle.size && rest.subList(0, needle.size) == needle
                    }
                ) {
                    return true
                }

                if (i + 2 < tokens.size && (tokens[i + 1] == "my" || tokens[i + 1] == "me")) {
                    return true
                }

                if (i + 1 < tokens.size) {
                    val reqEnd = if (i >= 1 && tokens[i - 1] in ADVERBS_BEFORE_READ) i - 1 else i
                    val politePrefix = (reqEnd >= 1 && tokens[reqEnd - 1] == "please") ||
                        (reqEnd >= 2 && tokens[reqEnd - 1] in setOf("you", "we") && (
                            tokens[reqEnd - 2] in setOf(
                                "can", "could", "would", "will", "should",
                                "cant", "couldnt", "wouldnt", "shouldnt", "wont"
                            ) || (reqEnd >= 3 && tokens[reqEnd - 2] == "t" && tokens[reqEnd - 3] in setOf(
                                "can", "couldn", "wouldn", "shouldn", "won"
                            ))
                        ))
                    val leadingImperative = i == imperativeStart && tokens[i + 1] in setOf(
                        "the", "this", "that", "it", "my", "all", "everything", "aloud", "out"
                    )
                    if (politePrefix || leadingImperative) return true
                }

                var whAdvBack = 0
                while (whAdvBack < 2 &&
                    i >= whAdvBack + 4 &&
                    tokens[i - 1 - whAdvBack] != "to" &&
                    (tokens[i - 1 - whAdvBack] in ADVERBS_BEFORE_READ || isPreverbalAdv(tokens[i - 1 - whAdvBack]))
                ) {
                    whAdvBack += 1
                }
                val whToIdx = if (i >= 4 + whAdvBack && tokens[i - 1 - whAdvBack] == "to") {
                    i - 1 - whAdvBack
                } else {
                    null
                }
                if (whToIdx != null) {
                    var vIdx = whToIdx - 1
                    if (vIdx >= 1 && tokens[vIdx] in ADVERBS_BEFORE_READ) {
                        vIdx -= 1
                    }
                    if (tokens[vIdx] in setOf("want", "need", "like", "prefer")) {
                        var subjPos = vIdx
                        var advSkip = 0
                        while (subjPos >= 1 && advSkip < 2 && isPreverbalAdv(tokens[subjPos - 1])) {
                            subjPos -= 1
                            advSkip += 1
                        }
                        if (subjPos >= 2 &&
                            tokens[subjPos - 1] in setOf("you", "phi") &&
                            tokens[subjPos - 2] in setOf("do", "would", "could", "can", "should", "will")
                        ) {
                            val auxPos = subjPos - 2
                            if (auxPos == 0) {
                                return true
                            }
                            if (tokens[0] in setOf("whose", "what", "which", "how")) {
                                val prefix = tokens.subList(1, auxPos)
                                val hasClauseOrReport = prefix.any { isWhPrefixClauseOrReportToken(it) }
                                val hasPersonNoun = prefix.any { isWhPersonOrAgentNoun(it) }
                                val hasPostReadObject = hasPostReadDirectObject(tokens, i)
                                if (!hasClauseOrReport && !hasPersonNoun && !hasPostReadObject) {
                                    return true
                                }
                            }
                        }
                    }
                }

                if (rest.size >= 3) {
                    for (j in 0 until rest.size - 1) {
                        if (rest[j] == "to" && rest[j + 1] == "me") return true
                    }
                }
            }
            return false
        }

        private val NON_ADVERB_LY_WORDS = setOf(
            "only", "fly", "rely", "reply", "apply", "supply", "imply", "comply",
            "multiply", "july", "emily", "kelly", "billy", "molly", "holly",
            "rally", "bully", "jelly", "belly", "ally", "family"
        )

        private val EXPLICIT_PREVERBAL_ADVS = setOf(
            "really", "just", "still", "also", "only", "actually",
            "truly", "desperately", "urgently", "else",
            "personally", "definitely", "certainly", "honestly",
            "probably", "likely", "here", "there", "simply", "merely",
            "even", "ever", "never", "almost", "already", "often",
            "always", "usually", "sometimes", "seldom", "rarely"
        )

        private fun isPreverbalAdv(w: String): Boolean {
            return w in EXPLICIT_PREVERBAL_ADVS ||
                (w.length >= 4 && w.endsWith("ly") && w !in NON_ADVERB_LY_WORDS)
        }

        private fun isWhPrefixClauseOrReportToken(w: String): Boolean {
            return w in setOf(
                "i", "we", "he", "she", "they", "it", "me", "us", "him", "her", "them",
                "said", "say", "says", "asked", "ask", "asks", "told", "tell", "tells",
                "wrote", "write", "writes", "thought", "think", "thinks", "heard", "hear", "hears",
                "meant", "mean", "means", "is", "was", "are", "were", "am", "be", "been", "being",
                "did", "do", "does", "had", "has", "have",
                "would", "could", "should", "will", "can", "may", "might", "must"
            )
        }

        private fun hasPostReadDirectObject(tokens: List<String>, idx: Int): Boolean {
            if (idx + 1 >= tokens.size) return false
            val next1 = tokens[idx + 1]
            if (next1 !in setOf(
                    "the", "this", "that", "these", "those", "a", "an",
                    "my", "your", "our", "their", "his", "her", "its",
                    "it", "them", "everything"
                )
            ) {
                return false
            }
            val next2 = tokens.getOrNull(idx + 2)
            if (next1 in setOf("this", "that") && next2 in setOf(
                    "morning", "afternoon", "evening", "night", "week", "weekend",
                    "month", "year", "day", "hour", "minute", "moment", "time", "second"
                )
            ) {
                return false
            }
            if (next1 == "that" && next2 != null && (isPreverbalAdv(next2) || next2 in setOf(
                    "much", "often", "fast", "soon", "early", "late", "long", "far", "hard", "well"
                ))
            ) {
                return false
            }
            if (next1 == "my" && next2 in setOf(
                    "friend", "friends", "buddy", "pal", "man", "dude",
                    "dear", "love", "mate", "guy", "guys", "folks"
                )
            ) {
                return false
            }
            return true
        }

        private fun isWhPersonOrAgentNoun(w: String): Boolean {
            return w in setOf(
                "user", "users", "person", "people", "member", "members", "friend", "friends",
                "colleague", "colleagues", "teammate", "teammates", "reviewer", "reviewers",
                "tester", "testers", "developer", "developers", "engineer", "engineers",
                "client", "clients", "customer", "customers", "author", "authors",
                "speaker", "speakers", "reader", "readers", "student", "students",
                "participant", "participants", "guest", "guests", "player", "players",
                "intern", "interns", "kid", "kids", "child", "children",
                "manager", "managers", "assistant", "assistants", "narrator", "narrators",
                "operator", "operators", "analyst", "analysts", "admin", "admins",
                "host", "hosts", "editor", "editors", "volunteer", "volunteers",
                "worker", "workers", "teacher", "teachers", "mentor", "mentors",
                "agent", "agents", "helper", "helpers", "partner", "partners",
                "someone", "somebody", "anyone", "anybody", "everyone", "everybody",
                "nobody", "alice", "bob", "charlie", "maria"
            )
        }

        private fun isPrecededByModalAt(tokens: List<String>, subjIdx: Int): Boolean {
            return (subjIdx >= 1 && tokens[subjIdx - 1] in setOf(
                "can", "could", "would", "should", "shall", "may", "will", "let", "lets",
                "cant", "couldnt", "wouldnt", "shouldnt", "wont"
            )) || (subjIdx >= 2 && tokens[subjIdx - 1] == "t" && tokens[subjIdx - 2] in setOf(
                "can", "couldn", "wouldn", "shouldn", "won"
            )) || (subjIdx >= 2 && tokens[subjIdx - 1] == "s" && tokens[subjIdx - 2] == "let")
        }

        private fun isSkippedReadOrReciteOccurrence(tokens: List<String>, idx: Int): Boolean {
            val hasReflexive = tokens.subList(idx + 1, tokens.size).any {
                it in setOf("myself", "ourselves", "herself", "himself", "themselves")
            }
            val asksForMe = tokens.getOrNull(idx + 1) == "me" ||
                (idx + 1 until tokens.size - 1).any { j ->
                    tokens[j] in setOf("to", "for") && tokens[j + 1] == "me"
                }
            if (hasReflexive && !asksForMe) return true

            if (idx == 0) return false
            val checkAdverbOffset = idx >= 2 && tokens[idx - 1] in ADVERBS_BEFORE_READ
            val maxK = if (checkAdverbOffset) 2 else 1
            for (k in 0 until maxK) {
                val auxIdx = idx - 1 - k
                val tok = tokens[auxIdx]
                if (tok in setOf(
                        "already", "have", "has", "had", "did", "just", "ve", "d",
                        "didnt", "havent", "hasnt", "hadnt"
                    )
                ) {
                    return true
                }
                if (tok == "s" && !(auxIdx >= 1 && tokens[auxIdx - 1] == "let")) {
                    return true
                }
                if (tok == "t" && auxIdx >= 1 && tokens[auxIdx - 1] in setOf(
                        "didn", "haven", "hasn", "hadn", "wasn", "weren", "isn", "aren",
                        "don", "doesn", "can", "couldn", "wouldn", "shouldn", "won",
                        "mustn", "needn", "daren"
                    )
                ) {
                    return true
                }
                if (tok == "not" && auxIdx >= 1 && tokens[auxIdx - 1] in setOf(
                        "did", "have", "has", "had", "do", "does", "would", "could", "should",
                        "will", "can", "cannot", "must", "may", "might", "am", "is", "are",
                        "was", "were"
                    )
                ) {
                    return true
                }
            }

            // Pivot-scoped pre-infinitive negation, UI link/navigation-action, & 1st/3rd-person stative-report
            // detection before "to" (+ optional adverbs) + read/recite.
            var preInfAdvBack = 0
            while (preInfAdvBack < 2 &&
                idx >= preInfAdvBack + 2 &&
                tokens[idx - 1 - preInfAdvBack] != "to" &&
                (tokens[idx - 1 - preInfAdvBack] in ADVERBS_BEFORE_READ || isPreverbalAdv(tokens[idx - 1 - preInfAdvBack]))
            ) {
                preInfAdvBack += 1
            }
            val preInfOffset = 1 + preInfAdvBack
            if (idx >= preInfOffset) {
                val preInfIdx = idx - preInfOffset
                if (tokens[preInfIdx] == "to") {
                    val whWords = setOf(
                        "who", "whom", "whose", "what", "which", "why", "how", "when", "where"
                    )
                    val uiActionVerbs = setOf(
                        "click", "tap", "press", "select", "scroll", "swipe",
                        "open", "expand", "follow", "visit"
                    )
                    val uiBridgePrepsOrDets = setOf(
                        "on", "in", "into", "down", "up", "left", "right", "over", "through",
                        "the", "this", "that", "a", "an", "my", "your",
                        "below", "above", "more"
                    )
                    val uiTargetNouns = setOf(
                        "link", "button", "card", "row", "item", "tab", "page", "section",
                        "panel", "drawer", "modal", "tile", "banner", "menu", "icon",
                        "option", "badge", "chip", "control", "widget", "view", "details",
                        "toggle", "switch", "slider", "checkbox", "radio", "dropdown", "picker"
                    )
                    val uiBridgeTokens = uiBridgePrepsOrDets + uiTargetNouns + setOf("here", "there", "it")
                    val excludedUiModifiers = setOf(
                        "please", "kindly", "phi", "you", "we", "let", "lets",
                        "and", "or", "but", "not", "never", "to", "read", "recite"
                    )
                    val uiTrailingAdverbs = setOf(
                        "now", "then", "please", "kindly", "today", "tonight", "tomorrow",
                        "immediately", "soon", "already", "again", "once", "twice", "first",
                        "here", "there", "away"
                    )
                    val uiDegreeAdvs = setOf(
                        "very", "so", "too", "quite", "really", "pretty", "rather",
                        "extremely", "super", "fairly"
                    )
                    val uiLocativePreps = setOf(
                        "on", "at", "in", "to", "of", "near", "above", "below", "under",
                        "beneath", "beside", "behind", "inside", "within"
                    )
                    val uiLocativeDets = setOf(
                        "the", "this", "that", "a", "an", "my", "your", "our", "each"
                    )
                    val uiLocativeMods = setOf(
                        "far", "near", "upper", "lower", "outer", "inner",
                        "top", "bottom", "left", "right", "front", "back",
                        "next", "main", "primary", "secondary", "extreme",
                        "search", "navigation", "nav", "status", "address", "menu",
                        "title", "action", "tab", "side", "tool", "app",
                        "header", "footer", "control", "command", "quick", "floating"
                    )
                    val uiLocativeNouns = setOf(
                        "left", "right", "top", "bottom", "center", "centre", "middle", "side",
                        "edge", "corner", "end", "start", "front", "back", "fold", "screen",
                        "display", "window", "dialog", "dialogue", "bar", "toolbar", "sidebar",
                        "navbar", "header", "footer", "sheet", "overlay", "popup", "popover",
                        "toast", "list", "grid", "table", "box", "area", "region"
                    )
                    val maxBack = minOf(preInfIdx, 20)
                    val isUiLinkPrefix = (1..maxBack).any { back ->
                        if (tokens[preInfIdx - back] !in uiActionVerbs) {
                            false
                        } else {
                            val rawMid = tokens.subList(preInfIdx - back + 1, preInfIdx)
                            var midEnd = rawMid.size
                            while (true) {
                                if (midEnd >= 3 && (
                                        (rawMid[midEnd - 2] == "right" && rawMid[midEnd - 1] in setOf("now", "away", "here", "there")) ||
                                            (rawMid[midEnd - 2] == "over" && rawMid[midEnd - 1] in setOf("here", "there")) ||
                                            (rawMid[midEnd - 2] == "at" && rawMid[midEnd - 1] == "once")
                                        )
                                ) {
                                    midEnd -= 2
                                    continue
                                }
                                if (midEnd >= 2 && (
                                        rawMid[midEnd - 1] in uiTrailingAdverbs ||
                                            isPreverbalAdv(rawMid[midEnd - 1]) ||
                                            (midEnd < rawMid.size && rawMid[midEnd - 1] in uiDegreeAdvs)
                                        )
                                ) {
                                    midEnd -= 1
                                    continue
                                }
                                if (midEnd >= 3) {
                                    var scan = midEnd
                                    var nounCount = 0
                                    var hasLocNoun = false
                                    while (scan > 1 && nounCount < 4) {
                                        val tok = rawMid[scan - 1]
                                        if (tok in uiLocativeNouns || tok in uiTargetNouns) {
                                            hasLocNoun = true
                                            scan -= 1
                                            nounCount += 1
                                        } else if (tok in uiLocativeMods || (hasLocNoun && tok in uiDegreeAdvs)) {
                                            scan -= 1
                                            nounCount += 1
                                        } else {
                                            break
                                        }
                                    }
                                    if (hasLocNoun) {
                                        var detCount = 0
                                        while (scan > 1 && detCount < 2 && rawMid[scan - 1] in uiLocativeDets) {
                                            scan -= 1
                                            detCount += 1
                                        }
                                        if (scan >= 2 && rawMid[scan - 1] in uiLocativePreps) {
                                            var prepStart = scan - 1
                                            if (rawMid[prepStart] == "to" && prepStart >= 2 && rawMid[prepStart - 1] == "next") {
                                                prepStart -= 1
                                            }
                                            val prev = rawMid[prepStart - 1]
                                            if (prev in uiTargetNouns || prev in uiLocativeNouns || prev in uiBridgeTokens || prev in uiTrailingAdverbs || isPreverbalAdv(prev)) {
                                                midEnd = prepStart
                                                continue
                                            }
                                        }
                                    }
                                }
                                break
                            }
                            val mid = rawMid.subList(0, midEnd)
                            (mid.isNotEmpty() && mid.all { it in uiBridgeTokens }) || (
                                mid.size >= 2 &&
                                    mid.last() in uiTargetNouns &&
                                    run {
                                        var prefixLen = 0
                                        while (prefixLen < mid.size - 1 && mid[prefixLen] in uiBridgePrepsOrDets) {
                                            prefixLen += 1
                                        }
                                        val mods = mid.subList(prefixLen, mid.size - 1)
                                        mods.isNotEmpty() && mods.all { it !in excludedUiModifiers }
                                    }
                                )
                        }
                    }
                    if (isUiLinkPrefix) {
                        return true
                    }
                    val pivotIdx = (preInfIdx - 1 downTo 0).firstOrNull { p ->
                        tokens[p] in setOf("but", "yet", "though", "although", "however", "instead")
                    }
                    val pivotStart = if (pivotIdx != null) pivotIdx + 1 else 0
                    val segStart = if (pivotStart < preInfIdx && tokens[pivotStart] in CLAUSE_LEAD_CONNECTORS) {
                        pivotStart + 1
                    } else {
                        pivotStart
                    }
                    val seg = tokens.subList(segStart, preInfIdx)
                    if (seg.isEmpty() || seg.all {
                            it in setOf(
                                "please", "kindly", "just", "only",
                                "simply", "merely", "now", "then", "also"
                            )
                        }
                    ) {
                        return true
                    }
                    val stativeReportOrAskVerbs = setOf(
                        "need", "needs", "needed", "want", "wants", "wanted",
                        "forgot", "forget", "forgets", "have", "has", "had",
                        "plan", "plans", "planned", "try", "tries", "tried",
                        "like", "likes", "liked", "love", "loves", "loved",
                        "hope", "hopes", "hoped", "expect", "expects", "expected", "expecting",
                        "decide", "decides", "decided", "mean", "meant",
                        "prefer", "prefers", "preferred", "used", "ought", "going",
                        "remember", "remembers", "remembered", "remembering",
                        "manage", "manages", "managed", "managing",
                        "fail", "fails", "failed", "failing",
                        "refuse", "refuses", "refused", "refusing",
                        "decline", "declines", "declined", "declining",
                        "hesitate", "hesitates", "hesitated", "hesitating",
                        "start", "starts", "started", "starting",
                        "begin", "begins", "began", "beginning",
                        "continue", "continues", "continued", "continuing",
                        "intend", "intends", "intended",
                        "chose", "choose", "chooses", "choosing",
                        "wait", "waits", "waiting",
                        "wish", "wishes", "wished", "wishing",
                        "attempt", "attempts", "attempted", "attempting",
                        "seek", "seeks", "seeking",
                        "learn", "learns", "learned", "learnt", "learning",
                        "ready", "able", "supposed", "about", "happy",
                        "glad", "sorry", "afraid", "eager", "trying", "planning",
                        "hoping", "wanting", "needing", "forgetting", "got", "getting",
                        "ask", "asks", "asked", "asking",
                        "tell", "tells", "told", "telling",
                        "remind", "reminds", "reminded", "reminding"
                    )
                    val auxTokens = setOf(
                        "am", "m", "is", "s", "are", "re", "was", "were", "be", "been",
                        "will", "ll", "would", "d", "can", "could", "should", "shall",
                        "may", "might", "must",
                        "have", "has", "had"
                    )
                    val interrogativeAuxWords = setOf(
                        "do", "does", "did",
                        "am", "is", "are", "was", "were", "be",
                        "would", "could", "can", "should", "shall", "will",
                        "may", "might", "must",
                        "have", "has", "had"
                    )
                    fun isNpStopToken(w: String): Boolean {
                        return w in auxTokens ||
                            isPreverbalAdv(w) ||
                            w in stativeReportOrAskVerbs ||
                            w in setOf("do", "does", "did", "you", "phi")
                    }
                    val aStart = if (seg.size >= 5 && seg[0] in whWords) 1 else 0
                    if (seg.size >= aStart + 4 &&
                        seg[aStart] in setOf(
                            "do", "does", "did", "would", "will", "can", "could", "should", "are", "were"
                        ) &&
                        seg[aStart + 1] in setOf("you", "phi")
                    ) {
                        var p = aStart + 2
                        while (p < seg.size && isPreverbalAdv(seg[p])) {
                            p += 1
                        }
                        if (p < seg.size && seg[p] in setOf(
                                "want", "wants", "wanted", "wanting",
                                "need", "needs", "needed", "needing",
                                "like", "likes", "liked",
                                "prefer", "prefers", "preferred",
                                "expect", "expects", "expected", "expecting",
                                "ask", "asks", "asked", "asking",
                                "tell", "tells", "told", "telling",
                                "allow", "allows", "allowed", "allowing"
                            )
                        ) {
                            val obj = seg.subList(p + 1, seg.size)
                            if (obj.isNotEmpty() && obj.none { it in setOf("you", "phi") }) {
                                return true
                            }
                        }
                    }
                    if (seg.size >= 4) {
                        var wV = seg.size - 1
                        if (wV >= 1 && seg[wV] in ADVERBS_BEFORE_READ) {
                            wV -= 1
                        }
                        if (seg[wV] in setOf("want", "need", "like", "prefer", "ask", "tell")) {
                            var wSubj = wV
                            var wAdv = 0
                            while (wSubj >= 1 && wAdv < 2 && isPreverbalAdv(seg[wSubj - 1])) {
                                wSubj -= 1
                                wAdv += 1
                            }
                            if (wSubj >= 2 &&
                                seg[wSubj - 1] in setOf("you", "phi") &&
                                seg[wSubj - 2] in setOf("do", "would", "could", "can", "should", "will")
                            ) {
                                val auxPos = wSubj - 2
                                if (auxPos > 0 && seg[0] in setOf("who", "whom", "whose", "what", "which", "how")) {
                                    val prefix = seg.subList(1, auxPos)
                                    val isNonAssistantWh = seg[0] in setOf("who", "whom") ||
                                        seg[wV] in setOf("ask", "tell") ||
                                        prefix.any { isWhPrefixClauseOrReportToken(it) } ||
                                        prefix.any { isWhPersonOrAgentNoun(it) } ||
                                        hasPostReadDirectObject(tokens, idx)
                                    if (isNonAssistantWh) {
                                        return true
                                    }
                                }
                            }
                        }
                    }
                    if (seg.size >= 2) {
                        val qOffset: Int
                        val isInterrogativeAux: Boolean
                        if (seg.size >= 4 &&
                            seg[0] in whWords &&
                            seg[1] in interrogativeAuxWords &&
                            seg[2] !in setOf("you", "phi")
                        ) {
                            qOffset = 2
                            isInterrogativeAux = true
                        } else if (seg.size >= 3 &&
                            seg[0] in interrogativeAuxWords &&
                            seg[1] !in setOf("you", "phi")
                        ) {
                            qOffset = 1
                            isInterrogativeAux = true
                        } else {
                            qOffset = 0
                            isInterrogativeAux = false
                        }
                        val qSeg = seg.subList(qOffset, seg.size)
                        val subjEnd: Int?
                        val isWhSubj: Boolean
                        when {
                            qSeg.size >= 4 &&
                                qSeg[0] in setOf("who", "whom", "what", "which") &&
                                (qSeg[1] == "of" || (qSeg.size >= 5 && qSeg[1] in setOf("one", "ones") && qSeg[2] == "of")) -> {
                                val ofIdx = if (qSeg[1] == "of") 1 else 2
                                var npEnd = ofIdx + 1
                                while (npEnd < qSeg.size && npEnd - (ofIdx + 1) < 8) {
                                    val w = qSeg[npEnd]
                                    if (w == "you" &&
                                        npEnd == ofIdx + 1 &&
                                        npEnd + 1 < qSeg.size &&
                                        qSeg[npEnd + 1] !in setOf("want", "need", "like")
                                    ) {
                                        npEnd += 1
                                        continue
                                    }
                                    if (isNpStopToken(w)) {
                                        break
                                    }
                                    npEnd += 1
                                }
                                subjEnd = if (npEnd > ofIdx + 1) npEnd else 1
                                isWhSubj = true
                            }
                            qSeg[0] in setOf("who", "whom", "what") -> {
                                subjEnd = 1
                                isWhSubj = true
                            }
                            qSeg.size >= 3 &&
                                qSeg[0] in setOf("which", "whose") &&
                                qSeg[1] !in setOf("you", "phi", "do", "does", "did") -> {
                                subjEnd = if (qSeg[1] in auxTokens ||
                                    isPreverbalAdv(qSeg[1]) ||
                                    qSeg[1] in stativeReportOrAskVerbs
                                ) {
                                    1
                                } else {
                                    var npEnd = 2
                                    while (npEnd < qSeg.size && npEnd < 10 && !isNpStopToken(qSeg[npEnd])) {
                                        npEnd += 1
                                    }
                                    npEnd
                                }
                                isWhSubj = true
                            }
                            qSeg[0] == "which" -> {
                                subjEnd = 1
                                isWhSubj = true
                            }
                            qSeg[0] in setOf(
                                "i", "we", "he", "she", "they", "it",
                                "someone", "somebody", "everyone", "everybody",
                                "anyone", "anybody", "nobody",
                                "users", "people", "developers", "customers", "clients",
                                "engineers", "reviewers", "testers", "team",
                                "alice", "bob", "charlie", "maria"
                            ) -> {
                                subjEnd = 1
                                isWhSubj = false
                            }
                            qSeg.size >= 3 &&
                                qSeg[0] in SUBJECT_DETERMINERS_OR_POSSESSIVES &&
                                qSeg[1] !in setOf("you", "phi") -> {
                                var npEnd = 2
                                while (npEnd < qSeg.size && npEnd < 10 && !isNpStopToken(qSeg[npEnd])) {
                                    npEnd += 1
                                }
                                subjEnd = npEnd
                                isWhSubj = false
                            }
                            else -> {
                                subjEnd = null
                                isWhSubj = false
                            }
                        }
                        if (subjEnd != null) {
                            var vPos = subjEnd
                            var auxCount = 0
                            while (vPos < qSeg.size && auxCount < 3 && qSeg[vPos] in auxTokens) {
                                vPos += 1
                                auxCount += 1
                            }
                            var advCount = 0
                            while (vPos < qSeg.size && advCount < 4 && isPreverbalAdv(qSeg[vPos])) {
                                vPos += 1
                                advCount += 1
                            }
                            val isStativeOrReport = vPos < qSeg.size && qSeg[vPos] in stativeReportOrAskVerbs
                            val targetsAssistant = qSeg.subList(vPos, qSeg.size).any { it in setOf("you", "phi") }
                            val isPastThirdPersonReport = vPos < qSeg.size &&
                                qSeg[vPos] in setOf("asked", "told", "reminded", "wanted", "needed", "expected") &&
                                qSeg[0] !in setOf("i", "we")
                            if (isStativeOrReport &&
                                (!targetsAssistant || isInterrogativeAux || isWhSubj || isPastThirdPersonReport)
                            ) {
                                return true
                            }
                        }
                    }
                    for (j in (preInfIdx - 1) downTo 0) {
                        val jt = tokens[j]
                        if (jt in setOf("but", "yet", "though", "although", "however", "instead")) {
                            break
                        }
                        val isNegCue = jt in setOf(
                            "not", "never", "no", "nobody", "nothing", "nowhere", "neither", "nor",
                            "stop", "quit",
                            "cannot", "dont", "doesnt", "didnt", "wont", "wouldnt", "couldnt",
                            "shouldnt", "cant", "isnt", "arent", "wasnt", "werent", "havent",
                            "hasnt", "hadnt", "without", "hardly", "barely", "scarcely",
                            "seldom", "rarely"
                        ) || (jt == "t" && j >= 1 && tokens[j - 1] in setOf(
                            "don", "doesn", "didn", "won", "wouldn", "couldn", "shouldn", "can",
                            "isn", "aren", "wasn", "weren", "haven", "hasn", "hadn",
                            "mustn", "needn", "daren"
                        ))
                        if (isNegCue) {
                            return true
                        }
                    }
                }
            }

            val subjOffset = if (checkAdverbOffset) 2 else 1
            if (idx >= subjOffset) {
                val subjIdx = idx - subjOffset
                val subj = tokens[subjIdx]
                val precededByModal = isPrecededByModalAt(tokens, subjIdx)
                val leadStart = if (tokens.isNotEmpty() && tokens[0] in CLAUSE_LEAD_CONNECTORS) 1 else 0
                val leadAuxLen = if (leadStart < tokens.size && tokens[leadStart] in setOf(
                        "did", "does", "do", "have", "has", "had",
                        "didnt", "havent", "hasnt", "hadnt", "dont", "doesnt"
                    )
                ) {
                    1
                } else if (leadStart + 1 < tokens.size && tokens[leadStart + 1] == "t" && tokens[leadStart] in setOf(
                        "didn", "haven", "hasn", "hadn", "don", "doesn"
                    )
                ) {
                    2
                } else {
                    0
                }
                val leadMidStart = leadStart + leadAuxLen
                val leadMid = if (leadMidStart <= idx) tokens.subList(leadMidStart, idx) else emptyList()
                val hasImperativeInMid = leadMid.any {
                    it in setOf("please", "kindly", "can", "could", "would", "will", "should", "let", "lets", "to")
                }
                val lastAndRel = leadMid.lastIndexOf("and")
                val coordinatedSubjectOnly = lastAndRel < 0 || (
                    leadMidStart + lastAndRel < subjIdx && (
                        leadMidStart + lastAndRel + 1 == subjIdx ||
                            tokens.subList(leadMidStart + lastAndRel + 1, subjIdx)
                                .all { it in SUBJECT_DETERMINERS_OR_POSSESSIVES }
                        )
                    )
                if (leadAuxLen > 0 &&
                    subjIdx >= leadStart + leadAuxLen &&
                    !precededByModal &&
                    subj !in setOf("please", "kindly", "to", "and") &&
                    !hasImperativeInMid &&
                    coordinatedSubjectOnly
                ) {
                    return true
                }
                val timePrefixLen = if (leadStart + 3 <= tokens.size &&
                    tokens[leadStart] == "the" &&
                    ((tokens[leadStart + 1] in setOf("last", "first", "next") && tokens[leadStart + 2] == "time") ||
                        (tokens[leadStart + 1] == "other" && tokens[leadStart + 2] == "day"))
                ) {
                    3
                } else if (leadStart + 2 <= tokens.size &&
                    ((tokens[leadStart] in setOf("last", "first", "this", "next", "one", "that", "each", "every") &&
                        tokens[leadStart + 1] == "time") ||
                        (tokens[leadStart] == "last" && tokens[leadStart + 1] == "year"))
                ) {
                    2
                } else {
                    0
                }
                if (timePrefixLen > 0) {
                    val afterTime = leadStart + timePrefixLen
                    if (subjIdx >= afterTime &&
                        !precededByModal &&
                        subj !in setOf("please", "kindly", "do", "let", "lets", "to") &&
                        tokens.subList(afterTime, subjIdx).all { it in SUBJECT_DETERMINERS_OR_POSSESSIVES }
                    ) {
                        return true
                    }
                }
                if (subj in setOf("i", "we", "they", "he", "she", "you", "it") && !precededByModal) {
                    return true
                }
                if (subj in setOf(
                        "who", "whom", "whose", "what", "which", "someone", "somebody",
                        "anyone", "anybody", "everyone", "everybody", "nobody",
                        "people", "users", "alice", "bob"
                    ) && !precededByModal
                ) {
                    return true
                }
                if (subjIdx == 0 && !precededByModal && subj !in IMPERATIVE_OR_VOCATIVE_WORDS) {
                    return true
                }
                if (subjIdx == 1 && !precededByModal &&
                    (tokens[0] in SUBJECT_DETERMINERS_OR_POSSESSIVES || tokens[0] in CLAUSE_LEAD_CONNECTORS) &&
                    subj !in IMPERATIVE_OR_VOCATIVE_WORDS &&
                    subj != "to"
                ) {
                    return true
                }
                if (subjIdx >= 2 && !precededByModal &&
                    tokens[subjIdx - 1] in SUBJECT_DETERMINERS_OR_POSSESSIVES &&
                    !isPrecededByModalAt(tokens, subjIdx - 1) &&
                    subj !in IMPERATIVE_OR_VOCATIVE_WORDS &&
                    subj != "to"
                ) {
                    return true
                }
                if (subjIdx == 2 && !precededByModal &&
                    tokens[0] in SUBJECT_DETERMINERS_OR_POSSESSIVES &&
                    subj !in IMPERATIVE_OR_VOCATIVE_WORDS &&
                    subj != "to" &&
                    tokens[1] != "to"
                ) {
                    return true
                }
                if (subj in setOf("i", "we", "they", "he", "she", "you", "it")) {
                    val nonModalAux = subjIdx >= 1 && tokens[subjIdx - 1] in setOf(
                        "did", "have", "has", "had", "do", "does", "didnt", "havent", "hasnt", "hadnt"
                    )
                    val nonModalNeg = subjIdx >= 2 && tokens[subjIdx - 1] == "t" && tokens[subjIdx - 2] in setOf(
                        "didn", "haven", "hasn", "hadn", "don", "doesn"
                    )
                    if (nonModalAux || nonModalNeg) {
                        return true
                    }
                }
            }
            return false
        }

        private fun containsTokenPhrase(tokens: List<String>, phrase: String): Boolean {
            val needle = phrase.split(' ')
            if (needle.size > tokens.size) return false
            for (start in 0..(tokens.size - needle.size)) {
                var allMatch = true
                for (offset in needle.indices) {
                    if (tokens[start + offset] != needle[offset]) {
                        allMatch = false
                        break
                    }
                }
                if (allMatch) return true
            }
            return false
        }

        /** Shapes a spoken reply for [VoiceResponseMode] (short single sentence vs. fuller read). */
        fun shapeReplyForMode(reply: String, mode: VoiceResponseMode): String {
            val normalized = reply.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")
            if (normalized.isEmpty()) return ""
            return when (mode) {
                is VoiceResponseMode.ExplicitUserReadRequest -> normalized
                is VoiceResponseMode.BackgroundProgress -> {
                    val cap = mode.maxWords.coerceAtLeast(1)
                    val firstSentence = extractFirstSentence(normalized)
                    val words = firstSentence.split(Regex("\\s+")).filter { it.isNotEmpty() }
                    if (words.isEmpty()) return ""
                    var shaped = words.take(cap).joinToString(" ")
                        .trimEnd(',', ';', ':', '-', '—')
                        .trim()
                    if (shaped.isEmpty()) return ""
                    if (!shaped.endsWith('.') && !shaped.endsWith('!') && !shaped.endsWith('?')) {
                        shaped += "."
                    }
                    shaped
                }
            }
        }

        private fun extractFirstSentence(normalized: String): String {
            for (idx in normalized.indices) {
                val ch = normalized[idx]
                if (ch == '.' || ch == '!' || ch == '?') {
                    val nextIdx = idx + 1
                    if (nextIdx >= normalized.length || normalized[nextIdx].isWhitespace()) {
                        return normalized.substring(0, nextIdx).trim()
                    }
                }
            }
            return normalized.trim()
        }

        private val EXCLUDED_NOVELTY_VOICES: Set<String> = setOf(
            "albert", "bad news", "bahh", "bells", "boing", "bubbles", "cellos",
            "eddy", "flo", "fred", "good news", "grandma", "grandpa", "jester",
            "junior", "organ", "ralph", "reed", "rocko", "sandy", "shelley",
            "superstar", "trinoids", "whisper", "wobble", "zarvox"
        )

        private val PREFERRED_ANDROID_VOICE_IDS: List<String> = listOf(
            "en-gb-x-gba-local",
            "en-gb-x-gbc-local",
            "en-gb-x-rjs-local",
            "en-us-x-tpf-local",
            "en-us-x-iob-local",
            "en-us-x-sfg-local",
            "en-au-x-aua-local",
            "en-au-x-auc-local"
        )

        private fun containsSegmentToken(haystack: String, token: String): Boolean {
            if (token.isEmpty() || haystack.length < token.length) return false
            var searchFrom = 0
            while (searchFrom <= haystack.length - token.length) {
                val idx = haystack.indexOf(token, searchFrom)
                if (idx < 0) return false
                val end = idx + token.length
                val beforeOk = idx == 0 || !haystack[idx - 1].isLetterOrDigit()
                val afterOk = end == haystack.length || !haystack[end].isLetterOrDigit()
                if (beforeOk && afterOk) return true
                searchFrom = idx + 1
            }
            return false
        }

        /** Returns `true` if a voice name matches any excluded novelty/robotic voice. */
        fun isNoveltyOrExcludedVoice(voiceName: String): Boolean {
            val lower = voiceName.trim().lowercase(Locale.US)
            if (lower.isEmpty()) return false
            return EXCLUDED_NOVELTY_VOICES.any { banned ->
                val slug = banned.replace(" ", "")
                containsSegmentToken(lower, banned) ||
                    (slug != banned && containsSegmentToken(lower, slug))
            }
        }

        private fun androidVoiceTierScore(candidate: OfflineVoiceCandidate, preferredLocale: Locale): Int {
            val lowerName = candidate.name.lowercase(Locale.US)
            val lowerLocale = candidate.localeTag.lowercase(Locale.US).replace('_', '-')

            // Tier 0..2: en-gb-x-gba-local, en-gb-x-gbc-local, en-gb-x-rjs-local
            for (idx in 0..2) {
                if (lowerName.contains(PREFERRED_ANDROID_VOICE_IDS[idx])) return idx
            }
            // Tier 3: en-ie female local (match token-bounded "male" so "female" is not excluded!)
            val hasExplicitMaleToken = Regex("(^|[^a-z])male([^a-z]|$)").containsMatchIn(lowerName)
            if (lowerLocale.startsWith("en-ie") && !hasExplicitMaleToken && !lowerName.contains("rjs")) {
                return 3
            }
            // Tier 4..8: en-us-x-tpf-local, iob, sfg, en-au-x-aua, auc
            for (idx in 3 until PREFERRED_ANDROID_VOICE_IDS.size) {
                if (lowerName.contains(PREFERRED_ANDROID_VOICE_IDS[idx])) return idx + 1
            }
            // Tier 9: Any remaining offline en-GB voice (highest quality)
            if (lowerLocale.startsWith("en-gb")) return 10
            // Tier 10: Any remaining offline en-IE voice
            if (lowerLocale.startsWith("en-ie")) return 11
            // Tier 11: Any remaining offline en-US voice
            if (lowerLocale.startsWith("en-us")) return 12
            // Tier 12: Any remaining offline voice matching preferred language
            val prefLang = preferredLocale.language.lowercase(Locale.US)
            if (prefLang.isNotEmpty() && lowerLocale.startsWith(prefLang)) return 13
            return 14
        }

        /**
         * Ranks offline local TTS voices for Phi's "Transatlantic / Refined British-Irish warmth"
         * persona, filtering out network-required, uninstalled, and novelty/robotic voices.
         */
        fun rankOfflineVoices(
            candidates: List<OfflineVoiceCandidate>,
            preferredLocale: Locale = Locale.US
        ): List<OfflineVoiceCandidate> {
            return candidates
                .filter { !it.isNetworkRequired && !it.notInstalled && !isNoveltyOrExcludedVoice(it.name) }
                .sortedWith(
                    compareBy<OfflineVoiceCandidate>(
                        { androidVoiceTierScore(it, preferredLocale) },
                        { -it.quality },
                        { it.name.lowercase(Locale.US) }
                    )
                )
        }

        /** Selects the top-ranked offline voice, never falling back blindly to `candidates.first()`. */
        fun selectBestOfflineVoice(
            candidates: List<OfflineVoiceCandidate>,
            preferredLocale: Locale = Locale.US
        ): OfflineVoiceCandidate? = rankOfflineVoices(candidates, preferredLocale).firstOrNull()

        /** Splits a spoken reply into natural breath-paced clauses with conversational prosody. */
        fun planNaturalSpeechClauses(text: String): List<SpokenClause> {
            val trimmed = text.trim()
            if (trimmed.isEmpty()) return emptyList()

            val rawClauses = mutableListOf<String>()
            val current = StringBuilder()
            for (ch in trimmed) {
                current.append(ch)
                if (ch == '.' || ch == '!' || ch == '?' || ch == ';' || ch == '—' || (ch == ',' && current.length >= 24)) {
                    val piece = current.toString().trim()
                    if (piece.isNotEmpty()) {
                        rawClauses.add(piece)
                    }
                    current.clear()
                }
            }
            val tail = current.toString().trim()
            if (tail.isNotEmpty()) {
                if (rawClauses.isNotEmpty() && tail.length < 10) {
                    rawClauses[rawClauses.lastIndex] = "${rawClauses.last()} $tail"
                } else {
                    rawClauses.add(tail)
                }
            }
            if (rawClauses.isEmpty()) rawClauses.add(trimmed)

            return rawClauses.mapIndexed { idx, clause ->
                val isFirst = idx == 0
                val isLast = idx == rawClauses.lastIndex
                val pitch = when {
                    isFirst -> 1.06f
                    isLast -> 0.98f
                    else -> 1.01f
                }
                val rate = if (isLast && rawClauses.size > 1) 1.02f else 1.05f
                SpokenClause(
                    text = clause,
                    pitch = pitch,
                    speechRate = rate,
                    pauseBeforeMs = if (isFirst) 0L else 60L
                )
            }
        }

        /** Immediate low-latency conversational acknowledgment spoken while LFM3 streams locally. */
        fun speculativeAcknowledgment(instruction: String): String {
            val lower = instruction.lowercase(Locale.US)
            return when {
                lower.contains("theme") || lower.contains("dark") || lower.contains("violet") || lower.contains("color") ->
                    "Got it — restyling your app now, keeping your records safe."
                lower.contains("medication") || lower.contains("checklist") || lower.contains("todo") ->
                    "On it — adding your interactive checklist right now."
                lower.contains("migraine") || lower.contains("pain") || lower.contains("symptom") ->
                    "Got it — shaping your private migraine tracker on-device."
                lower.contains("pomodoro") || lower.contains("timer") || lower.contains("focus") ->
                    "On it — building your focus timer right now."
                lower.contains("budget") || lower.contains("expense") ->
                    "Got it — setting up your private expense tracker locally."
                else ->
                    "On it — shaping your app privately on-device."
            }
        }

        /** Creates a headless instance for deterministic JVM unit tests (no Android framework calls). */
        fun createForTesting(
            locale: Locale = Locale.US,
            deferInitializationMs: Long = 0L,
            onTranscriptFinalized: (String) -> Unit = {}
        ): VoiceGuideManager = VoiceGuideManager(
            context = null,
            locale = locale,
            onTranscriptFinalized = onTranscriptFinalized,
            headless = true,
            deferInitializationMs = deferInitializationMs.coerceAtLeast(0L)
        )
    }
}
