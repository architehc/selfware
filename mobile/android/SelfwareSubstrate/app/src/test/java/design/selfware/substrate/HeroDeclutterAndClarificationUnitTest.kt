package design.selfware.substrate

import design.selfware.substrate.bridge.AmbientCurveBackdropModel
import design.selfware.substrate.bridge.CurvePolarity
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.ui.HeroStallGuideLogic
import design.selfware.substrate.ui.HeroStallGuideStage
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HeroDeclutterAndClarificationUnitTest {

    @Test
    fun stallGuideTransitionsDeterministicallyAt4_5sAnd9_0sAndClearsOnInteraction() {
        assertEquals(
            HeroStallGuideStage.ACTIVE,
            HeroStallGuideLogic.resolveStage(0L, hasInteracted = false, isListening = false, isMorphing = false)
        )
        assertEquals(
            HeroStallGuideStage.ACTIVE,
            HeroStallGuideLogic.resolveStage(4_499L, hasInteracted = false, isListening = false, isMorphing = false)
        )
        assertEquals(
            HeroStallGuideStage.GUIDE_PRIMARY_CTA,
            HeroStallGuideLogic.resolveStage(4_500L, hasInteracted = false, isListening = false, isMorphing = false)
        )
        assertEquals(
            HeroStallGuideStage.GUIDE_PRIMARY_CTA,
            HeroStallGuideLogic.resolveStage(8_999L, hasInteracted = false, isListening = false, isMorphing = false)
        )
        assertEquals(
            HeroStallGuideStage.GUIDE_FLOATING_ORB,
            HeroStallGuideLogic.resolveStage(9_000L, hasInteracted = false, isListening = false, isMorphing = false)
        )
        assertEquals(
            HeroStallGuideStage.ACTIVE,
            HeroStallGuideLogic.resolveStage(15_000L, hasInteracted = true, isListening = false, isMorphing = false)
        )
        assertEquals(
            HeroStallGuideStage.ACTIVE,
            HeroStallGuideLogic.resolveStage(15_000L, hasInteracted = false, isListening = true, isMorphing = false)
        )
        assertEquals(
            HeroStallGuideStage.ACTIVE,
            HeroStallGuideLogic.resolveStage(15_000L, hasInteracted = false, isListening = false, isMorphing = true)
        )
    }

    @Test
    fun ambientCurveClampsOpacityToWcagAaaBoundsAndParsesJson() {
        val raw = JSONObject(
            """
            {
              "normalized_points": [0.1, 0.45, 0.72, 0.95],
              "polarity": "rising",
              "intensity": 0.99,
              "observed_subject": "Spend",
              "window_label": "7d"
            }
            """.trimIndent()
        )
        val parsed = SelfwareJsonParser.parseAmbientCurveObject(raw)
        assertNotNull(parsed)
        assertEquals(CurvePolarity.RISING, parsed!!.polarity)
        assertEquals(0.22f, parsed.clampedIntensity, 1e-5f)
        assertEquals(4, parsed.normalizedPoints.size)

        val tooDim = AmbientCurveBackdropModel(listOf(0.2f, 0.8f), CurvePolarity.FLAT, intensity = 0.001f)
        assertEquals(0.04f, tooDim.clampedIntensity, 1e-5f)
    }

    @Test
    fun clarificationPromptParserExtractsAtMostFourOptionsAndHandlesNullPrompt() {
        val nullJson = """{"ok":true,"prompt":null,"egress_cloud_bytes":0}"""
        assertNull(SelfwareJsonParser.parseClarificationPrompt(nullJson))

        val promptJson = """
            {
              "ok": true,
              "prompt": {
                "prompt_id": "clarify_currency_expenses",
                "app_id": "private_expense_log",
                "domain": "currency",
                "question": "Track amounts in EUR, USD, Multi-FX, or private % mode?",
                "locale_hint": "EUR",
                "dismissible": true,
                "options": [
                  {"id": "currency_eur", "label": "EUR", "patch_unit": "EUR", "is_locale_default": true},
                  {"id": "currency_usd", "label": "USD", "patch_unit": "USD", "is_locale_default": false},
                  {"id": "currency_multi_fx", "label": "Multi-FX", "patch_unit": "EUR/FX", "is_locale_default": false},
                  {"id": "currency_percent_only", "label": "% Only", "patch_unit": "%", "is_locale_default": false},
                  {"id": "extra_ignored", "label": "Extra", "patch_unit": "X", "is_locale_default": false}
                ]
              }
            }
        """.trimIndent()
        val parsed = SelfwareJsonParser.parseClarificationPrompt(promptJson)
        assertNotNull(parsed)
        assertEquals("private_expense_log", parsed!!.appId)
        assertEquals("currency", parsed.domain)
        assertEquals(4, parsed.options.size)
        assertTrue(parsed.options[0].isLocaleDefault)
        assertEquals("%", parsed.options[3].patchUnit)
    }
}
