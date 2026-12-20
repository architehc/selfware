package design.selfware.substrate

import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MascotScreenContext
import design.selfware.substrate.bridge.PersonaCopyContext
import design.selfware.substrate.bridge.PersonaId
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwarePersonaFallback
import design.selfware.substrate.ui.PhiPersonaVoiceBridge
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceResponseMode
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PersonaBridgeTest {

    @Test
    fun hexColorPreservesAmberDefaultAndSupportsCobaltFallback() {
        assertEquals(HexColor.AMBER_ARGB, HexColor.parseArgb(null))
        assertEquals(HexColor.AMBER_HEX, HexColor.normalize(null))
        assertEquals("#3B82F6", HexColor.COBALT_HEX)
        assertEquals(0xFF3B82F6L, HexColor.COBALT_ARGB)
        assertEquals(HexColor.COBALT_ARGB, HexColor.parseArgb(null, HexColor.COBALT_ARGB))
        assertEquals(HexColor.COBALT_HEX, HexColor.normalize("invalid", HexColor.COBALT_HEX))
        assertEquals(0xFF10B981L, HexColor.parseArgb("#10b981", HexColor.COBALT_ARGB))
    }

    @Test
    fun personaBridgeHostJniAndJvmFallbackTwinRenderConsistentProfilesAndCopy() {
        if (SelfwareCoreJni.isHostJniRequired()) {
            assertTrue("Expected Host-JNI loaded when selfware.require.host.jni=true", SelfwareCoreJni.isLoaded)
        }

        val profiles = SelfwareCoreJni.listPersonasOrFallback()
        assertEquals(3, profiles.size)
        assertEquals(listOf(PersonaId.ELAINE_FOX, PersonaId.NEON, PersonaId.SABLE), profiles.map { it.id })

        val copyCtx = PersonaCopyContext(
            screen = MascotScreenContext.PRIVACY,
            state = MascotExpressionState.SUCCESS,
            userTranscript = "Switch to violet dark theme"
        )
        val out = SelfwareCoreJni.renderPersonaCopyOrFallback(
            handle = 0L,
            context = copyCtx,
            activePersona = PersonaId.NEON
        )
        assertEquals(PersonaId.NEON, out.personaId)
        assertEquals("#10B981", out.accentLightHex)
        assertEquals("#34D399", out.accentDarkHex)
        assertTrue(out.voiceAck.lowercase().contains("restyling"))

        // Also verify pure-Kotlin JvmFallbackTwin directly for 1:1 parity
        val fallbackOut = SelfwarePersonaFallback.renderCopy(copyCtx, PersonaId.NEON)
        assertEquals(PersonaId.NEON, fallbackOut.personaId)
        assertEquals("#10B981", fallbackOut.accentLightHex)
        assertEquals("#34D399", fallbackOut.accentDarkHex)
        assertTrue(fallbackOut.voiceAck.lowercase().contains("restyling"))
    }

    @Test
    fun fallbackMatrix90CombinationsBoundsDistinctVoicesAndSableZeroExclamation() {
        val allCaptions = mutableSetOf<String>()
        val allCompactHints = mutableSetOf<String>()

        for (screen in MascotScreenContext.entries) {
            for (state in MascotExpressionState.entries) {
                val cellCaptions = mutableSetOf<String>()
                for (persona in PersonaId.entries) {
                    val out = SelfwarePersonaFallback.renderCopy(
                        PersonaCopyContext(
                            personaId = persona,
                            screen = screen,
                            state = state,
                            activeAppTitle = "Migraine Log",
                            activePeripheral = "BLE Pulse Ox",
                            userTranscript = "Add a medication checklist",
                            isAirgapped = true,
                            isNeuralLive = true
                        )
                    )
                    assertTrue(out.caption.isNotEmpty() && out.caption.length <= 110)
                    assertTrue(out.caption.length <= 100)
                    assertTrue(out.compactHint.isNotEmpty() && out.compactHint.length <= 36)
                    assertTrue(out.voiceAck.lowercase().contains("checklist"))
                    assertFalse(out.caption.contains("http://") || out.caption.contains("https://"))
                    assertFalse(out.accentLightHex.equals("#E07A24", ignoreCase = true))
                    assertFalse(out.accentDarkHex.equals("#F59E0B", ignoreCase = true))

                    if (persona == PersonaId.SABLE) {
                        assertFalse(out.caption.contains('!'))
                        assertFalse(out.compactHint.contains('!'))
                        assertFalse(out.voiceAck.contains('!'))
                        assertFalse(out.systemPrePrompt.contains('!'))
                        assertFalse(out.builderSpeakToneHint.contains('!'))
                    }

                    cellCaptions.add(out.caption)
                    allCaptions.add(out.caption)
                    allCompactHints.add("${persona.wireValue}:${state.wireValue}:${out.compactHint}")
                }
                assertEquals(3, cellCaptions.size)
            }
        }
        assertEquals(90, allCaptions.size)
        assertEquals(18, allCompactHints.size)
    }

    @Test
    fun jsonParserDecodesRustWireSnakeCaseAndCamelCasePayloads() {
        val listJson = """
            {
              "ok": true,
              "default_persona": "elaine_fox",
              "personas": [
                {
                  "id": "elaine_fox",
                  "display_name": "Phi · Elaine",
                  "tagline": "Sharp-tongued studio realist · 0 B cloud",
                  "system_pre_prompt": "Elaine local prompt",
                  "builder_speak_tone_hint": "Tone: crisp",
                  "accent_light_hex": "#3B82F6",
                  "accent_dark_hex": "#60A5FA",
                  "ring_accent_hex": "#3B82F6"
                },
                {
                  "id": "neon",
                  "displayName": "Neon",
                  "tagline": "Optimistic local mad-scientist · 0 B cloud",
                  "systemPrePrompt": "Neon local prompt",
                  "builderSpeakToneHint": "Tone: upbeat",
                  "accentLightHex": "#10B981",
                  "accentDarkHex": "#34D399",
                  "ringAccentHex": "#10B981"
                },
                {
                  "id": "sable",
                  "display_name": "Sable",
                  "tagline": "Calm architectural minimalist · 0 B cloud",
                  "system_pre_prompt": "Sable local prompt",
                  "builder_speak_tone_hint": "Tone: calm",
                  "accent_light_hex": "#64748B",
                  "accent_dark_hex": "#94A3B8",
                  "ring_accent_hex": "#64748B"
                }
              ]
            }
        """.trimIndent()
        val parsedList = SelfwareJsonParser.parsePersonasList(listJson)
        assertEquals(3, parsedList.size)
        assertEquals("Phi · Elaine", parsedList[0].displayName)
        assertEquals("#60A5FA", parsedList[0].accentDarkHex)
        assertEquals("#10B981", parsedList[1].accentLightHex)
        assertEquals("#64748B", parsedList[2].ringAccentHex)

        val setJson = """
            {
              "ok": true,
              "active_persona": "sable",
              "profile": {
                "id": "sable",
                "display_name": "Sable",
                "tagline": "Calm architectural minimalist · 0 B cloud",
                "system_pre_prompt": "Sable prompt",
                "builder_speak_tone_hint": "Tone: calm",
                "accent_light_hex": "#64748B",
                "accent_dark_hex": "#94A3B8",
                "ring_accent_hex": "#64748B"
              }
            }
        """.trimIndent()
        val setProfile = SelfwareJsonParser.parseSetPersonaResponse(setJson)
        assertEquals(PersonaId.SABLE, setProfile.id)
        assertEquals("#94A3B8", setProfile.accentDarkHex)

        val encoded = JSONObject(
            SelfwareJsonParser.encodePersonaCopyContext(
                PersonaCopyContext(
                    personaId = PersonaId.NEON,
                    screen = MascotScreenContext.MICRO_APP,
                    state = MascotExpressionState.ACTIVE_PERIPHERAL,
                    activeAppTitle = "Migraine Log",
                    activePeripheral = "BLE Pulse Ox",
                    userTranscript = "Become a migraine tracker",
                    isAirgapped = true,
                    isNeuralLive = false
                )
            )
        )
        assertEquals("neon", encoded.getString("persona_id"))
        assertEquals("micro_app", encoded.getString("screen"))
        assertEquals("active_peripheral", encoded.getString("state"))
        assertEquals("BLE Pulse Ox", encoded.getString("active_peripheral"))

        val copyJson = """
            {
              "ok": true,
              "persona_id": "sable",
              "system_pre_prompt": "Sable prompt",
              "builder_speak_tone_hint": "Tone: calm",
              "caption": "Local substrate ready. Zero external network egress permitted.",
              "compact_hint": "0 B egress. Ready.",
              "voice_ack": "Constructing local migraine tracker. No telemetry leaves this device.",
              "accent_light_hex": "#64748B",
              "accent_dark_hex": "#94A3B8",
              "ring_accent_hex": "#64748B"
            }
        """.trimIndent()
        val parsedCopy = SelfwareJsonParser.parsePersonaCopyOutput(copyJson)
        assertEquals(PersonaId.SABLE, parsedCopy.personaId)
        assertEquals("0 B egress. Ready.", parsedCopy.compactHint)
        assertTrue(parsedCopy.voiceAck.lowercase().contains("migraine"))
    }

    @Test
    fun unicodeEmojiTruncationPreservesSurrogatePairsAndMatchesRustSwift() {
        val thirteenRockets = "🚀".repeat(13)
        val thirteenOut = SelfwarePersonaFallback.renderCopy(
            PersonaCopyContext(
                personaId = PersonaId.ELAINE_FOX,
                screen = MascotScreenContext.MICRO_APP,
                state = MascotExpressionState.SUCCESS,
                activeAppTitle = thirteenRockets
            )
        )
        assertFalse(hasUnpairedSurrogate(thirteenOut.caption))
        assertEquals(
            "Updated $thirteenRockets cleanly. Honestly, even I'm mildly impressed.",
            thirteenOut.caption
        )
        assertTrue(thirteenOut.caption.codePointCount(0, thirteenOut.caption.length) <= 100)

        val emojiPrefixOut = SelfwarePersonaFallback.renderCopy(
            PersonaCopyContext(
                personaId = PersonaId.ELAINE_FOX,
                screen = MascotScreenContext.MICRO_APP,
                state = MascotExpressionState.SUCCESS,
                activeAppTitle = "🚀🎉🦊🔥🌟💫 AlphaBetaGammaDelta"
            )
        )
        assertFalse(hasUnpairedSurrogate(emojiPrefixOut.caption))
        assertEquals(
            "Updated 🚀🎉🦊🔥🌟💫 AlphaBetaGammaDe\u2026 cleanly. Honestly, even I'm mildly impressed.",
            emojiPrefixOut.caption
        )
        assertTrue(emojiPrefixOut.caption.codePointCount(0, emojiPrefixOut.caption.length) <= 100)

        val wordBreakOut = SelfwarePersonaFallback.renderCopy(
            PersonaCopyContext(
                personaId = PersonaId.ELAINE_FOX,
                screen = MascotScreenContext.MICRO_APP,
                state = MascotExpressionState.SUCCESS,
                activeAppTitle = "🚀🎉🦊🔥🌟💫 AlphaBeta GammaDelta"
            )
        )
        assertFalse(hasUnpairedSurrogate(wordBreakOut.caption))
        assertEquals(
            "Updated 🚀🎉🦊🔥🌟💫 AlphaBeta\u2026 cleanly. Honestly, even I'm mildly impressed.",
            wordBreakOut.caption
        )

        val thirtyRocketsOut = SelfwarePersonaFallback.renderCopy(
            PersonaCopyContext(
                personaId = PersonaId.ELAINE_FOX,
                screen = MascotScreenContext.MICRO_APP,
                state = MascotExpressionState.SUCCESS,
                activeAppTitle = "🚀".repeat(30)
            )
        )
        assertFalse(hasUnpairedSurrogate(thirtyRocketsOut.caption))
        assertEquals(
            "Updated ${"🚀".repeat(23)}\u2026 cleanly. Honestly, even I'm mildly impressed.",
            thirtyRocketsOut.caption
        )
        assertTrue(thirtyRocketsOut.caption.codePointCount(0, thirtyRocketsOut.caption.length) <= 100)
    }

    private fun hasUnpairedSurrogate(text: String): Boolean {
        var i = 0
        while (i < text.length) {
            val ch = text[i]
            if (Character.isHighSurrogate(ch)) {
                if (i + 1 >= text.length || !Character.isLowSurrogate(text[i + 1])) {
                    return true
                }
                i += 2
            } else if (Character.isLowSurrogate(ch)) {
                return true
            } else {
                i += 1
            }
        }
        return false
    }

    @Test
    fun speakableAcknowledgmentHandlesMultiPunctuationAndAbbreviationsWithoutVoiceTruncation() {
        val adversarialTitles = listOf(
            "Foo... Bar" to listOf("foo", "bar"),
            "Wait?! App" to listOf("wait", "app"),
            "Alert!!" to listOf("alert"),
            "Dr. Smith" to listOf("dr smith"),
            "e.g. Log" to listOf("e.g log"),
            "v2.0 Log" to listOf("v2.0 log")
        )
        val expectedPersonaTrailing = mapOf(
            PersonaId.ELAINE_FOX to listOf("locally", "0 b cloud", "zero drama"),
            PersonaId.NEON to listOf("on-device", "pure local compute"),
            PersonaId.SABLE to listOf("locally", "zero bytes leave the device")
        )

        for (persona in PersonaId.entries) {
            for ((title, expectedTitleFragments) in adversarialTitles) {
                val rawAck = PhiPersonaVoiceBridge.renderSpeculativeAcknowledgment(
                    personaId = persona,
                    instruction = "Make this nicer",
                    activeAppTitle = title
                )
                val speakable = PhiPersonaVoiceBridge.formatSpeakableAcknowledgment(rawAck)
                val shaped = VoiceGuideManager.shapeReplyForMode(
                    reply = speakable,
                    mode = VoiceResponseMode.BackgroundProgress(24)
                )

                assertTrue("Shaped ack blank for $persona / '$title'", shaped.isNotBlank())
                for (fragment in expectedTitleFragments) {
                    assertTrue(
                        "Title fragment '$fragment' dropped for $persona / '$title': speakable='$speakable' shaped='$shaped'",
                        shaped.lowercase().contains(fragment)
                    )
                }
                for (trailing in expectedPersonaTrailing.getValue(persona)) {
                    assertTrue(
                        "Trailing confirmation '$trailing' dropped for $persona / '$title': raw='$rawAck' speakable='$speakable' shaped='$shaped'",
                        shaped.lowercase().contains(trailing)
                    )
                }
                assertFalse(
                    "Abbreviation split awkwardly with em-dash for '$title': '$shaped'",
                    shaped.contains("Dr \u2014") || shaped.contains("e.g \u2014")
                )
                if (persona == PersonaId.SABLE) {
                    assertFalse("Sable ack must not contain '!': '$shaped'", shaped.contains('!'))
                }
            }
        }

        // Consecutive single-word sentences and mixed abbreviations + real sentence breaks must never drop clauses
        val chained = PhiPersonaVoiceBridge.formatSpeakableAcknowledgment("Wait. Alert!! Locally.")
        assertEquals("Wait \u2014 alert \u2014 locally.", chained)
        assertEquals(
            "Wait \u2014 alert \u2014 locally.",
            VoiceGuideManager.shapeReplyForMode(chained, VoiceResponseMode.BackgroundProgress(24))
        )

        val abbrevPlusBreak = PhiPersonaVoiceBridge.formatSpeakableAcknowledgment(
            "Checking Mr. & Mrs. Jones. Local telemetry stays at 0 B."
        )
        assertEquals("Checking Mr & Mrs Jones \u2014 local telemetry stays at 0 B.", abbrevPlusBreak)
        assertEquals(
            "Checking Mr & Mrs Jones \u2014 local telemetry stays at 0 B.",
            VoiceGuideManager.shapeReplyForMode(abbrevPlusBreak, VoiceResponseMode.BackgroundProgress(24))
        )
    }
}
