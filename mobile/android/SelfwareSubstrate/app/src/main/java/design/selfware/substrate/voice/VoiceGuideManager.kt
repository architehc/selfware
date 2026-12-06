package design.selfware.substrate.voice

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Bundle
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
import java.util.Locale
import java.util.UUID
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
    @Suppress("UNUSED_PARAMETER") headless: Boolean
) {
    constructor(
        context: Context,
        locale: Locale = Locale.getDefault(),
        onTranscriptFinalized: (String) -> Unit
    ) : this(context as Context?, locale, onTranscriptFinalized, false)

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

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var visemeClockJob: Job? = null
    private var pcmCaptureJob: Job? = null
    @Volatile
    private var audioRecord: AudioRecord? = null
    @Volatile
    private var activeUtteranceId: String? = null
    @Volatile
    private var activeUtteranceText: String = ""

    private val pcmLock = Any()
    private val capturedPcmChunks = ArrayDeque<Short>()
    private var rmsContourPhase: Float = 0f

    private var recognizer: SpeechRecognizer? = null
    private var tts: TextToSpeech? = null
    private var ttsReady: Boolean = false
    private var latestPartial: String = ""

    val isOnDeviceSpeechSupported: Boolean
        get() = context?.let { SpeechRecognizer.isOnDeviceRecognitionAvailable(it) } ?: false

    /** Thread-safe snapshot of captured 16 kHz mono PCM16 samples ready for local Whisper STT. */
    val capturedPcm16kHz: ShortArray
        get() = synchronized(pcmLock) {
            ShortArray(capturedPcmChunks.size) { idx -> capturedPcmChunks[idx] }
        }

    init {
        if (context != null) {
            initOfflineTts(context)
        }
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
        if (!SpeechRecognizer.isOnDeviceRecognitionAvailable(ctx)) {
            startLocalPcm16kCapture(ctx, mode)
            return
        }

        stopCaptureInternal()
        _isLocalPcmOnly.value = false
        _localPcmStatusHint.value = null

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

            override fun onError(error: Int) {
                when (error) {
                    SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED,
                    SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> {
                        // Offline OS language pack missing: seamlessly open honest 16 kHz PCM capture + quick chips.
                        stopCaptureInternal()
                        startLocalPcm16kCapture(ctx, mode)
                        return
                    }
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS ->
                        _state.value = VoiceGuideState.Error(
                            "Microphone (RECORD_AUDIO) permission required for local voice capture."
                        )
                    SpeechRecognizer.ERROR_NO_MATCH ->
                        _state.value = VoiceGuideState.Error("No local speech detected. Try speaking again.")
                    else ->
                        _state.value = VoiceGuideState.Error("On-device recognizer stopped (code $error).")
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
        stopCaptureInternal()
        _isLocalPcmOnly.value = true
        _localPcmStatusHint.value = hint
        _shouldFocusComposer.value = true
        latestPartial = ""
        _state.value = VoiceGuideState.Listening(mode, "")
    }

    /** Selects a 1-tap quick voice-morph chip, closes listening cleanly, and routes locally. */
    fun selectQuickVoiceChip(chip: QuickVoiceMorphChip) {
        stopCaptureInternal()
        clearCapturedPcmBuffer()
        latestPartial = chip.instruction
        _state.value = VoiceGuideState.RoutingIntent(chip.instruction)
        onTranscriptFinalized(chip.instruction)
    }

    fun stopListeningAndCommit() {
        val wasLocalPcm = _isLocalPcmOnly.value
        if (wasLocalPcm) {
            stopCaptureInternal()
            _state.value = VoiceGuideState.Idle
            return
        }
        recognizer?.stopListening()
        resetSpectrumState()
    }

    fun cancel() {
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
     * Speaks a reply strictly offline (`KEY_FEATURE_NETWORK_SYNTHESIS = "false"` and local neural/high-quality
     * voice only), using natural clause-paced prosody and synchronizing [currentViseme] via [PhiVisemeMapper].
     */
    fun speakLocalReply(reply: String) {
        val text = reply.trim()
        stopVisemeClock()
        if (text.isEmpty()) {
            _state.value = VoiceGuideState.Idle
            return
        }
        speakClausesOffline(text, updateStateToSpeaking = true)
    }

    private fun speakClausesOffline(text: String, updateStateToSpeaking: Boolean) {
        val engine = tts
        if (engine == null || !ttsReady) {
            if (updateStateToSpeaking) _state.value = VoiceGuideState.Idle
            return
        }
        val clauses = planNaturalSpeechClauses(text)
        if (clauses.isEmpty()) {
            if (updateStateToSpeaking) _state.value = VoiceGuideState.Idle
            return
        }

        val lastUtteranceId = UUID.randomUUID().toString()
        activeUtteranceId = lastUtteranceId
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
                engine.playSilentUtterance(clause.pauseBeforeMs, TextToSpeech.QUEUE_ADD, "pause_${idx}_$lastUtteranceId")
            }
            engine.setPitch(clause.pitch)
            engine.setSpeechRate(clause.speechRate)
            val id = if (idx == clauses.lastIndex) lastUtteranceId else "clause_${idx}_$lastUtteranceId"
            val queued = engine.speak(clause.text, queueMode, params, id)
            if (idx == 0 && queued != TextToSpeech.ERROR) {
                startVisemeClock(lastUtteranceId, text)
            } else if (queued == TextToSpeech.ERROR) {
                stopVisemeClock()
                if (updateStateToSpeaking) _state.value = VoiceGuideState.Idle
                return
            }
        }
    }

    fun shutdown() {
        stopCaptureInternal()
        clearCapturedPcmBuffer()
        stopVisemeClock()
        scope.cancel()
        tts?.stop()
        tts?.shutdown()
        tts = null
        ttsReady = false
    }

    @SuppressLint("MissingPermission")
    private fun startLocalPcm16kCapture(ctx: Context, mode: VoiceCaptureMode) {
        stopCaptureInternal()

        val hasMicPerm = ContextCompat.checkSelfPermission(ctx, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (!hasMicPerm) {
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
        _localPcmStatusHint.value = DEFAULT_LOCAL_PCM_HINT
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
        activeUtteranceText = ""
        visemeClockJob?.cancel()
        visemeClockJob = null
        _currentViseme.value = PhiViseme.REST
    }

    private fun initOfflineTts(ctx: Context) {
        tts = TextToSpeech(ctx.applicationContext) { status ->
            if (status != TextToSpeech.SUCCESS) {
                ttsReady = false
                return@TextToSpeech
            }
            val engine = tts ?: return@TextToSpeech
            val installedLocalVoices = engine.voices
                ?.filter { voice ->
                    !voice.isNetworkConnectionRequired &&
                        (voice.features == null || !voice.features.contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED))
                }
                ?.sortedByDescending { it.quality }
                .orEmpty()
            val offlineVoice = installedLocalVoices.firstOrNull { it.locale.language == locale.language }
                ?: installedLocalVoices.firstOrNull()

            if (offlineVoice != null) {
                engine.voice = offlineVoice
                ttsReady = true
            } else {
                // Fail closed if only network voices exist.
                ttsReady = false
            }

            engine.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                override fun onStart(utteranceId: String?) {
                    val expected = activeUtteranceId
                    if (utteranceId != null && utteranceId == expected) {
                        startVisemeClock(utteranceId, activeUtteranceText)
                    }
                }

                override fun onDone(utteranceId: String?) {
                    if (utteranceId == null || utteranceId == activeUtteranceId) {
                        stopVisemeClock()
                    }
                    if (_state.value is VoiceGuideState.Speaking) {
                        _state.value = VoiceGuideState.Idle
                    }
                }

                @Deprecated("Deprecated in Android API")
                override fun onError(utteranceId: String?) {
                    if (utteranceId == null || utteranceId == activeUtteranceId) {
                        stopVisemeClock()
                    }
                    if (_state.value is VoiceGuideState.Speaking) {
                        _state.value = VoiceGuideState.Idle
                    }
                }

                override fun onError(utteranceId: String?, errorCode: Int) {
                    if (utteranceId == null || utteranceId == activeUtteranceId) {
                        stopVisemeClock()
                    }
                    if (_state.value is VoiceGuideState.Speaking) {
                        _state.value = VoiceGuideState.Idle
                    }
                }

                override fun onStop(utteranceId: String?, interrupted: Boolean) {
                    if (utteranceId == null || utteranceId == activeUtteranceId) {
                        stopVisemeClock()
                    }
                    if (_state.value is VoiceGuideState.Speaking) {
                        _state.value = VoiceGuideState.Idle
                    }
                }
            })
        }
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

        const val DEFAULT_LOCAL_PCM_HINT: String =
            "Mic live (16 kHz PCM) · Offline OS speech pack not installed — tap a quick morph or type"

        const val NO_MIC_FALLBACK_HINT: String =
            "Offline OS speech pack not installed & mic input unavailable — tap a quick morph or type"

        val QUICK_VOICE_MORPH_CHIPS: List<QuickVoiceMorphChip> = listOf(
            QuickVoiceMorphChip("Migraine tracker", "Become a private migraine tracker"),
            QuickVoiceMorphChip("Add medication checklist", "Add a medication checklist"),
            QuickVoiceMorphChip("Pomodoro coach", "Become a Pomodoro focus coach"),
            QuickVoiceMorphChip("Budget tracker", "Become a private budget tracker")
        )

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
                    isFirst -> 1.04f
                    isLast -> 0.98f
                    else -> 1.01f
                }
                val rate = if (isLast && rawClauses.size > 1) 1.02f else 1.06f
                SpokenClause(
                    text = clause,
                    pitch = pitch,
                    speechRate = rate,
                    pauseBeforeMs = if (isFirst) 0L else 55L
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
            onTranscriptFinalized: (String) -> Unit = {}
        ): VoiceGuideManager = VoiceGuideManager(
            context = null,
            locale = locale,
            onTranscriptFinalized = onTranscriptFinalized,
            headless = true
        )
    }
}
