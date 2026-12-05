import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class VoiceAndAnimationTests: XCTestCase {
    private func makeSineWave(frequencyHz: Double, sampleRate: Double = 16_000.0, count: Int = 512, amplitude: Float = 0.65) -> [Float] {
        (0..<count).map { idx in
            let phase = (2.0 * Double.pi * frequencyHz * Double(idx)) / sampleRate
            return amplitude * Float(sin(phase))
        }
    }

    func testPcmSpectrumAnalyzerDetectsSilence() {
        let emptyFrame = PcmSpectrumAnalyzer.analyze(samples: [], sampleRate: 16_000.0)
        XCTAssertEqual(emptyFrame.bands.count, 16)
        XCTAssertEqual(emptyFrame.rms, 0.0, accuracy: 1e-12)
        XCTAssertTrue(emptyFrame.bands.allSatisfy { $0 == 0.0 })

        let silence = Array(repeating: Float(0.0), count: 512)
        let silentFrame = PcmSpectrumAnalyzer.analyze(samples: silence, sampleRate: 16_000.0)
        XCTAssertEqual(silentFrame.bands.count, 16)
        XCTAssertEqual(silentFrame.rms, 0.0, accuracy: 1e-9)
        XCTAssertTrue(silentFrame.bands.allSatisfy { abs($0) < 1e-9 })
    }

    func testPcmSpectrumAnalyzerSeparatesLow300HzFromHigh3200Hz() {
        let lowTone = makeSineWave(frequencyHz: 300.0, sampleRate: 16_000.0, count: 512, amplitude: 0.6)
        let highTone = makeSineWave(frequencyHz: 3_200.0, sampleRate: 16_000.0, count: 512, amplitude: 0.6)

        let lowSpec = PcmSpectrumAnalyzer.analyze(samples: lowTone, sampleRate: 16_000.0)
        let highSpec = PcmSpectrumAnalyzer.analyze(samples: highTone, sampleRate: 16_000.0)

        XCTAssertEqual(lowSpec.bands.count, 16)
        XCTAssertEqual(highSpec.bands.count, 16)
        XCTAssertGreaterThan(lowSpec.rms, 0.5)
        XCTAssertGreaterThan(highSpec.rms, 0.5)

        let lowBandPeak = lowSpec.bands.enumerated().max(by: { $0.element < $1.element })?.offset ?? -1
        let highBandPeak = highSpec.bands.enumerated().max(by: { $0.element < $1.element })?.offset ?? -1

        // 300 Hz must peak in lower speech bands (indices 2...5), 3200 Hz in upper bands (indices 11...14).
        XCTAssertTrue((2...5).contains(lowBandPeak), "Expected 300 Hz peak in bands 2...5, got band \(lowBandPeak)")
        XCTAssertTrue((11...14).contains(highBandPeak), "Expected 3200 Hz peak in bands 11...14, got band \(highBandPeak)")

        let lowEnergyInLowBands = lowSpec.bands[0..<8].reduce(0.0, +)
        let lowEnergyInHighBands = lowSpec.bands[8..<16].reduce(0.0, +)
        XCTAssertGreaterThan(lowEnergyInLowBands, lowEnergyInHighBands * 5.0)

        let highEnergyInLowBands = highSpec.bands[0..<8].reduce(0.0, +)
        let highEnergyInHighBands = highSpec.bands[8..<16].reduce(0.0, +)
        XCTAssertGreaterThan(highEnergyInHighBands, highEnergyInLowBands * 5.0)
    }

    func testPcmSpectrumAnalyzerClampsClippedAndNonFiniteInputsCleanly() {
        var extreme: [Float] = []
        extreme.reserveCapacity(512)
        for i in 0..<512 {
            switch i % 6 {
            case 0: extreme.append(100.0)
            case 1: extreme.append(-100.0)
            case 2: extreme.append(.nan)
            case 3: extreme.append(.infinity)
            case 4: extreme.append(-.infinity)
            default: extreme.append(2.5)
            }
        }

        let frame = PcmSpectrumAnalyzer.analyze(samples: extreme, sampleRate: 16_000.0)
        XCTAssertEqual(frame.bands.count, 16)
        XCTAssertTrue(frame.rms.isFinite)
        XCTAssertGreaterThanOrEqual(frame.rms, 0.0)
        XCTAssertLessThanOrEqual(frame.rms, 1.0)
        for (idx, val) in frame.bands.enumerated() {
            XCTAssertTrue(val.isFinite, "Band \(idx) must be finite")
            XCTAssertGreaterThanOrEqual(val, 0.0, "Band \(idx) must be >= 0.0")
            XCTAssertLessThanOrEqual(val, 1.0, "Band \(idx) must be <= 1.0")
        }
    }

    func testPcmResampling48kHzTo16kHzPreservesSpectralPeak() {
        let tone48k = makeSineWave(frequencyHz: 300.0, sampleRate: 48_000.0, count: 1_536, amplitude: 0.6)
        let resampled = PcmSpectrumAnalyzer.resampleTo16kHz(tone48k, fromSampleRate: 48_000.0)
        XCTAssertEqual(resampled.count, 512)
        let spec = PcmSpectrumAnalyzer.analyze(samples: resampled, sampleRate: 16_000.0)
        let peakBand = spec.bands.enumerated().max(by: { $0.element < $1.element })?.offset ?? -1
        XCTAssertTrue((2...5).contains(peakBand), "Expected 48 kHz -> 16 kHz resampled 300 Hz peak in bands 2...5, got \(peakBand)")
    }

    @MainActor
    func testVoiceGuideEngineIngestPcmUpdatesSpectrumAndCancelResetsCleanly() {
        let engine = VoiceGuideEngine(locale: Locale(identifier: "en_US"))
        XCTAssertEqual(engine.audioBands.count, 16)
        XCTAssertTrue(engine.audioBands.allSatisfy { $0 == 0.0 })
        XCTAssertEqual(engine.audioLevel, 0.0, accuracy: 1e-12)

        // Inject deterministic 3200 Hz tone at 48 kHz and confirm 16 kHz buffering + upper-band spectrum update.
        let tone48k = makeSineWave(frequencyHz: 3_200.0, sampleRate: 48_000.0, count: 1_536, amplitude: 0.7)
        engine.ingestPcmSamplesForTesting(tone48k, sampleRate: 48_000.0)

        XCTAssertEqual(engine.capturedPcm16kHz.count, 512)
        XCTAssertEqual(engine.audioBands.count, 16)
        XCTAssertGreaterThan(engine.audioLevel, 0.5)
        let upperSum = engine.audioBands[8..<16].reduce(0.0, +)
        let lowerSum = engine.audioBands[0..<8].reduce(0.0, +)
        XCTAssertGreaterThan(upperSum, lowerSum * 4.0)

        // Cancel must zero all 16 bands, audioLevel, buffered PCM, and never trigger cloud recognition.
        engine.cancel()
        XCTAssertEqual(engine.audioBands, Array(repeating: 0.0, count: 16))
        XCTAssertEqual(engine.audioLevel, 0.0, accuracy: 1e-12)
        XCTAssertTrue(engine.capturedPcm16kHz.isEmpty)
        XCTAssertFalse(engine.isLocalPcmOnly)
        XCTAssertEqual(engine.state, .idle)
    }

    @MainActor
    func testVoiceGuideEngineQuickVoiceMorphChipsDispatchCleanly() {
        let labels = VoiceGuideEngine.quickVoiceMorphChips.map(\.label)
        XCTAssertEqual(
            labels,
            ["Migraine tracker", "Add medication checklist", "Pomodoro coach", "Budget tracker"]
        )

        let engine = VoiceGuideEngine(locale: Locale(identifier: "en_US"))
        var receivedTranscript: String?
        engine.onTranscriptFinalized = { transcript in
            receivedTranscript = transcript
        }

        let chip = VoiceGuideEngine.quickVoiceMorphChips[0]
        engine.selectQuickVoiceChip(chip)
        XCTAssertEqual(receivedTranscript, chip.instruction)
        XCTAssertEqual(engine.state, .routingIntent(transcript: chip.instruction))
    }

    func testLiquidSubstrateAnimationBoundsReduceMotionAndThermalThrottle() {
        // Stagger delay strictly capped <= 280 ms.
        XCTAssertEqual(LiquidSubstrateMotion.maxStaggerDelayMs, 280)
        XCTAssertEqual(LiquidSubstrateMotion.staggerDelayMs(index: -3, reduceMotion: false), 0)
        XCTAssertEqual(LiquidSubstrateMotion.staggerDelayMs(index: 0, reduceMotion: false), 0)
        XCTAssertEqual(LiquidSubstrateMotion.staggerDelayMs(index: 2, reduceMotion: false), 90)
        XCTAssertLessThanOrEqual(LiquidSubstrateMotion.staggerDelayMs(index: 6, reduceMotion: false), 280)
        XCTAssertEqual(LiquidSubstrateMotion.staggerDelayMs(index: 20, reduceMotion: false), 280)
        XCTAssertEqual(LiquidSubstrateMotion.staggerDelaySeconds(index: 50, reduceMotion: false), 0.28, accuracy: 1e-9)

        // Reduce Motion disables stagger, vertical offset, scale bloom, and particles.
        XCTAssertEqual(LiquidSubstrateMotion.staggerDelayMs(index: 5, reduceMotion: true), 0)
        XCTAssertEqual(LiquidSubstrateMotion.entranceOffsetY(reduceMotion: true), 0.0)
        XCTAssertEqual(LiquidSubstrateMotion.entranceInitialScale(reduceMotion: true), 1.0)
        XCTAssertFalse(LiquidSubstrateMotion.particlesEnabled(reduceMotion: true, thermalThrottled: false))

        // Thermal throttle (>= serious) disables particles, stagger, offset, and halo animation.
        XCTAssertFalse(LiquidSubstrateMotion.isThermalThrottled(.nominal))
        XCTAssertFalse(LiquidSubstrateMotion.isThermalThrottled(.fair))
        XCTAssertTrue(LiquidSubstrateMotion.isThermalThrottled(.serious))
        XCTAssertTrue(LiquidSubstrateMotion.isThermalThrottled(.critical))
        XCTAssertFalse(LiquidSubstrateMotion.particlesEnabled(reduceMotion: false, thermalThrottled: true))
        XCTAssertEqual(LiquidSubstrateMotion.staggerDelayMs(index: 5, reduceMotion: false, thermalThrottled: true), 0)
        XCTAssertEqual(LiquidSubstrateMotion.entranceOffsetY(reduceMotion: false, thermalThrottled: true), 0.0)

        let liveBands = Array(repeating: 0.75, count: 16)
        XCTAssertEqual(
            LiquidSubstrateMotion.normalizedHaloBands(
                liveBands,
                audioLevel: 0.8,
                isListening: true,
                reduceMotion: false,
                thermalThrottled: true
            ),
            Array(repeating: 0.0, count: 16)
        )
        XCTAssertEqual(
            LiquidSubstrateMotion.normalizedHaloBands(
                liveBands,
                audioLevel: 0.8,
                isListening: true,
                reduceMotion: true,
                thermalThrottled: false
            ),
            Array(repeating: 0.0, count: 16)
        )

        // Normal active mode preserves clamped 16-band halo & 550 ms SWMV vault shimmer constant.
        XCTAssertTrue(LiquidSubstrateMotion.particlesEnabled(reduceMotion: false, thermalThrottled: false))
        XCTAssertEqual(LiquidSubstrateMotion.entranceOffsetY(reduceMotion: false), 10.0)
        XCTAssertEqual(LiquidSubstrateMotion.entranceInitialScale(reduceMotion: false), 0.95, accuracy: 1e-6)
        XCTAssertEqual(LiquidSubstrateMotion.vaultSealShimmerDurationMs, 550)
        let activeHalo = LiquidSubstrateMotion.normalizedHaloBands(
            [1.8, -0.5, .nan, 0.4],
            isListening: true,
            reduceMotion: false,
            thermalThrottled: false
        )
        XCTAssertEqual(activeHalo.count, 16)
        XCTAssertEqual(activeHalo[0], 1.0, accuracy: 1e-9)
        XCTAssertEqual(activeHalo[1], 0.0, accuracy: 1e-9)
        XCTAssertEqual(activeHalo[2], 0.0, accuracy: 1e-9)
        XCTAssertEqual(activeHalo[3], 0.4, accuracy: 1e-9)
    }

    func testVoiceCommandResultDecodesKvReuseAndPrefillDecodeTelemetry() throws {
        let json = """
        {
          "ok": true,
          "tool": "edit_micro_app",
          "inference_mode": "neural_live",
          "spoken_reply": "Added medication checklist.",
          "router_telemetry": {
            "prefill_ms": 14.5,
            "decode_ms": 9.5,
            "reused_prefix_tokens": 128,
            "generated_tokens": 24
          },
          "builder_telemetry": {
            "prefill_ms": 82.0,
            "decode_ms": 340.0,
            "reused_prefix_tokens": 512,
            "generated_tokens": 196,
            "decode_tps": 28.4
          }
        }
        """
        let decoded = try JSONDecoder().decode(
            VoiceCommandResult.self,
            from: XCTUnwrap(json.data(using: .utf8))
        )
        XCTAssertTrue(decoded.ok)
        XCTAssertEqual(decoded.reusedPrefixTokens, 640)
        XCTAssertEqual(decoded.generatedTokens, 220)
        XCTAssertEqual(decoded.timingsMs["route_ms"] ?? 0.0, 24.0, accuracy: 0.01)
        XCTAssertEqual(decoded.timingsMs["build_ms"] ?? 0.0, 422.0, accuracy: 0.01)
        XCTAssertEqual(decoded.timingsMs["total_ms"] ?? 0.0, 446.0, accuracy: 0.01)
        XCTAssertEqual(decoded.timingsMs["prefill_ms"] ?? 0.0, 82.0, accuracy: 0.01)
        XCTAssertEqual(decoded.timingsMs["decode_ms"] ?? 0.0, 340.0, accuracy: 0.01)
    }

    func testNaturalSpeechProsodyClausePlanningAndSpeculativeAcknowledgment() {
        XCTAssertTrue(VoiceGuideEngine.planNaturalSpeechClauses("   ").isEmpty)

        let multi = VoiceGuideEngine.planNaturalSpeechClauses(
            "Migraine tracker is ready! Your entries stay encrypted locally; tap to log an episode."
        )
        XCTAssertEqual(multi.count, 3)
        XCTAssertEqual(multi[0].preDelaySeconds, 0.0, accuracy: 1e-9)
        XCTAssertGreaterThan(multi[0].pitchMultiplier, 1.0)
        XCTAssertGreaterThan(multi[1].preDelaySeconds, 0.0)
        XCTAssertLessThan(multi[2].pitchMultiplier, 1.0)

        let ackMed = VoiceGuideEngine.speculativeAcknowledgment(forInstruction: "Add a medication checklist")
        XCTAssertTrue(ackMed.lowercased().contains("checklist"))
        let ackMigraine = VoiceGuideEngine.speculativeAcknowledgment(forInstruction: "Become a private migraine tracker")
        XCTAssertTrue(ackMigraine.lowercased().contains("migraine"))
        let ackTheme = VoiceGuideEngine.speculativeAcknowledgment(forInstruction: "Switch to a violet dark theme")
        XCTAssertTrue(ackTheme.lowercased().contains("restyling"))
    }

    func testLoadedModelsReportSingleResidentSwapIsNeuralLiveReadyWithoutEagerRouter() throws {
        let json = """
        {
          "ok": true,
          "report": {
            "models_dir": "/data/local/models",
            "residency_policy": "single_resident_swap",
            "router_loaded": false,
            "builder_available": true,
            "builder_loaded": false,
            "kv_precision": "RotatedQ4_0",
            "verified_badges": [
              {
                "model_id": "functiongemma-270m-it",
                "quant_format": "UD-Q6_K_XL",
                "sha256_verified": true,
                "size_bytes": 253000000,
                "kv_precision": "RotatedQ4_0"
              },
              {
                "model_id": "lfm3-1.7b-gsq-1gb",
                "quant_format": "IQ4_XS",
                "sha256_verified": true,
                "size_bytes": 963000000,
                "kv_precision": "RotatedQ4_0"
              }
            ]
          }
        }
        """
        let report = try JSONDecoder().decode(LoadedModelsReport.self, from: XCTUnwrap(json.data(using: .utf8)))
        XCTAssertTrue(report.ok)
        XCTAssertFalse(report.routerReady)
        XCTAssertTrue(report.builderReady)
        XCTAssertEqual(report.memoryMode, "single_resident_swap")
        XCTAssertTrue(report.isNeuralLiveReady)

        // Unverified badges must still fail closed.
        let unverified = LoadedModelsReport(
            ok: true,
            modelsDir: "/tmp",
            routerReady: false,
            builderReady: true,
            backend: "cpu-simd",
            kvPrecision: .rotatedQ4_0,
            verifiedModels: [],
            memoryMode: "single_resident_swap"
        )
        XCTAssertFalse(unverified.isNeuralLiveReady)
    }
}
