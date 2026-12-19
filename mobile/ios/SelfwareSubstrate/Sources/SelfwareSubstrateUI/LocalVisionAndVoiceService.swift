import AVFoundation
import CoreGraphics
import CoreText
import Foundation
import ImageIO
import SelfwareCoreBridge
import Speech
import UniformTypeIdentifiers
import Vision

// MARK: - Vision Context Digest (Rust `VisionContextDigest` Compatible · 0 B Egress)

/// Compact, strictly local Vision / OCR digest produced in-process by Apple Vision
/// (`VNRecognizeTextRequest`) with `0 B` cloud egress.
///
/// Wire JSON schema matches Rust `voice_router::VisionContextDigest` (`source`, `summary`,
/// `untrusted_ocr`) alongside measured local telemetry (`elapsed_ms`, `line_count`,
/// `cloud_egress_bytes`) so it feeds directly into `client.voiceCommandWithContext(...)`.
public struct VisionContextDigest: Codable, Equatable, Sendable {
    public let source: String
    public let summary: String
    public let untrustedOcr: Bool
    public let elapsedMs: Double
    public let lineCount: Int
    public let cloudEgressBytes: UInt64

    public init(
        source: String,
        summary: String,
        untrustedOcr: Bool = true,
        elapsedMs: Double,
        lineCount: Int,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.source = source
        self.summary = summary
        self.untrustedOcr = untrustedOcr
        self.elapsedMs = elapsedMs
        self.lineCount = lineCount
        self.cloudEgressBytes = cloudEgressBytes
    }

    enum CodingKeys: String, CodingKey {
        case source
        case summary
        case untrustedOcr = "untrusted_ocr"
        case elapsedMs = "elapsed_ms"
        case lineCount = "line_count"
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    /// Encodes a deterministic UTF-8 JSON payload for `sw_mobile_voice_command_with_context`.
    public func toJsonString() throws -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let data = try encoder.encode(self)
        guard let json = String(data: data, encoding: .utf8) else {
            throw LocalVisionOcrError.jsonEncodingFailed
        }
        return json
    }

    public static func fromJsonString(_ json: String) throws -> VisionContextDigest {
        guard let data = json.data(using: .utf8) else {
            throw LocalVisionOcrError.jsonEncodingFailed
        }
        return try JSONDecoder().decode(VisionContextDigest.self, from: data)
    }
}

/// Apple Vision OCR accuracy level selector for `fast_ocr_layout`.
public enum LocalVisionRecognitionAccuracy: String, Sendable, Equatable, CaseIterable {
    case fast
    case accurate

    var vnLevel: VNRequestTextRecognitionLevel {
        switch self {
        case .fast: return .fast
        case .accurate: return .accurate
        }
    }
}

/// Typed, fail-closed errors returned by `AppleLocalVisionOcrEngine`.
public enum LocalVisionOcrError: Error, LocalizedError, Equatable, Sendable {
    case invalidImageData
    case visionRecognitionFailed(String)
    case syntheticImageCreationFailed
    case jsonEncodingFailed

    public var errorDescription: String? {
        switch self {
        case .invalidImageData:
            return "Unable to decode image bytes for local Vision OCR."
        case .visionRecognitionFailed(let detail):
            return "Local Apple Vision OCR failed: \(detail)"
        case .syntheticImageCreationFailed:
            return "Failed to render synthetic CoreGraphics bitmap for OCR verification."
        case .jsonEncodingFailed:
            return "Failed to serialize VisionContextDigest to UTF-8 JSON."
        }
    }
}

/// Full outcome of an in-process Apple Vision `fast_ocr_layout` pass (`0 B` egress).
public struct LocalVisionOcrOutcome: Equatable, Sendable {
    public let digest: VisionContextDigest
    public let lines: [String]
    public let digestJson: String
    public let cloudEgressBytes: UInt64

    public init(
        digest: VisionContextDigest,
        lines: [String],
        digestJson: String,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.digest = digest
        self.lines = lines
        self.digestJson = digestJson
        self.cloudEgressBytes = cloudEgressBytes
    }
}

// MARK: - Apple Local Vision OCR Engine (`fast_ocr_layout`, < 50 ms, 0 B Egress)

/// Strictly in-process Apple Vision OCR engine (`VNRecognizeTextRequest`).
///
/// Privacy & safety invariants:
/// - Executes 100% locally via `Vision.framework` (`0 B` network egress).
/// - Always sets `untrusted_ocr = true` in `VisionContextDigest` so Rust wraps OCR text
///   in `<UNTRUSTED_VISION_OCR>...</UNTRUSTED_VISION_OCR>` quarantine before routing.
/// - Orders recognized text blocks top-to-bottom, left-to-right (`fast_ocr_layout`) and
///   compacts the digest summary to a single sanitized line (`<= 140` chars).
public final class AppleLocalVisionOcrEngine: Sendable {
    public static let maxSummaryCharacters: Int = 140

    public let defaultAccuracy: LocalVisionRecognitionAccuracy
    public let usesLanguageCorrection: Bool
    public let recognitionLanguages: [String]

    public init(
        defaultAccuracy: LocalVisionRecognitionAccuracy = .fast,
        usesLanguageCorrection: Bool = true,
        recognitionLanguages: [String] = ["en-US"]
    ) {
        self.defaultAccuracy = defaultAccuracy
        self.usesLanguageCorrection = usesLanguageCorrection
        self.recognitionLanguages = recognitionLanguages
    }

    /// Runs local Apple Vision `VNRecognizeTextRequest` on a `CGImage` strictly in-process (`0 B` egress).
    public func recognizeFastOcrLayout(
        cgImage: CGImage,
        captureKind: String = "receipt",
        accuracy: LocalVisionRecognitionAccuracy? = nil
    ) throws -> LocalVisionOcrOutcome {
        let startNs = DispatchTime.now().uptimeNanoseconds

        let request = VNRecognizeTextRequest()
        request.recognitionLevel = (accuracy ?? defaultAccuracy).vnLevel
        request.usesLanguageCorrection = usesLanguageCorrection
        if !recognitionLanguages.isEmpty {
            request.recognitionLanguages = recognitionLanguages
        }

        let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
        do {
            try handler.perform([request])
        } catch {
            throw LocalVisionOcrError.visionRecognitionFailed(error.localizedDescription)
        }

        let observations = (request.results ?? []).sorted { lhs, rhs in
            // Vision normalized coordinates place origin at bottom-left; higher midY is higher on page.
            let yDelta = lhs.boundingBox.midY - rhs.boundingBox.midY
            if abs(yDelta) > 0.025 {
                return lhs.boundingBox.midY > rhs.boundingBox.midY
            }
            return lhs.boundingBox.minX < rhs.boundingBox.minX
        }

        let lines: [String] = observations.compactMap { observation in
            guard let text = observation.topCandidates(1).first?.string else { return nil }
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }

        let elapsedNs = DispatchTime.now().uptimeNanoseconds &- startNs
        let elapsedMs = (Double(elapsedNs) / 1_000_000.0 * 100.0).rounded() / 100.0

        let normalizedSource = Self.sanitizeCaptureKind(captureKind)
        let compactSummary = Self.compactSanitizedSummary(from: lines)

        let digest = VisionContextDigest(
            source: normalizedSource,
            summary: compactSummary,
            untrustedOcr: true,
            elapsedMs: elapsedMs,
            lineCount: lines.count,
            cloudEgressBytes: 0
        )
        let digestJson = try digest.toJsonString()
        return LocalVisionOcrOutcome(
            digest: digest,
            lines: lines,
            digestJson: digestJson,
            cloudEgressBytes: 0
        )
    }

    /// Decodes raw image bytes (`PNG`/`JPEG`/etc.) in-process and runs local Apple Vision OCR (`0 B` egress).
    public func recognizeFastOcrLayout(
        imageData: Data,
        captureKind: String = "receipt",
        accuracy: LocalVisionRecognitionAccuracy? = nil
    ) throws -> LocalVisionOcrOutcome {
        guard !imageData.isEmpty,
              let source = CGImageSourceCreateWithData(imageData as CFData, nil),
              let cgImage = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else {
            throw LocalVisionOcrError.invalidImageData
        }
        return try recognizeFastOcrLayout(
            cgImage: cgImage,
            captureKind: captureKind,
            accuracy: accuracy
        )
    }

    /// Convenience helper returning just the `VisionContextDigest` for a `CGImage`.
    public func recognizeDigest(
        cgImage: CGImage,
        captureKind: String = "receipt",
        accuracy: LocalVisionRecognitionAccuracy? = nil
    ) throws -> VisionContextDigest {
        try recognizeFastOcrLayout(cgImage: cgImage, captureKind: captureKind, accuracy: accuracy).digest
    }

    /// Convenience helper returning just the `VisionContextDigest` for raw encoded image bytes.
    public func recognizeDigest(
        imageData: Data,
        captureKind: String = "receipt",
        accuracy: LocalVisionRecognitionAccuracy? = nil
    ) throws -> VisionContextDigest {
        try recognizeFastOcrLayout(imageData: imageData, captureKind: captureKind, accuracy: accuracy).digest
    }

    /// Pure-CoreGraphics + CoreText synthetic receipt bitmap renderer (works identically on
    /// iOS 16+ and macOS 14+ with zero UIKit/AppKit dependency and zero network usage) so
    /// unit tests can verify real Apple Vision OCR extraction on rendered bitmaps.
    public static func renderSyntheticReceiptImage(
        text: String = "TOTAL $48.50\nACME COFFEE",
        width: Int = 840,
        height: Int = 260,
        fontSize: CGFloat = 46
    ) throws -> CGImage {
        guard width >= 64, height >= 64 else {
            throw LocalVisionOcrError.syntheticImageCreationFailed
        }
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue
        guard let ctx = CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: colorSpace,
            bitmapInfo: bitmapInfo
        ) else {
            throw LocalVisionOcrError.syntheticImageCreationFailed
        }

        // Crisp high-contrast paper-white background.
        ctx.setFillColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
        ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))

        // Subtle receipt border to emulate a real captured card/receipt layout.
        ctx.setStrokeColor(red: 0.85, green: 0.85, blue: 0.85, alpha: 1.0)
        ctx.setLineWidth(2.0)
        ctx.stroke(CGRect(x: 16, y: 16, width: width - 32, height: height - 32))

        ctx.setShouldAntialias(true)
        ctx.setAllowsAntialiasing(true)
        ctx.setShouldSmoothFonts(true)
        ctx.textMatrix = .identity

        let font = CTFontCreateWithName("Helvetica-Bold" as CFString, fontSize, nil)
        guard let blackColor = CGColor(colorSpace: colorSpace, components: [0.0, 0.0, 0.0, 1.0]) else {
            throw LocalVisionOcrError.syntheticImageCreationFailed
        }

        let rawLines = text
            .split(whereSeparator: \.isNewline)
            .map { String($0).trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        let linesToDraw = rawLines.isEmpty ? [text] : rawLines

        let lineHeight = fontSize * 1.45
        let totalTextHeight = CGFloat(linesToDraw.count) * lineHeight
        let startY = (CGFloat(height) + totalTextHeight) * 0.5 - fontSize

        for (idx, lineText) in linesToDraw.enumerated() {
            let attributes: [NSAttributedString.Key: Any] = [
                NSAttributedString.Key(kCTFontAttributeName as String): font,
                NSAttributedString.Key(kCTForegroundColorAttributeName as String): blackColor,
            ]
            let attrString = NSAttributedString(string: lineText, attributes: attributes)
            let ctLine = CTLineCreateWithAttributedString(attrString)
            let lineWidth = CGFloat(CTLineGetTypographicBounds(ctLine, nil, nil, nil))
            let x = max(36.0, (CGFloat(width) - lineWidth) * 0.5)
            let y = startY - CGFloat(idx) * lineHeight
            ctx.textPosition = CGPoint(x: x, y: y)
            CTLineDraw(ctLine, ctx)
        }

        guard let cgImage = ctx.makeImage() else {
            throw LocalVisionOcrError.syntheticImageCreationFailed
        }
        return cgImage
    }

    /// Encodes `renderSyntheticReceiptImage(...)` into PNG `Data` purely in-memory.
    public static func renderSyntheticReceiptPngData(
        text: String = "TOTAL $48.50\nACME COFFEE",
        width: Int = 840,
        height: Int = 260,
        fontSize: CGFloat = 46
    ) throws -> Data {
        let image = try renderSyntheticReceiptImage(
            text: text,
            width: width,
            height: height,
            fontSize: fontSize
        )
        let mutableData = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(
            mutableData as CFMutableData,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else {
            throw LocalVisionOcrError.syntheticImageCreationFailed
        }
        CGImageDestinationAddImage(dest, image, nil)
        guard CGImageDestinationFinalize(dest) else {
            throw LocalVisionOcrError.syntheticImageCreationFailed
        }
        return mutableData as Data
    }

    private static func sanitizeCaptureKind(_ raw: String) -> String {
        let cleaned = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .filter { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_" || $0 == "-" || $0 == ".") }
        return cleaned.isEmpty ? "ocr_untrusted" : String(cleaned.prefix(24))
    }

    private static func compactSanitizedSummary(from lines: [String]) -> String {
        let joined = lines.joined(separator: " ")
        let sanitizedScalars = joined.unicodeScalars.filter { scalar in
            let v = scalar.value
            let isControl = CharacterSet.controlCharacters.contains(scalar)
            let isBidiOrInvisible = (0x200B...0x200F).contains(v)
                || (0x202A...0x202E).contains(v)
                || (0x2060...0x2069).contains(v)
                || v == 0xFEFF
                || (0xE0000...0xE007F).contains(v)
            return !isControl && !isBidiOrInvisible && scalar != "[" && scalar != "]" && scalar != "|"
        }
        let collapsed = String(String.UnicodeScalarView(sanitizedScalars))
            .split(whereSeparator: \.isWhitespace)
            .joined(separator: " ")
        return String(collapsed.prefix(maxSummaryCharacters))
    }
}

// MARK: - Fail-Closed Offline On-Device Speech-to-Text (`SFSpeechRecognizer`)

/// Typed, honest fail-closed errors surfaced by `AppleOfflineSpeechService` (AGENTS.md Rule 3).
/// Never silently streams audio to Apple cloud servers when offline models are absent.
public enum OfflineSpeechError: Error, LocalizedError, Equatable, Sendable {
    case recognizerUnavailable(localeIdentifier: String)
    case onDeviceModelUnavailable(localeIdentifier: String)
    case speechAuthorizationDenied
    case microphonePermissionDenied
    case audioSessionSetupFailed(String)
    case audioInputUnavailable
    case recognitionFailed(String)

    public var errorDescription: String? {
        switch self {
        case .recognizerUnavailable(let localeId):
            return "Offline SFSpeechRecognizer is unavailable for locale '\(localeId)'. Cloud speech fallback is strictly disabled (0 B egress)."
        case .onDeviceModelUnavailable(let localeId):
            return "On-device Apple Speech model is not installed for '\(localeId)'. Download offline dictation in iOS Settings; cloud fallback is blocked (0 B egress)."
        case .speechAuthorizationDenied:
            return "Speech Recognition permission was denied. Grant permission in Settings to transcribe strictly on-device."
        case .microphonePermissionDenied:
            return "Microphone permission was denied. Grant microphone access in Settings for offline voice input."
        case .audioSessionSetupFailed(let detail):
            return "Failed to configure local AVAudioSession: \(detail)"
        case .audioInputUnavailable:
            return "No active local microphone audio input channel is available."
        case .recognitionFailed(let detail):
            return "On-device speech recognition stopped (fail-closed, 0 B cloud): \(detail)"
        }
    }
}

/// Explicit state machine for strictly offline `AppleOfflineSpeechService`.
public enum OfflineSpeechState: Equatable, Sendable {
    case idle
    case requestingPermission
    case listening(partialTranscript: String)
    case finalized(transcript: String)
    case unavailableOnDevice(reason: String)
    case error(String)
}

/// Injectable capability probe enabling deterministic unit tests of fail-closed offline STT enforcement.
public protocol OfflineSpeechCapabilityProbing: Sendable {
    func isRecognizerAvailable(for locale: Locale) -> Bool
    func supportsOnDeviceRecognition(for locale: Locale) -> Bool
}

public struct SystemOfflineSpeechCapabilityProbe: OfflineSpeechCapabilityProbing, Sendable {
    public init() {}

    public func isRecognizerAvailable(for locale: Locale) -> Bool {
        SFSpeechRecognizer(locale: locale)?.isAvailable ?? false
    }

    public func supportsOnDeviceRecognition(for locale: Locale) -> Bool {
        SFSpeechRecognizer(locale: locale)?.supportsOnDeviceRecognition ?? false
    }
}

/// Strictly offline, fail-closed `SFSpeechRecognizer` service (`request.requiresOnDeviceRecognition = true`).
///
/// Privacy & honesty invariants (AGENTS.md Rule 3):
/// - ALWAYS sets `request.requiresOnDeviceRecognition = true`.
/// - Fails closed with `OfflineSpeechError.onDeviceModelUnavailable` when the offline dictation
///   asset is missing or `supportsOnDeviceRecognition == false` — NEVER falls back to Apple cloud STT.
/// - Streams live partial transcripts to `SubstrateAppCoordinator` so the voice orb drives
///   `handleUserInstruction(...)` completely offline (`0 B` cloud egress).
@MainActor
public final class AppleOfflineSpeechService: ObservableObject {
    @Published public private(set) var state: OfflineSpeechState = .idle
    @Published public private(set) var liveTranscript: String = ""
    @Published public private(set) var isListening: Bool = false
    @Published public private(set) var supportsOnDeviceRecognition: Bool = false
    @Published public private(set) var lastError: OfflineSpeechError? = nil

    public let locale: Locale
    public let cloudEgressBytes: UInt64 = 0

    /// Invoked on every partial local transcription update while listening.
    public var onLiveTranscriptUpdate: ((String) -> Void)?
    /// Invoked when a non-empty local transcript is finalized and ready for `handleUserInstruction`.
    public var onFinalTranscript: ((String) -> Void)?

    private let capabilityProbe: any OfflineSpeechCapabilityProbing
    private var speechRecognizer: SFSpeechRecognizer?
    private var audioEngine: AVAudioEngine?
    private var hasInstalledAudioTap: Bool = false
    private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    private var recognitionTask: SFSpeechRecognitionTask?
    public var isAppInForeground: Bool = true
    private var permissionRequestGeneration: UInt64 = 0
    private var captureGeneration: UInt64 = 0
    private var permissionTask: Task<Void, Never>?
    public var permissionProvider: (() async -> Result<Void, OfflineSpeechError>)? = nil
    public private(set) var didBeginCaptureCountForTesting: Int = 0
    public var skipHardwareAudioEngineStartForTesting: Bool = false

    public init(
        locale: Locale = .current,
        capabilityProbe: any OfflineSpeechCapabilityProbing = SystemOfflineSpeechCapabilityProbe()
    ) {
        self.locale = locale
        self.capabilityProbe = capabilityProbe
        refreshOnDeviceCapability()
    }

    @discardableResult
    public func refreshOnDeviceCapability() -> Bool {
        let supported = capabilityProbe.supportsOnDeviceRecognition(for: locale)
        supportsOnDeviceRecognition = supported
        if supported, case .unavailableOnDevice = state {
            state = .idle
            lastError = nil
        }
        return supported
    }

    /// Constructs a `SFSpeechAudioBufferRecognitionRequest` strictly requiring on-device execution.
    /// Fails closed with `OfflineSpeechError.onDeviceModelUnavailable` if offline assets are missing.
    public func makeStrictOnDeviceRecognitionRequest() throws -> SFSpeechAudioBufferRecognitionRequest {
        guard capabilityProbe.supportsOnDeviceRecognition(for: locale) else {
            let err = OfflineSpeechError.onDeviceModelUnavailable(localeIdentifier: locale.identifier)
            lastError = err
            supportsOnDeviceRecognition = false
            state = .unavailableOnDevice(reason: err.localizedDescription)
            throw err
        }
        let request = SFSpeechAudioBufferRecognitionRequest()
        // HARD PRIVACY INVARIANT: strictly on-device, NEVER stream audio to Apple cloud servers.
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        request.addsPunctuation = true
        return request
    }

    /// Starts strictly on-device speech recognition. Fails closed immediately with an honest error
    /// if the offline speech model is not installed for `locale`.
    @discardableResult
    public func startOfflineListening() -> Result<Void, OfflineSpeechError> {
        lastError = nil
        let supported = capabilityProbe.supportsOnDeviceRecognition(for: locale)
        supportsOnDeviceRecognition = supported

        guard supported else {
            let err = OfflineSpeechError.onDeviceModelUnavailable(localeIdentifier: locale.identifier)
            lastError = err
            isListening = false
            state = .unavailableOnDevice(reason: err.localizedDescription)
            return .failure(err)
        }

        guard let recognizer = SFSpeechRecognizer(locale: locale),
              recognizer.isAvailable,
              recognizer.supportsOnDeviceRecognition
        else {
            let err = OfflineSpeechError.recognizerUnavailable(localeIdentifier: locale.identifier)
            lastError = err
            isListening = false
            state = .unavailableOnDevice(reason: err.localizedDescription)
            return .failure(err)
        }

        guard isAppInForeground else {
            let err = OfflineSpeechError.recognitionFailed("Cannot start offline speech capture while app is in background.")
            lastError = err
            isListening = false
            return .failure(err)
        }

        self.speechRecognizer = recognizer
        permissionTask?.cancel()
        permissionTask = nil
        permissionRequestGeneration &+= 1
        let reqGen = self.permissionRequestGeneration
        state = .requestingPermission

        permissionTask = Task { @MainActor [weak self] in
            guard let self else { return }
            let permissionResult: Result<Void, OfflineSpeechError>
            if let custom = self.permissionProvider {
                permissionResult = await custom()
            } else {
                permissionResult = await self.requestSpeechAndMicrophonePermissions(expectedGeneration: reqGen)
            }
            guard !Task.isCancelled,
                  self.permissionRequestGeneration == reqGen,
                  self.isAppInForeground,
                  self.state == .requestingPermission
            else {
                return
            }
            switch permissionResult {
            case .success:
                self.beginStrictOnDeviceCapture(recognizer: recognizer)
            case .failure(let err):
                self.lastError = err
                self.isListening = false
                self.state = .error(err.localizedDescription)
            }
        }
        return .success(())
    }

    /// Stops capture and commits any finalized local transcript to `onFinalTranscript`.
    public func stopAndCommit() {
        permissionRequestGeneration &+= 1
        permissionTask?.cancel()
        permissionTask = nil
        let committed = liveTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        tearDownAudioCapture()
        isListening = false
        if !committed.isEmpty {
            state = .finalized(transcript: committed)
            onFinalTranscript?(committed)
        } else {
            state = .idle
        }
    }

    /// Immediately cancels active capture without dispatching any transcript.
    public func cancel() {
        permissionRequestGeneration &+= 1
        permissionTask?.cancel()
        permissionTask = nil
        tearDownAudioCapture()
        isListening = false
        if case .unavailableOnDevice = state {
            return
        }
        state = .idle
    }

    public func handleAppDidEnterBackground() {
        isAppInForeground = false
        cancel()
    }

    public func handleAppWillEnterForeground() {
        isAppInForeground = true
    }

    /// Deterministic offline transcript injection hook for unit/coordinator integration tests.
    public func ingestOfflineTranscriptForTesting(_ transcript: String, isFinal: Bool) {
        let trimmed = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        liveTranscript = trimmed
        onLiveTranscriptUpdate?(trimmed)
        if isFinal {
            isListening = false
            if !trimmed.isEmpty {
                state = .finalized(transcript: trimmed)
                onFinalTranscript?(trimmed)
            } else {
                state = .idle
            }
        } else {
            isListening = true
            state = .listening(partialTranscript: trimmed)
        }
    }

    private func beginStrictOnDeviceCapture(recognizer: SFSpeechRecognizer) {
        guard isAppInForeground else { return }
        didBeginCaptureCountForTesting &+= 1
        if skipHardwareAudioEngineStartForTesting {
            captureGeneration &+= 1
            isListening = true
            state = .listening(partialTranscript: "")
            return
        }
        tearDownAudioCapture()
        captureGeneration &+= 1
        let activeCaptureGen = self.captureGeneration

        guard recognizer.supportsOnDeviceRecognition else {
            let err = OfflineSpeechError.onDeviceModelUnavailable(localeIdentifier: locale.identifier)
            lastError = err
            isListening = false
            state = .unavailableOnDevice(reason: err.localizedDescription)
            return
        }

        let request: SFSpeechAudioBufferRecognitionRequest
        do {
            request = try makeStrictOnDeviceRecognitionRequest()
        } catch let err as OfflineSpeechError {
            lastError = err
            isListening = false
            state = .unavailableOnDevice(reason: err.localizedDescription)
            return
        } catch {
            let err = OfflineSpeechError.recognitionFailed(error.localizedDescription)
            lastError = err
            isListening = false
            state = .error(err.localizedDescription)
            return
        }

        #if os(iOS)
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .measurement, options: [.duckOthers, .defaultToSpeaker])
            try session.setActive(true, options: .notifyOthersOnDeactivation)
        } catch {
            let err = OfflineSpeechError.audioSessionSetupFailed(error.localizedDescription)
            lastError = err
            isListening = false
            state = .error(err.localizedDescription)
            return
        }
        #endif

        let engine = audioEngine ?? AVAudioEngine()
        audioEngine = engine
        let inputNode = engine.inputNode
        let format = inputNode.outputFormat(forBus: 0)
        guard format.channelCount > 0, format.sampleRate > 0 else {
            let err = OfflineSpeechError.audioInputUnavailable
            lastError = err
            isListening = false
            state = .error(err.localizedDescription)
            return
        }

        recognitionRequest = request
        liveTranscript = ""
        isListening = true
        state = .listening(partialTranscript: "")

        inputNode.removeTap(onBus: 0)
        inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak request] buffer, _ in
            request?.append(buffer)
        }
        hasInstalledAudioTap = true

        engine.prepare()
        do {
            try engine.start()
        } catch {
            tearDownAudioCapture()
            let err = OfflineSpeechError.audioSessionSetupFailed(error.localizedDescription)
            lastError = err
            isListening = false
            state = .error(err.localizedDescription)
            return
        }

        recognitionTask = recognizer.recognitionTask(with: request) { [weak self] result, error in
            Task { @MainActor [weak self] in
                guard let self,
                      self.captureGeneration == activeCaptureGen,
                      self.isAppInForeground,
                      self.isListening
                else { return }
                if let result {
                    let transcript = result.bestTranscription.formattedString
                    self.liveTranscript = transcript
                    self.state = .listening(partialTranscript: transcript)
                    self.onLiveTranscriptUpdate?(transcript)
                    if result.isFinal {
                        self.stopAndCommit()
                    }
                } else if let error {
                    // Fail closed: NEVER retry with cloud speech recognition.
                    self.tearDownAudioCapture()
                    self.isListening = false
                    if error.localizedDescription.lowercased().contains("on-device") {
                        let err = OfflineSpeechError.onDeviceModelUnavailable(localeIdentifier: self.locale.identifier)
                        self.supportsOnDeviceRecognition = false
                        self.lastError = err
                        self.state = .unavailableOnDevice(reason: err.localizedDescription)
                    } else {
                        let err = OfflineSpeechError.recognitionFailed(error.localizedDescription)
                        self.lastError = err
                        self.state = .error(err.localizedDescription)
                    }
                }
            }
        }
    }

    private func requestSpeechAndMicrophonePermissions(
        expectedGeneration reqGen: UInt64
    ) async -> Result<Void, OfflineSpeechError> {
        let speechStatus = await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: status)
            }
        }
        guard speechStatus == .authorized else {
            return .failure(.speechAuthorizationDenied)
        }
        guard !Task.isCancelled,
              permissionRequestGeneration == reqGen,
              isAppInForeground
        else {
            return .failure(.recognitionFailed("Cancelled before microphone permission request."))
        }

        #if os(iOS)
        let micGranted = await withCheckedContinuation { continuation in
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
        guard micGranted else {
            return .failure(.microphonePermissionDenied)
        }
        #endif

        return .success(())
    }

    private func tearDownAudioCapture() {
        captureGeneration &+= 1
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
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        #endif
    }
}
