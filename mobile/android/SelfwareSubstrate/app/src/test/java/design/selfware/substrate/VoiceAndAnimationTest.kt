package design.selfware.substrate

import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.ui.LiquidSubstrateMotion
import design.selfware.substrate.voice.OfflineVoiceCandidate
import design.selfware.substrate.voice.PcmSpectrumAnalyzer
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import design.selfware.substrate.voice.VoiceResponseMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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
        assertEquals(1.06f, clauses[0].pitch, 1e-6f)
        assertEquals(1.05f, clauses[0].speechRate, 1e-6f)
        assertEquals(60L, clauses[1].pauseBeforeMs)
        assertEquals(1.01f, clauses[1].pitch, 1e-6f)
        assertEquals(1.05f, clauses[1].speechRate, 1e-6f)
        assertEquals(60L, clauses[2].pauseBeforeMs)
        assertEquals(0.98f, clauses[2].pitch, 1e-6f)
        assertEquals(1.02f, clauses[2].speechRate, 1e-6f)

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

    @Test
    fun offlineVoiceRankingExcludesNoveltyAndPrefersBritishIrishWarmth() {
        val candidates = listOf(
            OfflineVoiceCandidate(name = "Albert", localeTag = "en-US", quality = 500),
            OfflineVoiceCandidate(name = "Zarvox", localeTag = "en-US", quality = 500),
            OfflineVoiceCandidate(name = "Bubbles", localeTag = "en-US", quality = 400),
            OfflineVoiceCandidate(name = "Eddy", localeTag = "en-US", quality = 400),
            OfflineVoiceCandidate(name = "en-gb-x-gba-network", localeTag = "en-GB", quality = 500, isNetworkRequired = true),
            OfflineVoiceCandidate(name = "en-gb-x-gba-notinstalled", localeTag = "en-GB", quality = 500, notInstalled = true),
            OfflineVoiceCandidate(name = "en-ie-x-male-local", localeTag = "en-IE", quality = 500),
            OfflineVoiceCandidate(name = "en-au-x-auc-local", localeTag = "en-AU", quality = 400),
            OfflineVoiceCandidate(name = "en-au-x-aua-local", localeTag = "en-AU", quality = 400),
            OfflineVoiceCandidate(name = "en-us-x-sfg-local", localeTag = "en-US", quality = 400),
            OfflineVoiceCandidate(name = "en-us-x-iob-local", localeTag = "en-US", quality = 400),
            OfflineVoiceCandidate(name = "en-us-x-tpf-local", localeTag = "en-US", quality = 400),
            OfflineVoiceCandidate(name = "en-ie-x-female-local", localeTag = "en-IE", quality = 400),
            OfflineVoiceCandidate(name = "en-gb-x-rjs-local", localeTag = "en-GB", quality = 400),
            OfflineVoiceCandidate(name = "en-gb-x-gbc-local", localeTag = "en-GB", quality = 400),
            OfflineVoiceCandidate(name = "en-gb-x-gba-local", localeTag = "en-GB", quality = 400)
        )

        val ranked = VoiceGuideManager.rankOfflineVoices(candidates)
        assertFalse(ranked.any { VoiceGuideManager.isNoveltyOrExcludedVoice(it.name) })
        assertFalse(ranked.any { it.isNetworkRequired || it.notInstalled })
        assertEquals(
            listOf(
                "en-gb-x-gba-local",
                "en-gb-x-gbc-local",
                "en-gb-x-rjs-local",
                "en-ie-x-female-local",
                "en-us-x-tpf-local",
                "en-us-x-iob-local",
                "en-us-x-sfg-local",
                "en-au-x-aua-local",
                "en-au-x-auc-local",
                "en-ie-x-male-local"
            ),
            ranked.map { it.name }
        )
        assertEquals("en-gb-x-gba-local", ranked.first().name)

        val gbaIdx = ranked.indexOfFirst { it.name == "en-gb-x-gba-local" }
        val gbcIdx = ranked.indexOfFirst { it.name == "en-gb-x-gbc-local" }
        val ieIdx = ranked.indexOfFirst { it.name == "en-ie-x-female-local" }
        val tpfIdx = ranked.indexOfFirst { it.name == "en-us-x-tpf-local" }
        assertTrue(gbaIdx in 0 until gbcIdx)
        assertTrue(gbcIdx < ieIdx)
        assertTrue(ieIdx < tpfIdx)

        // Never fall back blindly to novelty voices when no valid non-novelty offline voice exists,
        // including all 26 novelty names and locale/quality suffixes (e.g. "Albert (en-US)", "Zarvox Enhanced").
        val all26Novelty = listOf(
            "Albert", "Bad News", "Bahh", "Bells", "Boing", "Bubbles", "Cellos",
            "Eddy", "Flo", "Fred", "Good News", "Grandma", "Grandpa", "Jester",
            "Junior", "Organ", "Ralph", "Reed", "Rocko", "Sandy", "Shelley",
            "Superstar", "Trinoids", "Whisper", "Wobble", "Zarvox"
        )
        for (novelty in all26Novelty) {
            assertTrue("Expected novelty voice '$novelty' to be excluded", VoiceGuideManager.isNoveltyOrExcludedVoice(novelty))
        }
        assertTrue(VoiceGuideManager.isNoveltyOrExcludedVoice("Albert (en-US)"))
        assertTrue(VoiceGuideManager.isNoveltyOrExcludedVoice("Zarvox Enhanced"))
        assertTrue(VoiceGuideManager.isNoveltyOrExcludedVoice("Bubbles-local"))
        assertFalse(VoiceGuideManager.isNoveltyOrExcludedVoice("Freddie (en-GB)"))
        assertNull(
            VoiceGuideManager.selectBestOfflineVoice(
                listOf(
                    OfflineVoiceCandidate(name = "Albert", localeTag = "en-US"),
                    OfflineVoiceCandidate(name = "Albert (en-US)", localeTag = "en-US", quality = 500),
                    OfflineVoiceCandidate(name = "Zarvox Enhanced", localeTag = "en-US", quality = 500),
                    OfflineVoiceCandidate(name = "Bubbles-local", localeTag = "en-US", quality = 400),
                    OfflineVoiceCandidate(name = "Zarvox", localeTag = "en-US")
                )
            )
        )
    }

    @Test
    fun voiceResponseModeShapingAndHeadlessDiagnosticsWorkCleanly() {
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Please read the full summary aloud"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Please read the summary aloud"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Please read the summary I wrote yesterday"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Can you read the summary from yesterday?"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Read the summary I wrote 3 days ago"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Please read the summary I wrote 3 days ago"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Read that report I wrote earlier"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Hey Phi, read the summary I wrote 3 days ago"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Ok Phi, read the disclaimer I saw last week"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Phi, read the summary I wrote yesterday"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Read the summary"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("I read it, please read the disclaimer aloud"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Can we read the summary?"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Should we read the disclaimer?"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("I want you to read the summary aloud"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Read my disclaimer to me"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Read me the disclaimer"))
        assertTrue(VoiceGuideManager.isExplicitUserReadRequest("Read me my notes"))
        assertTrue(
            VoiceGuideManager.isExplicitUserReadRequest(
                "I already read the summary, now please read the disclaimer aloud"
            )
        )
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I read the summary"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("We read the summary"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("They read the disclaimer"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("He read the summary"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("She read the disclaimer"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I didn't ask you to read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I'd rather you not read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Would rather you not recite that"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("No need to read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I don't need you to read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Hey Phi, I read the summary"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I don't want you to read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I do not want you to recite that"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Do not read aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Don't read my notes"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Never read aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Stop reading"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Don't you read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Do not you read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Don't you dare read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Do not ever read my notes"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Why don't you read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Could you not read that aloud"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Would you not read my notes"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Can you not read the disclaimer"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I already read the summary"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I read the summary yesterday"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I read the notes last night"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I read the summary yesterday morning"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I read the disclaimer last week and loved it"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I read the disclaimer earlier"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("I read the summary last month"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Is it already ready?"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Open thread view"))
        assertFalse(VoiceGuideManager.isExplicitUserReadRequest("Make this read-only"))

        // Iteration 8 F5 cross-language parity regressions.
        val parityShouldRead = listOf(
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
            "Please r\u200Bead the summary",
            // Iteration 11 F5 positive regressions
            "Please read² the summary",
            "Please r\u034Fead the summary",
            "Please r\u202Fead the summary",
            "Please\u202Fread\u202Fthe\u202Fsummary",
            "Please r" + String(Character.toChars(0xE0061)) + "ead the summary",
            // Iteration 12 F5 positive regressions
            "Please r\u200Aead the summary",
            "Please read\u034Fthe summary",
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
            "Which of the summaries do you want to really carefully read?"
        )
        for (utterance in parityShouldRead) {
            assertTrue("Expected true for '$utterance'", VoiceGuideManager.isExplicitUserReadRequest(utterance))
        }
        val parityShouldNotRead = listOf(
            "We didn't read the summary",
            "I didn't read the summary",
            "They didn't read the disclaimer",
            "We haven't read the summary",
            "I had read the summary",
            "We just read the summary",
            "We've read the summary",
            "I wasn't asking you to read that aloud",
            "I wouldn't ask you to read that aloud",
            "I didn\u2019t ask you to read that aloud",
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
            "I didn't ask you to r\u200Bead that",
            // Iteration 11 F5 negative regressions
            "Did Charlie read the summary?",
            "Did Maria recite the disclaimer?",
            "Does Phi read the summary?",
            "Last time Charlie read the summary",
            "Click here to read the summary",
            "I want to read the summary myself",
            "Stop asking me to read the summary",
            "Did café read the summary?",
            "I didn't ask you to r" + String(Character.toChars(0xE0061)) + "ead that",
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
            "Open the th\u034Fread",
            "I al\u200Bready read the summary",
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
            "Which of your colleagues would you ask to read the summary?"
        )
        for (utterance in parityShouldNotRead) {
            assertFalse("Expected false for '$utterance'", VoiceGuideManager.isExplicitUserReadRequest(utterance))
        }

        val verbose = "Building your private tracker using LFM3 1.7B locally with extra status words here. Second sentence excluded."
        val brief = VoiceGuideManager.shapeReplyForMode(verbose, VoiceResponseMode.BackgroundProgress(12))
        assertTrue(brief.split(Regex("\\s+")).size <= 12)
        assertFalse(brief.contains("Second sentence"))
        assertEquals(verbose, VoiceGuideManager.shapeReplyForMode(verbose, VoiceResponseMode.ExplicitUserReadRequest))

        val manager = VoiceGuideManager.createForTesting()
        try {
            val diag = manager.verifyVoiceCapabilities()
            assertTrue(diag.isHeadless)
            assertTrue(diag.ttsNetworkSynthesisDisabled)
            assertEquals("headless", diag.sttMode)
        } finally {
            manager.shutdown()
        }
    }
}
