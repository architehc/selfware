import AVFoundation
import Foundation
import SelfwareCoreBridge
import Speech

/// Voice capture interaction mode.
public enum VoiceCaptureMode: String, Sendable, Equatable {
    case pushToTalk = "Push-to-Talk"
    case handsFree = "Hands-Free"
}

/// 1-tap voice-morph quick suggestion surfaced inside the listening panel (especially useful
/// in iOS Simulator or offline devices without OS dictation packs installed).
public struct QuickVoiceMorphChip: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let instruction: String

    public init(id: String? = nil, label: String, instruction: String) {
        self.id = id ?? label
        self.label = label
        self.instruction = instruction
    }
}

/// Result of analyzing a mono PCM audio frame into 16 normalized spectrum bands and normalized RMS.
public struct PcmSpectrumFrame: Equatable, Sendable {
    public let bands: [Double]
    public let rms: Double

    public init(bands: [Double], rms: Double) {
        self.bands = bands
        self.rms = rms
    }

    public static let silence = PcmSpectrumFrame(
        bands: Array(repeating: 0.0, count: PcmSpectrumAnalyzer.bandCount),
        rms: 0.0
    )
}

/// Pure-Swift, zero-dependency 16-band audio spectrum & RMS analyzer over mono float PCM frames.
///
/// Uses a Hann-windowed 512-point radix-2 Cooley-Tukey FFT pooled into 16 contiguous
/// logarithmically spaced speech & harmonic bands (`80 Hz` – `7600 Hz`) so pure tones
/// anywhere in the vocal band resolve cleanly with zero blind spots between bins.
public enum PcmSpectrumAnalyzer: Sendable {
    public static let bandCount: Int = 16
    public static let targetSampleRate: Double = 16_000.0
    public static let fftSize: Int = 512
    public static let minFrequencyHz: Double = 80.0
    public static let maxFrequencyHz: Double = 7_600.0

    /// Precomputed 17 logarithmic band edge frequencies spanning `[80 Hz .. 7600 Hz]`.
    public static let bandEdgesHz: [Double] = {
        let ratio = maxFrequencyHz / minFrequencyHz
        return (0...bandCount).map { idx in
            minFrequencyHz * pow(ratio, Double(idx) / Double(bandCount))
        }
    }()

    /// Sanitizes and linearly resamples mono float PCM samples to 16 kHz (`targetSampleRate`).
    public static func resampleTo16kHz(_ samples: [Float], fromSampleRate: Double) -> [Float] {
        guard !samples.isEmpty else { return [] }
        let sanitized = samples.map { sanitizeSample($0) }
        guard fromSampleRate.isFinite, fromSampleRate > 0.0 else {
            return sanitized
        }
        if abs(fromSampleRate - targetSampleRate) < 1.0 {
            return sanitized
        }
        let ratio = fromSampleRate / targetSampleRate
        let outCount = max(1, Int((Double(sanitized.count) / ratio).rounded(.down)))
        var output: [Float] = []
        output.reserveCapacity(outCount)
        let lastIdx = sanitized.count - 1
        for i in 0..<outCount {
            let srcPos = Double(i) * ratio
            let idx0 = min(lastIdx, Int(srcPos))
            let idx1 = min(lastIdx, idx0 + 1)
            let frac = Float(srcPos - Double(idx0))
            let interpolated = sanitized[idx0] * (1.0 - frac) + sanitized[idx1] * frac
            output.append(sanitizeSample(interpolated))
        }
        return output
    }

    /// Computes 16 normalized frequency energy bands (`0.0...1.0`) and normalized RMS (`0.0...1.0`).
    public static func analyze(samples: [Float], sampleRate: Double = targetSampleRate) -> PcmSpectrumFrame {
        guard !samples.isEmpty, sampleRate.isFinite, sampleRate > 0.0 else {
            return .silence
        }

        let windowCount = min(samples.count, fftSize)
        let startOffset = samples.count - windowCount

        var sumSquares: Double = 0.0
        var re = Array(repeating: 0.0, count: fftSize)
        var im = Array(repeating: 0.0, count: fftSize)
        var windowSum: Double = 0.0

        for i in 0..<windowCount {
            let s = Double(sanitizeSample(samples[startOffset + i]))
            sumSquares += s * s
            let hann: Double = windowCount > 1
                ? 0.5 * (1.0 - cos((2.0 * Double.pi * Double(i)) / Double(windowCount - 1)))
                : 1.0
            re[i] = s * hann
            windowSum += hann
        }

        let rawRms = sqrt(sumSquares / Double(windowCount))
        let normalizedRms = clampUnit(rawRms * 6.0)
        if rawRms <= 1e-9 {
            return PcmSpectrumFrame(bands: Array(repeating: 0.0, count: bandCount), rms: 0.0)
        }

        radix2Fft(re: &re, im: &im)

        let halfBins = fftSize / 2
        let normDenom = max(1.0, windowSum)
        var magnitudes = Array(repeating: 0.0, count: halfBins)
        for bin in 1..<halfBins {
            let mag = (2.0 * hypot(re[bin], im[bin])) / normDenom
            magnitudes[bin] = mag.isFinite ? max(0.0, mag) : 0.0
        }

        let binHz = sampleRate / Double(fftSize)
        let nyquistLimit = sampleRate * 0.495
        let logScale = log1p(6.0)
        var bands = Array(repeating: 0.0, count: bandCount)

        for bandIdx in 0..<bandCount {
            let loHz = bandEdgesHz[bandIdx]
            let hiHz = bandEdgesHz[bandIdx + 1]
            guard loHz < nyquistLimit else {
                bands[bandIdx] = 0.0
                continue
            }
            let clampedHi = min(hiHz, nyquistLimit)
            let loBin = max(1, min(halfBins - 1, Int(floor(loHz / binHz))))
            let hiBin = max(loBin, min(halfBins - 1, Int(ceil(clampedHi / binHz))))

            var peakMag = 0.0
            var sumSq = 0.0
            let binCount = hiBin - loBin + 1
            for bin in loBin...hiBin {
                let m = magnitudes[bin]
                if m > peakMag { peakMag = m }
                sumSq += m * m
            }
            let rmsMag = sqrt(sumSq / Double(max(1, binCount)))
            let blended = 0.80 * peakMag + 0.20 * rmsMag
            let perceptual = log1p(max(0.0, blended) * 6.0) / logScale
            bands[bandIdx] = clampUnit(perceptual)
        }

        return PcmSpectrumFrame(bands: bands, rms: normalizedRms)
    }

    private static func sanitizeSample(_ sample: Float) -> Float {
        guard sample.isFinite else { return 0.0 }
        return max(-1.0, min(1.0, sample))
    }

    private static func clampUnit(_ value: Double) -> Double {
        guard value.isFinite else { return 0.0 }
        return max(0.0, min(1.0, value))
    }

    /// In-place iterative radix-2 Cooley-Tukey FFT (`n` must be a power of 2).
    private static func radix2Fft(re: inout [Double], im: inout [Double]) {
        let n = re.count
        guard n > 1 else { return }

        // Bit-reversal permutation
        var j = 0
        for i in 1..<n {
            var bit = n >> 1
            while j >= bit {
                j -= bit
                bit >>= 1
            }
            j += bit
            if i < j {
                re.swapAt(i, j)
                im.swapAt(i, j)
            }
        }

        var len = 2
        while len <= n {
            let halfLen = len >> 1
            let angle = -2.0 * Double.pi / Double(len)
            let wLenRe = cos(angle)
            let wLenIm = sin(angle)

            var i = 0
            while i < n {
                var wRe = 1.0
                var wIm = 0.0
                for k in 0..<halfLen {
                    let uRe = re[i + k]
                    let uIm = im[i + k]
                    let vIdx = i + k + halfLen
                    let vRe = re[vIdx] * wRe - im[vIdx] * wIm
                    let vIm = re[vIdx] * wIm + im[vIdx] * wRe

                    re[i + k] = uRe + vRe
                    im[i + k] = uIm + vIm
                    re[vIdx] = uRe - vRe
                    im[vIdx] = uIm - vIm

                    let nextWRe = wRe * wLenRe - wIm * wLenIm
                    let nextWIm = wRe * wLenIm + wIm * wLenRe
                    wRe = nextWRe
                    wIm = nextWIm
                }
                i += len
            }
            len <<= 1
        }
    }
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

/// 100% on-device speech recognition + 16 kHz raw PCM capture + offline TTS guide for Selfware Substrate.
///
/// Privacy invariant:
/// - `request.requiresOnDeviceRecognition = true` is ALWAYS enforced whenever OS speech recognition runs.
/// - `recognizer.supportsOnDeviceRecognition` is checked before creating any `SFSpeechRecognitionTask`.
/// - When OS on-device speech recognition is unavailable (such as iOS Simulator or devices without
///   offline Apple Dictation downloaded), the engine NEVER falls back to Apple cloud servers — instead
///   it captures local 16 kHz mono PCM (`capturedPcm16kHz`, ready for local Whisper STT) to drive the
///   live 16-band spectrum halo and displays honest PCM preview status + 1-tap quick voice-morph chips.
@MainActor
public final class VoiceGuideEngine: NSObject, ObservableObject {
    /// Rolling buffer cap for local 16 kHz mono PCM capture (30 seconds @ 16 kHz).
    public static let maxCapturedPcmSamples: Int = 16_000 * 30

    /// 1-tap quick voice-morph chips rendered inside the live listening panel.
    public static let quickVoiceMorphChips: [QuickVoiceMorphChip] = [
        QuickVoiceMorphChip(label: "Migraine tracker", instruction: "Become a private migraine tracker"),
        QuickVoiceMorphChip(label: "Add medication checklist", instruction: "Add a medication checklist"),
        QuickVoiceMorphChip(label: "Pomodoro coach", instruction: "Become a Pomodoro focus coach"),
        QuickVoiceMorphChip(label: "Budget tracker", instruction: "Become a private budget tracker"),
    ]

    @Published public private(set) var state: VoiceGuideState = .idle
    @Published public private(set) var captureMode: VoiceCaptureMode = .pushToTalk
    @Published public private(set) var latestTranscript: String = ""
    @Published public private(set) var latestSpokenReply: String = ""
    @Published public private(set) var onDeviceRecognitionSupported: Bool = false
    /// `true` while listening in honest 16 kHz raw PCM preview mode (OS on-device STT unavailable).
    @Published public private(set) var isLocalPcmOnly: Bool = false
    /// Honest status hint shown during local 16 kHz PCM preview or audio-input fallback.
    @Published public private(set) var localPcmStatusHint: String? = nil
    /// Signals the UI to focus the text composer when microphone hardware is unavailable.
    @Published public var shouldFocusComposer: Bool = false
    /// Live Preston Blair mouth viseme driven by `AVSpeechSynthesizerDelegate.willSpeakRangeOfSpeechString`.
    @Published public var currentViseme: PhiViseme = .rest
    /// Active spoken utterance transcript while offline TTS is speaking (empty at rest).
    @Published public var speakingTranscript: String = ""
    /// Measured normalized microphone RMS level (`0.0...1.0`) while listening on-device.
    @Published public private(set) var audioLevel: Double = 0.0
    /// Live 16-band normalized spectrum (`0.0...1.0`) computed strictly on-device from PCM frames.
    @Published public private(set) var audioBands: [Double] = Array(repeating: 0.0, count: PcmSpectrumAnalyzer.bandCount)
    /// Captured 16 kHz mono float PCM buffer ready for local on-device Whisper STT (never sent off-device).
    @Published public private(set) var capturedPcm16kHz: [Float] = []

    private let locale: Locale
    private var speechRecognizer: SFSpeechRecognizer?
    private var audioEngine: AVAudioEngine?
    private var hasInstalledAudioTap: Bool = false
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
        if supported, case .unavailableOnDevice = state {
            state = .idle
        }
    }

    public func setCaptureMode(_ mode: VoiceCaptureMode) {
        captureMode = mode
    }

    /// Requests permissions and begins strictly on-device speech recognition, or honest local 16 kHz PCM
    /// preview capture when OS on-device STT is unavailable (e.g. iOS Simulator). Never calls cloud STT.
    public func startListening(mode: VoiceCaptureMode? = nil, seedPrompt: String? = nil) {
        let activeMode = mode ?? captureMode
        captureMode = activeMode
        shouldFocusComposer = false
        capturedPcm16kHz.removeAll(keepingCapacity: true)

        let recognizer = SFSpeechRecognizer(locale: locale)
        self.speechRecognizer = recognizer
        let supported = recognizer?.supportsOnDeviceRecognition ?? false
        self.onDeviceRecognitionSupported = supported

        if let recognizer, supported {
            isLocalPcmOnly = false
            localPcmStatusHint = nil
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
        } else {
            // Strict privacy invariant: NEVER construct cloud SFSpeechRecognitionTask.
            // Open honest live 16 kHz PCM mic capture + 1-tap quick voice-morph chips instead of a dead error.
            isLocalPcmOnly = true
            state = .requestingPermission

            Task { [weak self] in
                guard let self else { return }
                let micGranted = await self.requestMicrophonePermissionOnly()
                guard micGranted else {
                    self.openComposerFallback(
                        mode: activeMode,
                        hint: "Microphone permission not granted · Pick a quick voice morph below or type your command."
                    )
                    return
                }
                self.beginLocalPcmPreviewCapture(mode: activeMode)
            }
        }
    }

    /// Stops microphone capture and commits any real OS-transcribed transcript for local intent routing.
    /// In local PCM-only preview mode (no OS STT), returns cleanly to `.idle` without fabricating text.
    public func stopListeningAndCommit() {
        silenceCommitTask?.cancel()
        silenceCommitTask = nil

        let wasLocalPcmOnly = isLocalPcmOnly
        let transcriptToCommit = latestTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        tearDownAudioCapture()

        if !wasLocalPcmOnly && !transcriptToCommit.isEmpty {
            state = .routingIntent(transcript: transcriptToCommit)
            onTranscriptFinalized?(transcriptToCommit)
        } else {
            state = .idle
        }
    }

    /// Selects a 1-tap quick voice-morph chip, cleanly closes listening, and dispatches the instruction locally.
    public func selectQuickVoiceChip(_ chip: QuickVoiceMorphChip) {
        silenceCommitTask?.cancel()
        silenceCommitTask = nil
        tearDownAudioCapture()
        capturedPcm16kHz.removeAll(keepingCapacity: false)
        latestTranscript = chip.instruction
        state = .routingIntent(transcript: chip.instruction)
        onTranscriptFinalized?(chip.instruction)
    }

    /// Cancels active listening or speech synthesis immediately and zeroes live spectrum state.
    public func cancel() {
        silenceCommitTask?.cancel()
        silenceCommitTask = nil
        resetSpeechVisemes()
        tearDownAudioCapture()
        capturedPcm16kHz.removeAll(keepingCapacity: false)
        if speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        state = .idle
    }

    /// Deterministic testing hook: ingests raw float PCM samples, resamples to 16 kHz into
    /// `capturedPcm16kHz`, and updates `audioBands` + `audioLevel` synchronously on `@MainActor`.
    public func ingestPcmSamplesForTesting(_ samples: [Float], sampleRate: Double = 16_000) {
        let pcm16k = PcmSpectrumAnalyzer.resampleTo16kHz(samples, fromSampleRate: sampleRate)
        let frame = PcmSpectrumAnalyzer.analyze(samples: pcm16k, sampleRate: PcmSpectrumAnalyzer.targetSampleRate)
        appendCapturedPcm16kHz(pcm16k)
        audioBands = frame.bands
        audioLevel = frame.rms
    }

    /// Updates state while `sw_mobile_build_or_edit_micro_app` streams tokens locally.
    public func reportBuildingProgress(instruction: String, streamedTokens: String) {
        state = .buildingMicroApp(instruction: instruction, streamedTokens: streamedTokens)
    }

    /// Natural breath-paced clause segment for expressive, low-latency offline TTS.
    public struct SpokenClause: Equatable, Sendable {
        public let text: String
        public let pitchMultiplier: Float
        public let rate: Float
        public let preDelaySeconds: TimeInterval
        public let postDelaySeconds: TimeInterval
    }

    /// Splits a spoken reply into natural breath-paced clauses with conversational prosody.
    public nonisolated static func planNaturalSpeechClauses(_ text: String) -> [SpokenClause] {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }

        var rawClauses: [String] = []
        var current = ""
        for ch in trimmed {
            current.append(ch)
            if ch == "." || ch == "!" || ch == "?" || ch == ";" || ch == "—" || (ch == "," && current.count >= 24) {
                let piece = current.trimmingCharacters(in: .whitespacesAndNewlines)
                if !piece.isEmpty {
                    rawClauses.append(piece)
                }
                current = ""
            }
        }
        let tail = current.trimmingCharacters(in: .whitespacesAndNewlines)
        if !tail.isEmpty {
            if let last = rawClauses.last, tail.count < 10 {
                rawClauses[rawClauses.count - 1] = "\(last) \(tail)"
            } else {
                rawClauses.append(tail)
            }
        }
        if rawClauses.isEmpty { rawClauses = [trimmed] }

        let baseRate = min(max(AVSpeechUtteranceDefaultSpeechRate * 1.04, 0.48), 0.56)
        return rawClauses.enumerated().map { idx, clause in
            let isFirst = idx == 0
            let isLast = idx == rawClauses.count - 1
            let pitch: Float = isFirst ? 1.04 : (isLast ? 0.98 : 1.01)
            let rate: Float = isFirst ? baseRate : (isLast ? max(0.47, baseRate - 0.02) : baseRate)
            return SpokenClause(
                text: clause,
                pitchMultiplier: pitch,
                rate: rate,
                preDelaySeconds: isFirst ? 0.0 : 0.055,
                postDelaySeconds: isLast ? 0.04 : 0.02
            )
        }
    }

    /// Immediate low-latency conversational acknowledgment spoken while LFM3 streams in parallel.
    public nonisolated static func speculativeAcknowledgment(forInstruction instruction: String) -> String {
        let lower = instruction.lowercased()
        if lower.contains("theme") || lower.contains("dark") || lower.contains("violet") || lower.contains("color") {
            return "Got it — restyling your app now, keeping your records safe."
        }
        if lower.contains("medication") || lower.contains("checklist") || lower.contains("todo") {
            return "On it — adding your interactive checklist right now."
        }
        if lower.contains("migraine") || lower.contains("pain") || lower.contains("symptom") {
            return "Got it — shaping your private migraine tracker on-device."
        }
        if lower.contains("pomodoro") || lower.contains("timer") || lower.contains("focus") {
            return "On it — building your focus timer right now."
        }
        if lower.contains("budget") || lower.contains("expense") {
            return "Got it — setting up your private expense tracker locally."
        }
        return "On it — shaping your app privately on-device."
    }

    /// Speaks an immediate natural speculative acknowledgment (TTFA < 150 ms) without dropping streaming UI.
    public func speakSpeculativeAcknowledgment(forInstruction instruction: String) {
        let ack = Self.speculativeAcknowledgment(forInstruction: instruction)
        let clauses = Self.planNaturalSpeechClauses(ack)
        guard !clauses.isEmpty else { return }

        if speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        visemeStepTask?.cancel()
        visemeStepTask = nil
        latestSpokenReply = ack
        speakingTranscript = ack

        let voice = selectLocalVoice(for: locale)
        for clause in clauses {
            let utterance = AVSpeechUtterance(string: clause.text)
            utterance.voice = voice
            utterance.rate = clause.rate
            utterance.pitchMultiplier = clause.pitchMultiplier
            utterance.preUtteranceDelay = clause.preDelaySeconds
            utterance.postUtteranceDelay = clause.postDelaySeconds
            speechSynthesizer.speak(utterance)
        }
    }

    /// Speaks a reply using strictly on-device `AVSpeechSynthesizer` voices with natural clause-paced prosody.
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

        let voice = selectLocalVoice(for: locale)
        let clauses = Self.planNaturalSpeechClauses(trimmed)
        for clause in clauses {
            let utterance = AVSpeechUtterance(string: clause.text)
            utterance.voice = voice
            utterance.rate = clause.rate
            utterance.pitchMultiplier = clause.pitchMultiplier
            utterance.preUtteranceDelay = clause.preDelaySeconds
            utterance.postUtteranceDelay = clause.postDelaySeconds
            speechSynthesizer.speak(utterance)
        }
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

    private static var defaultLocalPcmHint: String {
        #if targetEnvironment(simulator)
        return "Mic live (16 kHz PCM) · On-device OS STT unavailable in Simulator — pick a voice chip or type below"
        #else
        return "Mic live (16 kHz PCM) · Offline OS speech pack unavailable — pick a voice chip or type below"
        #endif
    }

    private static var missingAudioInputHint: String {
        #if targetEnvironment(simulator)
        return "In Simulator menu: I/O -> Audio Input -> MacBook Microphone — or pick a quick morph / type below"
        #else
        return "No active microphone input detected — pick a quick morph or type below"
        #endif
    }

    private func openComposerFallback(mode: VoiceCaptureMode, hint: String) {
        tearDownAudioCapture()
        isLocalPcmOnly = true
        localPcmStatusHint = hint
        shouldFocusComposer = true
        latestTranscript = ""
        state = .listening(mode: mode, partialTranscript: "")
    }

    private func appendCapturedPcm16kHz(_ pcm16k: [Float]) {
        guard !pcm16k.isEmpty else { return }
        capturedPcm16kHz.append(contentsOf: pcm16k)
        let overflow = capturedPcm16kHz.count - Self.maxCapturedPcmSamples
        if overflow > 0 {
            capturedPcm16kHz.removeFirst(overflow)
        }
    }

    private func selectLocalVoice(for locale: Locale) -> AVSpeechSynthesisVoice? {
        let languagePrefix = locale.language.languageCode?.identifier ?? "en"
        let localVoices = AVSpeechSynthesisVoice.speechVoices().filter { voice in
            voice.language.hasPrefix(languagePrefix)
        }
        if #available(iOS 16.0, macOS 13.0, *) {
            if let premium = localVoices.first(where: { $0.quality == .premium }) {
                return premium
            }
        }
        return localVoices.first(where: { $0.quality == .enhanced })
            ?? localVoices.first
            ?? AVSpeechSynthesisVoice(language: locale.identifier)
    }

    private func requestMicrophonePermissionOnly() async -> Bool {
        #if os(iOS)
        return await withCheckedContinuation { continuation in
            AVAudioApplication.requestRecordPermission { granted in
                continuation.resume(returning: granted)
            }
        }
        #else
        return true
        #endif
    }

    private func requestSpeechAndMicrophonePermissions() async -> Bool {
        let speechStatus = await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: status)
            }
        }
        guard speechStatus == .authorized else { return false }
        return await requestMicrophonePermissionOnly()
    }

    private func beginLocalPcmPreviewCapture(mode: VoiceCaptureMode) {
        tearDownAudioCapture()

        #if os(iOS)
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .measurement, options: [.duckOthers, .defaultToSpeaker])
            try session.setActive(true, options: .notifyOthersOnDeactivation)
        } catch {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
            return
        }
        #endif

        let engine = self.audioEngine ?? AVAudioEngine()
        self.audioEngine = engine
        let inputNode = engine.inputNode
        let recordingFormat = inputNode.outputFormat(forBus: 0)
        guard recordingFormat.channelCount > 0, recordingFormat.sampleRate > 0 else {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
            return
        }

        let inputSampleRate = recordingFormat.sampleRate
        self.latestTranscript = ""
        self.isLocalPcmOnly = true
        self.localPcmStatusHint = Self.defaultLocalPcmHint
        self.state = .listening(mode: mode, partialTranscript: "")

        inputNode.removeTap(onBus: 0)
        inputNode.installTap(onBus: 0, bufferSize: 1024, format: recordingFormat) { [weak self] buffer, _ in
            let monoSamples = Self.extractMonoFloatSamples(buffer)
            let pcm16k = PcmSpectrumAnalyzer.resampleTo16kHz(monoSamples, fromSampleRate: inputSampleRate)
            let spectrum = PcmSpectrumAnalyzer.analyze(
                samples: pcm16k,
                sampleRate: PcmSpectrumAnalyzer.targetSampleRate
            )
            Task { @MainActor [weak self] in
                guard let self, case .listening = self.state else { return }
                self.appendCapturedPcm16kHz(pcm16k)
                self.audioLevel = spectrum.rms
                self.audioBands = spectrum.bands
            }
        }
        hasInstalledAudioTap = true

        engine.prepare()
        do {
            try engine.start()
        } catch {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
        }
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
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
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
        self.isLocalPcmOnly = false
        self.localPcmStatusHint = nil
        self.state = .listening(mode: mode, partialTranscript: initialText)

        let engine = self.audioEngine ?? AVAudioEngine()
        self.audioEngine = engine
        let inputNode = engine.inputNode
        let recordingFormat = inputNode.outputFormat(forBus: 0)
        guard recordingFormat.channelCount > 0, recordingFormat.sampleRate > 0 else {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
            return
        }

        let inputSampleRate = recordingFormat.sampleRate
        inputNode.removeTap(onBus: 0)
        inputNode.installTap(onBus: 0, bufferSize: 1024, format: recordingFormat) { [weak self, weak request] buffer, _ in
            request?.append(buffer)
            let monoSamples = Self.extractMonoFloatSamples(buffer)
            let pcm16k = PcmSpectrumAnalyzer.resampleTo16kHz(monoSamples, fromSampleRate: inputSampleRate)
            let spectrum = PcmSpectrumAnalyzer.analyze(
                samples: pcm16k,
                sampleRate: PcmSpectrumAnalyzer.targetSampleRate
            )
            Task { @MainActor [weak self] in
                guard let self, case .listening = self.state else { return }
                self.appendCapturedPcm16kHz(pcm16k)
                self.audioLevel = spectrum.rms
                self.audioBands = spectrum.bands
            }
        }
        hasInstalledAudioTap = true

        engine.prepare()
        do {
            try engine.start()
        } catch {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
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
                    // Preserve fail-closed privacy: if OS rejects on-device STT at runtime, switch to
                    // honest 16 kHz local PCM preview instead of ever using cloud servers.
                    let nsError = error as NSError
                    self.tearDownAudioCapture()
                    if nsError.localizedDescription.lowercased().contains("on-device") {
                        self.onDeviceRecognitionSupported = false
                        self.beginLocalPcmPreviewCapture(mode: mode)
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
                guard let self, case .listening(.handsFree, _) = self.state, !self.isLocalPcmOnly else { return }
                self.stopListeningAndCommit()
            }
        }
    }

    private func tearDownAudioCapture() {
        if let engine = audioEngine {
            if engine.isRunning {
                engine.stop()
            }
            if hasInstalledAudioTap {
                engine.inputNode.removeTap(onBus: 0)
                hasInstalledAudioTap = false
            }
        } else {
            hasInstalledAudioTap = false
        }
        recognitionRequest?.endAudio()
        recognitionRequest = nil
        recognitionTask?.cancel()
        recognitionTask = nil
        audioLevel = 0.0
        audioBands = Array(repeating: 0.0, count: PcmSpectrumAnalyzer.bandCount)
        isLocalPcmOnly = false
        localPcmStatusHint = nil
    }

    /// Extracts mono float samples from an `AVAudioPCMBuffer` safely across channel layouts.
    private nonisolated static func extractMonoFloatSamples(_ buffer: AVAudioPCMBuffer) -> [Float] {
        let frameCount = Int(buffer.frameLength)
        guard frameCount > 0, let channelData = buffer.floatChannelData?[0] else {
            return []
        }
        var out: [Float] = []
        out.reserveCapacity(frameCount)
        for idx in 0..<frameCount {
            out.append(channelData[idx])
        }
        return out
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
