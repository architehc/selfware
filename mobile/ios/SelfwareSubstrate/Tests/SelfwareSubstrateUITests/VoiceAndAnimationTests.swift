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
        XCTAssertEqual(multi[0].pitchMultiplier, 1.05, accuracy: 1e-6)
        XCTAssertEqual(multi[0].rate, 0.52, accuracy: 1e-6)
        XCTAssertEqual(multi[1].preDelaySeconds, 0.06, accuracy: 1e-9)
        XCTAssertEqual(multi[1].pitchMultiplier, 1.01, accuracy: 1e-6)
        XCTAssertEqual(multi[1].rate, 0.52, accuracy: 1e-6)
        XCTAssertEqual(multi[2].preDelaySeconds, 0.06, accuracy: 1e-9)
        XCTAssertEqual(multi[2].pitchMultiplier, 0.98, accuracy: 1e-6)
        XCTAssertEqual(multi[2].rate, 0.51, accuracy: 1e-6)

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

    func testVoiceRankingExcludesNoveltyAndPrefersBritishIrishFemaleWarmth() {
        let candidates = [
            OfflineVoiceDescriptor(name: "Albert", identifier: "com.apple.speech.synthesis.voice.Albert", language: "en-US", qualityRank: 3, isFemale: false),
            OfflineVoiceDescriptor(name: "Zarvox", identifier: "com.apple.speech.synthesis.voice.Zarvox", language: "en-US", qualityRank: 3, isFemale: false),
            OfflineVoiceDescriptor(name: "Bubbles", identifier: "com.apple.speech.synthesis.voice.Bubbles", language: "en-US", qualityRank: 2, isFemale: false),
            OfflineVoiceDescriptor(name: "Eddy", identifier: "com.apple.eloquence.en-US.Eddy", language: "en-US", qualityRank: 2, isFemale: false),
            OfflineVoiceDescriptor(name: "Daniel", identifier: "com.apple.voice.compact.en-GB.Daniel", language: "en-GB", qualityRank: 1, isFemale: false),
            OfflineVoiceDescriptor(name: "Serena", identifier: "com.apple.voice.enhanced.en-GB.Serena", language: "en-GB", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Serena", identifier: "com.apple.voice.premium.en-GB.Serena", language: "en-GB", qualityRank: 3, isFemale: true),
            OfflineVoiceDescriptor(name: "Stephanie", identifier: "com.apple.voice.enhanced.en-GB.Stephanie", language: "en-GB", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Kate", identifier: "com.apple.voice.enhanced.en-GB.Kate", language: "en-GB", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Martha", identifier: "com.apple.voice.enhanced.en-GB.Martha", language: "en-GB", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Moira", identifier: "com.apple.voice.enhanced.en-IE.Moira", language: "en-IE", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Zoe", identifier: "com.apple.voice.enhanced.en-US.Zoe", language: "en-US", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Ava", identifier: "com.apple.voice.enhanced.en-US.Ava", language: "en-US", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Allison", identifier: "com.apple.voice.enhanced.en-US.Allison", language: "en-US", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Samantha", identifier: "com.apple.voice.enhanced.en-US.Samantha", language: "en-US", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Tessa", identifier: "com.apple.voice.enhanced.en-ZA.Tessa", language: "en-ZA", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Karen", identifier: "com.apple.voice.enhanced.en-AU.Karen", language: "en-AU", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Matilda", identifier: "com.apple.voice.enhanced.en-AU.Matilda", language: "en-AU", qualityRank: 2, isFemale: true),
            OfflineVoiceDescriptor(name: "Fiona", identifier: "com.apple.voice.compact.en-GB.Fiona", language: "en-GB", qualityRank: 1, isFemale: true),
        ]

        let ranked = VoiceGuideEngine.rankOfflineVoices(candidates)
        XCTAssertFalse(ranked.contains(where: { ["Albert", "Zarvox", "Bubbles", "Eddy"].contains($0.name) }))
        XCTAssertEqual(ranked.first?.identifier, "com.apple.voice.premium.en-GB.Serena")

        let expectedOrder = [
            "Serena", "Serena", "Stephanie", "Kate", "Martha",
            "Moira",
            "Zoe", "Ava", "Allison", "Samantha",
            "Tessa", "Karen", "Matilda",
            "Fiona", "Daniel",
        ]
        XCTAssertEqual(ranked.map(\.name), expectedOrder)

        let serenaIdx = try! XCTUnwrap(ranked.firstIndex(where: { $0.name == "Serena" }))
        let moiraIdx = try! XCTUnwrap(ranked.firstIndex(where: { $0.name == "Moira" }))
        let zoeIdx = try! XCTUnwrap(ranked.firstIndex(where: { $0.name == "Zoe" }))
        XCTAssertLessThan(serenaIdx, moiraIdx)
        XCTAssertLessThan(moiraIdx, zoeIdx)

        // Within same named tier, .premium > .enhanced > .default.
        let serenaPremiumIdx = try! XCTUnwrap(ranked.firstIndex(where: { $0.identifier == "com.apple.voice.premium.en-GB.Serena" }))
        let serenaEnhancedIdx = try! XCTUnwrap(ranked.firstIndex(where: { $0.identifier == "com.apple.voice.enhanced.en-GB.Serena" }))
        XCTAssertLessThan(serenaPremiumIdx, serenaEnhancedIdx)

        // All 26 novelty voices excluded + segment-boundary exclusion (Fred excluded, Freddie preserved).
        let all26Novelty = [
            "Albert", "Bad News", "Bahh", "Bells", "Boing", "Bubbles", "Cellos",
            "Eddy", "Flo", "Fred", "Good News", "Grandma", "Grandpa", "Jester",
            "Junior", "Organ", "Ralph", "Reed", "Rocko", "Sandy", "Shelley",
            "Superstar", "Trinoids", "Whisper", "Wobble", "Zarvox",
        ]
        for novelty in all26Novelty {
            let slug = novelty.lowercased().replacingOccurrences(of: " ", with: "")
            XCTAssertTrue(
                VoiceGuideEngine.isNoveltyOrExcludedVoice(
                    name: novelty,
                    identifier: "com.apple.speech.synthesis.voice.\(slug)"
                ),
                "Expected novelty voice '\(novelty)' to be excluded"
            )
        }
        XCTAssertTrue(
            VoiceGuideEngine.isNoveltyOrExcludedVoice(
                name: "Fred",
                identifier: "com.apple.voice.compact.en-US.Fred"
            )
        )
        XCTAssertTrue(
            VoiceGuideEngine.isNoveltyOrExcludedVoice(
                name: "Albert (en-US)",
                identifier: "com.apple.speech.synthesis.voice.Albert"
            )
        )
        XCTAssertFalse(
            VoiceGuideEngine.isNoveltyOrExcludedVoice(
                name: "Freddie",
                identifier: "com.apple.voice.en-GB.Freddie"
            )
        )

        // If only novelty voices are installed, never fall back blindly to Albert/Zarvox.
        let onlyNovelty = [
            OfflineVoiceDescriptor(name: "Albert", identifier: "com.apple.speech.synthesis.voice.Albert", language: "en-US", qualityRank: 1),
            OfflineVoiceDescriptor(name: "Zarvox", identifier: "com.apple.speech.synthesis.voice.Zarvox", language: "en-US", qualityRank: 1),
        ]
        XCTAssertNil(VoiceGuideEngine.selectBestOfflineVoice(from: onlyNovelty))
    }

    @MainActor
    func testVoiceResponseModeAndCapabilityDiagnosticsVerifyOfflineTts() async {
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Please read my migraine notes aloud"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Please read the summary aloud"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Please read the summary I wrote yesterday"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Can you read the summary from yesterday?"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Read the summary I wrote 3 days ago"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Please read the summary I wrote 3 days ago"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Read that report I wrote earlier"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Hey Phi, read the summary I wrote 3 days ago"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Ok Phi, read the disclaimer I saw last week"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Phi, read the summary I wrote yesterday"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Read the summary"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("I read it, please read the disclaimer aloud"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Can we read the summary?"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Should we read the disclaimer?"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("I want you to read the summary aloud"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Read the disclaimer to me"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Read me the disclaimer"))
        XCTAssertTrue(VoiceGuideEngine.isExplicitUserReadRequest("Read me my notes"))
        XCTAssertTrue(
            VoiceGuideEngine.isExplicitUserReadRequest(
                "I already read the summary, now please read the disclaimer aloud"
            )
        )
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I read the summary"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("We read the summary"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("They read the disclaimer"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("He read the summary"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("She read the disclaimer"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I didn't ask you to read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I'd rather you not read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Would rather you not recite that"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("No need to read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I don't need you to read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Hey Phi, I read the summary"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I don't want you to read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I do not want you to recite that"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Do not read aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Don't read my notes"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Never read aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Stop reading"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Don't you read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Do not you read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Don't you dare read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Do not ever read my notes"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Why don't you read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Could you not read that aloud"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Would you not read my notes"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Can you not read the disclaimer"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I already read the summary"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I read the summary yesterday"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I read the notes last night"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I read the summary yesterday morning"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I read the disclaimer last week and loved it"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I read the disclaimer earlier"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("I read the summary last month"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Is it already finished?"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Open the thread list"))
        XCTAssertFalse(VoiceGuideEngine.isExplicitUserReadRequest("Are you ready?"))

        // Iteration 8 F5 cross-language parity regressions.
        let parityShouldRead = [
            "Please read the summary",
            "Can we read the summary I wrote 3 days ago?",
            "Could you read the summary?",
            "Would you read the summary?",
            "Could we read the summary?",
            "Can he read the summary?",
            "Let's read the summary",
            "Let's read the summary I wrote yesterday",
            "Could you actually read the summary?",
            "Can't you read the summary?",
            "We didn't read the summary, please read it aloud",
            "I had read the notes, now please read the disclaimer",
            "Please recite my migraine notes",
            "Can't we read the summary?",
            "Couldn't we read the summary?",
            "Shouldn't we read the summary?",
            "Wouldn't we read the summary?",
            "I didn't ask you to read that, please read the summary",
            "I didn't ask you to read that, I want you to recite the summary",
            // Iteration 10 F5 positive regressions
            "Hey Phi, read the summary",
            "Please, read the summary",
            "Ok, read the summary",
            "Can Alice read the summary?",
            "Let's read the summary",
            "Could you carefully read the summary?",
            "Please carefully read this",
            "I didn't tell Phi to read that, please read the summary",
            "Please r\u{200b}ead the summary",
            // Iteration 11 F5 positive regressions
            "Please read² the summary",
            "Please r\u{034f}ead the summary",
            "Please r\u{202f}ead the summary",
            "Please\u{202f}read\u{202f}the\u{202f}summary",
            "Please r\u{e0061}ead the summary",
            // Iteration 12 F5 positive regressions
            "Please r\u{200a}ead the summary",
            "Please read\u{034f}the summary",
            "Please -read the summary",
            "When ready, read the summary",
            // Iteration 13 F5 positive regressions
            "I want you to read the log",
            "I want you to read the logs",
            "I really want you to read the summary",
            // Iteration 14 F5 positive control (Challenge 4)
            "Do you want to read the summary?",
            "Click the blue button, please read the summary",
            // Iteration 15 F5 positive controls (Challenge 4)
            "Do you want Phi to read the summary?",
            "I secretly want you to read the summary",
            // Iteration 16 F5 positive boundary controls (Challenge 4)
            "Can I read the summary?",
            "Should I read the summary?",
            "Read the summary on the right",
            "Which of the summaries do you want to read?",
            // Iteration 17 F5 positive regressions (Challenger 16 Challenge 4 & Reviewer 16 Minor 3)
            "Which of the summaries do you really want to read?",
            "Which summary do you really want to read?",
            "Which of the summaries do you want to carefully read?",
            "Which of the notes would you prefer to read?",
            "Can he read the summary?",
            // Iteration 18 F5 positive regressions (Challenger 17 Challenge 4)
            "Which of the summaries do you want to read this morning?",
            "Which of the summaries do you want to read this afternoon?",
            "Which of the summaries do you want to read that badly?",
            "Which of the summaries do you want to read my friend?",
            "Which of the summaries do you want to really carefully read?",
        ]
        for utterance in parityShouldRead {
            XCTAssertTrue(
                VoiceGuideEngine.isExplicitUserReadRequest(utterance),
                "Expected true for '\(utterance)'"
            )
        }
        let parityShouldNotRead = [
            "We didn't read the summary",
            "I didn't read the summary",
            "They didn't read the disclaimer",
            "We haven't read the summary",
            "I had read the summary",
            "We just read the summary",
            "We've read the summary",
            "I wasn't asking you to read that aloud",
            "I wouldn't ask you to read that aloud",
            "I didn\u{2019}t ask you to read that aloud",
            "You read the summary yesterday",
            "I hadn't read the summary",
            "We hadn't read the summary",
            "He hasn't read the summary",
            "He has read the summary",
            "I did not read the summary",
            "We have not read the summary",
            "I had not read the summary",
            "I'd read the summary",
            "He's read the summary",
            "I didn't even read the summary",
            "We haven't yet read the summary",
            "They weren't asking you to read that aloud",
            "I was not asking you to read that aloud",
            "I'm not asking you to read that aloud",
            "I didn't say read the summary",
            "I didn't say to read the summary",
            "I don't want to read the summary",
            "Let's not read the summary",
            "We didn't recite the summary",
            "Did you read the summary?",
            "Have you read the summary?",
            "Had you read the summary?",
            "Didn't you read the summary?",
            "Haven't you read the summary?",
            "Do you read the summary?",
            "Could we not read that aloud?",
            "Can we not read that aloud?",
            "Should we not read that aloud?",
            "Would we not read that aloud?",
            "They weren't asking Phi to recite the notes",
            "They weren't asking Phi to read the notes",
            "Have you ever read the summary?",
            "Did you even read the summary?",
            "Did you actually read the disclaimer?",
            "Didn't you ever read the summary?",
            "Did you actually recite the disclaimer?",
            "Who read the summary?",
            "Alice read the summary",
            "You read the summary",
            // Iteration 10 F5 negative regressions
            "Did you only read the summary?",
            "Did you finally read the summary?",
            "Did you carefully read the disclaimer?",
            "I usually read the notes",
            "Alice carefully read the summary",
            "Did you carefully recite the disclaimer?",
            "The user read the summary",
            "My friend read the summary",
            "Then Charlie read the disclaimer",
            "The new user read the summary",
            "Did the user read the summary?",
            "I told you not to read the summary",
            "Don't bother to read the summary",
            "I didn't tell Phi to read the summary",
            "Nobody asked you to read the summary",
            "No need for you to read the summary",
            "Never ask me to read the summary",
            "I told you not to recite the summary",
            "I didn't tell Phi to recite the summary",
            "I didn't ask you to r\u{200b}ead that",
            // Iteration 11 F5 negative regressions
            "Did Charlie read the summary?",
            "Did Maria recite the disclaimer?",
            "Does Phi read the summary?",
            "Last time Charlie read the summary",
            "Click here to read the summary",
            "I want to read the summary myself",
            "Stop asking me to read the summary",
            "Did café read the summary?",
            "I didn't ask you to r\u{e0061}ead that",
            // Iteration 12 F5 negative regressions
            "Did Alice and Charlie read the summary?",
            "Click on this to read the summary",
            "Scroll down to read the summary",
            "Open the card to read the summary",
            "I need to read the summary",
            "He wants to read the summary",
            "We forgot to read the summary",
            "When Charlie read the summary",
            "Before Charlie read the summary",
            "After Charlie read the summary",
            "Open the th\u{034f}read",
            "I al\u{200b}ready read the summary",
            // Iteration 13 F5 negative regressions
            "Click on the blue button to read the summary",
            "Tap the green link to read the summary",
            "I really need to read the summary",
            "Users want to read the summary",
            "Someone else wants to read the summary",
            "I need to read the log",
            // Iteration 14 F5 negative regressions (Challenger 13 Challenge 4)
            "Does anyone else want to read the summary?",
            "Click the big blue download button to read the summary",
            "I personally want to read the summary",
            "I definitely need to read the summary",
            "Someone here wants to read the summary",
            "Click the button, please to read the summary",
            // Iteration 15 F5 negative regressions (Challenger 14 Challenge 4)
            "Why do users want to read the summary?",
            "Who wants to read the summary?",
            "Click the big blue download button now to read the summary",
            "Press the big bright blue primary download button to read the summary",
            "I genuinely want to read the summary",
            "I secretly want to read the summary",
            "Do you want me to read the summary?",
            "Did anyone ask you to read the summary?",
            "Which users want to read the summary?",
            "Would you like me to read the summary?",
            // Iteration 16 F5 negative regressions (Challenger 15 Challenge 4 & Auditor 15 Caveat 2)
            "Why are users trying to read the summary?",
            "Why would users want to read the summary?",
            "How can users learn to read the summary?",
            "Which of the users wants to read the summary?",
            "Click the big blue download button on the right to read the summary",
            "Press the big bright blue primary download button right now to read the summary",
            "Tap the giant crimson secondary confirm button right now to read the summary",
            "Open the settings modal quickly to read the summary",
            "Users might want to read the summary",
            "I must remember to read the summary",
            "Users may be trying to read the summary",
            "Click the card in the top right corner right now to read the summary",
            // Iteration 17 F5 negative regressions (Challenger 16 Challenge 4 & Reviewer 16 Minor 2)
            "Click the big blue button at the bottom of the screen to read the summary",
            "Click the big blue button on the far right to read the summary",
            "Click the big blue button in the upper left corner to read the summary",
            "Open the settings modal very quickly to read the summary",
            "The new user might want to read the summary",
            "Which of the very active beta users wants to read the summary?",
            "Which of the users would you like to read the summary?",
            "Who do you want to read the summary?",
            "What I said was would you like to read the summary?",
            "Tap the toggle in the top left corner quickly to read the summary",
            // Iteration 18 F5 negative regressions (Challenger 17 Challenge 4 & Reviewer 17 Minor 2)
            "Click the big blue button at the very bottom of the screen to read the summary",
            "Click the big blue button under the search bar to read the summary",
            "Tap the settings icon in the navigation bar to read the summary",
            "All of the new users might want to read the summary",
            "Several of the very active new beta users might want to read the summary",
            "Which intern do you want to read?",
            "Which kid do you want to read out loud?",
            "Which of your colleagues would you ask to read the summary?",
        ]
        for utterance in parityShouldNotRead {
            XCTAssertFalse(
                VoiceGuideEngine.isExplicitUserReadRequest(utterance),
                "Expected false for '\(utterance)'"
            )
        }

        let verbose = "Building your encrypted tracker locally with LFM3 1.7B and twenty extra words that must be trimmed. Second sentence excluded."
        let brief = VoiceGuideEngine.shapeReply(verbose, for: .backgroundProgress(maxWords: 12))
        XCTAssertLessThanOrEqual(brief.split(whereSeparator: { $0.isWhitespace }).count, 12)
        XCTAssertFalse(brief.contains("Second sentence"))
        XCTAssertEqual(VoiceGuideEngine.shapeReply(verbose, for: .explicitUserReadRequest), verbose)

        let engine = VoiceGuideEngine(locale: Locale(identifier: "en_US"))
        let diag = engine.verifyVoiceCapabilities()
        XCTAssertGreaterThan(diag.ttsLocalVoiceCount, 0)
        if let selectedName = diag.selectedTtsVoiceName {
            XCTAssertFalse(VoiceGuideEngine.isNoveltyOrExcludedVoice(name: selectedName, identifier: diag.selectedTtsVoiceIdentifier ?? ""))
        }
        let synthOk = await engine.verifyOfflineTtsSynthesis(sampleText: "Phi ready.")
        XCTAssertTrue(synthOk)
        XCTAssertGreaterThan(engine.capabilityDiagnostics.ttsBufferRenderedFrameCount, 0)
    }
}
