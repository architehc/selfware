package design.selfware.substrate

import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.ui.LiquidSubstrateMotion
import design.selfware.substrate.voice.PcmSpectrumAnalyzer
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.sin

class VoiceAndAnimationTest {

    private fun makeSineWavePcm16(
        frequencyHz: Double,
        sampleRate: Int = 16_000,
        count: Int = 512,
        amplitude: Double = 0.65
    ): ShortArray = ShortArray(count) { idx ->
        val phase = (2.0 * PI * frequencyHz * idx.toDouble()) / sampleRate.toDouble()
        (sin(phase) * amplitude * 32767.0).roundToInt().coerceIn(-32768, 32767).toShort()
    }

    @Test
    fun pcmSpectrumAnalyzerDetectsSilence() {
        val emptyFrame = PcmSpectrumAnalyzer.analyzePcm16(ShortArray(0), 16_000)
        assertEquals(16, emptyFrame.bands.size)
        assertEquals(0f, emptyFrame.rms, 1e-6f)
        assertTrue(emptyFrame.bands.all { it == 0f })

        val silentFrame = PcmSpectrumAnalyzer.analyzePcm16(ShortArray(512), 16_000)
        assertEquals(16, silentFrame.bands.size)
        assertEquals(0f, silentFrame.rms, 1e-6f)
        assertTrue(silentFrame.bands.all { abs(it) < 1e-6f })
    }

    @Test
    fun pcmSpectrumAnalyzerSeparatesLow300HzFromHigh3200Hz() {
        val lowTone = makeSineWavePcm16(300.0, 16_000, 512, 0.6)
        val highTone = makeSineWavePcm16(3_200.0, 16_000, 512, 0.6)

        val lowSpec = PcmSpectrumAnalyzer.analyzePcm16(lowTone, 16_000)
        val highSpec = PcmSpectrumAnalyzer.analyzePcm16(highTone, 16_000)

        assertEquals(16, lowSpec.bands.size)
        assertEquals(16, highSpec.bands.size)
        assertTrue(lowSpec.rms > 0.5f)
        assertTrue(highSpec.rms > 0.5f)

        val lowPeak = lowSpec.bands.indices.maxByOrNull { lowSpec.bands[it] } ?: -1
        val highPeak = highSpec.bands.indices.maxByOrNull { highSpec.bands[it] } ?: -1

        assertTrue("Expected 300 Hz peak in bands 2..5, got $lowPeak", lowPeak in 2..5)
        assertTrue("Expected 3200 Hz peak in bands 11..14, got $highPeak", highPeak in 11..14)

        val lowEnergyLow = lowSpec.bands.subList(0, 8).sum()
        val lowEnergyHigh = lowSpec.bands.subList(8, 16).sum()
        assertTrue(lowEnergyLow > lowEnergyHigh * 5f)

        val highEnergyLow = highSpec.bands.subList(0, 8).sum()
        val highEnergyHigh = highSpec.bands.subList(8, 16).sum()
        assertTrue(highEnergyHigh > highEnergyLow * 5f)
    }

    @Test
    fun pcmSpectrumAnalyzerClampsNonFiniteAndExtremeValues() {
        val extreme = FloatArray(512) { idx ->
            when (idx % 6) {
                0 -> 100f
                1 -> -100f
                2 -> Float.NaN
                3 -> Float.POSITIVE_INFINITY
                4 -> Float.NEGATIVE_INFINITY
                else -> 2.5f
            }
        }
        val frame = PcmSpectrumAnalyzer.analyzeFloat(extreme, 16_000)
        assertEquals(16, frame.bands.size)
        assertTrue(frame.rms.isFinite() && frame.rms in 0f..1f)
        frame.bands.forEachIndexed { idx, value ->
            assertTrue("Band $idx must be finite in 0..1, got $value", value.isFinite() && value in 0f..1f)
        }
    }

    @Test
    fun voiceGuideManagerIngestPcmUpdatesSpectrumAndCancelResetsCleanly() {
        val manager = VoiceGuideManager.createForTesting()
        try {
            assertEquals(16, manager.audioBands.value.size)
            assertTrue(manager.audioBands.value.all { it == 0f })
            assertEquals(0f, manager.audioLevel.value, 1e-6f)

            val tone = makeSineWavePcm16(3_200.0, 16_000, 512, 0.7)
            manager.ingestPcm16ForTesting(tone, 16_000)

            assertEquals(512, manager.capturedPcm16kHz.size)
            assertTrue(manager.audioLevel.value > 0.5f)
            val upperSum = manager.audioBands.value.subList(8, 16).sum()
            val lowerSum = manager.audioBands.value.subList(0, 8).sum()
            assertTrue(upperSum > lowerSum * 4f)

            manager.cancel()
            assertEquals(List(16) { 0f }, manager.audioBands.value)
            assertEquals(0f, manager.audioLevel.value, 1e-6f)
            assertEquals(0, manager.capturedPcm16kHz.size)
            assertFalse(manager.isLocalPcmOnly.value)
            assertEquals(VoiceGuideState.Idle, manager.state.value)
        } finally {
            manager.shutdown()
        }
    }

    @Test
    fun voiceGuideManagerQuickChipsAndNaturalProsodyPlanningWork() {
        var capturedTranscript: String? = null
        val manager = VoiceGuideManager.createForTesting { capturedTranscript = it }
        try {
            val labels = VoiceGuideManager.QUICK_VOICE_MORPH_CHIPS.map { it.label }
            assertEquals(
                listOf("Migraine tracker", "Add medication checklist", "Pomodoro coach", "Budget tracker"),
                labels
            )
            val chip = VoiceGuideManager.QUICK_VOICE_MORPH_CHIPS.first()
            manager.selectQuickVoiceChip(chip)
            assertEquals(chip.instruction, capturedTranscript)
            assertEquals(VoiceGuideState.RoutingIntent(chip.instruction), manager.state.value)
        } finally {
            manager.shutdown()
        }

        assertTrue(VoiceGuideManager.planNaturalSpeechClauses("   ").isEmpty())
        val clauses = VoiceGuideManager.planNaturalSpeechClauses(
            "Migraine tracker is ready! Your entries stay encrypted locally; tap to log an episode."
        )
        assertEquals(3, clauses.size)
        assertEquals(0L, clauses[0].pauseBeforeMs)
        assertTrue(clauses[0].pitch > 1f)
        assertTrue(clauses[1].pauseBeforeMs > 0L)
        assertTrue(clauses[2].pitch < 1f)

        assertTrue(VoiceGuideManager.speculativeAcknowledgment("Add medication checklist").lowercase().contains("checklist"))
        assertTrue(VoiceGuideManager.speculativeAcknowledgment("Become a migraine tracker").lowercase().contains("migraine"))
        assertTrue(VoiceGuideManager.speculativeAcknowledgment("Switch to violet dark theme").lowercase().contains("restyling"))
    }

    @Test
    fun liquidSubstrateMotionBoundsReduceMotionAndThermalThrottle() {
        assertEquals(280, LiquidSubstrateMotion.MAX_STAGGER_DELAY_MS)
        assertEquals(0, LiquidSubstrateMotion.staggerDelayMs(-2, reduceMotion = false))
        assertEquals(0, LiquidSubstrateMotion.staggerDelayMs(0, reduceMotion = false))
        assertEquals(90, LiquidSubstrateMotion.staggerDelayMs(2, reduceMotion = false))
        assertEquals(280, LiquidSubstrateMotion.staggerDelayMs(20, reduceMotion = false))

        // Reduce motion disables stagger, offset, scale bloom, and particles.
        assertEquals(0, LiquidSubstrateMotion.staggerDelayMs(5, reduceMotion = true))
        assertEquals(0f, LiquidSubstrateMotion.entranceOffsetYDp(reduceMotion = true), 1e-6f)
        assertEquals(1f, LiquidSubstrateMotion.entranceInitialScale(reduceMotion = true), 1e-6f)
        assertFalse(LiquidSubstrateMotion.particlesEnabled(reduceMotion = true, thermalThrottled = false))

        // Thermal throttle (>= SERIOUS) disables animations cleanly.
        assertFalse(LiquidSubstrateMotion.isThermalThrottled(MobileThermalLevel.NOMINAL))
        assertFalse(LiquidSubstrateMotion.isThermalThrottled(MobileThermalLevel.FAIR))
        assertTrue(LiquidSubstrateMotion.isThermalThrottled(MobileThermalLevel.SERIOUS))
        assertTrue(LiquidSubstrateMotion.isThermalThrottled(MobileThermalLevel.CRITICAL))
        assertFalse(LiquidSubstrateMotion.particlesEnabled(reduceMotion = false, thermalThrottled = true))
        assertEquals(0, LiquidSubstrateMotion.staggerDelayMs(5, reduceMotion = false, thermalThrottled = true))
        assertEquals(
            List(16) { 0f },
            LiquidSubstrateMotion.normalizedHaloBands(
                audioBands = List(16) { 0.8f },
                audioLevel = 0.8f,
                isListening = true,
                reduceMotion = false,
                thermalThrottled = true
            )
        )

        // Active mode clamps non-finite/out-of-range halo bands and preserves 550 ms SWMV vault shimmer.
        assertEquals(550, LiquidSubstrateMotion.VAULT_SEAL_SHIMMER_DURATION_MS)
        val clamped = LiquidSubstrateMotion.normalizedHaloBands(
            audioBands = listOf(1.9f, -0.5f, Float.NaN, 0.45f),
            isListening = true,
            reduceMotion = false,
            thermalThrottled = false
        )
        assertEquals(16, clamped.size)
        assertEquals(1f, clamped[0], 1e-6f)
        assertEquals(0f, clamped[1], 1e-6f)
        assertEquals(0f, clamped[2], 1e-6f)
        assertEquals(0.45f, clamped[3], 1e-6f)
    }

    @Test
    fun singleResidentSwapAndVoiceTelemetryParseAccurately() {
        val loadJson = """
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
                    "size_bytes": 253000000
                  },
                  {
                    "model_id": "lfm3-1.7b-gsq-1gb",
                    "quant_format": "IQ4_XS",
                    "sha256_verified": true,
                    "size_bytes": 963000000
                  }
                ]
              }
            }
        """.trimIndent()
        val report = SelfwareJsonParser.parseLoadedModelsReport(loadJson)
        assertTrue(report.ok)
        assertFalse(report.routerReady)
        assertTrue(report.builderReady)
        assertEquals("single_resident_swap", report.memoryMode)
        assertTrue(report.isNeuralLiveReady)

        // Fail closed when verifiedModels is empty even under single_resident_swap.
        val unverified = LoadedModelsReport(
            ok = true,
            modelsDir = "/tmp",
            routerReady = false,
            builderReady = true,
            backend = "cpu-simd",
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            verifiedModels = emptyList(),
            memoryMode = "single_resident_swap"
        )
        assertFalse(unverified.isNeuralLiveReady)

        val voiceJson = """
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
                "generated_tokens": 196
              }
            }
        """.trimIndent()
        val cmd = SelfwareJsonParser.parseVoiceCommandResult(voiceJson)
        assertTrue(cmd.ok)
        assertEquals(640, cmd.reusedPrefixTokens)
        assertEquals(220, cmd.generatedTokens)
        assertEquals(24.0, cmd.timingsMs["route_ms"] ?: 0.0, 0.01)
        assertEquals(422.0, cmd.timingsMs["build_ms"] ?: 0.0, 0.01)
        assertEquals(446.0, cmd.timingsMs["total_ms"] ?: 0.0, 0.01)
    }
}
