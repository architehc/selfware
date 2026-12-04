import AVFoundation
import Foundation
import SelfwareCoreBridge
import Speech

/// Voice capture interaction mode.
public enum VoiceCaptureMode: String, Sendable, Equatable {
    case pushToTalk = "Push-to-Talk"
    case handsFree = "Hands-Free"
}

/// Explicit state machine for the 100% on-device voice guide.
public enum VoiceGuideState: Equatable, Sendable {
    case idle
    case requestingPermission
    case listening(mode: VoiceCaptureMode, partialTranscript: String)
    case routingIntent(transcript: String)
    case buildingMicroApp(instruction: String, streamedTokens: String)
    case speaking(reply: String)
    /// Fail-closed state: device lacks on-device speech assets. Never falls back to Apple cloud servers.
    case unavailableOnDevice(reason: String)
    case error(message: String)
}

/// 100% on-device speech recognition + offline TTS guide for Selfware Substrate.
///
/// Privacy invariant:
/// - `request.requiresOnDeviceRecognition = true` is ALWAYS enforced.
/// - `recognizer.supportsOnDeviceRecognition` is checked before opening the microphone.
/// - If on-device speech recognition is unavailable for the user's locale or device,
///   the engine fails CLOSED with `.unavailableOnDevice` instead of sending audio to Apple servers.
@MainActor
public final class VoiceGuideEngine: NSObject, ObservableObject {
    @Published public private(set) var state: VoiceGuideState = .idle
    @Published public private(set) var captureMode: VoiceCaptureMode = .pushToTalk
    @Published public private(set) var latestTranscript: String = ""
    @Published public private(set) var latestSpokenReply: String = ""
    @Published public private(set) var onDeviceRecognitionSupported: Bool = false
    /// Live Preston Blair mouth viseme driven by `AVSpeechSynthesizerDelegate.willSpeakRangeOfSpeechString`.
    @Published public var currentViseme: PhiViseme = .rest
    /// Active spoken utterance transcript while offline TTS is speaking (empty at rest).
    @Published public var speakingTranscript: String = ""
    /// Measured normalized microphone RMS level (`0.0...1.0`) while listening on-device.
    @Published public private(set) var audioLevel: Double = 0.0

    private let locale: Locale
    private var speechRecognizer: SFSpeechRecognizer?
    private let audioEngine = AVAudioEngine()
    private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    private var recognitionTask: SFSpeechRecognitionTask?
    private let speechSynthesizer = AVSpeechSynthesizer()
    private var silenceCommitTask: Task<Void, Never>?
    private var visemeStepTask: Task<Void, Never>?

    /// Callback invoked when a finalized local transcript is ready to route through FunctionGemma / LFM3.
    public var onTranscriptFinalized: ((String) -> Void)?

    public init(locale: Locale = .current) {
        self.locale = locale
        super.init()
        self.speechSynthesizer.delegate = self
        refreshOnDeviceCapability()
    }

    public func refreshOnDeviceCapability() {
        let recognizer = SFSpeechRecognizer(locale: locale)
        self.speechRecognizer = recognizer
        let supported = recognizer?.supportsOnDeviceRecognition ?? false
        self.onDeviceRecognitionSupported = supported
        if !supported {
            #if os(macOS)
            let settingsHint = "System Settings -> Keyboard -> Dictation"
            #else
            let settingsHint = "iOS Settings -> General -> Keyboard -> Dictation"
            #endif
            state = .unavailableOnDevice(
                reason: "On-device speech recognition is unavailable for locale '\(locale.identifier)'. "
                    + "Selfware refuses to send voice audio to cloud servers. Download offline dictation "
                    + "assets in \(settingsHint) or type instructions directly."
            )
        } else if case .unavailableOnDevice = state {
            state = .idle
        }
    }

    public func setCaptureMode(_ mode: VoiceCaptureMode) {
        captureMode = mode
    }

    /// Requests microphone + speech permissions and begins strictly on-device recognition.
    public func startListening(mode: VoiceCaptureMode? = nil, seedPrompt: String? = nil) {
        let activeMode = mode ?? captureMode
        captureMode = activeMode

        guard let recognizer = SFSpeechRecognizer(locale: locale) else {
            state = .unavailableOnDevice(
                reason: "No speech recognizer available for locale '\(locale.identifier)'. "
                    + "Cloud speech fallback is permanently disabled by Selfware's Air-Gap policy."
            )
            onDeviceRecognitionSupported = false
            return
        }

        // Fail-closed privacy invariant: NEVER stream audio off-device.
        guard recognizer.supportsOnDeviceRecognition else {
            onDeviceRecognitionSupported = false
            state = .unavailableOnDevice(
                reason: "Apple on-device speech model is not installed for '\(locale.identifier)'. "
                    + "Selfware fails closed rather than transmitting microphone audio to Apple servers."
            )
            return
        }

        self.speechRecognizer = recognizer
        self.onDeviceRecognitionSupported = true
        state = .requestingPermission

        Task { [weak self] in
            guard let self else { return }
            let authorized = await self.requestSpeechAndMicrophonePermissions()
            guard authorized else {
                self.state = .error(
                    message: "Microphone or Speech Recognition permission denied. "
                        + "Grant access in Settings to use on-device voice guidance."
                )
                return
            }
            self.beginOnDeviceAudioCapture(recognizer: recognizer, mode: activeMode, seedPrompt: seedPrompt)
        }
    }

    /// Stops microphone capture and commits the captured transcript for local intent routing.
    public func stopListeningAndCommit() {
        silenceCommitTask?.cancel()
        silenceCommitTask = nil

        let transcriptToCommit = latestTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        tearDownAudioCapture()

        if !transcriptToCommit.isEmpty {
            state = .routingIntent(transcript: transcriptToCommit)
            onTranscriptFinalized?(transcriptToCommit)
        } else {
            state = .idle
        }
    }

    /// Cancels active listening or speech synthesis immediately.
    public func cancel() {
        silenceCommitTask?.cancel()
        silenceCommitTask = nil
        resetSpeechVisemes()
        tearDownAudioCapture()
        if speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        if onDeviceRecognitionSupported {
            state = .idle
        }
    }

    /// Updates state while `sw_mobile_build_or_edit_micro_app` streams tokens locally.
    public func reportBuildingProgress(instruction: String, streamedTokens: String) {
        state = .buildingMicroApp(instruction: instruction, streamedTokens: streamedTokens)
    }

    /// Speaks a reply using strictly on-device `AVSpeechSynthesizer` voices.
    public func speakLocalReply(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            resetSpeechVisemes()
            state = .idle
            return
        }

        latestSpokenReply = trimmed
        speakingTranscript = trimmed
        state = .speaking(reply: trimmed)

        if speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        visemeStepTask?.cancel()
        visemeStepTask = nil

        let utterance = AVSpeechUtterance(string: trimmed)
        utterance.voice = selectLocalVoice(for: locale)
        utterance.rate = AVSpeechUtteranceDefaultSpeechRate
        speechSynthesizer.speak(utterance)
    }

    /// Steps `currentViseme` smoothly across the Preston Blair viseme sequence for a spoken word.
    public func animateVisemes(forSpokenWord word: String, estimatedDurationMs: Double = 220.0) {
        visemeStepTask?.cancel()
        let frames = PhiVisemeMapper.timedVisemes(forWord: word, targetDurationMs: estimatedDurationMs)
        guard let first = frames.first else {
            currentViseme = .rest
            return
        }
        currentViseme = first.viseme
        guard frames.count > 1 else { return }

        visemeStepTask = Task { @MainActor [weak self] in
            for idx in 0..<frames.count {
                guard let self, !Task.isCancelled else { return }
                self.currentViseme = frames[idx].viseme
                let sleepMs = max(24, Int(frames[idx].durationMs.rounded()))
                try? await Task.sleep(for: .milliseconds(sleepMs))
            }
            guard let self, !Task.isCancelled else { return }
            if case .speaking = self.state {
                self.currentViseme = .rest
            }
        }
    }

    private func resetSpeechVisemes() {
        visemeStepTask?.cancel()
        visemeStepTask = nil
        currentViseme = .rest
        speakingTranscript = ""
    }

    // MARK: - Private Audio & Permission Helpers

    private func selectLocalVoice(for locale: Locale) -> AVSpeechSynthesisVoice? {
        let languagePrefix = locale.language.languageCode?.identifier ?? "en"
        let localVoices = AVSpeechSynthesisVoice.speechVoices().filter { voice in
            voice.language.hasPrefix(languagePrefix)
        }
        return localVoices.first(where: { $0.quality == .enhanced })
            ?? localVoices.first
            ?? AVSpeechSynthesisVoice(language: locale.identifier)
    }

    private func requestSpeechAndMicrophonePermissions() async -> Bool {
        let speechStatus = await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: status)
            }
        }
        guard speechStatus == .authorized else { return false }

        #if os(iOS)
        let micGranted = await withCheckedContinuation { continuation in
            AVAudioApplication.requestRecordPermission { granted in
                continuation.resume(returning: granted)
            }
        }
        return micGranted
        #else
        return true
        #endif
    }

    private func beginOnDeviceAudioCapture(
        recognizer: SFSpeechRecognizer,
        mode: VoiceCaptureMode,
        seedPrompt: String?
    ) {
        tearDownAudioCapture()

        #if os(iOS)
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .measurement, options: [.duckOthers, .defaultToSpeaker])
            try session.setActive(true, options: .notifyOthersOnDeactivation)
        } catch {
            state = .error(message: "Failed to configure local AVAudioSession: \(error.localizedDescription)")
            return
        }
        #endif

        let request = SFSpeechAudioBufferRecognitionRequest()
        // CRITICAL PRIVACY REQUIREMENT: strictly enforce on-device speech recognition.
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        request.addsPunctuation = true
        self.recognitionRequest = request

        let initialText = seedPrompt?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        self.latestTranscript = initialText
        self.state = .listening(mode: mode, partialTranscript: initialText)

        let inputNode = audioEngine.inputNode
        let recordingFormat = inputNode.outputFormat(forBus: 0)
        inputNode.removeTap(onBus: 0)
        inputNode.installTap(onBus: 0, bufferSize: 1024, format: recordingFormat) { [weak self, weak request] buffer, _ in
            request?.append(buffer)
            let measuredLevel = Self.measureNormalizedRms(buffer)
            Task { @MainActor [weak self] in
                self?.audioLevel = measuredLevel
            }
        }

        audioEngine.prepare()
        do {
            try audioEngine.start()
        } catch {
            tearDownAudioCapture()
            state = .error(message: "Failed to start local audio capture: \(error.localizedDescription)")
            return
        }

        recognitionTask = recognizer.recognitionTask(with: request) { [weak self] result, error in
            Task { @MainActor [weak self] in
                guard let self else { return }
                if let result {
                    let transcript = result.bestTranscription.formattedString
                    self.latestTranscript = transcript
                    self.state = .listening(mode: mode, partialTranscript: transcript)

                    if mode == .handsFree {
                        self.scheduleHandsFreeAutoCommit()
                    }
                    if result.isFinal {
                        self.stopListeningAndCommit()
                    }
                } else if let error {
                    // Preserve fail-closed messaging if iOS rejects on-device recognition at runtime.
                    let nsError = error as NSError
                    self.tearDownAudioCapture()
                    if nsError.localizedDescription.lowercased().contains("on-device") {
                        self.onDeviceRecognitionSupported = false
                        self.state = .unavailableOnDevice(
                            reason: "iOS reported on-device recognition is unavailable: \(error.localizedDescription). "
                                + "Cloud fallback is disabled."
                        )
                    } else if case .listening = self.state {
                        self.state = .error(message: "On-device speech recognition stopped: \(error.localizedDescription)")
                    }
                }
            }
        }
    }

    private func scheduleHandsFreeAutoCommit() {
        silenceCommitTask?.cancel()
        silenceCommitTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(1400))
            guard !Task.isCancelled else { return }
            await MainActor.run {
                guard let self, case .listening(.handsFree, _) = self.state else { return }
                self.stopListeningAndCommit()
            }
        }
    }

    private func tearDownAudioCapture() {
        if audioEngine.isRunning {
            audioEngine.stop()
        }
        audioEngine.inputNode.removeTap(onBus: 0)
        recognitionRequest?.endAudio()
        recognitionRequest = nil
        recognitionTask?.cancel()
        recognitionTask = nil
        audioLevel = 0.0
    }

    /// Computes normalized microphone RMS amplitude (`0.0...1.0`) directly from PCM float samples.
    private nonisolated static func measureNormalizedRms(_ buffer: AVAudioPCMBuffer) -> Double {
        let frameCount = Int(buffer.frameLength)
        guard frameCount > 0, let channelData = buffer.floatChannelData?[0] else {
            return 0.0
        }
        var sumSquares: Double = 0.0
        for idx in 0..<frameCount {
            let sample = Double(channelData[idx])
            sumSquares += sample * sample
        }
        let rms = sqrt(sumSquares / Double(frameCount))
        // Map typical conversational microphone RMS (~0.005..0.18) smoothly onto 0...1.
        let scaled = rms * 6.0
        return max(0.0, min(1.0, scaled))
    }
}

extension VoiceGuideEngine: AVSpeechSynthesizerDelegate {
    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        didStart utterance: AVSpeechUtterance
    ) {
        let spokenText = utterance.speechString
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.speakingTranscript = spokenText
        }
    }

    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        willSpeakRangeOfSpeechString characterRange: NSRange,
        utterance: AVSpeechUtterance
    ) {
        let fullText = utterance.speechString
        let nsText = fullText as NSString
        guard characterRange.location != NSNotFound,
              characterRange.location >= 0,
              characterRange.location < nsText.length
        else {
            return
        }
        let safeLength = min(characterRange.length, nsText.length - characterRange.location)
        guard safeLength > 0 else { return }
        let wordSlice = nsText.substring(with: NSRange(location: characterRange.location, length: safeLength))
        let estimatedDurationMs = max(120.0, min(360.0, Double(safeLength) * 46.0))

        Task { @MainActor [weak self] in
            guard let self else { return }
            self.speakingTranscript = fullText
            self.animateVisemes(forSpokenWord: wordSlice, estimatedDurationMs: estimatedDurationMs)
        }
    }

    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        didFinish utterance: AVSpeechUtterance
    ) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.resetSpeechVisemes()
            if case .speaking = self.state {
                self.state = .idle
            }
        }
    }

    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        didCancel utterance: AVSpeechUtterance
    ) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.resetSpeechVisemes()
            if case .speaking = self.state {
                self.state = .idle
            }
        }
    }
}
