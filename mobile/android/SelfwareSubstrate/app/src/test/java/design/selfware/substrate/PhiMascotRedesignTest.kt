package design.selfware.substrate

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MascotScreenContext
import design.selfware.substrate.bridge.PersonaCopyContext
import design.selfware.substrate.bridge.PersonaId
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwarePersonaFallback
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.PhiFacialPose
import design.selfware.substrate.ui.PhiMascotLod
import design.selfware.substrate.ui.PhiMascotLodSpec
import design.selfware.substrate.ui.PhiMascotSize
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiParametricGeometry
import design.selfware.substrate.ui.PhiPersonaVoiceBridge
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.accessibleAccentInk
import design.selfware.substrate.ui.compositeColorOver
import design.selfware.substrate.ui.orbRingColor
import design.selfware.substrate.ui.resolvePhiStatusPillColors
import design.selfware.substrate.ui.wcagContrastRatio
import design.selfware.substrate.voice.VoiceCaptureMode
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import design.selfware.substrate.voice.VoiceResponseMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CompletableFuture
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.math.PI
import kotlin.math.hypot

class PhiMascotRedesignTest {

    private fun contrastRatio(fg: Color, bg: Color): Double {
        val l1 = fg.luminance().toDouble()
        val l2 = bg.luminance().toDouble()
        return (maxOf(l1, l2) + 0.05) / (minOf(l1, l2) + 0.05)
    }

    @Test
    fun architecturalLightDarkChromeAndOrbRingStatesHaveZeroOrangeAndAaContrast() {
        val light = SelfwarePalette.Light
        val dark = SelfwarePalette.Dark

        assertEquals(Color(0xFFE11D48), light.statusBlocked)
        assertEquals(Color(0xFFE11D48), light.statusRose)
        assertEquals(Color(0xFFFB7185), dark.statusBlocked)
        assertEquals(Color(0xFFFB7185), dark.statusRose)
        assertEquals(light.statusNeutral, HonestStatusLevel.NEUTRAL.resolveColor(light))
        assertEquals(dark.statusNeutral, HonestStatusLevel.NEUTRAL.resolveColor(dark))

        val forbiddenOrangeChrome = setOf(
            Color(0xFFE07A24),
            Color(0xFFF59E0B),
            Color(0xFFFBBF24),
            Color(0xFFFDE047)
        )
        for (palette in listOf(light, dark)) {
            val colors = MascotExpressionState.entries.map { orbRingColor(it, palette) }
            colors.forEach { c ->
                assertFalse("Orb ring must never use orange/amber chrome: $c", c in forbiddenOrangeChrome)
            }
            assertEquals(palette.statusNeutral, orbRingColor(MascotExpressionState.IDLE, palette))
            assertEquals(palette.statusVerified, orbRingColor(MascotExpressionState.LISTENING, palette))
            assertEquals(palette.accent, orbRingColor(MascotExpressionState.THINKING, palette))
            assertEquals(palette.accentAlt, orbRingColor(MascotExpressionState.ACTIVE_PERIPHERAL, palette))
            assertEquals(palette.statusVerified, orbRingColor(MascotExpressionState.SUCCESS, palette))
            assertEquals(palette.statusRose, orbRingColor(MascotExpressionState.SKEPTICAL_ERROR, palette))
        }

        val forbiddenMoodHexes = setOf("#e07a24", "#f59e0b", "#fbbf24", "#fde047", "#a78bfa")
        for (mood in PhiMood.entries) {
            assertFalse(
                "PhiMood ${mood.name} accentHex must not be legacy orange/gold/violet: ${mood.spec.accentHex}",
                mood.spec.accentHex.lowercase() in forbiddenMoodHexes
            )
            val (_, lightTextArgb) = resolvePhiStatusPillColors(mood, isDark = false)
            val (_, darkTextArgb) = resolvePhiStatusPillColors(mood, isDark = true)
            assertTrue(
                "Light pill contrast < 4.5 for ${mood.name}",
                contrastRatio(Color(lightTextArgb), light.panel) >= 4.5
            )
            assertTrue(
                "Dark pill contrast < 4.5 for ${mood.name}",
                contrastRatio(Color(darkTextArgb), dark.panel) >= 4.5
            )
        }
    }

    @Test
    fun dualScaleLodKeepsCompactOrbEarsInsideRingAndEnlargesFeatures() {
        val heroLod = PhiMascotLodSpec.resolve(PhiMascotSize.HERO, 156f)
        assertEquals(PhiMascotLod.HERO, heroLod.lod)
        assertEquals(1.0f, heroLod.zoom, 1e-6f)
        assertEquals(1.0f, heroLod.featureScale, 1e-6f)
        assertTrue(heroLod.showSubPixelDetails)

        val compactLod = PhiMascotLodSpec.resolve(PhiMascotSize.COMPACT, 52f)
        assertEquals(PhiMascotLod.COMPACT, compactLod.lod)
        assertTrue(compactLod.zoom > 1.1f)
        assertTrue(compactLod.featureScale > 1.15f)
        assertTrue(compactLod.strokeScale > 1.3f)
        assertFalse(compactLod.showSubPixelDetails)

        // All sampled head/ear points at maximum ear perk stay inside circular orb clip radius (<= 95 in 200x200 space)
        for (step in 0..200) {
            val t = (2.0 * PI * step) / 200.0
            val (mx, my) = PhiParametricGeometry.headPoint(t, PhiParametricGeometry.EARS_MAX)
            val sx = (PhiParametricGeometry.ORIGIN_X + mx * PhiParametricGeometry.SCALE).toFloat()
            val sy = (PhiParametricGeometry.ORIGIN_Y + my * PhiParametricGeometry.SCALE).toFloat()
            val (tx, ty) = compactLod.transformPoint(sx, sy)
            val dist = hypot(tx - 100f, ty - 100f)
            assertTrue("Compact LOD ear/head point ($tx, $ty) clipped at dist=$dist", dist <= 95f)
        }
    }

    @Test
    fun allSixExpressionStatesHaveDistinctFacialGeometryAndMoodResolution() {
        val idle = PhiFacialPose.forState(MascotExpressionState.IDLE)
        val listening = PhiFacialPose.forState(MascotExpressionState.LISTENING)
        val thinking = PhiFacialPose.forState(MascotExpressionState.THINKING)
        val peripheral = PhiFacialPose.forState(MascotExpressionState.ACTIVE_PERIPHERAL)
        val success = PhiFacialPose.forState(MascotExpressionState.SUCCESS)
        val skeptical = PhiFacialPose.forState(MascotExpressionState.SKEPTICAL_ERROR)

        // Calm attentive idle (no 30% sleepy slit)
        assertTrue(idle.eyeOpenL >= 0.7f && idle.eyeOpenR >= 0.7f)
        assertEquals(idle.eyeOpenL, idle.eyeOpenR, 1e-6f)

        // Wide attentive listening
        assertEquals(1.0f, listening.eyeOpenL, 1e-6f)
        assertEquals(1.0f, listening.eyeOpenR, 1e-6f)
        assertTrue(listening.gazeY < 0f)

        // Thinking upward gaze + asymmetric smirk
        assertTrue(thinking.gazeX > 0.5f && thinking.gazeY < -0.5f)
        assertTrue(thinking.smirkSkew > 0.2f)

        // Active peripheral dilated pupils + asymmetric brow lift
        assertTrue(peripheral.pupilScale > 1.15f)
        assertNotEquals(peripheral.browLiftL, peripheral.browLiftR, 0.5f)

        // Success joyful eye arcs + full smile
        assertEquals(1.0f, success.eyeArc, 1e-6f)
        assertEquals(1.0f, success.smile, 1e-6f)

        // Skeptical/Error asymmetric squint + side-eye + crooked frown
        assertNotEquals(skeptical.eyeOpenL, skeptical.eyeOpenR, 0.1f)
        assertTrue(skeptical.gazeX < -0.5f)
        assertTrue(skeptical.smirkSkew < -0.2f)
        assertTrue(skeptical.smile < 0f)

        // All 6 poses are pairwise distinct
        val poses = listOf(idle, listening, thinking, peripheral, success, skeptical)
        assertEquals(6, poses.toSet().size)

        // MainActivity resolvePhiMood & resolveMascotExpressionState cover all 6 states + GUARD + SPARK
        assertEquals(
            PhiMood.GUARD,
            MainActivity.resolvePhiMood(
                isPrivacySheetOpen = true,
                voiceState = VoiceGuideState.Idle,
                isMorphing = false,
                morphStreamPreview = "",
                lastOperationSucceeded = false,
                hasError = false,
                activePeripheral = "ble_gatt"
            )
        )
        assertEquals(
            PhiMood.SPARK,
            MainActivity.resolvePhiMood(
                isPrivacySheetOpen = false,
                voiceState = VoiceGuideState.Idle,
                isMorphing = false,
                morphStreamPreview = "",
                lastOperationSucceeded = false,
                hasError = false,
                isEureka = true
            )
        )
        assertEquals(
            PhiMood.CURIOUS,
            MainActivity.resolvePhiMood(
                isPrivacySheetOpen = false,
                voiceState = VoiceGuideState.Idle,
                isMorphing = false,
                morphStreamPreview = "",
                lastOperationSucceeded = false,
                hasError = false,
                activePeripheral = "ble_pulse_ox"
            )
        )
        assertEquals(
            MascotExpressionState.ACTIVE_PERIPHERAL,
            MainActivity.resolveMascotExpressionState(
                voiceState = VoiceGuideState.Idle,
                isMorphing = false,
                lastOperationSucceeded = false,
                hasError = false,
                activePeripheral = "ble_pulse_ox"
            )
        )
        assertEquals(
            MascotExpressionState.SKEPTICAL_ERROR,
            MainActivity.resolveMascotExpressionState(
                voiceState = VoiceGuideState.Idle,
                isMorphing = false,
                lastOperationSucceeded = false,
                hasError = true
            )
        )
        assertEquals(
            MascotExpressionState.THINKING,
            MainActivity.resolveMascotExpressionState(
                voiceState = VoiceGuideState.RoutingIntent("Become a tracker"),
                isMorphing = false,
                lastOperationSucceeded = false,
                hasError = false
            )
        )
        assertEquals(
            MascotExpressionState.LISTENING,
            MainActivity.resolveMascotExpressionState(
                voiceState = VoiceGuideState.Listening(VoiceCaptureMode.PUSH_TO_TALK, "Hello"),
                isMorphing = false,
                lastOperationSucceeded = false,
                hasError = false
            )
        )
        assertEquals(
            MascotExpressionState.SUCCESS,
            MainActivity.resolveMascotExpressionState(
                voiceState = VoiceGuideState.Idle,
                isMorphing = false,
                lastOperationSucceeded = true,
                hasError = false
            )
        )
        assertEquals(
            MascotExpressionState.IDLE,
            MainActivity.resolveMascotExpressionState(
                voiceState = VoiceGuideState.Idle,
                isMorphing = false,
                lastOperationSucceeded = false,
                hasError = false
            )
        )
    }

    @Test
    fun personaVoiceBridgeProducesDistinctPromptsCaptionsAndVoiceAcksAcrossAllThreePersonas() {
        val prePrompts = PersonaId.entries.map { PhiPersonaVoiceBridge.resolveSystemPrePrompt(it) }
        val toneHints = PersonaId.entries.map { PhiPersonaVoiceBridge.resolveToneHint(it) }
        assertEquals(3, prePrompts.toSet().size)
        assertEquals(3, toneHints.toSet().size)
        assertTrue(prePrompts.all { it.contains("0 B cloud", ignoreCase = true) })

        for (screen in listOf(
            MascotScreenContext.LAUNCHER,
            MascotScreenContext.PRIVACY,
            MascotScreenContext.MICRO_APP
        )) {
            val outputs = PersonaId.entries.map { persona ->
                PhiPersonaVoiceBridge.resolveCopy(
                    context = PersonaCopyContext(
                        personaId = persona,
                        screen = screen,
                        state = MascotExpressionState.IDLE,
                        activeAppTitle = "Migraine Tracker"
                    ),
                    activePersona = persona
                )
            }
            assertEquals(3, outputs.map { it.caption }.toSet().size)
            assertEquals(3, outputs.map { it.compactHint }.toSet().size)
            outputs.forEach { out ->
                assertTrue(out.caption.isNotBlank())
                assertTrue(out.caption.codePointCount(0, out.caption.length) <= SelfwarePersonaFallback.MAX_CAPTION_CHARS)
                assertTrue(out.compactHint.codePointCount(0, out.compactHint.length) <= SelfwarePersonaFallback.MAX_COMPACT_HINT_CHARS)
                assertNotEquals(HexColor.AMBER_HEX, out.accentLightHex)
                assertNotEquals(HexColor.AMBER_HEX, out.accentDarkHex)
            }
            val sableOut = outputs.first { it.personaId == PersonaId.SABLE }
            assertFalse(sableOut.caption.contains("!"))
            assertFalse(sableOut.compactHint.contains("!"))
        }

        // Speculative voice acknowledgments across all 3 personas preserve domain keywords for VoiceGuideManager
        for (persona in PersonaId.entries) {
            val checklistAck = PhiPersonaVoiceBridge.renderSpeculativeAcknowledgment(persona, "Add medication checklist")
            val migraineAck = PhiPersonaVoiceBridge.renderSpeculativeAcknowledgment(persona, "Become a migraine tracker")
            val themeAck = PhiPersonaVoiceBridge.renderSpeculativeAcknowledgment(persona, "Switch to dark theme")
            assertTrue("Missing 'checklist' for $persona: $checklistAck", checklistAck.lowercase().contains("checklist"))
            assertTrue("Missing 'migraine' for $persona: $migraineAck", migraineAck.lowercase().contains("migraine"))
            assertTrue("Missing 'restyling' for $persona: $themeAck", themeAck.lowercase().contains("restyling"))
        }
    }

    @Test
    fun resolveCopyUsesStatelessHandleZeroWithoutAcquiringClientLock() {
        val unsafeClass = Class.forName("sun.misc.Unsafe")
        val unsafeField = unsafeClass.getDeclaredField("theUnsafe").apply { isAccessible = true }
        val unsafe = unsafeField.get(null)
        val allocateInstance = unsafeClass.getMethod("allocateInstance", Class::class.java)
        val busyClient = allocateInstance.invoke(unsafe, SelfwareSubstrateClient::class.java) as SelfwareSubstrateClient
        val clientLock = ReentrantLock()
        SelfwareSubstrateClient::class.java.getDeclaredField("lock").apply {
            isAccessible = true
            set(busyClient, clientLock)
        }
        SelfwareSubstrateClient::class.java.getDeclaredField("handle").apply {
            isAccessible = true
            setLong(busyClient, 1234L)
        }
        SelfwareSubstrateClient::class.java.getDeclaredField("activePersonaFallback").apply {
            isAccessible = true
            set(busyClient, PersonaId.ELAINE_FOX)
        }

        val lockAcquired = CountDownLatch(1)
        val releaseLock = CountDownLatch(1)
        val holderThread = Thread {
            clientLock.lock()
            try {
                lockAcquired.countDown()
                releaseLock.await(5, TimeUnit.SECONDS)
            } finally {
                clientLock.unlock()
            }
        }
        holderThread.start()
        assertTrue("Background thread failed to acquire client lock", lockAcquired.await(2, TimeUnit.SECONDS))

        try {
            for (persona in PersonaId.entries) {
                for (ctxPersona in listOf(null, persona)) {
                    val ctx = PersonaCopyContext(
                        personaId = ctxPersona,
                        screen = MascotScreenContext.LAUNCHER,
                        state = MascotExpressionState.THINKING,
                        activeAppTitle = "Migraine Tracker",
                        userTranscript = "Become a private migraine tracker"
                    )
                    val resolved = CompletableFuture.supplyAsync {
                        PhiPersonaVoiceBridge.resolveCopy(
                            context = ctx,
                            activePersona = persona,
                            client = busyClient
                        )
                    }.get(500, TimeUnit.MILLISECONDS)

                    val expected = SelfwareCoreJni.renderPersonaCopyOrFallback(
                        handle = 0L,
                        context = if (ctxPersona == null) ctx.copy(personaId = persona) else ctx,
                        activePersona = persona
                    )
                    assertEquals(expected, resolved)
                    assertEquals(persona, resolved.personaId)
                }
            }
            val ack = CompletableFuture.supplyAsync {
                PhiPersonaVoiceBridge.renderSpeculativeAcknowledgment(
                    personaId = PersonaId.ELAINE_FOX,
                    instruction = "Become a private migraine tracker",
                    client = busyClient
                )
            }.get(500, TimeUnit.MILLISECONDS)
            assertTrue(ack.lowercase().contains("migraine"))
        } finally {
            releaseLock.countDown()
            holderThread.join(2_000)
        }
    }

    @Test
    fun formatSpeakableAcknowledgmentPreservesAllTwentyFourDomainAcksThroughVoiceGuideShaping() {
        val domainCases = listOf(
            Triple("Switch to dark theme", null, listOf("restyling", "palette")),
            Triple("Add medication checklist", null, listOf("checklist", "medication")),
            Triple("Become a private migraine tracker", null, listOf("migraine", "tracker")),
            Triple("Become a Pomodoro focus timer", null, listOf("focus", "timer")),
            Triple("Become an encrypted expense log", null, listOf("expense")),
            Triple("Export my vault as JSON", null, listOf("export", "local")),
            Triple("Make this nicer", "Migraine Log", listOf("migraine log")),
            Triple("", null, listOf("app"))
        )
        val sableSecondClauseKeywords = listOf(
            "untouched",
            "encryption",
            "telemetry",
            "dependency",
            "synchronization",
            "storage",
            "bytes",
            "specification"
        )

        var totalChecked = 0
        for (persona in PersonaId.entries) {
            domainCases.forEachIndexed { idx, (instruction, appTitle, expectedKeywords) ->
                val rawAck = PhiPersonaVoiceBridge.renderSpeculativeAcknowledgment(
                    personaId = persona,
                    instruction = instruction,
                    activeAppTitle = appTitle
                )
                val speakable = PhiPersonaVoiceBridge.formatSpeakableAcknowledgment(rawAck)
                val shaped = VoiceGuideManager.shapeReplyForMode(
                    reply = speakable,
                    mode = VoiceResponseMode.BackgroundProgress(24)
                )
                assertTrue("Shaped ack was empty for $persona / $instruction", shaped.isNotBlank())
                assertTrue(
                    "Shaped ack exceeded 24 words for $persona / $instruction: '$shaped'",
                    shaped.split(Regex("\\s+")).size <= 24
                )
                val rawWords = rawAck.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }.size
                val shapedWords = shaped.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }.size
                assertTrue(
                    "Second clause truncated for $persona / '$instruction': raw='$rawAck' shaped='$shaped'",
                    shapedWords >= rawWords
                )
                for (kw in expectedKeywords) {
                    assertTrue(
                        "Keyword '$kw' lost after VoiceGuideManager shaping for $persona: '$shaped'",
                        shaped.lowercase().contains(kw)
                    )
                }
                if (persona == PersonaId.SABLE) {
                    assertFalse("Sable speakable ack must not contain '!': '$shaped'", shaped.contains('!'))
                    assertTrue(
                        "Sable second clause keyword '${sableSecondClauseKeywords[idx]}' lost: '$shaped'",
                        shaped.lowercase().contains(sableSecondClauseKeywords[idx])
                    )
                }
                totalChecked += 1
            }
        }
        assertEquals(24, totalChecked)

        // Preserves acronyms and first-person pronoun "I'm" while lowercasing standard clause continuations
        assertEquals(
            "Alert triggered \u2014 BLE sensor offline.",
            PhiPersonaVoiceBridge.formatSpeakableAcknowledgment("Alert triggered. BLE sensor offline.")
        )
        assertEquals(
            "Check complete \u2014 I'm ready locally.",
            PhiPersonaVoiceBridge.formatSpeakableAcknowledgment("Check complete. I'm ready locally.")
        )
        assertEquals(
            "Ugh, headaches \u2014 building your private migraine tracker right here on-device.",
            PhiPersonaVoiceBridge.formatSpeakableAcknowledgment(
                "Ugh, headaches. Building your private migraine tracker right here on-device."
            )
        )
    }

    @Test
    fun unifiedMoodAndExpressionStateHaveZeroDesyncAcrossAllStateCombinations() {
        val voiceStates = listOf(
            VoiceGuideState.Idle,
            VoiceGuideState.Listening(VoiceCaptureMode.PUSH_TO_TALK, ""),
            VoiceGuideState.Listening(VoiceCaptureMode.HANDS_FREE, "migraine"),
            VoiceGuideState.RoutingIntent("Become a tracker"),
            VoiceGuideState.BuildingMicroApp("Become a tracker", ""),
            VoiceGuideState.BuildingMicroApp("Become a tracker", "{\"app_id\":"),
            VoiceGuideState.Speaking("Ready."),
            VoiceGuideState.UnavailableOnDevice("Offline pack missing"),
            VoiceGuideState.Error("Mic fault")
        )
        val bools = listOf(false, true)
        val previews = listOf("", "{\"ui\":{}}")
        val peripherals = listOf(null, "", "ble_pulse_ox")

        var nonPrivacyCount = 0
        var privacyCount = 0
        var desyncCount = 0

        for (isPrivacy in bools) {
            for (voiceState in voiceStates) {
                val isListening = voiceState is VoiceGuideState.Listening
                for (isMorphing in bools) {
                    for (preview in previews) {
                        for (succeeded in bools) {
                            for (hasError in bools) {
                                for (peripheral in peripherals) {
                                    for (isEureka in bools) {
                                        val mood = MainActivity.resolvePhiMood(
                                            isPrivacySheetOpen = isPrivacy,
                                            voiceState = voiceState,
                                            isMorphing = isMorphing,
                                            morphStreamPreview = preview,
                                            lastOperationSucceeded = succeeded,
                                            hasError = hasError,
                                            activePeripheral = peripheral,
                                            isEureka = isEureka
                                        )
                                        val expr = MainActivity.resolveMascotExpressionState(
                                            voiceState = voiceState,
                                            isMorphing = isMorphing,
                                            lastOperationSucceeded = succeeded,
                                            hasError = hasError,
                                            activePeripheral = peripheral,
                                            isEureka = isEureka
                                        )
                                        if (isPrivacy) {
                                            privacyCount += 1
                                            assertEquals(PhiMood.GUARD, mood)
                                        } else {
                                            nonPrivacyCount += 1
                                            if (mood.toExpressionState(isListening) != expr) {
                                                desyncCount += 1
                                            }
                                            assertEquals(
                                                "Desync for vs=$voiceState morph=$isMorphing preview=$preview succ=$succeeded err=$hasError periph=$peripheral eureka=$isEureka",
                                                expr,
                                                mood.toExpressionState(isListening)
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assertEquals(864, nonPrivacyCount)
        assertEquals(864, privacyCount)
        assertEquals(1728, nonPrivacyCount + privacyCount)
        assertEquals(0, desyncCount)

        // Explicit edge checks for previously divergent branches
        val partialListeningMood = MainActivity.resolvePhiMood(
            isPrivacySheetOpen = false,
            voiceState = VoiceGuideState.Listening(VoiceCaptureMode.PUSH_TO_TALK, "migraine"),
            isMorphing = false,
            morphStreamPreview = "",
            lastOperationSucceeded = false,
            hasError = false
        )
        assertEquals(PhiMood.GREETING, partialListeningMood)
        assertEquals(MascotExpressionState.LISTENING, partialListeningMood.toExpressionState(isListening = true))

        val morphWhileListeningMood = MainActivity.resolvePhiMood(
            isPrivacySheetOpen = false,
            voiceState = VoiceGuideState.Listening(VoiceCaptureMode.PUSH_TO_TALK, "migraine"),
            isMorphing = true,
            morphStreamPreview = "{\"ui\":",
            lastOperationSucceeded = false,
            hasError = false
        )
        assertEquals(PhiMood.FLOW, morphWhileListeningMood)
        assertEquals(MascotExpressionState.THINKING, morphWhileListeningMood.toExpressionState(isListening = true))
        assertEquals(
            MascotExpressionState.THINKING,
            PhiFacialPose.forMood(morphWhileListeningMood, isListening = true).expressionState
        )
    }

    @Test
    fun compactLodContainsDynamicHeadTiltEarsWithinOrbAndScalesFeatures() {
        val compactLod = PhiMascotLodSpec.resolve(PhiMascotSize.COMPACT, 52f)
        assertEquals(PhiMascotLod.COMPACT, compactLod.lod)
        assertTrue(
            "Effective feature scale must be >= 1.35f, got ${compactLod.featureScale * compactLod.zoom}",
            compactLod.featureScale * compactLod.zoom >= 1.35f
        )
        assertTrue(
            "Effective stroke scale must be >= 1.35f, got ${compactLod.strokeScale * compactLod.zoom}",
            compactLod.strokeScale * compactLod.zoom >= 1.35f
        )

        val tilts = (-14..14).map { it * 0.5f } + listOf(-6.0f, -4.0f, -3.2f, 5.5f, 7.0f)
        val earLevels = (0..20).map { idx ->
            PhiParametricGeometry.EARS_MIN +
                (PhiParametricGeometry.EARS_MAX - PhiParametricGeometry.EARS_MIN) * (idx / 20.0)
        }
        val bobs = listOf(-0.9f, 0f, 0.9f)
        val breathOffsets = listOf(-0.9f, 0f, 0.9f)

        var maxObservedDist = 0f
        for (ears in earLevels) {
            for (step in 0..200) {
                val t = (2.0 * PI * step) / 200.0
                val (mx, my) = PhiParametricGeometry.headPoint(t, ears)
                val sx = (PhiParametricGeometry.ORIGIN_X + mx * PhiParametricGeometry.SCALE).toFloat()
                val sy = (PhiParametricGeometry.ORIGIN_Y + my * PhiParametricGeometry.SCALE).toFloat()
                for (tilt in tilts) {
                    for (bob in bobs) {
                        for (breathY in breathOffsets) {
                            val (tx, ty) = compactLod.transformHeadPoint(
                                x = sx,
                                y = sy,
                                rawHeadTiltDeg = tilt,
                                headCounterBob = bob,
                                breathY = breathY
                            )
                            val dist = hypot(tx - 100f, ty - 100f)
                            if (dist > maxObservedDist) maxObservedDist = dist
                            assertTrue(
                                "Compact LOD ear/head point ($tx, $ty) clipped at dist=$dist (tilt=$tilt, ears=$ears, bob=$bob, breathY=$breathY)",
                                dist <= 95f
                            )
                        }
                    }
                }
            }
        }
        assertTrue("Expected non-zero maxObservedDist, got $maxObservedDist", maxObservedDist > 60f)
    }

    @Test
    fun lightAndDarkBadgesSelectedRowsAndTokenPillMeetWcagAaContrastAcrossPanelAndPanelAlt() {
        val light = SelfwarePalette.Light
        val dark = SelfwarePalette.Dark

        // 1. Light HonestStatusBadge (VERIFIED, PARTIAL, BLOCKED, INFO, NEUTRAL) on panel & panelAlt + 6% badge fill
        assertEquals(Color(0xFF065F46), HonestStatusLevel.VERIFIED.resolveTextColor(light))
        for (level in HonestStatusLevel.entries) {
            val fg = level.resolveTextColor(light)
            val tint = level.resolveColor(light).copy(alpha = 0.06f)
            val panelBadgeBg = compositeColorOver(tint, light.panel)
            val panelAltBadgeBg = compositeColorOver(tint, light.panelAlt)

            val panelContrast = wcagContrastRatio(fg, light.panel)
            val panelAltContrast = wcagContrastRatio(fg, light.panelAlt)
            val panelBadgeContrast = wcagContrastRatio(fg, panelBadgeBg)
            val panelAltBadgeContrast = wcagContrastRatio(fg, panelAltBadgeBg)

            assertTrue(
                "Light $level on panel contrast < 4.5 ($panelContrast)",
                panelContrast >= 4.5
            )
            assertTrue(
                "Light $level on panelAlt contrast < 4.5 ($panelAltContrast)",
                panelAltContrast >= 4.5
            )
            assertTrue(
                "Light $level badge on panel contrast < 4.5 ($panelBadgeContrast)",
                panelBadgeContrast >= 4.5
            )
            assertTrue(
                "Light $level badge on panelAlt contrast < 4.5 ($panelAltBadgeContrast)",
                panelAltBadgeContrast >= 4.5
            )
        }

        // 2. Selected 12% #2563EB row background over Light panel (direct text & HonestStatusBadge 6% chip for every HonestStatusLevel)
        val selectedRowBg = compositeColorOver(light.accent.copy(alpha = 0.12f), light.panel)
        for (level in HonestStatusLevel.entries) {
            val fg = level.resolveTextColor(light)
            val badgeOverSelectedBg = compositeColorOver(
                level.resolveColor(light).copy(alpha = 0.06f),
                selectedRowBg
            )
            val directContrast = wcagContrastRatio(fg, selectedRowBg)
            val badgeContrast = wcagContrastRatio(fg, badgeOverSelectedBg)
            assertTrue(
                "Light $level on 12% selected row contrast < 4.5 ($directContrast)",
                directContrast >= 4.5
            )
            assertTrue(
                "Light $level 6% badge on 12% selected row contrast < 4.5 ($badgeContrast)",
                badgeContrast >= 4.5
            )
        }

        // 3. Dark HonestStatusBadge across panel & panelAlt + 14% badge fill
        for (level in HonestStatusLevel.entries) {
            val fg = level.resolveTextColor(dark)
            val tint = level.resolveColor(dark).copy(alpha = 0.14f)
            val panelBadgeBg = compositeColorOver(tint, dark.panel)
            val panelAltBadgeBg = compositeColorOver(tint, dark.panelAlt)

            assertTrue(
                "Dark $level on panel contrast < 4.5 (${wcagContrastRatio(fg, dark.panel)})",
                wcagContrastRatio(fg, dark.panel) >= 4.5
            )
            assertTrue(
                "Dark $level on panelAlt contrast < 4.5 (${wcagContrastRatio(fg, dark.panelAlt)})",
                wcagContrastRatio(fg, dark.panelAlt) >= 4.5
            )
            assertTrue(
                "Dark $level badge on panel contrast < 4.5 (${wcagContrastRatio(fg, panelBadgeBg)})",
                wcagContrastRatio(fg, panelBadgeBg) >= 4.5
            )
            assertTrue(
                "Dark $level badge on panelAlt contrast < 4.5 (${wcagContrastRatio(fg, panelAltBadgeBg)})",
                wcagContrastRatio(fg, panelAltBadgeBg) >= 4.5
            )
        }

        // 4. Streaming "$streamedTokenCount tok" pill (14% accent over panelAlt) in Light & Dark for default + custom accents
        val lightAccents = listOf(
            light.accent,
            light.accentAlt,
            Color(0xFF10B981),
            Color(0xFF7C3AED),
            Color(0xFFF59E0B),
            Color(0xFFEC4899)
        )
        assertEquals(
            Color(0xFF1D4ED8),
            accessibleAccentInk(
                accent = light.accent,
                background = compositeColorOver(light.accent.copy(alpha = 0.14f), light.panelAlt),
                isDark = false
            )
        )
        for (accent in lightAccents) {
            val pillBg = compositeColorOver(accent.copy(alpha = 0.14f), light.panelAlt)
            val pillInk = accessibleAccentInk(accent = accent, background = pillBg, isDark = false)
            val ratio = wcagContrastRatio(pillInk, pillBg)
            assertTrue("Light 14% tok pill contrast < 4.5 for $accent ($ratio)", ratio >= 4.5)

            val panelAltInk = accessibleAccentInk(accent = accent, background = light.panelAlt, isDark = false)
            assertTrue(
                "Light panelAlt text contrast < 4.5 for $accent (${wcagContrastRatio(panelAltInk, light.panelAlt)})",
                wcagContrastRatio(panelAltInk, light.panelAlt) >= 4.5
            )
        }

        val darkAccents = listOf(
            dark.accent,
            dark.accentAlt,
            Color(0xFF2563EB),
            Color(0xFF10B981),
            Color(0xFF7C3AED)
        )
        assertEquals(
            dark.accent,
            accessibleAccentInk(
                accent = dark.accent,
                background = compositeColorOver(dark.accent.copy(alpha = 0.14f), dark.panelAlt),
                isDark = true
            )
        )
        for (accent in darkAccents) {
            val pillBg = compositeColorOver(accent.copy(alpha = 0.14f), dark.panelAlt)
            val pillInk = accessibleAccentInk(accent = accent, background = pillBg, isDark = true)
            val ratio = wcagContrastRatio(pillInk, pillBg)
            assertTrue("Dark 14% tok pill contrast < 4.5 for $accent ($ratio)", ratio >= 4.5)
        }
    }
}
