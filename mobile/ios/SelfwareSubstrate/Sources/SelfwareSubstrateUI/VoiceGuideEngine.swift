import AVFoundation
import Foundation
import SelfwareCoreBridge
import Speech

/// Voice capture interaction mode.
public enum VoiceCaptureMode: String, Sendable, Equatable {
    case pushToTalk = "Push-to-Talk"
    case handsFree = "Hands-Free"
}

/// Explicit active listening intent latch (`§2.5`) cleared immediately on `cancel()`, `stopListening()`,
/// scene backgrounding, or permission/audio failure so delayed permission grants never restart capture.
public enum VoiceListeningIntent: String, Sendable, Equatable {
    case idle
    case listeningRequested
}

/// Controllable async permission provider enabling deterministic XCTests of delayed permission grants (`§2.5`).
public struct VoicePermissionProvider: Sendable {
    public var requestSpeechAndMic: @Sendable () async -> Bool
    public var requestMicOnly: @Sendable () async -> Bool
    public var supportsOnDeviceOverride: Bool?

    public init(
        requestSpeechAndMic: @escaping @Sendable () async -> Bool,
        requestMicOnly: @escaping @Sendable () async -> Bool,
        supportsOnDeviceOverride: Bool? = nil
    ) {
        self.requestSpeechAndMic = requestSpeechAndMic
        self.requestMicOnly = requestMicOnly
        self.supportsOnDeviceOverride = supportsOnDeviceOverride
    }

    public static let system = VoicePermissionProvider(
        requestSpeechAndMic: {
            let speechStatus = await withCheckedContinuation { continuation in
                SFSpeechRecognizer.requestAuthorization { status in
                    continuation.resume(returning: status)
                }
            }
            guard speechStatus == .authorized else { return false }
            #if os(iOS)
            return await withCheckedContinuation { continuation in
                if #available(iOS 17.0, *) {
                    AVAudioApplication.requestRecordPermission { granted in
                        continuation.resume(returning: granted)
                    }
                } else {
                    AVAudioSession.sharedInstance().requestRecordPermission { granted in
                        continuation.resume(returning: granted)
                    }
                }
            }
            #else
            return true
            #endif
        },
        requestMicOnly: {
            #if os(iOS)
            return await withCheckedContinuation { continuation in
                if #available(iOS 17.0, *) {
                    AVAudioApplication.requestRecordPermission { granted in
                        continuation.resume(returning: granted)
                    }
                } else {
                    AVAudioSession.sharedInstance().requestRecordPermission { granted in
                        continuation.resume(returning: granted)
                    }
                }
            }
            #else
            return true
            #endif
        },
        supportsOnDeviceOverride: nil
    )
}

/// Lock-guarded task cancellation box allowing `deinit` to cancel in-flight async tasks safely off `@MainActor`.
private final class LockedLifecycleCancelBox: @unchecked Sendable {
    private let lock = NSLock()
    private var permissionTask: Task<Void, Never>?
    private var silenceTask: Task<Void, Never>?
    private var visemeTask: Task<Void, Never>?

    func setPermissionTask(_ task: Task<Void, Never>?) {
        lock.lock()
        permissionTask = task
        lock.unlock()
    }

    func cancelAndClearPermissionTask() {
        lock.lock()
        let task = permissionTask
        permissionTask = nil
        lock.unlock()
        task?.cancel()
    }

    func setSilenceTask(_ task: Task<Void, Never>?) {
        lock.lock()
        silenceTask = task
        lock.unlock()
    }

    func setVisemeTask(_ task: Task<Void, Never>?) {
        lock.lock()
        visemeTask = task
        lock.unlock()
    }

    func cancelAll() {
        lock.lock()
        let p = permissionTask
        let s = silenceTask
        let v = visemeTask
        permissionTask = nil
        silenceTask = nil
        visemeTask = nil
        lock.unlock()
        p?.cancel()
        s?.cancel()
        v?.cancel()
    }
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

/// Controls concise background progress speech vs. explicit user read requests (F5).
public enum VoiceResponseMode: Equatable, Sendable {
    case backgroundProgress(maxWords: Int = 12)
    case explicitUserReadRequest
}

/// Lightweight, framework-independent offline TTS voice descriptor for deterministic voice ranking.
public struct OfflineVoiceDescriptor: Equatable, Sendable {
    public let name: String
    public let identifier: String
    public let language: String
    public let qualityRank: Int
    public let isFemale: Bool

    public init(
        name: String,
        identifier: String,
        language: String,
        qualityRank: Int = 1,
        isFemale: Bool = false
    ) {
        self.name = name
        self.identifier = identifier
        self.language = language
        self.qualityRank = qualityRank
        self.isFemale = isFemale
    }
}

/// Measured on-device STT, microphone, and offline TTS capability diagnostics.
public struct VoiceCapabilityDiagnostics: Equatable, Sendable {
    public let isSimulator: Bool
    public let localeIdentifier: String
    public let speechRecognizerPresent: Bool
    public let speechRecognizerAvailable: Bool
    public let supportsOnDeviceRecognition: Bool
    public let speechAuthorizationStatus: String
    public let microphonePermissionStatus: String
    public let audioInputChannelCount: Int
    public let audioInputSampleRate: Double
    public let sttMode: String
    public let sttLimitReason: String?
    public let ttsLocalVoiceCount: Int
    public let selectedTtsVoiceIdentifier: String?
    public let selectedTtsVoiceName: String?
    public let selectedTtsVoiceQuality: String
    public let ttsLastStatus: String
    public var ttsStartedUtteranceCount: Int
    public var ttsFinishedUtteranceCount: Int
    public var ttsVisemeCallbackCount: Int
    public var ttsBufferRenderedFrameCount: Int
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
    /// Measured STT/TTS capabilities, platform/simulator limits, and utterance lifecycle counters.
    @Published public private(set) var capabilityDiagnostics: VoiceCapabilityDiagnostics

    /// Monotonic TTS generation counter (`P1 #8`) fencing `AVSpeechSynthesizerDelegate` callbacks
    /// so `didFinish` / `didCancel` from a superseded utterance can never reset `.speaking` of a newer utterance.
    @Published public private(set) var speechGeneration: UInt64 = 0

    /// Monotonic microphone capture generation (`§2.5`) incremented on every `startListening`,
    /// `stopListening`, `cancel()`, and background/inactive scene transition.
    @Published public private(set) var captureGeneration: UInt64 = 0
    /// Explicit active listening intent latch (`§2.5`) cleared on every stop/cancel/background/error exit.
    @Published public private(set) var currentIntent: VoiceListeningIntent = .idle
    /// Foreground scene gate (`§2.5`): delayed permission grants while `false` are rejected fail-closed.
    @Published public private(set) var isSceneActiveForeground: Bool = true
    /// Tracks whether the audio session is currently active for microphone capture (`§2.5`).
    @Published public private(set) var isAudioSessionActive: Bool = false
    /// Count of explicit audio-session deactivations across exit paths (deterministic XCTest witness).
    @Published public private(set) var audioSessionDeactivationCount: UInt64 = 0
    /// Count of `AVAudioEngine.start()` invocations (deterministic XCTest witness proving 0 starts on late grants).
    @Published public private(set) var audioEngineStartCount: UInt64 = 0

    private let locale: Locale
    private let permissionProvider: VoicePermissionProvider
    private let lifecycleCancelBox = LockedLifecycleCancelBox()
    private var pendingPermissionTask: Task<Void, Never>? {
        didSet { lifecycleCancelBox.setPermissionTask(pendingPermissionTask) }
    }
    private var speechRecognizer: SFSpeechRecognizer?
    private var audioEngine: AVAudioEngine?
    private var hasInstalledAudioTap: Bool = false
    private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    private var recognitionTask: SFSpeechRecognitionTask?
    private let speechSynthesizer = AVSpeechSynthesizer()
    private let verificationSynthesizer = AVSpeechSynthesizer()
    private var activeSpeechBatchIds: Set<ObjectIdentifier> = []
    private var utteranceGenerationById: [ObjectIdentifier: UInt64] = [:]
    private var finalUtteranceId: ObjectIdentifier?
    private var silenceCommitTask: Task<Void, Never>? {
        didSet { lifecycleCancelBox.setSilenceTask(silenceCommitTask) }
    }
    private var visemeStepTask: Task<Void, Never>? {
        didSet { lifecycleCancelBox.setVisemeTask(visemeStepTask) }
    }

    /// True when an async microphone/speech permission request task is currently in flight.
    public var hasPendingPermissionTask: Bool {
        pendingPermissionTask != nil
    }

    /// True strictly when `AVAudioEngine` is actively running.
    public var isAudioEngineRunning: Bool {
        audioEngine?.isRunning == true
    }

    /// Callback invoked when a finalized local transcript is ready to route through FunctionGemma / LFM3.
    public var onTranscriptFinalized: ((String) -> Void)?

    public init(
        locale: Locale = .current,
        permissionProvider: VoicePermissionProvider = .system
    ) {
        self.locale = locale
        self.permissionProvider = permissionProvider
        self.capabilityDiagnostics = Self.initialDiagnostics(locale: locale)
        super.init()
        self.speechSynthesizer.delegate = self
        refreshOnDeviceCapability()
    }

    deinit {
        lifecycleCancelBox.cancelAll()
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        #endif
    }

    public func refreshOnDeviceCapability() {
        let recognizer = SFSpeechRecognizer(locale: locale)
        self.speechRecognizer = recognizer
        let supported = recognizer?.supportsOnDeviceRecognition ?? false
        self.onDeviceRecognitionSupported = supported
        if supported, case .unavailableOnDevice = state {
            state = .idle
        }
        refreshDiagnosticsSnapshot(recognizer: recognizer)
    }

    /// Probes and returns current measured STT/TTS capabilities and simulator/device limits.
    @discardableResult
    public func verifyVoiceCapabilities() -> VoiceCapabilityDiagnostics {
        refreshOnDeviceCapability()
        return capabilityDiagnostics
    }

    public func setCaptureMode(_ mode: VoiceCaptureMode) {
        captureMode = mode
    }

    @discardableResult
    private func advanceSpeechGeneration() -> UInt64 {
        speechGeneration &+= 1
        activeSpeechBatchIds.removeAll(keepingCapacity: true)
        utteranceGenerationById.removeAll(keepingCapacity: true)
        finalUtteranceId = nil
        return speechGeneration
    }

    /// Deterministic registration hook associating an `AVSpeechUtterance` with the active `speechGeneration`.
    @discardableResult
    public func registerUtteranceForCurrentGeneration(
        _ utterance: AVSpeechUtterance,
        isFinal: Bool = true
    ) -> UInt64 {
        if speechGeneration == 0 {
            speechGeneration = 1
        }
        let id = ObjectIdentifier(utterance)
        utteranceGenerationById[id] = speechGeneration
        activeSpeechBatchIds.insert(id)
        if isFinal {
            finalUtteranceId = id
        }
        return speechGeneration
    }

    @discardableResult
    private func advanceCaptureGeneration() -> UInt64 {
        captureGeneration &+= 1
        return captureGeneration
    }

    private func cancelAndClearPendingPermissionTask() {
        pendingPermissionTask?.cancel()
        pendingPermissionTask = nil
        lifecycleCancelBox.cancelAndClearPermissionTask()
    }

    /// Updates foreground scene eligibility (`§2.5`), fencing and immediately tearing down any pending
    /// permission task or live microphone capture whenever the app transitions to `.inactive` or `.background`.
    public func handleScenePhaseTransition(isActiveForeground: Bool) {
        if isActiveForeground {
            isSceneActiveForeground = true
            return
        }
        isSceneActiveForeground = false
        currentIntent = .idle
        _ = advanceCaptureGeneration()
        cancelAndClearPendingPermissionTask()
        cancel()
    }

    /// Requests permissions and begins strictly on-device speech recognition, or honest local 16 kHz PCM
    /// preview capture when OS on-device STT is unavailable (e.g. iOS Simulator). Never calls cloud STT.
    public func startListening(mode: VoiceCaptureMode? = nil, seedPrompt: String? = nil) {
        cancelAndClearPendingPermissionTask()
        silenceCommitTask?.cancel()
        silenceCommitTask = nil
        let requestedGeneration = advanceCaptureGeneration()
        _ = advanceSpeechGeneration()
        if speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        guard isSceneActiveForeground else {
            currentIntent = .idle
            tearDownAudioCapture()
            state = .idle
            return
        }

        let activeMode = mode ?? captureMode
        captureMode = activeMode
        shouldFocusComposer = false
        capturedPcm16kHz.removeAll(keepingCapacity: true)
        currentIntent = .listeningRequested

        let recognizer = SFSpeechRecognizer(locale: locale)
        self.speechRecognizer = recognizer
        let supported = permissionProvider.supportsOnDeviceOverride
            ?? (recognizer?.supportsOnDeviceRecognition ?? false)
        self.onDeviceRecognitionSupported = supported

        if let recognizer, supported {
            isLocalPcmOnly = false
            localPcmStatusHint = nil
            state = .requestingPermission
            SelfwareVoiceOverAnnouncer.announce("Requesting on-device microphone and speech permission.")

            let task = Task { @MainActor [weak self] in
                guard let self else { return }
                let authorized = await self.requestSpeechAndMicrophonePermissions()
                if self.captureGeneration == requestedGeneration {
                    self.pendingPermissionTask = nil
                }
                guard !Task.isCancelled,
                      self.captureGeneration == requestedGeneration,
                      self.currentIntent == .listeningRequested,
                      self.isSceneActiveForeground == true
                else {
                    self.deactivateAudioSession()
                    return
                }
                guard authorized else {
                    self.currentIntent = .idle
                    self.tearDownAudioCapture()
                    self.state = .error(
                        message: "Microphone or Speech Recognition permission denied. "
                            + "Grant access in Settings to use on-device voice guidance."
                    )
                    SelfwareVoiceOverAnnouncer.announce("Microphone or speech recognition permission denied.")
                    return
                }
                self.beginOnDeviceAudioCapture(
                    recognizer: recognizer,
                    mode: activeMode,
                    seedPrompt: seedPrompt,
                    expectedGeneration: requestedGeneration
                )
            }
            pendingPermissionTask = task
        } else {
            // Strict privacy invariant: NEVER construct cloud SFSpeechRecognitionTask.
            // Open honest live 16 kHz PCM mic capture + 1-tap quick voice-morph chips instead of a dead error.
            isLocalPcmOnly = true
            state = .requestingPermission
            SelfwareVoiceOverAnnouncer.announce("Requesting on-device microphone permission.")

            let task = Task { @MainActor [weak self] in
                guard let self else { return }
                let micGranted = await self.requestMicrophonePermissionOnly()
                if self.captureGeneration == requestedGeneration {
                    self.pendingPermissionTask = nil
                }
                guard !Task.isCancelled,
                      self.captureGeneration == requestedGeneration,
                      self.currentIntent == .listeningRequested,
                      self.isSceneActiveForeground == true
                else {
                    self.deactivateAudioSession()
                    return
                }
                guard micGranted else {
                    self.currentIntent = .idle
                    self.openComposerFallback(
                        mode: activeMode,
                        hint: "Microphone permission not granted · Pick a quick voice morph below or type your command."
                    )
                    SelfwareVoiceOverAnnouncer.announce("Microphone permission denied. Text composer ready.")
                    return
                }
                self.beginLocalPcmPreviewCapture(
                    mode: activeMode,
                    expectedGeneration: requestedGeneration
                )
            }
            pendingPermissionTask = task
        }
    }

    /// Convenience stop alias forwarding to `stopListeningAndCommit()` with full generation & session teardown.
    public func stopListening() {
        stopListeningAndCommit()
    }

    /// Stops microphone capture and commits any real OS-transcribed transcript for local intent routing.
    /// In local PCM-only preview mode (no OS STT), returns cleanly to `.idle` without fabricating text.
    public func stopListeningAndCommit() {
        _ = advanceCaptureGeneration()
        currentIntent = .idle
        cancelAndClearPendingPermissionTask()
        silenceCommitTask?.cancel()
        silenceCommitTask = nil

        let wasLocalPcmOnly = isLocalPcmOnly
        let transcriptToCommit = latestTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        tearDownAudioCapture()

        if !wasLocalPcmOnly && !transcriptToCommit.isEmpty {
            state = .routingIntent(transcript: transcriptToCommit)
            SelfwareVoiceOverAnnouncer.announce("Microphone stopped. Routing spoken instruction locally.")
            onTranscriptFinalized?(transcriptToCommit)
        } else {
            state = .idle
            SelfwareVoiceOverAnnouncer.announce("Microphone capture stopped.")
        }
    }

    /// Selects a 1-tap quick voice-morph chip, cleanly closes listening, and dispatches the instruction locally.
    public func selectQuickVoiceChip(_ chip: QuickVoiceMorphChip) {
        _ = advanceCaptureGeneration()
        currentIntent = .idle
        cancelAndClearPendingPermissionTask()
        silenceCommitTask?.cancel()
        silenceCommitTask = nil
        tearDownAudioCapture()
        capturedPcm16kHz.removeAll(keepingCapacity: false)
        latestTranscript = chip.instruction
        state = .routingIntent(transcript: chip.instruction)
        SelfwareVoiceOverAnnouncer.announce("Selected \(chip.label).")
        onTranscriptFinalized?(chip.instruction)
    }

    /// Cancels active listening or speech synthesis immediately and zeroes live spectrum state.
    public func cancel() {
        _ = advanceCaptureGeneration()
        currentIntent = .idle
        cancelAndClearPendingPermissionTask()
        _ = advanceSpeechGeneration()
        silenceCommitTask?.cancel()
        silenceCommitTask = nil
        resetSpeechVisemes()
        tearDownAudioCapture()
        capturedPcm16kHz.removeAll(keepingCapacity: false)
        if speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        state = .idle
        SelfwareVoiceOverAnnouncer.announce("Voice capture cancelled.")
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

    /// Splits a spoken reply into natural breath-paced clauses with conversational prosody
    /// ("Transatlantic / Refined British-Irish warmth": base rate ~0.52, opening pitch 1.05,
    /// witty mid-clause pause 60 ms, warm settling finish pitch 0.98).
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

        let baseRate: Float = 0.52
        return rawClauses.enumerated().map { idx, clause in
            let isFirst = idx == 0
            let isLast = idx == rawClauses.count - 1
            let pitch: Float = isFirst ? 1.05 : (isLast ? 0.98 : 1.01)
            let rate: Float = isLast ? max(0.51, baseRate - 0.01) : baseRate
            return SpokenClause(
                text: clause,
                pitchMultiplier: pitch,
                rate: rate,
                preDelaySeconds: isFirst ? 0.0 : 0.06,
                postDelaySeconds: isLast ? 0.04 : 0.06
            )
        }
    }

    private nonisolated static let excludedNoveltyVoiceNames: Set<String> = [
        "albert", "bad news", "bahh", "bells", "boing", "bubbles", "cellos",
        "eddy", "flo", "fred", "good news", "grandma", "grandpa", "jester",
        "junior", "organ", "ralph", "reed", "rocko", "sandy", "shelley",
        "superstar", "trinoids", "whisper", "wobble", "zarvox",
    ]

    private nonisolated static func containsSegmentToken(_ haystack: String, token: String) -> Bool {
        guard !token.isEmpty, haystack.count >= token.count else { return false }
        var searchStart = haystack.startIndex
        while let range = haystack.range(of: token, range: searchStart..<haystack.endIndex) {
            let beforeOk: Bool = {
                if range.lowerBound == haystack.startIndex { return true }
                let prev = haystack[haystack.index(before: range.lowerBound)]
                return !prev.isLetter && !prev.isNumber
            }()
            let afterOk: Bool = {
                if range.upperBound == haystack.endIndex { return true }
                let next = haystack[range.upperBound]
                return !next.isLetter && !next.isNumber
            }()
            if beforeOk && afterOk {
                return true
            }
            searchStart = haystack.index(after: range.lowerBound)
        }
        return false
    }

    /// Returns `true` when an `AVSpeechSynthesisVoice` name or identifier matches any
    /// novelty/robotic voice that must be strictly excluded.
    public nonisolated static func isNoveltyOrExcludedVoice(name: String, identifier: String = "") -> Bool {
        let lowerName = name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let lowerId = identifier.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        for banned in excludedNoveltyVoiceNames {
            let slug = banned.replacingOccurrences(of: " ", with: "")
            if containsSegmentToken(lowerName, token: banned)
                || (slug != banned && containsSegmentToken(lowerName, token: slug))
            {
                return true
            }
            if !lowerId.isEmpty
                && (containsSegmentToken(lowerId, token: banned)
                    || (slug != banned && containsSegmentToken(lowerId, token: slug)))
            {
                return true
            }
        }
        return false
    }

    private nonisolated static func voiceTierAndSubRank(for descriptor: OfflineVoiceDescriptor) -> (Int, Int) {
        let lowerName = descriptor.name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let lowerId = descriptor.identifier.lowercased()
        let lowerLang = descriptor.language.lowercased().replacingOccurrences(of: "_", with: "-")

        func matches(_ target: String) -> Bool {
            containsSegmentToken(lowerName, token: target) || containsSegmentToken(lowerId, token: target)
        }

        // Tier 1: Refined British (Serena, Stephanie, Kate, Martha)
        let tier1 = ["serena", "stephanie", "kate", "martha"]
        if let idx = tier1.firstIndex(where: matches), lowerLang.hasPrefix("en-gb") || lowerLang.hasPrefix("en") {
            return (0, idx)
        }
        // Tier 2: Warm Irish (Moira)
        if matches("moira") {
            return (1, 0)
        }
        // Tier 3: Refined North American (Zoe, Ava, Allison, Samantha)
        let tier3 = ["zoe", "ava", "allison", "samantha"]
        if let idx = tier3.firstIndex(where: matches) {
            return (2, idx)
        }
        // Tier 4: Commonwealth warmth (Tessa, Karen, Matilda)
        let tier4 = ["tessa", "karen", "matilda"]
        if let idx = tier4.firstIndex(where: matches) {
            return (3, idx)
        }
        // Tier 5: Remaining non-novelty en-GB / en-IE / en-US voices (female preferred)
        if lowerLang.hasPrefix("en-gb") || lowerLang.hasPrefix("en-ie") || lowerLang.hasPrefix("en-us") {
            let genderPenalty = descriptor.isFemale ? 0 : 1
            let localeRank = lowerLang.hasPrefix("en-gb") ? 0 : (lowerLang.hasPrefix("en-ie") ? 1 : 2)
            return (4 + genderPenalty, localeRank)
        }
        if lowerLang.hasPrefix("en") {
            return (6, descriptor.isFemale ? 0 : 1)
        }
        return (7, 0)
    }

    /// Ranks local `AVSpeechSynthesisVoice` candidates according to the Tier-1 zero-download
    /// female voice casting spec, excluding novelty/robotic voices and preferring
    /// `.premium` > `.enhanced` > `.default` within each named tier.
    public nonisolated static func rankOfflineVoices(_ candidates: [OfflineVoiceDescriptor]) -> [OfflineVoiceDescriptor] {
        candidates
            .filter { !isNoveltyOrExcludedVoice(name: $0.name, identifier: $0.identifier) }
            .sorted { lhs, rhs in
                let (lTier, lSub) = voiceTierAndSubRank(for: lhs)
                let (rTier, rSub) = voiceTierAndSubRank(for: rhs)
                if lTier != rTier {
                    return lTier < rTier
                }
                if lhs.qualityRank != rhs.qualityRank {
                    return lhs.qualityRank > rhs.qualityRank
                }
                if lSub != rSub {
                    return lSub < rSub
                }
                return lhs.name.localizedCaseInsensitiveCompare(rhs.name) == .orderedAscending
            }
    }

    /// Selects the highest-ranked non-novelty offline voice, never falling back blindly to `first`.
    public nonisolated static func selectBestOfflineVoice(
        from candidates: [OfflineVoiceDescriptor]
    ) -> OfflineVoiceDescriptor? {
        rankOfflineVoices(candidates).first
    }

    private nonisolated static func containsTokenSequence(_ tokens: [String], phrase: String) -> Bool {
        let needle = phrase.split(separator: " ").map(String.init)
        guard !needle.isEmpty, needle.count <= tokens.count else { return false }
        for start in 0...(tokens.count - needle.count) {
            if Array(tokens[start..<(start + needle.count)]) == needle {
                return true
            }
        }
        return false
    }

    private nonisolated static let adverbsBeforeRead: Set<String> = [
        "only", "finally", "carefully", "usually", "often", "rarely", "seldom",
        "barely", "hardly", "merely", "simply", "quickly", "slowly", "quietly",
        "silently", "briefly", "already", "just", "even", "ever", "yet",
        "actually", "still", "really", "recently", "previously", "once", "twice",
    ]

    private nonisolated static let imperativeOrVocativeWords: Set<String> = [
        "phi", "please", "kindly", "just", "now", "then", "also",
        "first", "simply", "only", "go", "do", "let", "lets", "you", "we",
    ]

    private nonisolated static let subjectDeterminersOrPossessives: Set<String> = [
        "the", "a", "an", "this", "that", "these", "those",
        "my", "your", "his", "her", "its", "our", "their",
        "each", "every", "some", "any", "no", "another", "all",
        "one", "two", "three", "many", "most", "few", "several", "both",
    ]

    private nonisolated static let clauseLeadConnectors: Set<String> = [
        "then", "also", "later", "earlier", "meanwhile", "however", "actually",
        "eventually", "finally", "yesterday", "today", "soon", "already", "still",
        "first", "next", "suddenly", "apparently", "once",
        "and", "but", "so", "yet", "or", "well",
        "when", "before", "after", "while", "since", "until", "if", "unless", "although", "though", "whenever",
    ]

    private nonisolated static func isZeroWidthOrBidiFormat(_ v: UInt32) -> Bool {
        if v == 0x00AD || v == 0x034F || v == 0x061C || v == 0x115F || v == 0x1160
            || v == 0x180E || v == 0x3164 || v == 0xFEFF || v == 0xFFA0
        {
            return true
        }
        return (0x17B4...0x17B5).contains(v)
            || (0x200B...0x200F).contains(v)
            || (0x202A...0x202E).contains(v)
            || (0x2060...0x206F).contains(v)
            || (0xFE00...0xFE0F).contains(v)
            || (0xE0000...0xE007F).contains(v)
    }

    private nonisolated static func isNbspSeparator(_ v: UInt32) -> Bool {
        v == 0x00A0 || v == 0x1680 || (0x2000...0x200A).contains(v) || v == 0x202F || v == 0x205F || v == 0x3000
    }

    private nonisolated static func isAsciiAlnumScalar(_ v: UInt32) -> Bool {
        (v >= 97 && v <= 122) || (v >= 65 && v <= 90) || (v >= 48 && v <= 57)
    }

    private nonisolated static let nbspCollapseTargets: Set<String> = [
        "read", "reading", "recite", "reciting", "not", "never", "dont", "stop", "quit",
    ]

    private nonisolated static let intactReadWords: Set<String> = [
        "already", "ready", "reader", "readers", "readily", "readiness", "readable",
        "readout", "readback", "readme", "thread", "threads", "threaded", "spread",
        "spreads", "spreading", "spreadsheet", "spreadsheets", "bread", "dread",
        "tread", "proofread", "misread", "reread", "unread", "widespread", "instead", "homestead",
    ]

    private nonisolated static let f5ZwcTargets: Set<String> = [
        "read", "reading", "recite", "reciting", "not", "never", "dont", "didnt", "stop", "quit",
        "please", "aloud", "the", "this", "that", "it", "my", "me", "to", "you", "we", "did",
        "can", "could", "would", "should",
    ]

    private nonisolated static func normalizeNbspObfuscation(_ stripped: String) -> String {
        let scalars = Array(stripped.unicodeScalars)
        guard scalars.contains(where: { isNbspSeparator($0.value) }) else {
            return stripped
        }
        var out = ""
        out.reserveCapacity(stripped.utf8.count)
        var idx = 0
        while idx < scalars.count {
            let sc = scalars[idx]
            if isNbspSeparator(sc.value) {
                out.append(" ")
                idx += 1
                continue
            }
            if isAsciiAlnumScalar(sc.value) {
                let start = idx
                var end = idx + 1
                var hasNbsp = false
                idx += 1
                while idx < scalars.count {
                    let nextSc = scalars[idx]
                    if isAsciiAlnumScalar(nextSc.value) {
                        end = idx + 1
                        idx += 1
                    } else if isNbspSeparator(nextSc.value) {
                        if idx + 1 < scalars.count && isAsciiAlnumScalar(scalars[idx + 1].value) {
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
                if !hasNbsp {
                    for s in scalars[start..<end] {
                        out.unicodeScalars.append(s)
                    }
                } else {
                    var pieces: [String] = []
                    var cur = ""
                    for s in scalars[start..<end] {
                        if isNbspSeparator(s.value) {
                            if !cur.isEmpty {
                                pieces.append(cur)
                                cur = ""
                            }
                        } else {
                            cur.unicodeScalars.append(s)
                        }
                    }
                    if !cur.isEmpty {
                        pieces.append(cur)
                    }
                    var pIdx = 0
                    while pIdx < pieces.count {
                        let maxLen = min(pieces.count - pIdx, 12)
                        var matchedLen = 0
                        if maxLen >= 2 {
                            for len in stride(from: maxLen, through: 2, by: -1) {
                                let joined = pieces[pIdx..<(pIdx + len)].joined().lowercased()
                                if nbspCollapseTargets.contains(joined) {
                                    matchedLen = len
                                    break
                                }
                            }
                        }
                        if matchedLen > 0 {
                            out.append(pieces[pIdx..<(pIdx + matchedLen)].joined())
                            pIdx += matchedLen
                        } else {
                            out.append(pieces[pIdx])
                            pIdx += 1
                        }
                        if pIdx < pieces.count {
                            out.append(" ")
                        }
                    }
                }
            } else {
                out.unicodeScalars.append(sc)
                idx += 1
            }
        }
        return out
    }

    private nonisolated static func normalizeF5Transcript(_ raw: String) -> String {
        let scalars = Array(raw.unicodeScalars)
        let zwcNormalized: String
        if !scalars.contains(where: { isZeroWidthOrBidiFormat($0.value) }) {
            zwcNormalized = raw
        } else {
            var out = ""
            out.reserveCapacity(raw.utf8.count)
            var idx = 0
            while idx < scalars.count {
                let sc = scalars[idx]
                if isZeroWidthOrBidiFormat(sc.value) {
                    idx += 1
                    continue
                }
                if isAsciiAlnumScalar(sc.value) {
                    let start = idx
                    var end = idx + 1
                    idx += 1
                    while idx < scalars.count
                        && (isAsciiAlnumScalar(scalars[idx].value)
                            || isZeroWidthOrBidiFormat(scalars[idx].value))
                    {
                        if isAsciiAlnumScalar(scalars[idx].value) {
                            end = idx + 1
                        }
                        idx += 1
                    }
                    idx = end
                    var pieces: [String] = []
                    var cur = ""
                    for s in scalars[start..<end] {
                        if isZeroWidthOrBidiFormat(s.value) {
                            if !cur.isEmpty {
                                pieces.append(cur)
                                cur = ""
                            }
                        } else {
                            cur.unicodeScalars.append(s)
                        }
                    }
                    if !cur.isEmpty {
                        pieces.append(cur)
                    }
                    if pieces.count <= 1 {
                        out.append(pieces.joined())
                    } else {
                        let joinedLower = pieces.joined().lowercased()
                        if intactReadWords.contains(joinedLower) {
                            out.append(pieces.joined())
                        } else {
                            var pIdx = 0
                            var lastPieceUnspaced = false
                            while pIdx < pieces.count {
                                let maxLen = min(pieces.count - pIdx, 12)
                                var matchedLen = 0
                                if maxLen >= 2 {
                                    for len in stride(from: maxLen, through: 2, by: -1) {
                                        let joined = pieces[pIdx..<(pIdx + len)].joined().lowercased()
                                        if f5ZwcTargets.contains(joined) {
                                            matchedLen = len
                                            break
                                        }
                                    }
                                }
                                if matchedLen > 0 {
                                    if lastPieceUnspaced { out.append(" ") }
                                    out.append(pieces[pIdx..<(pIdx + matchedLen)].joined())
                                    pIdx += matchedLen
                                    if pIdx < pieces.count { out.append(" ") }
                                    lastPieceUnspaced = false
                                } else {
                                    let curLower = pieces[pIdx].lowercased()
                                    let curIsTarget = f5ZwcTargets.contains(curLower)
                                    if curIsTarget && lastPieceUnspaced { out.append(" ") }
                                    out.append(pieces[pIdx])
                                    pIdx += 1
                                    if curIsTarget {
                                        if pIdx < pieces.count { out.append(" ") }
                                        lastPieceUnspaced = false
                                    } else {
                                        lastPieceUnspaced = true
                                    }
                                }
                            }
                        }
                    }
                } else {
                    out.unicodeScalars.append(sc)
                    idx += 1
                }
            }
            zwcNormalized = out
        }
        return normalizeNbspObfuscation(zwcNormalized)
    }

    /// Returns `true` only when `transcript` explicitly asks Phi to read or recite text aloud (F5).
    public nonisolated static func isExplicitUserReadRequest(_ transcript: String) -> Bool {
        let cleaned = normalizeF5Transcript(transcript)
        let normalized = cleaned
            .split(whereSeparator: { $0.isWhitespace })
            .map { $0.lowercased() }
            .joined(separator: " ")
        guard !normalized.isEmpty else { return false }

        return normalized
            .split(whereSeparator: { [".", ";", "!", "?", ","].contains(String($0)) })
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
            .contains(where: { isExplicitUserReadClause($0) })
    }

    private nonisolated static func isExplicitUserReadClause(_ normalizedClause: String) -> Bool {
        let tokens = normalizedClause
            .split(whereSeparator: { !($0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-")) })
            .map { String($0).trimmingCharacters(in: CharacterSet(charactersIn: "-")) }
            .filter { !$0.isEmpty }
        guard !tokens.isEmpty else { return false }

        let negations = [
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
            "quit asking me to recite", "quit asking to recite", "quit telling me to recite",
        ]
        if negations.contains(where: { containsTokenSequence(tokens, phrase: $0) }) {
            return false
        }

        let hasPastAdverb = containsTokenSequence(tokens, phrase: "yesterday")
            || containsTokenSequence(tokens, phrase: "last night")
            || containsTokenSequence(tokens, phrase: "earlier today")
            || containsTokenSequence(tokens, phrase: "earlier")
            || containsTokenSequence(tokens, phrase: "last week")
            || containsTokenSequence(tokens, phrase: "last month")
            || containsTokenSequence(tokens, phrase: "ago")
        let imperativeStart: Int = if tokens.count >= 2
            && ["hey", "ok", "okay", "hi", "hello"].contains(tokens[0])
            && tokens[1] == "phi"
        {
            2
        } else if tokens.first == "phi" {
            1
        } else {
            0
        }
        let startsWithReadImperative = tokens.count >= imperativeStart + 2
            && tokens[imperativeStart] == "read"
            && ["the", "this", "that", "it", "my", "all", "everything", "aloud", "out", "me"].contains(tokens[imperativeStart + 1])
        let hasExplicitImperative = startsWithReadImperative
            || tokens.contains("please")
            || tokens.contains("aloud")
            || tokens.contains("recite")
            || containsTokenSequence(tokens, phrase: "can you")
            || containsTokenSequence(tokens, phrase: "could you")
            || containsTokenSequence(tokens, phrase: "would you")
            || containsTokenSequence(tokens, phrase: "can we")
            || containsTokenSequence(tokens, phrase: "could we")
            || containsTokenSequence(tokens, phrase: "should we")
            || containsTokenSequence(tokens, phrase: "can t you")
            || containsTokenSequence(tokens, phrase: "cant you")
            || containsTokenSequence(tokens, phrase: "couldn t you")
            || containsTokenSequence(tokens, phrase: "couldnt you")
            || containsTokenSequence(tokens, phrase: "wouldn t you")
            || containsTokenSequence(tokens, phrase: "wouldnt you")
            || containsTokenSequence(tokens, phrase: "can t we")
            || containsTokenSequence(tokens, phrase: "cant we")
            || containsTokenSequence(tokens, phrase: "couldn t we")
            || containsTokenSequence(tokens, phrase: "couldnt we")
            || containsTokenSequence(tokens, phrase: "shouldn t we")
            || containsTokenSequence(tokens, phrase: "shouldnt we")
            || containsTokenSequence(tokens, phrase: "wouldn t we")
            || containsTokenSequence(tokens, phrase: "wouldnt we")
            || containsTokenSequence(tokens, phrase: "let s")
            || containsTokenSequence(tokens, phrase: "lets")
            || containsTokenSequence(tokens, phrase: "let us")
            || containsTokenSequence(tokens, phrase: "out loud")
            || containsTokenSequence(tokens, phrase: "back to me")
            || containsTokenSequence(tokens, phrase: "read me")
        if hasPastAdverb && !hasExplicitImperative {
            return false
        }

        if tokens.indices.contains(where: { idx in tokens[idx] == "recite" && !isSkippedReadOrReciteOccurrence(tokens, at: idx) }) {
            return true
        }
        if containsTokenSequence(tokens, phrase: "speak the full")
            || containsTokenSequence(tokens, phrase: "tell me the whole")
        {
            return true
        }

        let readPrefixedPhrases = [
            "read aloud", "read out loud", "read it aloud", "read this aloud", "read that aloud",
            "read it to me", "read that to me", "read this to me", "read back", "read that back",
            "read it back", "read this back", "read that out", "read the full", "read the whole",
            "read everything", "read all of", "read the summary", "read the note", "read the notes",
            "read the disclaimer", "read the text", "read the report", "read the guide",
            "read the response", "read the message", "read the messages",
            "read the log", "read the logs",
        ]

        for idx in 0..<tokens.count {
            guard tokens[idx] == "read" else { continue }
            if isSkippedReadOrReciteOccurrence(tokens, at: idx) {
                continue
            }

            let rest = Array(tokens[idx...])
            if readPrefixedPhrases.contains(where: { phrase in
                let needle = phrase.split(separator: " ").map(String.init)
                return rest.count >= needle.count && Array(rest[0..<needle.count]) == needle
            }) {
                return true
            }

            if idx + 2 < tokens.count && (tokens[idx + 1] == "my" || tokens[idx + 1] == "me") {
                return true
            }

            if idx + 1 < tokens.count {
                let reqEnd = (idx >= 1 && adverbsBeforeRead.contains(tokens[idx - 1])) ? idx - 1 : idx
                let politePrefix = (reqEnd >= 1 && tokens[reqEnd - 1] == "please")
                    || (reqEnd >= 2 && ["you", "we"].contains(tokens[reqEnd - 1]) && (
                        ["can", "could", "would", "will", "should", "cant", "couldnt", "wouldnt", "shouldnt", "wont"]
                            .contains(tokens[reqEnd - 2])
                            || (reqEnd >= 3 && tokens[reqEnd - 2] == "t" && ["can", "couldn", "wouldn", "shouldn", "won"]
                                .contains(tokens[reqEnd - 3]))
                    ))
                let leadingImperative = idx == imperativeStart
                    && ["the", "this", "that", "it", "my", "all", "everything", "aloud", "out"].contains(tokens[idx + 1])
                if politePrefix || leadingImperative {
                    return true
                }
            }

            var whAdvBack = 0
            while whAdvBack < 2
                && idx >= whAdvBack + 4
                && tokens[idx - 1 - whAdvBack] != "to"
                && (adverbsBeforeRead.contains(tokens[idx - 1 - whAdvBack])
                    || isPreverbalAdv(tokens[idx - 1 - whAdvBack]))
            {
                whAdvBack += 1
            }
            let whToIdx: Int? = if idx >= 4 + whAdvBack && tokens[idx - 1 - whAdvBack] == "to" {
                idx - 1 - whAdvBack
            } else {
                nil
            }
            if let toIdx = whToIdx {
                var vIdx = toIdx - 1
                if vIdx >= 1 && adverbsBeforeRead.contains(tokens[vIdx]) {
                    vIdx -= 1
                }
                if ["want", "need", "like", "prefer"].contains(tokens[vIdx]) {
                    var subjPos = vIdx
                    var advSkip = 0
                    while subjPos >= 1 && advSkip < 2 && isPreverbalAdv(tokens[subjPos - 1]) {
                        subjPos -= 1
                        advSkip += 1
                    }
                    if subjPos >= 2
                        && ["you", "phi"].contains(tokens[subjPos - 1])
                        && ["do", "would", "could", "can", "should", "will"].contains(tokens[subjPos - 2])
                    {
                        let auxPos = subjPos - 2
                        if auxPos == 0 {
                            return true
                        }
                        if ["whose", "what", "which", "how"].contains(tokens[0]) {
                            let prefix = tokens[1..<auxPos]
                            let hasClauseOrReport = prefix.contains(where: { isWhPrefixClauseOrReportToken($0) })
                            let hasPersonNoun = prefix.contains(where: { isWhPersonOrAgentNoun($0) })
                            let hasPostReadObject = hasPostReadDirectObject(tokens, at: idx)
                            if !hasClauseOrReport && !hasPersonNoun && !hasPostReadObject {
                                return true
                            }
                        }
                    }
                }
            }

            if rest.count >= 3 {
                for j in 0..<(rest.count - 1) {
                    if rest[j] == "to" && rest[j + 1] == "me" {
                        return true
                    }
                }
            }
        }
        return false
    }

    private nonisolated static let nonAdverbLyWords: Set<String> = [
        "only", "fly", "rely", "reply", "apply", "supply", "imply", "comply",
        "multiply", "july", "emily", "kelly", "billy", "molly", "holly",
        "rally", "bully", "jelly", "belly", "ally", "family",
    ]

    private nonisolated static let explicitPreverbalAdvs: Set<String> = [
        "really", "just", "still", "also", "only", "actually",
        "truly", "desperately", "urgently", "else",
        "personally", "definitely", "certainly", "honestly",
        "probably", "likely", "here", "there", "simply", "merely",
        "even", "ever", "never", "almost", "already", "often",
        "always", "usually", "sometimes", "seldom", "rarely",
    ]

    private nonisolated static func isPreverbalAdv(_ w: String) -> Bool {
        explicitPreverbalAdvs.contains(w)
            || (w.count >= 4 && w.hasSuffix("ly") && !nonAdverbLyWords.contains(w))
    }

    private nonisolated static func isWhPrefixClauseOrReportToken(_ w: String) -> Bool {
        [
            "i", "we", "he", "she", "they", "it", "me", "us", "him", "her", "them",
            "said", "say", "says", "asked", "ask", "asks", "told", "tell", "tells",
            "wrote", "write", "writes", "thought", "think", "thinks", "heard", "hear", "hears",
            "meant", "mean", "means", "is", "was", "are", "were", "am", "be", "been", "being",
            "did", "do", "does", "had", "has", "have",
            "would", "could", "should", "will", "can", "may", "might", "must",
        ].contains(w)
    }

    private nonisolated static func hasPostReadDirectObject(
        _ tokens: [String],
        at idx: Int
    ) -> Bool {
        guard idx + 1 < tokens.count else {
            return false
        }
        let next1 = tokens[idx + 1]
        guard [
            "the", "this", "that", "these", "those", "a", "an",
            "my", "your", "our", "their", "his", "her", "its",
            "it", "them", "everything",
        ].contains(next1) else {
            return false
        }
        let next2: String? = (idx + 2 < tokens.count) ? tokens[idx + 2] : nil
        if ["this", "that"].contains(next1), let w2 = next2, [
            "morning", "afternoon", "evening", "night", "week", "weekend",
            "month", "year", "day", "hour", "minute", "moment", "time", "second",
        ].contains(w2) {
            return false
        }
        if next1 == "that", let w2 = next2, isPreverbalAdv(w2) || [
            "much", "often", "fast", "soon", "early", "late", "long", "far", "hard", "well",
        ].contains(w2) {
            return false
        }
        if next1 == "my", let w2 = next2, [
            "friend", "friends", "buddy", "pal", "man", "dude",
            "dear", "love", "mate", "guy", "guys", "folks",
        ].contains(w2) {
            return false
        }
        return true
    }

    private nonisolated static func isWhPersonOrAgentNoun(_ w: String) -> Bool {
        [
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
            "nobody", "alice", "bob", "charlie", "maria",
        ].contains(w)
    }

    private nonisolated static func isPrecededByModal(
        _ tokens: [String],
        at subjIdx: Int
    ) -> Bool {
        (subjIdx >= 1
            && [
                "can", "could", "would", "should", "shall", "may", "will", "let", "lets",
                "cant", "couldnt", "wouldnt", "shouldnt", "wont",
            ].contains(tokens[subjIdx - 1]))
            || (subjIdx >= 2 && tokens[subjIdx - 1] == "t" && [
                "can", "couldn", "wouldn", "shouldn", "won",
            ].contains(tokens[subjIdx - 2]))
            || (subjIdx >= 2 && tokens[subjIdx - 1] == "s" && tokens[subjIdx - 2] == "let")
    }

    private nonisolated static func isSkippedReadOrReciteOccurrence(
        _ tokens: [String],
        at idx: Int
    ) -> Bool {
        let hasReflexive = tokens[(idx + 1)...].contains {
            ["myself", "ourselves", "herself", "himself", "themselves"].contains($0)
        }
        let asksForMe = (idx + 1 < tokens.count && tokens[idx + 1] == "me")
            || ((idx + 1)..<max(idx + 1, tokens.count - 1)).contains { j in
                ["to", "for"].contains(tokens[j]) && tokens[j + 1] == "me"
            }
        if hasReflexive && !asksForMe {
            return true
        }

        if idx == 0 {
            return false
        }
        let checkAdverbOffset = idx >= 2 && adverbsBeforeRead.contains(tokens[idx - 1])
        let maxK = checkAdverbOffset ? 2 : 1
        for k in 0..<maxK {
            let auxIdx = idx - 1 - k
            let tok = tokens[auxIdx]
            if [
                "already", "have", "has", "had", "did", "just", "ve", "d",
                "didnt", "havent", "hasnt", "hadnt",
            ].contains(tok) {
                return true
            }
            if tok == "s" && !(auxIdx >= 1 && tokens[auxIdx - 1] == "let") {
                return true
            }
            if tok == "t" && auxIdx >= 1 && [
                "didn", "haven", "hasn", "hadn", "wasn", "weren", "isn", "aren",
                "don", "doesn", "can", "couldn", "wouldn", "shouldn", "won",
                "mustn", "needn", "daren",
            ].contains(tokens[auxIdx - 1]) {
                return true
            }
            if tok == "not" && auxIdx >= 1 && [
                "did", "have", "has", "had", "do", "does", "would", "could", "should",
                "will", "can", "cannot", "must", "may", "might", "am", "is", "are",
                "was", "were",
            ].contains(tokens[auxIdx - 1]) {
                return true
            }
        }

        // Pivot-scoped pre-infinitive negation, UI link/navigation-action, & 1st/3rd-person stative-report
        // detection before "to" (+ optional adverbs) + read/recite.
        var preInfAdvBack = 0
        while preInfAdvBack < 2
            && idx >= preInfAdvBack + 2
            && tokens[idx - 1 - preInfAdvBack] != "to"
            && (adverbsBeforeRead.contains(tokens[idx - 1 - preInfAdvBack])
                || isPreverbalAdv(tokens[idx - 1 - preInfAdvBack]))
        {
            preInfAdvBack += 1
        }
        let preInfOffset = 1 + preInfAdvBack
        if idx >= preInfOffset {
            let preInfIdx = idx - preInfOffset
            if tokens[preInfIdx] == "to" {
                let whWords: Set<String> = [
                    "who", "whom", "whose", "what", "which", "why", "how", "when", "where",
                ]
                let uiActionVerbs: Set<String> = [
                    "click", "tap", "press", "select", "scroll", "swipe",
                    "open", "expand", "follow", "visit",
                ]
                let uiBridgePrepsOrDets: Set<String> = [
                    "on", "in", "into", "down", "up", "left", "right", "over", "through",
                    "the", "this", "that", "a", "an", "my", "your",
                    "below", "above", "more",
                ]
                let uiTargetNouns: Set<String> = [
                    "link", "button", "card", "row", "item", "tab", "page", "section",
                    "panel", "drawer", "modal", "tile", "banner", "menu", "icon",
                    "option", "badge", "chip", "control", "widget", "view", "details",
                    "toggle", "switch", "slider", "checkbox", "radio", "dropdown", "picker",
                ]
                let uiBridgeTokens = uiBridgePrepsOrDets.union(uiTargetNouns).union(["here", "there", "it"])
                let excludedUiModifiers: Set<String> = [
                    "please", "kindly", "phi", "you", "we", "let", "lets",
                    "and", "or", "but", "not", "never", "to", "read", "recite",
                ]
                let uiTrailingAdverbs: Set<String> = [
                    "now", "then", "please", "kindly", "today", "tonight", "tomorrow",
                    "immediately", "soon", "already", "again", "once", "twice", "first",
                    "here", "there", "away",
                ]
                let uiDegreeAdvs: Set<String> = [
                    "very", "so", "too", "quite", "really", "pretty", "rather",
                    "extremely", "super", "fairly",
                ]
                let uiLocativePreps: Set<String> = [
                    "on", "at", "in", "to", "of", "near", "above", "below", "under",
                    "beneath", "beside", "behind", "inside", "within",
                ]
                let uiLocativeDets: Set<String> = [
                    "the", "this", "that", "a", "an", "my", "your", "our", "each",
                ]
                let uiLocativeMods: Set<String> = [
                    "far", "near", "upper", "lower", "outer", "inner",
                    "top", "bottom", "left", "right", "front", "back",
                    "next", "main", "primary", "secondary", "extreme",
                    "search", "navigation", "nav", "status", "address", "menu",
                    "title", "action", "tab", "side", "tool", "app",
                    "header", "footer", "control", "command", "quick", "floating",
                ]
                let uiLocativeNouns: Set<String> = [
                    "left", "right", "top", "bottom", "center", "centre", "middle", "side",
                    "edge", "corner", "end", "start", "front", "back", "fold", "screen",
                    "display", "window", "dialog", "dialogue", "bar", "toolbar", "sidebar",
                    "navbar", "header", "footer", "sheet", "overlay", "popup", "popover",
                    "toast", "list", "grid", "table", "box", "area", "region",
                ]
                let maxBack = min(preInfIdx, 20)
                let isUiLinkPrefix = maxBack >= 1 && (1...maxBack).contains(where: { back in
                    guard uiActionVerbs.contains(tokens[preInfIdx - back]) else {
                        return false
                    }
                    let rawMid = Array(tokens[(preInfIdx - back + 1)..<preInfIdx])
                    var midEnd = rawMid.count
                    while true {
                        if midEnd >= 3 && (
                            (rawMid[midEnd - 2] == "right" && ["now", "away", "here", "there"].contains(rawMid[midEnd - 1]))
                                || (rawMid[midEnd - 2] == "over" && ["here", "there"].contains(rawMid[midEnd - 1]))
                                || (rawMid[midEnd - 2] == "at" && rawMid[midEnd - 1] == "once")
                        ) {
                            midEnd -= 2
                            continue
                        }
                        if midEnd >= 2 && (
                            uiTrailingAdverbs.contains(rawMid[midEnd - 1])
                                || isPreverbalAdv(rawMid[midEnd - 1])
                                || (midEnd < rawMid.count && uiDegreeAdvs.contains(rawMid[midEnd - 1]))
                        ) {
                            midEnd -= 1
                            continue
                        }
                        if midEnd >= 3 {
                            var scan = midEnd
                            var nounCount = 0
                            var hasLocNoun = false
                            while scan > 1 && nounCount < 4 {
                                let tok = rawMid[scan - 1]
                                if uiLocativeNouns.contains(tok) || uiTargetNouns.contains(tok) {
                                    hasLocNoun = true
                                    scan -= 1
                                    nounCount += 1
                                } else if uiLocativeMods.contains(tok) || (hasLocNoun && uiDegreeAdvs.contains(tok)) {
                                    scan -= 1
                                    nounCount += 1
                                } else {
                                    break
                                }
                            }
                            if hasLocNoun {
                                var detCount = 0
                                while scan > 1 && detCount < 2 && uiLocativeDets.contains(rawMid[scan - 1]) {
                                    scan -= 1
                                    detCount += 1
                                }
                                if scan >= 2 && uiLocativePreps.contains(rawMid[scan - 1]) {
                                    var prepStart = scan - 1
                                    if rawMid[prepStart] == "to" && prepStart >= 2 && rawMid[prepStart - 1] == "next" {
                                        prepStart -= 1
                                    }
                                    let prev = rawMid[prepStart - 1]
                                    if uiTargetNouns.contains(prev) || uiLocativeNouns.contains(prev) || uiBridgeTokens.contains(prev) || uiTrailingAdverbs.contains(prev) || isPreverbalAdv(prev) {
                                        midEnd = prepStart
                                        continue
                                    }
                                }
                            }
                        }
                        break
                    }
                    let mid = Array(rawMid[..<midEnd])
                    if !mid.isEmpty && mid.allSatisfy({ uiBridgeTokens.contains($0) }) {
                        return true
                    }
                    if mid.count >= 2, let last = mid.last, uiTargetNouns.contains(last) {
                        var prefixLen = 0
                        while prefixLen < mid.count - 1 && uiBridgePrepsOrDets.contains(mid[prefixLen]) {
                            prefixLen += 1
                        }
                        let mods = mid[prefixLen..<(mid.count - 1)]
                        return !mods.isEmpty && mods.allSatisfy({ !excludedUiModifiers.contains($0) })
                    }
                    return false
                })
                if isUiLinkPrefix {
                    return true
                }
                let pivotIdx = stride(from: preInfIdx - 1, through: 0, by: -1).first(where: { p in
                    ["but", "yet", "though", "although", "however", "instead"].contains(tokens[p])
                })
                let pivotStart = pivotIdx.map { $0 + 1 } ?? 0
                let segStart = (pivotStart < preInfIdx && clauseLeadConnectors.contains(tokens[pivotStart]))
                    ? pivotStart + 1
                    : pivotStart
                let seg = Array(tokens[segStart..<preInfIdx])
                if seg.isEmpty || seg.allSatisfy({
                    ["please", "kindly", "just", "only", "simply", "merely", "now", "then", "also"].contains($0)
                }) {
                    return true
                }
                let stativeReportOrAskVerbs: Set<String> = [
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
                    "remind", "reminds", "reminded", "reminding",
                ]
                let auxTokens: Set<String> = [
                    "am", "m", "is", "s", "are", "re", "was", "were", "be", "been",
                    "will", "ll", "would", "d", "can", "could", "should", "shall",
                    "may", "might", "must",
                    "have", "has", "had",
                ]
                let interrogativeAuxWords: Set<String> = [
                    "do", "does", "did",
                    "am", "is", "are", "was", "were", "be",
                    "would", "could", "can", "should", "shall", "will",
                    "may", "might", "must",
                    "have", "has", "had",
                ]
                func isNpStopToken(_ w: String) -> Bool {
                    auxTokens.contains(w)
                        || isPreverbalAdv(w)
                        || stativeReportOrAskVerbs.contains(w)
                        || ["do", "does", "did", "you", "phi"].contains(w)
                }
                let aStart = (seg.count >= 5 && whWords.contains(seg[0])) ? 1 : 0
                if seg.count >= aStart + 4
                    && ["do", "does", "did", "would", "will", "can", "could", "should", "are", "were"].contains(seg[aStart])
                    && ["you", "phi"].contains(seg[aStart + 1])
                {
                    var p = aStart + 2
                    while p < seg.count && isPreverbalAdv(seg[p]) {
                        p += 1
                    }
                    if p < seg.count
                        && [
                            "want", "wants", "wanted", "wanting",
                            "need", "needs", "needed", "needing",
                            "like", "likes", "liked",
                            "prefer", "prefers", "preferred",
                            "expect", "expects", "expected", "expecting",
                            "ask", "asks", "asked", "asking",
                            "tell", "tells", "told", "telling",
                            "allow", "allows", "allowed", "allowing",
                        ].contains(seg[p])
                    {
                        let obj = seg[(p + 1)...]
                        if !obj.isEmpty && !obj.contains(where: { ["you", "phi"].contains($0) }) {
                            return true
                        }
                    }
                }
                if seg.count >= 4 {
                    var wV = seg.count - 1
                    if wV >= 1 && adverbsBeforeRead.contains(seg[wV]) {
                        wV -= 1
                    }
                    if ["want", "need", "like", "prefer", "ask", "tell"].contains(seg[wV]) {
                        var wSubj = wV
                        var wAdv = 0
                        while wSubj >= 1 && wAdv < 2 && isPreverbalAdv(seg[wSubj - 1]) {
                            wSubj -= 1
                            wAdv += 1
                        }
                        if wSubj >= 2
                            && ["you", "phi"].contains(seg[wSubj - 1])
                            && ["do", "would", "could", "can", "should", "will"].contains(seg[wSubj - 2])
                        {
                            let auxPos = wSubj - 2
                            if auxPos > 0 && ["who", "whom", "whose", "what", "which", "how"].contains(seg[0]) {
                                let prefix = seg[1..<auxPos]
                                let isNonAssistantWh = ["who", "whom"].contains(seg[0])
                                    || ["ask", "tell"].contains(seg[wV])
                                    || prefix.contains(where: { isWhPrefixClauseOrReportToken($0) })
                                    || prefix.contains(where: { isWhPersonOrAgentNoun($0) })
                                    || hasPostReadDirectObject(tokens, at: idx)
                                if isNonAssistantWh {
                                    return true
                                }
                            }
                        }
                    }
                }
                if seg.count >= 2 {
                    let qOffset: Int
                    let isInterrogativeAux: Bool
                    if seg.count >= 4
                        && whWords.contains(seg[0])
                        && interrogativeAuxWords.contains(seg[1])
                        && !["you", "phi"].contains(seg[2])
                    {
                        qOffset = 2
                        isInterrogativeAux = true
                    } else if seg.count >= 3
                        && interrogativeAuxWords.contains(seg[0])
                        && !["you", "phi"].contains(seg[1])
                    {
                        qOffset = 1
                        isInterrogativeAux = true
                    } else {
                        qOffset = 0
                        isInterrogativeAux = false
                    }
                    let qSeg = Array(seg[qOffset...])
                    let subjEnd: Int?
                    let isWhSubj: Bool
                    if qSeg.count >= 4
                        && ["who", "whom", "what", "which"].contains(qSeg[0])
                        && (qSeg[1] == "of" || (qSeg.count >= 5 && ["one", "ones"].contains(qSeg[1]) && qSeg[2] == "of"))
                    {
                        let ofIdx = qSeg[1] == "of" ? 1 : 2
                        var npEnd = ofIdx + 1
                        while npEnd < qSeg.count && npEnd - (ofIdx + 1) < 8 {
                            let w = qSeg[npEnd]
                            if w == "you"
                                && npEnd == ofIdx + 1
                                && npEnd + 1 < qSeg.count
                                && !["want", "need", "like"].contains(qSeg[npEnd + 1])
                            {
                                npEnd += 1
                                continue
                            }
                            if isNpStopToken(w) {
                                break
                            }
                            npEnd += 1
                        }
                        subjEnd = npEnd > ofIdx + 1 ? npEnd : 1
                        isWhSubj = true
                    } else if ["who", "whom", "what"].contains(qSeg[0]) {
                        subjEnd = 1
                        isWhSubj = true
                    } else if qSeg.count >= 3
                        && ["which", "whose"].contains(qSeg[0])
                        && !["you", "phi", "do", "does", "did"].contains(qSeg[1])
                    {
                        if auxTokens.contains(qSeg[1])
                            || isPreverbalAdv(qSeg[1])
                            || stativeReportOrAskVerbs.contains(qSeg[1])
                        {
                            subjEnd = 1
                        } else {
                            var npEnd = 2
                            while npEnd < qSeg.count && npEnd < 10 && !isNpStopToken(qSeg[npEnd]) {
                                npEnd += 1
                            }
                            subjEnd = npEnd
                        }
                        isWhSubj = true
                    } else if qSeg[0] == "which" {
                        subjEnd = 1
                        isWhSubj = true
                    } else if [
                        "i", "we", "he", "she", "they", "it",
                        "someone", "somebody", "everyone", "everybody",
                        "anyone", "anybody", "nobody",
                        "users", "people", "developers", "customers", "clients",
                        "engineers", "reviewers", "testers", "team",
                        "alice", "bob", "charlie", "maria",
                    ].contains(qSeg[0]) {
                        subjEnd = 1
                        isWhSubj = false
                    } else if qSeg.count >= 3
                        && subjectDeterminersOrPossessives.contains(qSeg[0])
                        && !["you", "phi"].contains(qSeg[1])
                    {
                        var npEnd = 2
                        while npEnd < qSeg.count && npEnd < 10 && !isNpStopToken(qSeg[npEnd]) {
                            npEnd += 1
                        }
                        subjEnd = npEnd
                        isWhSubj = false
                    } else {
                        subjEnd = nil
                        isWhSubj = false
                    }
                    if var vPos = subjEnd {
                        var auxCount = 0
                        while vPos < qSeg.count && auxCount < 3 && auxTokens.contains(qSeg[vPos]) {
                            vPos += 1
                            auxCount += 1
                        }
                        var advCount = 0
                        while vPos < qSeg.count && advCount < 4 && isPreverbalAdv(qSeg[vPos]) {
                            vPos += 1
                            advCount += 1
                        }
                        let isStativeOrReport = vPos < qSeg.count && stativeReportOrAskVerbs.contains(qSeg[vPos])
                        let targetsAssistant = qSeg[vPos...].contains(where: { ["you", "phi"].contains($0) })
                        let isPastThirdPersonReport = vPos < qSeg.count
                            && ["asked", "told", "reminded", "wanted", "needed", "expected"].contains(qSeg[vPos])
                            && !["i", "we"].contains(qSeg[0])
                        if isStativeOrReport
                            && (!targetsAssistant || isInterrogativeAux || isWhSubj || isPastThirdPersonReport)
                        {
                            return true
                        }
                    }
                }
                for j in stride(from: preInfIdx - 1, through: 0, by: -1) {
                    let jt = tokens[j]
                    if ["but", "yet", "though", "although", "however", "instead"].contains(jt) {
                        break
                    }
                    let isNegCue = [
                        "not", "never", "no", "nobody", "nothing", "nowhere", "neither", "nor",
                        "stop", "quit",
                        "cannot", "dont", "doesnt", "didnt", "wont", "wouldnt", "couldnt",
                        "shouldnt", "cant", "isnt", "arent", "wasnt", "werent", "havent",
                        "hasnt", "hadnt", "without", "hardly", "barely", "scarcely",
                        "seldom", "rarely",
                    ].contains(jt)
                        || (jt == "t" && j >= 1 && [
                            "don", "doesn", "didn", "won", "wouldn", "couldn", "shouldn", "can",
                            "isn", "aren", "wasn", "weren", "haven", "hasn", "hadn",
                            "mustn", "needn", "daren",
                        ].contains(tokens[j - 1]))
                    if isNegCue {
                        return true
                    }
                }
            }
        }

        let subjOffset = checkAdverbOffset ? 2 : 1
        if idx >= subjOffset {
            let subjIdx = idx - subjOffset
            let subj = tokens[subjIdx]
            let precededByModal = isPrecededByModal(tokens, at: subjIdx)
            let leadStart = (!tokens.isEmpty && clauseLeadConnectors.contains(tokens[0])) ? 1 : 0
            let leadAuxLen: Int = if leadStart < tokens.count && [
                "did", "does", "do", "have", "has", "had",
                "didnt", "havent", "hasnt", "hadnt", "dont", "doesnt",
            ].contains(tokens[leadStart]) {
                1
            } else if leadStart + 1 < tokens.count && tokens[leadStart + 1] == "t" && [
                "didn", "haven", "hasn", "hadn", "don", "doesn",
            ].contains(tokens[leadStart]) {
                2
            } else {
                0
            }
            let leadMidStart = leadStart + leadAuxLen
            let leadMid = leadMidStart <= idx ? Array(tokens[leadMidStart..<idx]) : []
            let hasImperativeInMid = leadMid.contains(where: {
                ["please", "kindly", "can", "could", "would", "will", "should", "let", "lets", "to"].contains($0)
            })
            let lastAndRel = leadMid.lastIndex(of: "and")
            let coordinatedSubjectOnly: Bool = if let rel = lastAndRel {
                leadMidStart + rel < subjIdx
                    && (leadMidStart + rel + 1 == subjIdx
                        || tokens[(leadMidStart + rel + 1)..<subjIdx]
                            .allSatisfy({ subjectDeterminersOrPossessives.contains($0) }))
            } else {
                true
            }
            if leadAuxLen > 0
                && subjIdx >= leadStart + leadAuxLen
                && !precededByModal
                && !["please", "kindly", "to", "and"].contains(subj)
                && !hasImperativeInMid
                && coordinatedSubjectOnly
            {
                return true
            }
            let timePrefixLen: Int = if leadStart + 3 <= tokens.count
                && tokens[leadStart] == "the"
                && ((["last", "first", "next"].contains(tokens[leadStart + 1]) && tokens[leadStart + 2] == "time")
                    || (tokens[leadStart + 1] == "other" && tokens[leadStart + 2] == "day"))
            {
                3
            } else if leadStart + 2 <= tokens.count
                && ((["last", "first", "this", "next", "one", "that", "each", "every"].contains(tokens[leadStart])
                    && tokens[leadStart + 1] == "time")
                    || (tokens[leadStart] == "last" && tokens[leadStart + 1] == "year"))
            {
                2
            } else {
                0
            }
            if timePrefixLen > 0 {
                let afterTime = leadStart + timePrefixLen
                if subjIdx >= afterTime
                    && !precededByModal
                    && !["please", "kindly", "do", "let", "lets", "to"].contains(subj)
                    && tokens[afterTime..<subjIdx].allSatisfy({ subjectDeterminersOrPossessives.contains($0) })
                {
                    return true
                }
            }
            if ["i", "we", "they", "he", "she", "you", "it"].contains(subj) && !precededByModal {
                return true
            }
            if [
                "who", "whom", "whose", "what", "which", "someone", "somebody",
                "anyone", "anybody", "everyone", "everybody", "nobody",
                "people", "users", "alice", "bob",
            ].contains(subj) && !precededByModal {
                return true
            }
            if subjIdx == 0 && !precededByModal && !imperativeOrVocativeWords.contains(subj) {
                return true
            }
            if subjIdx == 1 && !precededByModal
                && (subjectDeterminersOrPossessives.contains(tokens[0]) || clauseLeadConnectors.contains(tokens[0]))
                && !imperativeOrVocativeWords.contains(subj)
                && subj != "to"
            {
                return true
            }
            if subjIdx >= 2 && !precededByModal
                && subjectDeterminersOrPossessives.contains(tokens[subjIdx - 1])
                && !isPrecededByModal(tokens, at: subjIdx - 1)
                && !imperativeOrVocativeWords.contains(subj)
                && subj != "to"
            {
                return true
            }
            if subjIdx == 2 && !precededByModal
                && subjectDeterminersOrPossessives.contains(tokens[0])
                && !imperativeOrVocativeWords.contains(subj)
                && subj != "to"
                && tokens[1] != "to"
            {
                return true
            }
            if ["i", "we", "they", "he", "she", "you", "it"].contains(subj) {
                let nonModalAux = subjIdx >= 1 && [
                    "did", "have", "has", "had", "do", "does", "didnt", "havent", "hasnt", "hadnt",
                ].contains(tokens[subjIdx - 1])
                let nonModalNeg = subjIdx >= 2 && tokens[subjIdx - 1] == "t" && [
                    "didn", "haven", "hasn", "hadn", "don", "doesn",
                ].contains(tokens[subjIdx - 2])
                if nonModalAux || nonModalNeg {
                    return true
                }
            }
        }
        return false
    }

    /// Shapes a spoken reply according to `VoiceResponseMode` (short single sentence vs. fuller read).
    public nonisolated static func shapeReply(_ reply: String, for mode: VoiceResponseMode) -> String {
        let normalized = reply
            .split(whereSeparator: { $0.isWhitespace })
            .map(String.init)
            .joined(separator: " ")
        guard !normalized.isEmpty else { return "" }

        switch mode {
        case .explicitUserReadRequest:
            return normalized
        case .backgroundProgress(let maxWords):
            let cap = max(1, maxWords)
            let firstSentence = extractFirstSentence(normalized)
            let words = firstSentence.split(whereSeparator: { $0.isWhitespace }).map(String.init)
            guard !words.isEmpty else { return "" }
            var shaped = words.prefix(cap).joined(separator: " ")
                .trimmingCharacters(in: CharacterSet(charactersIn: ",;:-— "))
            guard !shaped.isEmpty else { return "" }
            if !shaped.hasSuffix(".") && !shaped.hasSuffix("!") && !shaped.hasSuffix("?") {
                shaped.append(".")
            }
            return shaped
        }
    }

    private nonisolated static func extractFirstSentence(_ normalized: String) -> String {
        for idx in normalized.indices {
            let ch = normalized[idx]
            if ch == "." || ch == "!" || ch == "?" {
                let nextIdx = normalized.index(after: idx)
                if nextIdx == normalized.endIndex || normalized[nextIdx].isWhitespace {
                    return String(normalized[..<nextIdx]).trimmingCharacters(in: .whitespacesAndNewlines)
                }
            }
        }
        return normalized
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

    private static var shouldSkipSimulatorHardwarePlaybackUnderXCTest: Bool {
        #if targetEnvironment(simulator)
        return ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
        #else
        return false
        #endif
    }

    /// Speaks an immediate natural speculative acknowledgment (TTFA < 150 ms) without dropping streaming UI.
    public func speakSpeculativeAcknowledgment(forInstruction instruction: String) {
        let ack = Self.speculativeAcknowledgment(forInstruction: instruction)
        let clauses = Self.planNaturalSpeechClauses(ack)
        guard !clauses.isEmpty else { return }

        let generation = advanceSpeechGeneration()
        if !Self.shouldSkipSimulatorHardwarePlaybackUnderXCTest, speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        visemeStepTask?.cancel()
        visemeStepTask = nil
        latestSpokenReply = ack
        speakingTranscript = ack
        guard !Self.shouldSkipSimulatorHardwarePlaybackUnderXCTest else { return }

        let voice = selectLocalVoice(for: locale)
        enqueueOfflineUtterances(clauses: clauses, voice: voice, generation: generation)
    }

    /// Speaks a concise single-sentence progress update while background work runs (F5).
    public func speakBackgroundProgress(_ status: String, maxWords: Int = 12) {
        let shaped = Self.shapeReply(status, for: .backgroundProgress(maxWords: maxWords))
        guard !shaped.isEmpty else { return }
        let clauses = Self.planNaturalSpeechClauses(shaped)
        guard !clauses.isEmpty else { return }

        let generation = advanceSpeechGeneration()
        if !Self.shouldSkipSimulatorHardwarePlaybackUnderXCTest, speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        visemeStepTask?.cancel()
        visemeStepTask = nil
        latestSpokenReply = shaped
        speakingTranscript = shaped
        guard !Self.shouldSkipSimulatorHardwarePlaybackUnderXCTest else { return }

        let voice = selectLocalVoice(for: locale)
        enqueueOfflineUtterances(clauses: clauses, voice: voice, generation: generation)
    }

    /// Speaks a reply using strictly on-device `AVSpeechSynthesizer` voices with natural clause-paced prosody.
    public func speakLocalReply(_ text: String) {
        speakLocalReply(text, mode: .explicitUserReadRequest)
    }

    /// Speaks a reply offline while applying `VoiceResponseMode` budget shaping (F5).
    public func speakLocalReply(_ text: String, mode: VoiceResponseMode) {
        let shaped = Self.shapeReply(text, for: mode)
        guard !shaped.isEmpty else {
            _ = advanceSpeechGeneration()
            resetSpeechVisemes()
            state = .idle
            return
        }

        let generation = advanceSpeechGeneration()
        latestSpokenReply = shaped
        speakingTranscript = shaped
        state = .speaking(reply: shaped)

        if !Self.shouldSkipSimulatorHardwarePlaybackUnderXCTest, speechSynthesizer.isSpeaking {
            speechSynthesizer.stopSpeaking(at: .immediate)
        }
        visemeStepTask?.cancel()
        visemeStepTask = nil
        guard !Self.shouldSkipSimulatorHardwarePlaybackUnderXCTest else { return }

        let voice = selectLocalVoice(for: locale)
        let clauses = Self.planNaturalSpeechClauses(shaped)
        enqueueOfflineUtterances(clauses: clauses, voice: voice, generation: generation)
    }

    private func enqueueOfflineUtterances(
        clauses: [SpokenClause],
        voice: AVSpeechSynthesisVoice?,
        generation: UInt64
    ) {
        activeSpeechBatchIds.removeAll(keepingCapacity: true)
        utteranceGenerationById.removeAll(keepingCapacity: true)
        finalUtteranceId = nil
        guard !clauses.isEmpty else { return }

        var utterances: [AVSpeechUtterance] = []
        utterances.reserveCapacity(clauses.count)
        for clause in clauses {
            let utterance = AVSpeechUtterance(string: clause.text)
            utterance.voice = voice
            utterance.rate = clause.rate
            utterance.pitchMultiplier = clause.pitchMultiplier
            utterance.preUtteranceDelay = clause.preDelaySeconds
            utterance.postUtteranceDelay = clause.postDelaySeconds
            utterances.append(utterance)
            let id = ObjectIdentifier(utterance)
            activeSpeechBatchIds.insert(id)
            utteranceGenerationById[id] = generation
        }
        if let last = utterances.last {
            finalUtteranceId = ObjectIdentifier(last)
        }
        for utterance in utterances {
            speechSynthesizer.speak(utterance)
        }
    }

    /// Verifies offline `AVSpeechSynthesizer` PCM synthesis via `write(_:toBufferCallback:)`
    /// on a dedicated synthesizer without interrupting active speech playback.
    @discardableResult
    public func verifyOfflineTtsSynthesis(sampleText: String = "Phi ready.") async -> Bool {
        let trimmed = sampleText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let voice = selectLocalVoice(for: locale) else {
            capabilityDiagnostics = updatedDiagnostics(ttsLastStatus: "unavailable_no_voice")
            return false
        }

        let utterance = AVSpeechUtterance(string: trimmed)
        utterance.voice = voice
        let synthesizer = verificationSynthesizer

        final class BufferAccumulator: @unchecked Sendable {
            private let lock = NSLock()
            private var totalFrames: Int = 0
            private var completed = false

            func record(buffer: AVAudioBuffer) -> Int? {
                lock.lock()
                defer { lock.unlock() }
                guard !completed else { return nil }
                if let pcm = buffer as? AVAudioPCMBuffer {
                    if pcm.frameLength == 0 {
                        completed = true
                        return totalFrames
                    }
                    totalFrames += Int(pcm.frameLength)
                    return nil
                }
                completed = true
                return totalFrames
            }

            func finishIfPending() -> Int? {
                lock.lock()
                defer { lock.unlock() }
                guard !completed else { return nil }
                completed = true
                return totalFrames
            }
        }
        let state = BufferAccumulator()

        let renderedFrames: Int = await withCheckedContinuation { continuation in
            synthesizer.write(utterance) { buffer in
                if let frames = state.record(buffer: buffer) {
                    continuation.resume(returning: frames)
                }
            }

            Task {
                try? await Task.sleep(for: .seconds(5))
                if let frames = state.finishIfPending() {
                    continuation.resume(returning: frames)
                }
            }
        }

        var next = capabilityDiagnostics
        next.ttsBufferRenderedFrameCount += renderedFrames
        capabilityDiagnostics = Self.withTtsStatus(
            next,
            status: renderedFrames > 0 ? "buffer_verified" : "unavailable_no_frames"
        )
        return renderedFrames > 0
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
        currentIntent = .idle
        tearDownAudioCapture()
        isLocalPcmOnly = true
        localPcmStatusHint = hint
        shouldFocusComposer = true
        latestTranscript = ""
        refreshDiagnosticsSnapshot(
            recognizer: speechRecognizer,
            sttModeOverride: "composer_and_chips_fallback",
            sttLimitReasonOverride: hint
        )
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
        let installedVoices = AVSpeechSynthesisVoice.speechVoices().filter { voice in
            voice.language.hasPrefix(languagePrefix) || voice.language.hasPrefix("en")
        }
        let descriptors = installedVoices.map { voice -> OfflineVoiceDescriptor in
            let qualityRank: Int
            if #available(iOS 16.0, macOS 13.0, *) {
                switch voice.quality {
                case .premium: qualityRank = 3
                case .enhanced: qualityRank = 2
                default: qualityRank = 1
                }
            } else {
                qualityRank = voice.quality == .enhanced ? 2 : 1
            }
            let isFemale: Bool
            if #available(iOS 17.0, macOS 14.0, *) {
                isFemale = voice.gender == .female
            } else {
                isFemale = false
            }
            return OfflineVoiceDescriptor(
                name: voice.name,
                identifier: voice.identifier,
                language: voice.language,
                qualityRank: qualityRank,
                isFemale: isFemale
            )
        }

        if let picked = Self.selectBestOfflineVoice(from: descriptors),
           let matched = installedVoices.first(where: { $0.identifier == picked.identifier }) {
            return matched
        }
        return nil
    }

    private func refreshDiagnosticsSnapshot(
        recognizer: SFSpeechRecognizer?,
        sttModeOverride: String? = nil,
        sttLimitReasonOverride: String? = nil
    ) {
        let isSim: Bool = {
            #if targetEnvironment(simulator)
            return true
            #else
            return false
            #endif
        }()
        let supported = recognizer?.supportsOnDeviceRecognition ?? false
        let available = recognizer?.isAvailable ?? false
        let authStr: String = {
            switch SFSpeechRecognizer.authorizationStatus() {
            case .authorized: return "authorized"
            case .denied: return "denied"
            case .restricted: return "restricted"
            case .notDetermined: return "not_determined"
            @unknown default: return "unknown"
            }
        }()
        let micPermStr: String = {
            #if os(iOS)
            if #available(iOS 17.0, *) {
                switch AVAudioApplication.shared.recordPermission {
                case .granted: return "granted"
                case .denied: return "denied"
                case .undetermined: return "undetermined"
                @unknown default: return "unknown"
                }
            } else {
                switch AVAudioSession.sharedInstance().recordPermission {
                case .granted: return "granted"
                case .denied: return "denied"
                case .undetermined: return "undetermined"
                @unknown default: return "unknown"
                }
            }
            #else
            return "not_applicable_macos"
            #endif
        }()
        let format = audioEngine?.inputNode.outputFormat(forBus: 0)
        let chCount = Int(format?.channelCount ?? 0)
        let sampleRate = format?.sampleRate ?? 0.0

        let languagePrefix = locale.language.languageCode?.identifier ?? "en"
        let localVoices = AVSpeechSynthesisVoice.speechVoices().filter {
            ($0.language.hasPrefix(languagePrefix) || $0.language.hasPrefix("en"))
                && !Self.isNoveltyOrExcludedVoice(name: $0.name, identifier: $0.identifier)
        }
        let selected = selectLocalVoice(for: locale)
        let qualityLabel: String = {
            guard let selected else { return "none" }
            if #available(iOS 16.0, macOS 13.0, *) {
                switch selected.quality {
                case .premium: return "premium"
                case .enhanced: return "enhanced"
                default: return "default"
                }
            }
            return selected.quality == .enhanced ? "enhanced" : "default"
        }()

        let resolvedSttMode = sttModeOverride ?? (
            supported ? "on_device_os_stt" : (shouldFocusComposer ? "composer_and_chips_fallback" : "local_pcm_16k_only")
        )
        let resolvedLimit: String? = sttLimitReasonOverride ?? (
            supported ? nil : (
                isSim
                    ? "ios_simulator_lacks_offline_sf_speech_recognizer_assets"
                    : "on_device_speech_recognition_unavailable"
            )
        )
        let ttsStatus = selected != nil
            ? (capabilityDiagnostics.ttsBufferRenderedFrameCount > 0 ? "buffer_verified" : "ready_offline")
            : "unavailable_no_voice"

        capabilityDiagnostics = VoiceCapabilityDiagnostics(
            isSimulator: isSim,
            localeIdentifier: locale.identifier,
            speechRecognizerPresent: recognizer != nil,
            speechRecognizerAvailable: available,
            supportsOnDeviceRecognition: supported,
            speechAuthorizationStatus: authStr,
            microphonePermissionStatus: micPermStr,
            audioInputChannelCount: chCount,
            audioInputSampleRate: sampleRate,
            sttMode: resolvedSttMode,
            sttLimitReason: resolvedLimit,
            ttsLocalVoiceCount: localVoices.count,
            selectedTtsVoiceIdentifier: selected?.identifier,
            selectedTtsVoiceName: selected?.name,
            selectedTtsVoiceQuality: qualityLabel,
            ttsLastStatus: ttsStatus,
            ttsStartedUtteranceCount: capabilityDiagnostics.ttsStartedUtteranceCount,
            ttsFinishedUtteranceCount: capabilityDiagnostics.ttsFinishedUtteranceCount,
            ttsVisemeCallbackCount: capabilityDiagnostics.ttsVisemeCallbackCount,
            ttsBufferRenderedFrameCount: capabilityDiagnostics.ttsBufferRenderedFrameCount
        )
    }

    private func updatedDiagnostics(ttsLastStatus: String) -> VoiceCapabilityDiagnostics {
        Self.withTtsStatus(capabilityDiagnostics, status: ttsLastStatus)
    }

    private nonisolated static func withTtsStatus(
        _ diag: VoiceCapabilityDiagnostics,
        status: String
    ) -> VoiceCapabilityDiagnostics {
        VoiceCapabilityDiagnostics(
            isSimulator: diag.isSimulator,
            localeIdentifier: diag.localeIdentifier,
            speechRecognizerPresent: diag.speechRecognizerPresent,
            speechRecognizerAvailable: diag.speechRecognizerAvailable,
            supportsOnDeviceRecognition: diag.supportsOnDeviceRecognition,
            speechAuthorizationStatus: diag.speechAuthorizationStatus,
            microphonePermissionStatus: diag.microphonePermissionStatus,
            audioInputChannelCount: diag.audioInputChannelCount,
            audioInputSampleRate: diag.audioInputSampleRate,
            sttMode: diag.sttMode,
            sttLimitReason: diag.sttLimitReason,
            ttsLocalVoiceCount: diag.ttsLocalVoiceCount,
            selectedTtsVoiceIdentifier: diag.selectedTtsVoiceIdentifier,
            selectedTtsVoiceName: diag.selectedTtsVoiceName,
            selectedTtsVoiceQuality: diag.selectedTtsVoiceQuality,
            ttsLastStatus: status,
            ttsStartedUtteranceCount: diag.ttsStartedUtteranceCount,
            ttsFinishedUtteranceCount: diag.ttsFinishedUtteranceCount,
            ttsVisemeCallbackCount: diag.ttsVisemeCallbackCount,
            ttsBufferRenderedFrameCount: diag.ttsBufferRenderedFrameCount
        )
    }

    private nonisolated static func initialDiagnostics(locale: Locale) -> VoiceCapabilityDiagnostics {
        let isSim: Bool = {
            #if targetEnvironment(simulator)
            return true
            #else
            return false
            #endif
        }()
        return VoiceCapabilityDiagnostics(
            isSimulator: isSim,
            localeIdentifier: locale.identifier,
            speechRecognizerPresent: false,
            speechRecognizerAvailable: false,
            supportsOnDeviceRecognition: false,
            speechAuthorizationStatus: "not_determined",
            microphonePermissionStatus: "unknown",
            audioInputChannelCount: 0,
            audioInputSampleRate: 0.0,
            sttMode: "local_pcm_16k_only",
            sttLimitReason: nil,
            ttsLocalVoiceCount: 0,
            selectedTtsVoiceIdentifier: nil,
            selectedTtsVoiceName: nil,
            selectedTtsVoiceQuality: "none",
            ttsLastStatus: "initializing",
            ttsStartedUtteranceCount: 0,
            ttsFinishedUtteranceCount: 0,
            ttsVisemeCallbackCount: 0,
            ttsBufferRenderedFrameCount: 0
        )
    }

    private func requestMicrophonePermissionOnly() async -> Bool {
        await permissionProvider.requestMicOnly()
    }

    private func requestSpeechAndMicrophonePermissions() async -> Bool {
        await permissionProvider.requestSpeechAndMic()
    }

    private func deactivateAudioSession() {
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        #endif
        isAudioSessionActive = false
        audioSessionDeactivationCount &+= 1
    }

    private func beginLocalPcmPreviewCapture(
        mode: VoiceCaptureMode,
        expectedGeneration: UInt64
    ) {
        guard !Task.isCancelled,
              captureGeneration == expectedGeneration,
              currentIntent == .listeningRequested,
              isSceneActiveForeground
        else {
            deactivateAudioSession()
            return
        }

        tearDownAudioCapture()

        #if os(iOS)
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .measurement, options: [.duckOthers, .defaultToSpeaker])
            try session.setActive(true, options: .notifyOthersOnDeactivation)
            isAudioSessionActive = true
        } catch {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
            return
        }
        #else
        isAudioSessionActive = true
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
                guard let self,
                      self.captureGeneration == expectedGeneration,
                      self.currentIntent == .listeningRequested,
                      self.isSceneActiveForeground,
                      case .listening = self.state
                else {
                    return
                }
                self.appendCapturedPcm16kHz(pcm16k)
                self.audioLevel = spectrum.rms
                self.audioBands = spectrum.bands
            }
        }
        hasInstalledAudioTap = true

        engine.prepare()
        do {
            try engine.start()
            audioEngineStartCount &+= 1
            SelfwareVoiceOverAnnouncer.announce("Microphone listening on device.")
        } catch {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
        }
    }

    private func beginOnDeviceAudioCapture(
        recognizer: SFSpeechRecognizer,
        mode: VoiceCaptureMode,
        seedPrompt: String?,
        expectedGeneration: UInt64
    ) {
        guard !Task.isCancelled,
              captureGeneration == expectedGeneration,
              currentIntent == .listeningRequested,
              isSceneActiveForeground
        else {
            deactivateAudioSession()
            return
        }

        tearDownAudioCapture()

        #if os(iOS)
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .measurement, options: [.duckOthers, .defaultToSpeaker])
            try session.setActive(true, options: .notifyOthersOnDeactivation)
            isAudioSessionActive = true
        } catch {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
            return
        }
        #else
        isAudioSessionActive = true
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
                guard let self,
                      self.captureGeneration == expectedGeneration,
                      self.currentIntent == .listeningRequested,
                      self.isSceneActiveForeground,
                      case .listening = self.state
                else {
                    return
                }
                self.appendCapturedPcm16kHz(pcm16k)
                self.audioLevel = spectrum.rms
                self.audioBands = spectrum.bands
            }
        }
        hasInstalledAudioTap = true

        engine.prepare()
        do {
            try engine.start()
            audioEngineStartCount &+= 1
            SelfwareVoiceOverAnnouncer.announce("Microphone listening on device.")
        } catch {
            openComposerFallback(mode: mode, hint: Self.missingAudioInputHint)
            return
        }

        recognitionTask = recognizer.recognitionTask(with: request) { [weak self] result, error in
            Task { @MainActor [weak self] in
                guard let self,
                      self.captureGeneration == expectedGeneration,
                      self.currentIntent == .listeningRequested,
                      self.isSceneActiveForeground
                else {
                    return
                }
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
                    // honest 16 kHz local PCM preview instead of ever using cloud servers — ONLY if generation & intent still match!
                    let nsError = error as NSError
                    self.tearDownAudioCapture()
                    if nsError.localizedDescription.lowercased().contains("on-device") {
                        self.onDeviceRecognitionSupported = false
                        self.beginLocalPcmPreviewCapture(mode: mode, expectedGeneration: expectedGeneration)
                    } else if case .listening = self.state {
                        self.currentIntent = .idle
                        self.state = .error(message: "On-device speech recognition stopped: \(error.localizedDescription)")
                    }
                }
            }
        }
    }

    private func scheduleHandsFreeAutoCommit() {
        silenceCommitTask?.cancel()
        let scheduledGen = captureGeneration
        silenceCommitTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(1400))
            guard !Task.isCancelled else { return }
            await MainActor.run {
                guard let self,
                      self.captureGeneration == scheduledGen,
                      self.currentIntent == .listeningRequested,
                      self.isSceneActiveForeground,
                      case .listening(.handsFree, _) = self.state,
                      !self.isLocalPcmOnly
                else {
                    return
                }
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
        deactivateAudioSession()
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
    @MainActor
    public func handleSpeechUtteranceDidStart(_ utterance: AVSpeechUtterance) {
        let id = ObjectIdentifier(utterance)
        guard let recordedGen = utteranceGenerationById[id], recordedGen == speechGeneration else {
            return
        }
        speakingTranscript = utterance.speechString
        capabilityDiagnostics.ttsStartedUtteranceCount += 1
    }

    @MainActor
    public func handleSpeechUtteranceWillSpeakRange(
        _ characterRange: NSRange,
        utterance: AVSpeechUtterance
    ) {
        let id = ObjectIdentifier(utterance)
        guard let recordedGen = utteranceGenerationById[id], recordedGen == speechGeneration else {
            return
        }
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
        speakingTranscript = fullText
        capabilityDiagnostics.ttsVisemeCallbackCount += 1
        animateVisemes(forSpokenWord: wordSlice, estimatedDurationMs: estimatedDurationMs)
    }

    @MainActor
    public func handleSpeechUtteranceDidFinish(_ utterance: AVSpeechUtterance) {
        let finishedId = ObjectIdentifier(utterance)
        guard let recordedGen = utteranceGenerationById.removeValue(forKey: finishedId),
              recordedGen == speechGeneration
        else {
            // Superseded utterance from an older `speechGeneration`: ignore so newer `.speaking` is preserved!
            return
        }
        activeSpeechBatchIds.remove(finishedId)
        capabilityDiagnostics.ttsFinishedUtteranceCount += 1
        if finishedId == finalUtteranceId || activeSpeechBatchIds.isEmpty {
            finalUtteranceId = nil
            activeSpeechBatchIds.removeAll(keepingCapacity: true)
            utteranceGenerationById.removeAll(keepingCapacity: true)
            resetSpeechVisemes()
            if case .speaking = state {
                state = .idle
            }
        }
    }

    @MainActor
    public func handleSpeechUtteranceDidCancel(_ utterance: AVSpeechUtterance) {
        let cancelledId = ObjectIdentifier(utterance)
        guard let recordedGen = utteranceGenerationById.removeValue(forKey: cancelledId),
              recordedGen == speechGeneration
        else {
            // Superseded utterance cancelled when newer utterance started: never reset newer `.speaking` state!
            return
        }
        activeSpeechBatchIds.remove(cancelledId)
        if cancelledId == finalUtteranceId || activeSpeechBatchIds.isEmpty {
            finalUtteranceId = nil
            activeSpeechBatchIds.removeAll(keepingCapacity: true)
            utteranceGenerationById.removeAll(keepingCapacity: true)
            resetSpeechVisemes()
            if case .speaking = state {
                state = .idle
            }
        }
    }

    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        didStart utterance: AVSpeechUtterance
    ) {
        Task { @MainActor [weak self] in
            self?.handleSpeechUtteranceDidStart(utterance)
        }
    }

    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        willSpeakRangeOfSpeechString characterRange: NSRange,
        utterance: AVSpeechUtterance
    ) {
        Task { @MainActor [weak self] in
            self?.handleSpeechUtteranceWillSpeakRange(characterRange, utterance: utterance)
        }
    }

    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        didFinish utterance: AVSpeechUtterance
    ) {
        Task { @MainActor [weak self] in
            self?.handleSpeechUtteranceDidFinish(utterance)
        }
    }

    nonisolated public func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        didCancel utterance: AVSpeechUtterance
    ) {
        Task { @MainActor [weak self] in
            self?.handleSpeechUtteranceDidCancel(utterance)
        }
    }
}
