package design.selfware.substrate.voice

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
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

enum class VoiceCaptureMode(val label: String) {
    PUSH_TO_TALK("Push-to-Talk"),
    HANDS_FREE("Hands-Free")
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
 *   `SpeechRecognizer.createOnDeviceSpeechRecognizer(context)` (API 31+, failing closed if unavailable)
 * - Offline `TextToSpeech` with `KEY_FEATURE_NETWORK_SYNTHESIS` disabled and strictly local voices
 *   (`!voice.isNetworkConnectionRequired`).
 */
class VoiceGuideManager(
    private val context: Context,
    private val locale: Locale = Locale.getDefault(),
    private val onTranscriptFinalized: (String) -> Unit
) {
    private val _state = MutableStateFlow<VoiceGuideState>(VoiceGuideState.Idle)
    val state: StateFlow<VoiceGuideState> = _state.asStateFlow()

    private val _captureMode = MutableStateFlow(VoiceCaptureMode.PUSH_TO_TALK)
    val captureMode: StateFlow<VoiceCaptureMode> = _captureMode.asStateFlow()

    private val _currentViseme = MutableStateFlow(PhiViseme.REST)
    val currentViseme: StateFlow<PhiViseme> = _currentViseme.asStateFlow()

    private val visemeScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var visemeClockJob: Job? = null
    @Volatile
    private var activeUtteranceId: String? = null
    @Volatile
    private var activeUtteranceText: String = ""

    private var recognizer: SpeechRecognizer? = null
    private var tts: TextToSpeech? = null
    private var ttsReady: Boolean = false
    private var latestPartial: String = ""

    val isOnDeviceSpeechSupported: Boolean
        get() = SpeechRecognizer.isOnDeviceRecognitionAvailable(context)

    init {
        if (!isOnDeviceSpeechSupported) {
            _state.value = VoiceGuideState.UnavailableOnDevice(
                "Android on-device speech recognition is not installed on this device. " +
                    "Selfware fails closed and never falls back to cloud Google Speech. " +
                    "Install offline speech models in Android Settings or type your instructions below."
            )
        }
        initOfflineTts()
    }

    fun setCaptureMode(mode: VoiceCaptureMode) {
        _captureMode.value = mode
    }

    /**
     * Must be called on the Android main thread (requirement of `SpeechRecognizer`).
     */
    fun startListening(mode: VoiceCaptureMode = _captureMode.value, seedPrompt: String? = null) {
        _captureMode.value = mode

        // Strict fail-closed check: never construct cloud SpeechRecognizer.createSpeechRecognizer(context).
        if (!SpeechRecognizer.isOnDeviceRecognitionAvailable(context)) {
            _state.value = VoiceGuideState.UnavailableOnDevice(
                "On-device SpeechRecognizer unavailable for locale ${locale.toLanguageTag()}. " +
                    "Cloud fallback is permanently disabled by Selfware's Air-Gap policy."
            )
            return
        }

        stopRecognizerInternal()

        val onDeviceRecognizer = SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
        onDeviceRecognizer.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) {
                _state.value = VoiceGuideState.Listening(mode, seedPrompt.orEmpty())
            }

            override fun onBeginningOfSpeech() = Unit
            override fun onRmsChanged(rmsdB: Float) = Unit
            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEndOfSpeech() = Unit

            override fun onError(error: Int) {
                val message = when (error) {
                    SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED,
                    SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> {
                        _state.value = VoiceGuideState.UnavailableOnDevice(
                            "Offline language pack for ${locale.toLanguageTag()} is not downloaded. " +
                                "Selfware refuses cloud fallback."
                        )
                        return
                    }
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS ->
                        "Microphone (RECORD_AUDIO) permission required for local voice capture."
                    SpeechRecognizer.ERROR_NO_MATCH ->
                        "No local speech detected. Try speaking again."
                    else -> "On-device recognizer stopped (code $error)."
                }
                _state.value = VoiceGuideState.Error(message)
            }

            override fun onResults(results: Bundle?) {
                val matches = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                val transcript = matches?.firstOrNull()?.trim().orEmpty().ifEmpty { latestPartial.trim() }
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

    fun stopListeningAndCommit() {
        recognizer?.stopListening()
    }

    fun cancel() {
        stopRecognizerInternal()
        stopVisemeClock()
        tts?.stop()
        if (isOnDeviceSpeechSupported) {
            _state.value = VoiceGuideState.Idle
        }
    }

    fun reportBuildingProgress(instruction: String, streamedTokens: String) {
        _state.value = VoiceGuideState.BuildingMicroApp(instruction, streamedTokens)
    }

    /**
     * Speaks a reply strictly offline (`KEY_FEATURE_NETWORK_SYNTHESIS = "false"` and local voice only),
     * synchronizing [currentViseme] with the spoken text via [PhiVisemeMapper].
     */
    fun speakLocalReply(reply: String) {
        val text = reply.trim()
        stopVisemeClock()
        if (text.isEmpty()) {
            _state.value = VoiceGuideState.Idle
            return
        }
        val engine = tts
        if (engine == null || !ttsReady) {
            _state.value = VoiceGuideState.Idle
            return
        }

        val utteranceId = UUID.randomUUID().toString()
        activeUtteranceId = utteranceId
        activeUtteranceText = text
        _state.value = VoiceGuideState.Speaking(text)
        val params = Bundle().apply {
            // Explicitly prohibit network TTS synthesis.
            putString(TextToSpeech.Engine.KEY_FEATURE_NETWORK_SYNTHESIS, "false")
        }
        val queued = engine.speak(text, TextToSpeech.QUEUE_FLUSH, params, utteranceId)
        if (queued == TextToSpeech.ERROR) {
            stopVisemeClock()
            _state.value = VoiceGuideState.Idle
        }
    }

    fun shutdown() {
        stopRecognizerInternal()
        stopVisemeClock()
        visemeScope.cancel()
        tts?.stop()
        tts?.shutdown()
        tts = null
        ttsReady = false
    }

    private fun startVisemeClock(utteranceId: String, text: String) {
        visemeClockJob?.cancel()
        val frames = PhiVisemeMapper.mapTextToVisemes(text)
        if (frames.isEmpty()) {
            _currentViseme.value = PhiViseme.REST
            return
        }
        visemeClockJob = visemeScope.launch {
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

    private fun initOfflineTts() {
        tts = TextToSpeech(context.applicationContext) { status ->
            if (status != TextToSpeech.SUCCESS) {
                ttsReady = false
                return@TextToSpeech
            }
            val engine = tts ?: return@TextToSpeech
            val offlineVoice = engine.voices
                ?.filter { !it.isNetworkConnectionRequired }
                ?.firstOrNull { it.locale.language == locale.language }
                ?: engine.voices?.firstOrNull { !it.isNetworkConnectionRequired }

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

    private fun stopRecognizerInternal() {
        recognizer?.cancel()
        recognizer?.destroy()
        recognizer = null
    }
}
