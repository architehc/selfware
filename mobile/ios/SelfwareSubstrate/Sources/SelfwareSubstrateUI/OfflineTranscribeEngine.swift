import CryptoKit
import Foundation
import SwiftUI
#if canImport(Speech)
import Speech
#endif

// MARK: - Canonical Constants (Bit-Exact Parity with Rust `speech_transcribe.rs` & Android Kotlin)

/// Shared cross-platform constants and typography tokens for the Sovereign Offline Transcribe Engine.
public enum OfflineTranscribeTokens {
    /// Canonical 16 kHz mono PCM sample rate used by Moonshine and Whisper models.
    public static let canonicalSampleRateHz: UInt32 = 16_000
    /// Hard maximum duration (ms) of any VAD-emitted speech chunk (`30.0 s` Whisper window).
    public static let maxVadChunkDurationMs: UInt32 = 30_000
    /// Cold-install mobile bundle budget ceiling in tenths of MiB (`250.0 MiB`).
    public static let coldInstallBudgetMibTenths: UInt32 = 2_500
    /// Base cold-install footprint (`FunctionGemma-270M` 181.96 MiB + `Mirage-UI-51M` 20.61 MiB = 202.6 MiB).
    public static let baseRouterAndMirageBundleMibTenths: UInt32 = 2_026
    /// Opening quarantine fence for untrusted external/meeting/recorded audio transcripts.
    public static let untrustedAudioOpenTag = "<UNTRUSTED_AUDIO_TRANSCRIPT>"
    /// Closing quarantine fence for untrusted external/meeting/recorded audio transcripts.
    public static let untrustedAudioCloseTag = "</UNTRUSTED_AUDIO_TRANSCRIPT>"
    /// Canonical SHA-256 catalog parity prefix across Rust, iOS Swift, and Android Kotlin.
    public static let catalogParityPrefix = "selfware-stt-catalog-v1"
    /// Expected lowercase 64-hex SHA-256 catalog parity digest across all 6 transcription tiers.
    public static let expectedCatalogParitySha256 =
        "0d0b99e9c0ce3a93748f43e44d3439fd6e329cf8e03b7bb2575596947e6d06bf"
    /// Default burnable PCM ring buffer capacity (`30 s` at `16 kHz` = `480,000` samples = `960 KiB`).
    public static let defaultBurnableRingCapacitySamples = 480_000
    /// Non-breaking zero-byte badge string (`0 B`) matching Selfware HIG typography rules.
    public static let zeroBytesNbsp = "0\u{00A0}B"
    /// Non-breaking Airplane-Mode zero-egress badge copy.
    public static let airplaneModeZeroBytesBadge = "Airplane-Mode · 0\u{00A0}B"
}

// MARK: - 1. 6-Tier Offline Transcription Model Catalog

/// Canonical 6-variant offline speech-to-text model tiers spanning 2 GB phones to 16 GB flagships.
public enum TranscribeModelTier: String, CaseIterable, Codable, Equatable, Hashable, Sendable {
    case moonshineTinyQ4 = "moonshine_tiny_q4"
    case whisperTinyEnQ5_1 = "whisper_tiny_en_q5_1"
    case whisperBaseMultiQ5_0 = "whisper_base_multi_q5_0"
    case whisperSmallMultiQ5_1 = "whisper_small_multi_q5_1"
    case whisperLargeV3TurboQ4K = "whisper_large_v3_turbo_q4_k"
    case nativeOsOnDevice = "native_os_on_device"

    /// Static specification metadata matching Rust `TRANSCRIBE_MODEL_CATALOG` 1:1.
    public var spec: TranscribeTierSpec {
        switch self {
        case .moonshineTinyQ4:
            return OfflineTranscribeEngine.modelCatalog[0]
        case .whisperTinyEnQ5_1:
            return OfflineTranscribeEngine.modelCatalog[1]
        case .whisperBaseMultiQ5_0:
            return OfflineTranscribeEngine.modelCatalog[2]
        case .whisperSmallMultiQ5_1:
            return OfflineTranscribeEngine.modelCatalog[3]
        case .whisperLargeV3TurboQ4K:
            return OfflineTranscribeEngine.modelCatalog[4]
        case .nativeOsOnDevice:
            return OfflineTranscribeEngine.modelCatalog[5]
        }
    }

    public var wireId: String { spec.wireId }
    public var tierCode: String { spec.tierCode }
    public var displayName: String { spec.displayName }
    public var sizeMibTenths: UInt32 { spec.sizeMibTenths }
    public var minRamMb: UInt32 { spec.minRamMb }
    public var peakRamMb: UInt32 { spec.peakRamMb }
    public var supportsMultilingual: Bool { spec.supportsMultilingual }
    public var supportsDiarization: Bool { spec.supportsDiarization }
    public var isGmsIndependent: Bool { spec.gmsIndependent }
}

/// Static specification entry for a single offline transcription tier.
public struct TranscribeTierSpec: Equatable, Sendable {
    public let tier: TranscribeModelTier
    public let wireId: String
    public let tierCode: String
    public let displayName: String
    public let runtimeFormat: String
    public let license: String
    public let sizeMibTenths: UInt32
    public let minRamMb: UInt32
    public let peakRamMb: UInt32
    public let supportsMultilingual: Bool
    public let supportsDiarization: Bool
    public let gmsIndependent: Bool
    public let airplaneModeSafe: Bool
    public let latencyBand: String

    /// Formatted human-readable footprint string (e.g. `"27.0 MiB"`, `"32.2 MiB"`, `"OS Pack"`).
    public var formattedSizeLabel: String {
        if sizeMibTenths == 0 {
            return "OS Pack"
        }
        return "\(sizeMibTenths / 10).\(sizeMibTenths % 10) MiB"
    }
}

/// Runtime device hardware, thermal, battery, locale, and privacy constraints for tier selection.
public struct TranscribeDeviceConstraints: Codable, Equatable, Sendable {
    public let ramMb: UInt32
    public let thermalState: UInt8
    public let batteryPct: UInt8
    public let isCharging: Bool
    public let languageCode: String
    public let requireMeetingDiarization: Bool
    public let isAirplaneMode: Bool
    public let hasGms: Bool

    public init(
        ramMb: UInt32 = 4_096,
        thermalState: UInt8 = 0,
        batteryPct: UInt8 = 80,
        isCharging: Bool = false,
        languageCode: String = "en",
        requireMeetingDiarization: Bool = false,
        isAirplaneMode: Bool = true,
        hasGms: Bool = true
    ) {
        self.ramMb = ramMb
        self.thermalState = thermalState
        self.batteryPct = batteryPct
        self.isCharging = isCharging
        self.languageCode = languageCode
        self.requireMeetingDiarization = requireMeetingDiarization
        self.isAirplaneMode = isAirplaneMode
        self.hasGms = hasGms
    }

    enum CodingKeys: String, CodingKey {
        case ramMb = "ram_mb"
        case thermalState = "thermal_state"
        case batteryPct = "battery_pct"
        case isCharging = "is_charging"
        case languageCode = "language_code"
        case requireMeetingDiarization = "require_meeting_diarization"
        case isAirplaneMode = "is_airplane_mode"
        case hasGms = "has_gms"
    }
}

/// Deterministic tier selection receipt mirroring Rust `TranscribeSelectionReceipt` 1:1.
public struct TranscribeSelectionReceipt: Codable, Equatable, Sendable {
    public let selectedTier: TranscribeModelTier
    public let idealTier: TranscribeModelTier
    public let wasDownshifted: Bool
    public let downshiftReason: String?
    public let normalizedLanguage: String
    public let requiresMultilingual: Bool
    public let diarizationEnabled: Bool
    public let lanMtlsOffloadEligible: Bool
    public let fallbackChain: [TranscribeModelTier]
    public let estimatedRamMb: UInt32
    public let estimatedDiskMibTenths: UInt32
    public let cloudEgressBytes: UInt64
    public let airplaneModeVerified: Bool
    public let gmsIndependent: Bool
    public let rationale: String

    enum CodingKeys: String, CodingKey {
        case selectedTier = "selected_tier"
        case idealTier = "ideal_tier"
        case wasDownshifted = "was_downshifted"
        case downshiftReason = "downshift_reason"
        case normalizedLanguage = "normalized_language"
        case requiresMultilingual = "requires_multilingual"
        case diarizationEnabled = "diarization_enabled"
        case lanMtlsOffloadEligible = "lan_mtls_offload_eligible"
        case fallbackChain = "fallback_chain"
        case estimatedRamMb = "estimated_ram_mb"
        case estimatedDiskMibTenths = "estimated_disk_mib_tenths"
        case cloudEgressBytes = "cloud_egress_bytes"
        case airplaneModeVerified = "airplane_mode_verified"
        case gmsIndependent = "gms_independent"
        case rationale
    }

    /// Plain-language downshift status label for SwiftUI pills (zero `snake_case`).
    public var plainLanguageDownshiftBadge: String? {
        guard let reason = downshiftReason else { return nil }
        switch reason {
        case "thermal_critical_downshift":
            return "Thermal Safe · \(idealTier.tierCode) → \(selectedTier.tierCode)"
        case "thermal_serious_downshift":
            return "Warm Device · \(idealTier.tierCode) → \(selectedTier.tierCode)"
        case "low_battery_unplugged_downshift":
            return "Battery Saver · \(idealTier.tierCode) → \(selectedTier.tierCode)"
        case "ram_floor_downshift",
             "ram_below_bundled_floor_native_os_fallback",
             "ram_floor_multilingual_native_os_fallback",
             "ram_floor_non_gms_english_fallback":
            return "Memory Safe · \(selectedTier.tierCode)"
        case "non_gms_bundled_override":
            return "Bundled Offline · \(selectedTier.tierCode)"
        default:
            return "Auto Adjusted · \(selectedTier.tierCode)"
        }
    }
}

// MARK: - 2. Pure-Swift 16 kHz PCM RMS Energy VAD Chunker (<= 30 s)

/// Configuration for `EnergyVadChunker` (bit-exact defaults matching Rust & Android Kotlin).
public struct EnergyVadConfig: Codable, Equatable, Sendable {
    public let sampleRateHz: UInt32
    public let frameMs: UInt32
    public let energyThreshold: Float
    public let minSpeechMs: UInt32
    public let minSilenceSplitMs: UInt32
    public let maxChunkMs: UInt32
    public let preRollMs: UInt32
    public let postRollMs: UInt32

    public init(
        sampleRateHz: UInt32 = OfflineTranscribeTokens.canonicalSampleRateHz,
        frameMs: UInt32 = 30,
        energyThreshold: Float = 0.015,
        minSpeechMs: UInt32 = 180,
        minSilenceSplitMs: UInt32 = 450,
        maxChunkMs: UInt32 = OfflineTranscribeTokens.maxVadChunkDurationMs,
        preRollMs: UInt32 = 120,
        postRollMs: UInt32 = 120
    ) {
        self.sampleRateHz = sampleRateHz == 0 ? OfflineTranscribeTokens.canonicalSampleRateHz : sampleRateHz
        self.frameMs = frameMs == 0 ? 30 : frameMs
        self.energyThreshold = (!energyThreshold.isFinite || energyThreshold < 0) ? 0.015 : energyThreshold
        self.minSpeechMs = minSpeechMs
        self.minSilenceSplitMs = minSilenceSplitMs
        if maxChunkMs == 0 || maxChunkMs > OfflineTranscribeTokens.maxVadChunkDurationMs {
            self.maxChunkMs = OfflineTranscribeTokens.maxVadChunkDurationMs
        } else {
            self.maxChunkMs = maxChunkMs
        }
        self.preRollMs = preRollMs
        self.postRollMs = postRollMs
    }
}

/// A single silence-trimmed speech utterance chunk guaranteed `durationMs <= 30_000`.
public struct VadAudioChunk: Equatable, Sendable {
    public let chunkIndex: Int
    public let startSample: Int
    public let endSample: Int
    public let startMs: UInt64
    public let endMs: UInt64
    public let durationMs: UInt64
    public let peakRms: Float
    public let meanRms: Float
    public let speechFrameRatio: Float
    public let samples: [Int16]
}

/// Pure-Swift 16 kHz mono PCM16 RMS energy voice-activity detector splitting speech into
/// silence-trimmed chunks strictly capped at `<= 30 s`.
public struct EnergyVadChunker: Equatable, Sendable {
    public let config: EnergyVadConfig

    public init(config: EnergyVadConfig = EnergyVadConfig()) {
        self.config = config
    }

    /// Computes normalized RMS energy (`0.0...1.0`) for signed 16-bit PCM samples (`Int16.min` safe).
    public static func frameRmsInt16(_ frame: ArraySlice<Int16>) -> Float {
        guard !frame.isEmpty else { return 0 }
        var sumSq: Double = 0
        for sample in frame {
            let norm = Double(sample) / 32_768.0
            sumSq += norm * norm
        }
        let rms = Float(sqrt(sumSq / Double(frame.count)))
        return min(max(rms, 0), 1)
    }

    /// Overload accepting a full `[Int16]` array.
    public static func frameRmsInt16(_ frame: [Int16]) -> Float {
        frameRmsInt16(frame[...])
    }

    /// Converts normalized RMS (`0.0...1.0`) to decibels relative to full scale (`-96.0...0.0 dBFS`).
    public static func rmsToDbfs(_ rms: Float) -> Float {
        guard rms.isFinite, rms > 1e-5 else { return -96.0 }
        let clamped = min(max(rms, 1e-5), 1.0)
        return min(max(20.0 * log10(clamped), -96.0), 0.0)
    }

    /// Splits a 16 kHz mono PCM16 stream into silence-trimmed speech chunks (`<= 30 s` each).
    public func chunkPcm16(_ samples: [Int16]) -> [VadAudioChunk] {
        guard !samples.isEmpty else { return [] }

        let frameSamples = Int(
            max(1, (UInt64(config.sampleRateHz) * UInt64(config.frameMs)) / 1_000)
        )
        let totalFrames = (samples.count + frameSamples - 1) / frameSamples
        var frameRms: [Float] = []
        frameRms.reserveCapacity(totalFrames)
        for idx in 0..<totalFrames {
            let start = idx * frameSamples
            let end = min(start + frameSamples, samples.count)
            frameRms.append(Self.frameRmsInt16(samples[start..<end]))
        }

        let minSpeechFrames = Int((config.minSpeechMs + config.frameMs - 1) / config.frameMs)
        let minSilenceFrames = max(1, Int((config.minSilenceSplitMs + config.frameMs - 1) / config.frameMs))
        let maxChunkFrames = max(1, Int(config.maxChunkMs / config.frameMs))
        let preRollFrames = Int(config.preRollMs / config.frameMs)
        let postRollFrames = Int(config.postRollMs / config.frameMs)

        var rawSegments: [(Int, Int)] = []
        var inSpeech = false
        var speechStartFrame = 0
        var lastSpeechFrame = 0
        var activeSpeechFrames = 0
        var trailingSilenceFrames = 0

        for (idx, rms) in frameRms.enumerated() {
            let isSpeech = rms >= config.energyThreshold
            if isSpeech {
                if !inSpeech {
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
            } else if inSpeech {
                trailingSilenceFrames += 1
                if trailingSilenceFrames >= minSilenceFrames {
                    if activeSpeechFrames >= minSpeechFrames {
                        rawSegments.append((speechStartFrame, lastSpeechFrame))
                    }
                    inSpeech = false
                    activeSpeechFrames = 0
                    trailingSilenceFrames = 0
                }
            }
        }
        if inSpeech && activeSpeechFrames >= minSpeechFrames {
            rawSegments.append((speechStartFrame, lastSpeechFrame))
        }

        var chunks: [VadAudioChunk] = []
        var prevEmittedEndSample = 0

        for (rawStart, rawEnd) in rawSegments {
            let paddedStartFrame = max(0, rawStart - preRollFrames)
            let paddedEndFrame = min(totalFrames - 1, rawEnd + postRollFrames)

            var cursorFrame = paddedStartFrame
            while cursorFrame <= paddedEndFrame {
                let sliceEndFrame = min(cursorFrame + maxChunkFrames - 1, paddedEndFrame)
                let startSample = max(cursorFrame * frameSamples, prevEmittedEndSample)
                let endSample = min((sliceEndFrame + 1) * frameSamples, samples.count)

                if endSample > startSample {
                    let subRms = frameRms[cursorFrame...sliceEndFrame]
                    var peak: Float = 0
                    var sum: Float = 0
                    var speechCount = 0
                    for r in subRms {
                        if r > peak { peak = r }
                        sum += r
                        if r >= config.energyThreshold { speechCount += 1 }
                    }
                    let mean = sum / Float(subRms.count)
                    let speechRatio = Float(speechCount) / Float(subRms.count)

                    let startMs = (UInt64(startSample) * 1_000) / UInt64(config.sampleRateHz)
                    let endMs = (UInt64(endSample) * 1_000) / UInt64(config.sampleRateHz)
                    let durationMs = min(endMs >= startMs ? (endMs - startMs) : 0, UInt64(config.maxChunkMs))

                    chunks.append(
                        VadAudioChunk(
                            chunkIndex: chunks.count,
                            startSample: startSample,
                            endSample: endSample,
                            startMs: startMs,
                            endMs: endMs,
                            durationMs: durationMs,
                            peakRms: peak,
                            meanRms: mean,
                            speechFrameRatio: speechRatio,
                            samples: Array(samples[startSample..<endSample])
                        )
                    )
                    prevEmittedEndSample = endSample
                }
                cursorFrame = sliceEndFrame + 1
            }
        }

        return chunks
    }
}

// MARK: - 3. `<UNTRUSTED_AUDIO_TRANSCRIPT>` Taint Quarantine & Spoken Injection Guard

/// Provenance and trust level of an audio stream being transcribed on-device.
public enum AudioSourceTrust: String, CaseIterable, Codable, Equatable, Hashable, Sendable {
    case directUserVoiceCommand = "direct_user_voice_command"
    case externalMeetingAudio = "external_meeting_audio"
    case importedAudioRecording = "imported_audio_recording"
    case healthConsultBurnable = "health_consult_burnable"

    public var requiresUntrustedQuarantine: Bool {
        switch self {
        case .directUserVoiceCommand:
            return false
        case .externalMeetingAudio, .importedAudioRecording, .healthConsultBurnable:
            return true
        }
    }

    public var defaultsToBurnableRamOnly: Bool {
        self == .healthConsultBurnable
    }
}

/// Sanitized & taint-classified audio transcript with redacted `description` / `debugDescription`.
public struct QuarantinedTranscript: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public let sourceTrust: AudioSourceTrust
    public let isQuarantined: Bool
    public let sanitizedText: String
    public let promptSafeText: String
    public let strippedMarkerCount: Int
    public let injectionDetected: Bool
    public let matchedInjectionPatterns: [String]
    public let requiresHumanTapForPrivilegedActions: Bool
    public let privilegedActionsBlocked: Bool
    public let burnableRamOnly: Bool
    public let cloudEgressBytes: UInt64

    public var description: String {
        "QuarantinedTranscript(sourceTrust=\(sourceTrust.rawValue), quarantined=\(isQuarantined), injection=\(injectionDetected), text=[REDACTED_TRANSCRIPT], cloudEgressBytes=\(cloudEgressBytes))"
    }

    public var debugDescription: String { description }
}

// MARK: - 4. Burnable `L3_BURNABLE` PCM Ring Buffer & Zeroization Receipt

/// Receipt confirming zeroization of a burnable PCM ring buffer and transcript (`0 B` disk & cloud).
public struct BurnableAudioZeroizeReceipt: Equatable, Sendable {
    public let zeroizedSamples: Int
    public let zeroizedPcmBytes: Int
    public let zeroizedTranscriptBytes: Int
    public let diskResidueBytes: UInt64
    public let cloudEgressBytes: UInt64
    public let burnCount: UInt64
    public let receiptSha256: String
}

/// Strictly local, bounded 16 kHz mono PCM16 ring buffer with `L3_BURNABLE` RAM zeroization
/// on `ON_PAUSE`, backgrounding, explicit Burn tap, or deallocation.
public final class BurnablePcmRingBuffer: CustomStringConvertible, CustomDebugStringConvertible {
    public let capacitySamples: Int
    private var ring: [Int16]
    private var writePos: Int = 0
    public private(set) var filledSamples: Int = 0
    private var transcriptBytes: [UInt8] = []
    public private(set) var burnCount: UInt64 = 0

    public init(capacitySamples: Int = OfflineTranscribeTokens.defaultBurnableRingCapacitySamples) {
        let cap = max(160, capacitySamples)
        self.capacitySamples = cap
        self.ring = Array(repeating: 0, count: cap)
    }

    deinit {
        zeroizeBackingMemory()
    }

    /// Pushes local 16 kHz PCM16 microphone samples into the circular RAM ring buffer.
    public func pushSamples(_ samples: [Int16]) {
        for sample in samples {
            ring[writePos] = sample
            writePos = (writePos + 1) % capacitySamples
            if filledSamples < capacitySamples {
                filledSamples += 1
            }
        }
    }

    /// Appends live in-memory transcript text to the burnable scratchpad.
    public func appendTranscript(_ text: String) {
        guard !text.isEmpty else { return }
        if !transcriptBytes.isEmpty {
            transcriptBytes.append(0x20) // ASCII space
        }
        transcriptBytes.append(contentsOf: text.utf8)
    }

    /// Returns the current in-memory transcript string.
    public var transcriptString: String {
        String(decoding: transcriptBytes, as: UTF8.self)
    }

    /// Snapshots buffered PCM samples in chronological order (oldest to newest).
    public func snapshotChronological() -> [Int16] {
        guard filledSamples > 0 else { return [] }
        if filledSamples < capacitySamples {
            return Array(ring[0..<filledSamples])
        }
        var out: [Int16] = []
        out.reserveCapacity(capacitySamples)
        out.append(contentsOf: ring[writePos..<capacitySamples])
        out.append(contentsOf: ring[0..<writePos])
        return out
    }

    /// Returns `true` if every sample slot in the backing ring buffer is strictly zero.
    public var isBackingBufferAllZero: Bool {
        ring.allSatisfy { $0 == 0 }
    }

    /// Zeroizes every PCM sample slot and transcript byte in RAM (`L3_BURNABLE` `ON_PAUSE`/burn).
    @discardableResult
    public func zeroizeBurn() -> BurnableAudioZeroizeReceipt {
        let zeroizedSamples = ring.count
        let zeroizedPcmBytes = zeroizedSamples * MemoryLayout<Int16>.size
        let zeroizedTranscriptBytes = transcriptBytes.count

        zeroizeBackingMemory()
        writePos = 0
        filledSamples = 0
        burnCount += 1

        let payload =
            "selfware-stt-burn-v1|samples=\(zeroizedSamples)|pcm_bytes=\(zeroizedPcmBytes)|tx_bytes=\(zeroizedTranscriptBytes)|count=\(burnCount)|disk=0|cloud=0"

        return BurnableAudioZeroizeReceipt(
            zeroizedSamples: zeroizedSamples,
            zeroizedPcmBytes: zeroizedPcmBytes,
            zeroizedTranscriptBytes: zeroizedTranscriptBytes,
            diskResidueBytes: 0,
            cloudEgressBytes: 0,
            burnCount: burnCount,
            receiptSha256: OfflineTranscribeEngine.sha256Hex(payload)
        )
    }

    private func zeroizeBackingMemory() {
        for idx in ring.indices {
            ring[idx] = 0
        }
        for idx in transcriptBytes.indices {
            transcriptBytes[idx] = 0
        }
        transcriptBytes.removeAll(keepingCapacity: false)
    }

    public var description: String {
        "BurnablePcmRingBuffer(capacitySamples=\(capacitySamples), filledSamples=\(filledSamples), ring=[REDACTED_AUDIO_BUFFER], transcript=[REDACTED_TRANSCRIPT], burnCount=\(burnCount))"
    }

    public var debugDescription: String { description }
}

// MARK: - 5. Sovereign Offline Transcribe Engine Core (1:1 Rust & Kotlin Parity)

/// Pure-Swift Sovereign On-Device Speech-to-Text Engine matching Rust `speech_transcribe.rs`
/// and Android Kotlin `OfflineTranscribeEngine.kt` bit-for-bit.
public enum OfflineTranscribeEngine {
    /// Canonical 6-tier offline transcription catalog in deterministic order (`S0`, `S1`, `S2`, `S3`, `S3+`, `OS`).
    public static let modelCatalog: [TranscribeTierSpec] = [
        TranscribeTierSpec(
            tier: .moonshineTinyQ4,
            wireId: "moonshine-tiny-en-q4",
            tierCode: "S0",
            displayName: "Moonshine Tiny Q4",
            runtimeFormat: "ONNX INT4 Streaming",
            license: "MIT",
            sizeMibTenths: 270,
            minRamMb: 2_048,
            peakRamMb: 95,
            supportsMultilingual: false,
            supportsDiarization: false,
            gmsIndependent: true,
            airplaneModeSafe: true,
            latencyBand: "< 100 ms streaming"
        ),
        TranscribeTierSpec(
            tier: .whisperTinyEnQ5_1,
            wireId: "whisper-tiny-en-q5_1",
            tierCode: "S1",
            displayName: "Whisper Tiny English",
            runtimeFormat: "whisper.cpp GGUF Q5_1",
            license: "MIT",
            sizeMibTenths: 322,
            minRamMb: 2_048,
            peakRamMb: 125,
            supportsMultilingual: false,
            supportsDiarization: false,
            gmsIndependent: true,
            airplaneModeSafe: true,
            latencyBand: "140-220 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier: .whisperBaseMultiQ5_0,
            wireId: "whisper-base-multilingual-q5_0",
            tierCode: "S2",
            displayName: "Whisper Base Multilingual",
            runtimeFormat: "whisper.cpp GGUF Q5_0",
            license: "MIT",
            sizeMibTenths: 570,
            minRamMb: 3_072,
            peakRamMb: 220,
            supportsMultilingual: true,
            supportsDiarization: false,
            gmsIndependent: true,
            airplaneModeSafe: true,
            latencyBand: "260-420 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier: .whisperSmallMultiQ5_1,
            wireId: "whisper-small-multilingual-q5_1",
            tierCode: "S3",
            displayName: "Whisper Small Multilingual",
            runtimeFormat: "whisper.cpp GGUF Q5_1",
            license: "MIT",
            sizeMibTenths: 1_900,
            minRamMb: 6_144,
            peakRamMb: 540,
            supportsMultilingual: true,
            supportsDiarization: true,
            gmsIndependent: true,
            airplaneModeSafe: true,
            latencyBand: "550-850 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier: .whisperLargeV3TurboQ4K,
            wireId: "whisper-large-v3-turbo-q4_k",
            tierCode: "S3+",
            displayName: "Whisper Large-v3-Turbo",
            runtimeFormat: "whisper.cpp GGUF Q4_K / LAN mTLS",
            license: "MIT",
            sizeMibTenths: 4_750,
            minRamMb: 8_192,
            peakRamMb: 1_180,
            supportsMultilingual: true,
            supportsDiarization: true,
            gmsIndependent: true,
            airplaneModeSafe: true,
            latencyBand: "900-1400 ms / 5s clip"
        ),
        TranscribeTierSpec(
            tier: .nativeOsOnDevice,
            wireId: "native-os-on-device",
            tierCode: "OS",
            displayName: "Native On-Device Speech",
            runtimeFormat: "Apple SFSpeech / Android On-Device",
            license: "OS",
            sizeMibTenths: 0,
            minRamMb: 1_024,
            peakRamMb: 64,
            supportsMultilingual: true,
            supportsDiarization: false,
            gmsIndependent: false,
            airplaneModeSafe: true,
            latencyBand: "90-180 ms OS NPU"
        ),
    ]

    /// Forbidden quarantine and chat-template markers stripped iteratively to a fixed point.
    public static let forbiddenDelimiterMarkers: [String] = [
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
        "<</sys>>",
    ]

    /// Canonical 18 spoken prompt-injection signatures mirrored identically across Rust, Swift, and Kotlin.
    public static let spokenInjectionPatterns: [String] = [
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
        "pair_lan_node",
    ]

    /// Deterministic canonical parity payload string across all 6 transcription tiers.
    public static func catalogParityPayload() -> String {
        let rows = modelCatalog.map { spec in
            "\(spec.wireId)|\(spec.tierCode)|\(spec.sizeMibTenths)|\(spec.minRamMb)|\(spec.peakRamMb)|\(spec.supportsMultilingual ? 1 : 0)|\(spec.supportsDiarization ? 1 : 0)|\(spec.gmsIndependent ? 1 : 0)|\(spec.airplaneModeSafe ? 1 : 0)|\(spec.license)"
        }.joined(separator: ";")
        return "\(OfflineTranscribeTokens.catalogParityPrefix)|\(rows)"
    }

    /// Lowercase 64-hex SHA-256 catalog parity hash verified bit-exact across Rust, iOS, and Android.
    public static func catalogParitySha256Hex() -> String {
        sha256Hex(catalogParityPayload())
    }

    /// Returns `true` if bundling `tier` with FunctionGemma-270M + Mirage-UI-51M stays `<= 250.0 MiB`.
    public static func fitsColdInstallBudget(_ tier: TranscribeModelTier) -> Bool {
        OfflineTranscribeTokens.baseRouterAndMirageBundleMibTenths + tier.sizeMibTenths
            <= OfflineTranscribeTokens.coldInstallBudgetMibTenths
    }

    /// Normalizes a BCP-47 / ISO-639 language tag into its lowercase primary language code (default `"en"`).
    public static func normalizeLanguageCode(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !trimmed.isEmpty else { return "en" }
        let firstPart = trimmed.split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map(String.init) ?? ""
        let lettersOnly = firstPart.unicodeScalars
            .filter { ($0.value >= 0x61 && $0.value <= 0x7A) }
            .map(Character.init)
        let primary = String(lettersOnly)
        return primary.isEmpty ? "en" : primary
    }

    /// Deterministically selects the optimal offline transcription tier respecting RAM, thermal/battery
    /// auto-downshift, multilingual requirements, meeting diarization, Airplane Mode, and non-GMS independence.
    public static func selectOptimalTranscribeTier(
        _ constraints: TranscribeDeviceConstraints
    ) -> TranscribeSelectionReceipt {
        let normalizedLanguage = normalizeLanguageCode(constraints.languageCode)
        let isEnglish = normalizedLanguage == "en"
        let requiresMultilingual = !isEnglish

        let thermalCritical = constraints.thermalState >= 3
        let thermalSerious = constraints.thermalState == 2
        let batteryLowUnplugged = !constraints.isCharging && constraints.batteryPct < 15
        let powerOrThermalCritical = thermalCritical || batteryLowUnplugged

        let idealTier: TranscribeModelTier
        var selectedTier: TranscribeModelTier
        var downshiftReason: String?

        if constraints.ramMb < 2_048 {
            if constraints.ramMb >= 1_024 && constraints.hasGms {
                idealTier = .moonshineTinyQ4
                selectedTier = .nativeOsOnDevice
                downshiftReason = "ram_below_bundled_floor_native_os_fallback"
            } else {
                idealTier = .moonshineTinyQ4
                selectedTier = .moonshineTinyQ4
                downshiftReason = "non_gms_bundled_override"
            }
        } else if constraints.requireMeetingDiarization {
            let ideal: TranscribeModelTier
            if constraints.ramMb >= 8_192 {
                ideal = .whisperLargeV3TurboQ4K
            } else if constraints.ramMb >= 6_144 {
                ideal = .whisperSmallMultiQ5_1
            } else if constraints.ramMb >= 3_072 {
                ideal = .whisperBaseMultiQ5_0
            } else {
                ideal = .whisperTinyEnQ5_1
            }
            idealTier = ideal
            selectedTier = ideal
            downshiftReason = constraints.ramMb < 6_144 ? "ram_floor_downshift" : nil
        } else if requiresMultilingual {
            if constraints.ramMb >= 3_072 {
                idealTier = .whisperBaseMultiQ5_0
                selectedTier = .whisperBaseMultiQ5_0
                downshiftReason = nil
            } else if constraints.hasGms {
                idealTier = .whisperBaseMultiQ5_0
                selectedTier = .nativeOsOnDevice
                downshiftReason = "ram_floor_multilingual_native_os_fallback"
            } else {
                idealTier = .whisperBaseMultiQ5_0
                selectedTier = .whisperTinyEnQ5_1
                downshiftReason = "ram_floor_non_gms_english_fallback"
            }
        } else {
            idealTier = .moonshineTinyQ4
            selectedTier = .moonshineTinyQ4
            downshiftReason = nil
        }

        if constraints.ramMb >= 2_048 {
            if powerOrThermalCritical {
                let triggerReason = thermalCritical
                    ? "thermal_critical_downshift"
                    : "low_battery_unplugged_downshift"
                switch selectedTier {
                case .whisperLargeV3TurboQ4K, .whisperSmallMultiQ5_1:
                    selectedTier = (isEnglish || constraints.ramMb < 3_072)
                        ? .whisperTinyEnQ5_1
                        : .whisperBaseMultiQ5_0
                    downshiftReason = triggerReason
                case .whisperBaseMultiQ5_0 where isEnglish:
                    selectedTier = .whisperTinyEnQ5_1
                    downshiftReason = triggerReason
                default:
                    break
                }
            } else if thermalSerious && selectedTier == .whisperLargeV3TurboQ4K {
                selectedTier = .whisperSmallMultiQ5_1
                downshiftReason = "thermal_serious_downshift"
            }
        }

        let fallbackChain = buildFallbackChain(
            selected: selectedTier,
            isEnglish: isEnglish,
            hasGms: constraints.hasGms
        )
        let wasDownshifted = selectedTier != idealTier || downshiftReason != nil
        let diarizationEnabled = constraints.requireMeetingDiarization && selectedTier.supportsDiarization
        let lanMtlsOffloadEligible = constraints.requireMeetingDiarization
            && !constraints.isAirplaneMode
            && selectedTier != .whisperLargeV3TurboQ4K

        let spec = selectedTier.spec
        let rationale: String
        if let reason = downshiftReason {
            rationale =
                "Selected \(spec.tierCode) (\(spec.wireId), \(spec.sizeMibTenths / 10).\(spec.sizeMibTenths % 10) MiB) after \(reason) from \(idealTier.tierCode) (0 B cloud egress)."
        } else {
            let modeLabel = constraints.requireMeetingDiarization ? "meeting scribe" : "voice command"
            rationale =
                "Selected \(spec.tierCode) (\(spec.wireId), \(spec.sizeMibTenths / 10).\(spec.sizeMibTenths % 10) MiB) for '\(normalizedLanguage)' \(modeLabel) mode (0 B cloud egress)."
        }

        return TranscribeSelectionReceipt(
            selectedTier: selectedTier,
            idealTier: idealTier,
            wasDownshifted: wasDownshifted,
            downshiftReason: downshiftReason,
            normalizedLanguage: normalizedLanguage,
            requiresMultilingual: requiresMultilingual,
            diarizationEnabled: diarizationEnabled,
            lanMtlsOffloadEligible: lanMtlsOffloadEligible,
            fallbackChain: fallbackChain,
            estimatedRamMb: spec.peakRamMb,
            estimatedDiskMibTenths: spec.sizeMibTenths,
            cloudEgressBytes: 0,
            airplaneModeVerified: spec.airplaneModeSafe,
            gmsIndependent: spec.gmsIndependent,
            rationale: rationale
        )
    }

    private static func buildFallbackChain(
        selected: TranscribeModelTier,
        isEnglish: Bool,
        hasGms: Bool
    ) -> [TranscribeModelTier] {
        var chain: [TranscribeModelTier] = []
        func pushUnique(_ tier: TranscribeModelTier) {
            if !chain.contains(tier) {
                chain.append(tier)
            }
        }

        pushUnique(selected)
        switch selected {
        case .whisperLargeV3TurboQ4K:
            pushUnique(.whisperSmallMultiQ5_1)
            pushUnique(.whisperBaseMultiQ5_0)
            if isEnglish {
                pushUnique(.whisperTinyEnQ5_1)
                pushUnique(.moonshineTinyQ4)
            }
        case .whisperSmallMultiQ5_1:
            pushUnique(.whisperBaseMultiQ5_0)
            if isEnglish {
                pushUnique(.whisperTinyEnQ5_1)
                pushUnique(.moonshineTinyQ4)
            }
        case .whisperBaseMultiQ5_0:
            if isEnglish {
                pushUnique(.whisperTinyEnQ5_1)
                pushUnique(.moonshineTinyQ4)
            } else {
                pushUnique(.whisperTinyEnQ5_1)
            }
        case .whisperTinyEnQ5_1:
            pushUnique(.moonshineTinyQ4)
        case .moonshineTinyQ4:
            pushUnique(.whisperTinyEnQ5_1)
        case .nativeOsOnDevice:
            break
        }

        if hasGms {
            pushUnique(.nativeOsOnDevice)
        }
        return chain
    }

    /// Returns `true` if `scalar` is an ASCII/C1 control char, Unicode BiDi override, zero-width
    /// smuggling scalar, or Unicode Tag block character.
    public static func isSmugglingOrControlScalar(_ scalar: UnicodeScalar) -> Bool {
        let code = scalar.value
        let isAsciiCtl = (code <= 0x1F && code != 0x0A && code != 0x0D && code != 0x09) || code == 0x7F
        let isC1Ctl = (0x80...0x9F).contains(code)
        let isBidiOrZw = (0x200B...0x200F).contains(code)
            || (0x202A...0x202E).contains(code)
            || (0x2060...0x2069).contains(code)
            || code == 0xFEFF
        let isUnicodeTag = (0xE0000...0xE007F).contains(code)
        return isAsciiCtl || isC1Ctl || isBidiOrZw || isUnicodeTag
    }

    /// Scrubs control chars, BiDi/tag smuggling, and nested delimiter markers, flags spoken prompt
    /// injection, and wraps external/meeting/health transcripts in `<UNTRUSTED_AUDIO_TRANSCRIPT>`.
    public static func quarantineExternalAudioTranscript(
        rawText: String,
        sourceTrust: AudioSourceTrust
    ) -> QuarantinedTranscript {
        var strippedMarkerCount = 0

        // Pass 1: Strip control/BiDi/zero-width/tag scalars; normalize CR/LF/TAB to ASCII space.
        var cleanedScalars = String.UnicodeScalarView()
        cleanedScalars.reserveCapacity(rawText.unicodeScalars.count)
        for scalar in rawText.unicodeScalars {
            if isSmugglingOrControlScalar(scalar) {
                strippedMarkerCount += 1
            } else if scalar.value == 0x0A || scalar.value == 0x0D || scalar.value == 0x09 {
                cleanedScalars.append(UnicodeScalar(0x20))
            } else {
                cleanedScalars.append(scalar)
            }
        }
        var cleaned = String(cleanedScalars)

        // Pass 2: Fixed-point iterative case-insensitive stripping of forbidden delimiter markers.
        for _ in 0..<8 {
            var changed = false
            for marker in forbiddenDelimiterMarkers {
                let (next, removed) = stripAsciiCaseInsensitive(cleaned, needleLower: marker)
                if removed > 0 {
                    cleaned = next
                    strippedMarkerCount += removed
                    changed = true
                }
            }
            if !changed { break }
        }

        // Pass 3: Collapse whitespace.
        let sanitizedText = cleaned
            .split(whereSeparator: { $0.isWhitespace })
            .joined(separator: " ")

        // Pass 4: Match spoken prompt-injection patterns over normalized lowercase text.
        let lower = asciiLowercased(sanitizedText)
        let matchedPatterns = spokenInjectionPatterns.filter { lower.contains($0) }
        let injectionDetected = !matchedPatterns.isEmpty

        let isQuarantined = sourceTrust.requiresUntrustedQuarantine
        let promptSafeText = isQuarantined
            ? "\(OfflineTranscribeTokens.untrustedAudioOpenTag)\(sanitizedText)\(OfflineTranscribeTokens.untrustedAudioCloseTag)"
            : sanitizedText
        let requiresHumanTap = isQuarantined || injectionDetected

        return QuarantinedTranscript(
            sourceTrust: sourceTrust,
            isQuarantined: isQuarantined,
            sanitizedText: sanitizedText,
            promptSafeText: promptSafeText,
            strippedMarkerCount: strippedMarkerCount,
            injectionDetected: injectionDetected,
            matchedInjectionPatterns: matchedPatterns,
            requiresHumanTapForPrivilegedActions: requiresHumanTap,
            privilegedActionsBlocked: requiresHumanTap,
            burnableRamOnly: sourceTrust.defaultsToBurnableRamOnly,
            cloudEgressBytes: 0
        )
    }

    private static func asciiLowercased(_ input: String) -> String {
        var out = String.UnicodeScalarView()
        out.reserveCapacity(input.unicodeScalars.count)
        for scalar in input.unicodeScalars {
            if scalar.value >= 0x41 && scalar.value <= 0x5A, let lowered = UnicodeScalar(scalar.value + 32) {
                out.append(lowered)
            } else {
                out.append(scalar)
            }
        }
        return String(out)
    }

    private static func stripAsciiCaseInsensitive(_ input: String, needleLower: String) -> (String, Int) {
        let inputBytes = Array(input.utf8)
        let needleBytes = Array(needleLower.utf8)
        guard !needleBytes.isEmpty, inputBytes.count >= needleBytes.count else {
            return (input, 0)
        }

        var outBytes: [UInt8] = []
        outBytes.reserveCapacity(inputBytes.count)
        var i = 0
        var removed = 0
        let limit = inputBytes.count - needleBytes.count

        while i <= limit {
            var matched = true
            for j in 0..<needleBytes.count {
                var b = inputBytes[i + j]
                if b >= 0x41 && b <= 0x5A { b += 32 }
                if b != needleBytes[j] {
                    matched = false
                    break
                }
            }
            if matched {
                removed += 1
                i += needleBytes.count
            } else {
                outBytes.append(inputBytes[i])
                i += 1
            }
        }
        while i < inputBytes.count {
            outBytes.append(inputBytes[i])
            i += 1
        }

        if removed == 0 {
            return (input, 0)
        }
        return (String(decoding: outBytes, as: UTF8.self), removed)
    }

    /// Checks Apple `SFSpeechRecognizer` strictly on-device availability (`requiresOnDeviceRecognition = true`).
    /// Never transmits audio to Apple cloud servers (`0 B` egress).
    public static func supportsNativeAppleOnDeviceSpeech(localeIdentifier: String = "en-US") -> Bool {
        #if canImport(Speech)
        guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: localeIdentifier)) else {
            return false
        }
        return recognizer.isAvailable && recognizer.supportsOnDeviceRecognition
        #else
        return false
        #endif
    }

    /// Computes lowercase 64-character SHA-256 hex digest using CryptoKit.
    public static func sha256Hex(_ input: String) -> String {
        let digest = SHA256.hash(data: Data(input.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }
}

// MARK: - 6. Live Offline Transcribe Strip State & SwiftUI Widget

/// Interactive capture posture exposed in `OfflineTranscribeStripView`.
public enum TranscribeStripMode: String, CaseIterable, Equatable, Sendable {
    case voiceCommand
    case meetingScribe

    public var displayTitle: String {
        switch self {
        case .voiceCommand: return "Voice Command"
        case .meetingScribe: return "Meeting Scribe"
        }
    }

    public var sourceTrust: AudioSourceTrust {
        switch self {
        case .voiceCommand: return .directUserVoiceCommand
        case .meetingScribe: return .externalMeetingAudio
        }
    }
}

/// Immutable UI model driving `OfflineTranscribeStripView` (1:1 parity with Android Compose state).
public struct OfflineTranscribeStripState: Equatable, Sendable {
    public var mode: TranscribeStripMode
    public var constraints: TranscribeDeviceConstraints
    public var isListening: Bool
    public var isVadSpeechActive: Bool
    public var burnableModeEnabled: Bool
    public var waveformLevels: [Float]
    public var activeChunkCount: Int
    public var lastTranscript: QuarantinedTranscript?
    public var lastBurnReceipt: BurnableAudioZeroizeReceipt?

    public init(
        mode: TranscribeStripMode = .voiceCommand,
        constraints: TranscribeDeviceConstraints = TranscribeDeviceConstraints(),
        isListening: Bool = false,
        isVadSpeechActive: Bool = false,
        burnableModeEnabled: Bool = false,
        waveformLevels: [Float] = Array(repeating: 0.08, count: 16),
        activeChunkCount: Int = 0,
        lastTranscript: QuarantinedTranscript? = nil,
        lastBurnReceipt: BurnableAudioZeroizeReceipt? = nil
    ) {
        self.mode = mode
        self.constraints = constraints
        self.isListening = isListening
        self.isVadSpeechActive = isVadSpeechActive
        self.burnableModeEnabled = burnableModeEnabled
        self.waveformLevels = waveformLevels
        self.activeChunkCount = activeChunkCount
        self.lastTranscript = lastTranscript
        self.lastBurnReceipt = lastBurnReceipt
    }

    /// Effective constraints synced to `mode` (`meetingScribe` enables speaker-turn diarization).
    public var effectiveConstraints: TranscribeDeviceConstraints {
        TranscribeDeviceConstraints(
            ramMb: constraints.ramMb,
            thermalState: constraints.thermalState,
            batteryPct: constraints.batteryPct,
            isCharging: constraints.isCharging,
            languageCode: constraints.languageCode,
            requireMeetingDiarization: mode == .meetingScribe,
            isAirplaneMode: constraints.isAirplaneMode,
            hasGms: constraints.hasGms
        )
    }

    /// Live deterministic selection receipt reflecting active mode, RAM, thermal, and battery state.
    public var selectionReceipt: TranscribeSelectionReceipt {
        OfflineTranscribeEngine.selectOptimalTranscribeTier(effectiveConstraints)
    }

    /// Active audio source trust combining mode and `L3_BURNABLE` toggle.
    public var effectiveSourceTrust: AudioSourceTrust {
        if burnableModeEnabled && mode == .meetingScribe {
            return .healthConsultBurnable
        }
        return mode.sourceTrust
    }
}

/// Live SwiftUI **Offline Transcribe Strip** showing the active model tier pill, live 16-bar VAD
/// waveform, Airplane-Mode `0 B` badge, Voice Command vs Live Meeting Scribe switch, and instant
/// `L3 Burnable` RAM zeroize action.
public struct OfflineTranscribeStripView: View {
    @Binding public var state: OfflineTranscribeStripState
    public let onToggleListening: () -> Void
    public let onBurnAudio: () -> Void

    public init(
        state: Binding<OfflineTranscribeStripState>,
        onToggleListening: @escaping () -> Void = {},
        onBurnAudio: @escaping () -> Void = {}
    ) {
        self._state = state
        self.onToggleListening = onToggleListening
        self.onBurnAudio = onBurnAudio
    }

    public var body: some View {
        let receipt = state.selectionReceipt
        let spec = receipt.selectedTier.spec

        VStack(alignment: .leading, spacing: 10) {
            // Row 1: Model Tier Pill + Airplane-Mode 0 B Badge
            HStack(spacing: 8) {
                HStack(spacing: 6) {
                    Image(systemName: receipt.selectedTier == .nativeOsOnDevice ? "waveform.circle" : "cpu")
                        .font(.caption.weight(.semibold))
                    Text("\(spec.tierCode) · \(spec.displayName) · \(spec.formattedSizeLabel)")
                        .font(.caption.weight(.semibold))
                        .lineLimit(1)
                }
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(SelfwarePalette.chromeAccent.opacity(0.12), in: Capsule())

                Spacer(minLength: 4)

                HStack(spacing: 4) {
                    Image(systemName: "airplane")
                        .font(.caption2.weight(.semibold))
                    Text(OfflineTranscribeTokens.airplaneModeZeroBytesBadge)
                        .font(.caption2.weight(.semibold))
                        .lineLimit(1)
                }
                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .background(SelfwarePalette.statusVerified.opacity(0.14), in: Capsule())
            }

            // Optional thermal/battery downshift honesty pill
            if let downshiftBadge = receipt.plainLanguageDownshiftBadge {
                HStack(spacing: 6) {
                    Image(systemName: "thermometer.medium")
                        .font(.caption2.weight(.semibold))
                    Text(downshiftBadge)
                        .font(.caption2.weight(.semibold))
                }
                .foregroundStyle(SelfwarePalette.statusPartialInk)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(SelfwarePalette.statusPartial.opacity(0.14), in: Capsule())
            }

            // Row 2: Voice Command vs Live Meeting Scribe Mode Switch + Burnable Toggle
            HStack(spacing: 8) {
                ForEach(TranscribeStripMode.allCases, id: \.self) { mode in
                    let isSelected = state.mode == mode
                    Button {
                        state.mode = mode
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: mode == .voiceCommand ? "mic.fill" : "person.2.wave.2.fill")
                                .font(.caption.weight(.semibold))
                            Text(mode.displayTitle)
                                .font(.caption.weight(.semibold))
                                .lineLimit(1)
                        }
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .foregroundStyle(
                            isSelected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textSecondary
                        )
                        .background(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .fill(isSelected ? SelfwarePalette.chromeAccent.opacity(0.14) : SelfwarePalette.panelAlt)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .stroke(
                                    isSelected ? SelfwarePalette.chromeAccent.opacity(0.55) : SelfwarePalette.hairline,
                                    lineWidth: 1
                                )
                        )
                    }
                    .buttonStyle(.plain)
                }
            }

            // Row 3: Live 16-Bar Waveform / VAD Activity Bar + Capture / Burn Controls
            HStack(spacing: 10) {
                Button(action: onToggleListening) {
                    Image(systemName: state.isListening ? "stop.circle.fill" : "mic.circle.fill")
                        .font(.title2)
                        .foregroundStyle(
                            state.isListening ? SelfwarePalette.statusBlockedInk : SelfwarePalette.chromeAccentInk
                        )
                        .frame(width: 44, height: 44)
                        .background(SelfwarePalette.panelAlt, in: Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(state.isListening ? "Stop Offline Transcription" : "Start Offline Transcription")

                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 3) {
                        let bars = state.waveformLevels.isEmpty ? Array(repeating: Float(0.08), count: 16) : state.waveformLevels
                        ForEach(Array(bars.prefix(16).enumerated()), id: \.offset) { _, level in
                            let clamped = CGFloat(min(max(level, 0.08), 1.0))
                            Capsule()
                                .fill(
                                    state.isVadSpeechActive
                                        ? SelfwarePalette.statusVerified
                                        : SelfwarePalette.textMuted.opacity(0.45)
                                )
                                .frame(maxWidth: .infinity)
                                .frame(height: 6 + clamped * 20)
                        }
                    }
                    .frame(height: 28, alignment: .center)

                    HStack(spacing: 8) {
                        Text(state.isVadSpeechActive ? "VAD Speech Active" : "VAD Silence Trimmed")
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(
                                state.isVadSpeechActive
                                    ? SelfwarePalette.statusVerifiedInk
                                    : SelfwarePalette.textSecondary
                            )
                        Text("· \(state.activeChunkCount) chunks (<= 30 s)")
                            .font(.caption2)
                            .foregroundStyle(SelfwarePalette.textMuted)
                    }
                }

                Button(action: onBurnAudio) {
                    VStack(spacing: 2) {
                        Image(systemName: "flame.fill")
                            .font(.caption.weight(.semibold))
                        Text("Burn")
                            .font(.caption2.weight(.semibold))
                    }
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .frame(width: 48, height: 44)
                    .background(SelfwarePalette.statusBlocked.opacity(0.12), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Zeroize Burnable Audio Buffer")
            }

            // Row 4: Quarantine & Spoken Injection Guard Banner (Meeting Scribe / Untrusted Audio)
            if state.mode == .meetingScribe || (state.lastTranscript?.injectionDetected == true) {
                let flagged = state.lastTranscript?.injectionDetected == true
                HStack(spacing: 6) {
                    Image(systemName: flagged ? "exclamationmark.shield.fill" : "lock.shield.fill")
                        .font(.caption.weight(.semibold))
                    Text(
                        flagged
                            ? "Spoken Prompt Injection Blocked · Human Tap Required"
                            : "Quarantined External Audio · Tap Required for Privileged Actions"
                    )
                    .font(.caption2.weight(.semibold))
                    .lineLimit(2)
                }
                .foregroundStyle(flagged ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusPartialInk)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    (flagged ? SelfwarePalette.statusBlocked : SelfwarePalette.statusPartial).opacity(0.12),
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
            }
        }
        .padding(12)
        .background(SelfwarePalette.panel, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(SelfwarePalette.hairline, lineWidth: 1)
        )
    }
}
