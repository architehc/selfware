package design.selfware.substrate

import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiPalette
import design.selfware.substrate.ui.PhiParametricGeometry
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PhiVisemeMapper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.hypot
import kotlin.math.sqrt

class PhiMascotTest {

    @Test
    fun goldenRatioAndMirroredGaussianEarSymmetryHoldAcrossRange() {
        val expectedPhi = (1.0 + sqrt(5.0)) / 2.0
        assertEquals(expectedPhi, PhiParametricGeometry.PHI, 1e-12)
        assertEquals(
            PhiParametricGeometry.PHI + 1.0,
            PhiParametricGeometry.PHI * PhiParametricGeometry.PHI,
            1e-12
        )

        // Exact tail hinge transform matches phi_fox.js toScreen(0.22, 0.58)
        val expectedPivot = PhiParametricGeometry.toScreen(0.22, 0.58)
        assertEquals(expectedPivot.first, PhiParametricGeometry.TAIL_PIVOT.first, 1e-9)
        assertEquals(expectedPivot.second, PhiParametricGeometry.TAIL_PIVOT.second, 1e-9)

        // Head symmetry: replacing t with PI - t MUST negate x and preserve y for every ear height.
        val earLevels = listOf(
            PhiParametricGeometry.EARS_MIN,
            PhiParametricGeometry.EARS_REST,
            PhiParametricGeometry.EARS_MAX
        )
        for (ears in earLevels) {
            for (step in 0..36) {
                val t = (PI * step) / 36.0
                val (x1, y1) = PhiParametricGeometry.headPoint(t, ears)
                val (x2, y2) = PhiParametricGeometry.headPoint(PI - t, ears)
                assertTrue(x1.isFinite() && y1.isFinite())
                assertEquals("head x mirror failed at t=$t ears=$ears", -x1, x2, 1e-9)
                assertEquals("head y symmetry failed at t=$t ears=$ears", y1, y2, 1e-9)
            }
        }

        // Body superellipse symmetry across x = 0 and finiteness across full perimeter.
        for (softness in listOf(
            PhiParametricGeometry.SOFTNESS_MIN,
            PhiParametricGeometry.SOFTNESS_REST,
            PhiParametricGeometry.SOFTNESS_MAX
        )) {
            for (step in 0..24) {
                val t = (PI * step) / 24.0
                val (bx1, by1) = PhiParametricGeometry.bodyPoint(t, softness)
                val (bx2, by2) = PhiParametricGeometry.bodyPoint(PI - t, softness)
                assertTrue(bx1.isFinite() && by1.isFinite())
                assertEquals(-bx1, bx2, 1e-9)
                assertEquals(by1, by2, 1e-9)
            }
        }
    }

    @Test
    fun goldenSpiralTailDecaysByPhiEveryQuarterTurn() {
        val curls = listOf(
            PhiParametricGeometry.CURL_MIN,
            PhiParametricGeometry.CURL_REST,
            PhiParametricGeometry.CURL_MAX
        )
        for (curl in curls) {
            val omega = 5.2 * curl
            val quarterTurnDeltaU = PI / (2.0 * omega)
            for (u in listOf(0.05, 0.20, 0.45, 0.60)) {
                val s1 = PhiParametricGeometry.tailSample(u, curl)
                val s2 = PhiParametricGeometry.tailSample(u + quarterTurnDeltaU, curl)
                assertEquals("Quarter-turn angle step must be PI/2", PI / 2.0, s1.theta - s2.theta, 1e-9)
                assertEquals(
                    "Golden spiral radius must decay by PHI per quarter turn (curl=$curl, u=$u)",
                    PhiParametricGeometry.PHI,
                    s1.radius / s2.radius,
                    1e-9
                )
            }

            // Endpoints u = 0.0 and u = 1.0 must remain strictly finite with unit normals.
            for (u in listOf(0.0, 0.5, 1.0)) {
                val sample = PhiParametricGeometry.tailSample(u, curl)
                assertTrue(sample.x.isFinite() && sample.y.isFinite())
                assertTrue(sample.width.isFinite() && sample.width > 0.0)
                assertEquals(1.0, hypot(sample.nx, sample.ny), 1e-9)
            }

            val ribbon = PhiParametricGeometry.sampleTailRibbon(curl, steps = 40)
            assertEquals(82, ribbon.size)
            assertTrue(ribbon.all { (x, y) -> x.isFinite() && y.isFinite() })
        }
    }

    @Test
    fun allTwelveCanonicalMoodsAndPaletteMatchSourceOfTruth() {
        assertEquals(12, PhiMood.entries.size)
        val expectedIds = setOf(
            "greeting", "thinking", "working", "success", "error", "idle",
            "curious", "evolve", "flow", "guard", "spark", "sleep"
        )
        assertEquals(expectedIds, PhiMood.entries.map { it.spec.id }.toSet())

        for (mood in PhiMood.entries) {
            val spec = mood.spec
            assertEquals(mood, PhiMood.fromId(spec.id))
            assertTrue(spec.label.isNotBlank())
            assertTrue(spec.statusText.startsWith("Phi · "))
            assertTrue(spec.accentHex.startsWith("#") && spec.accentHex.length == 7)
            assertTrue(HexColor.parseArgb(spec.accentHex) != 0L)
            assertTrue(spec.eyeOpen in 0f..1f)
            assertTrue(spec.eyeArc in 0f..1f)
            assertTrue(spec.tailEnergy > 0f)
        }

        // Spot-check canonical phi_expression.js mood parameters & accessories.
        assertEquals("Phi · Listening", PhiMood.GREETING.spec.statusText)
        assertNull(PhiMood.GREETING.spec.accessory)
        assertEquals("thoughts", PhiMood.THINKING.spec.accessory)
        assertEquals("sprout", PhiMood.SUCCESS.spec.accessory)
        assertEquals(1f, PhiMood.SUCCESS.spec.eyeArc, 1e-6f)
        assertEquals(14f, PhiMood.ERROR.spec.browAngle, 1e-6f)
        assertEquals(-0.8f, PhiMood.ERROR.spec.smile, 1e-6f)
        assertEquals("reticle", PhiMood.CURIOUS.spec.accessory)
        assertEquals("Phi · Reworking", PhiMood.EVOLVE.spec.statusText)
        assertEquals("glyph", PhiMood.EVOLVE.spec.accessory)
        assertEquals("speedlines", PhiMood.FLOW.spec.accessory)
        assertEquals("shield", PhiMood.GUARD.spec.accessory)
        assertEquals("Phi · Guarding", PhiMood.GUARD.spec.statusText)
        assertEquals("sparkles", PhiMood.SPARK.spec.accessory)
        assertEquals("zs", PhiMood.SLEEP.spec.accessory)

        // Canonical palette hex constants from phi_fox.js.
        assertEquals(0xFFD4A373L, PhiPalette.FUR_ARGB)
        assertEquals(0xFFB87333L, PhiPalette.TAIL_ARGB)
        assertEquals(0xFFFFF2DFL, PhiPalette.CREAM_ARGB)
        assertEquals(0xFF241B16L, PhiPalette.INK_ARGB)
        assertEquals(0xFF8F9779L, PhiPalette.SAGE_ARGB)
        assertEquals(0xFFB98A5EL, PhiPalette.SHADE_ARGB)
        assertEquals(0xFFE8C468L, PhiPalette.SPARK_ARGB)
    }

    @Test
    fun allTenPrestonBlairVisemesAndWordMappingsAreAccurate() {
        assertEquals(10, PhiViseme.entries.size)
        val expectedVisemes = setOf(
            PhiViseme.REST, PhiViseme.MBP, PhiViseme.FV, PhiViseme.L_TH, PhiViseme.WQ,
            PhiViseme.AI, PhiViseme.E, PhiViseme.O, PhiViseme.U, PhiViseme.ETC
        )
        assertEquals(expectedVisemes, PhiViseme.entries.toSet())

        // Exact lexicon entries from phi_viseme.js.
        val phiFrames = PhiVisemeMapper.mapWordToVisemes("phi")
        assertEquals(listOf(PhiViseme.FV, PhiViseme.AI), phiFrames.map { it.viseme })

        val selfwareFrames = PhiVisemeMapper.mapWordToVisemes("selfware")
        assertEquals(
            listOf(
                PhiViseme.ETC, PhiViseme.E, PhiViseme.L_TH, PhiViseme.FV,
                PhiViseme.WQ, PhiViseme.E, PhiViseme.ETC
            ),
            selfwareFrames.map { it.viseme }
        )

        // Character / digraph coverage across all Preston Blair categories.
        assertEquals(PhiViseme.MBP, PhiVisemeMapper.mapCharToViseme('m'))
        assertEquals(PhiViseme.MBP, PhiVisemeMapper.mapCharToViseme('b'))
        assertEquals(PhiViseme.MBP, PhiVisemeMapper.mapCharToViseme('p'))
        assertEquals(PhiViseme.FV, PhiVisemeMapper.mapCharToViseme('f'))
        assertEquals(PhiViseme.FV, PhiVisemeMapper.mapCharToViseme('v'))
        assertEquals(PhiViseme.L_TH, PhiVisemeMapper.mapCharToViseme('l'))
        assertEquals(PhiViseme.WQ, PhiVisemeMapper.mapCharToViseme('w'))
        assertEquals(PhiViseme.AI, PhiVisemeMapper.mapCharToViseme('a'))
        assertEquals(PhiViseme.E, PhiVisemeMapper.mapCharToViseme('e'))
        assertEquals(PhiViseme.O, PhiVisemeMapper.mapCharToViseme('o'))
        assertEquals(PhiViseme.U, PhiVisemeMapper.mapCharToViseme('u'))
        assertEquals(PhiViseme.ETC, PhiVisemeMapper.mapCharToViseme('t'))
        assertEquals(PhiViseme.REST, PhiVisemeMapper.mapCharToViseme(' '))

        assertTrue(PhiVisemeMapper.mapWordToVisemes("the").any { it.viseme == PhiViseme.L_TH })
        assertTrue(PhiVisemeMapper.mapWordToVisemes("why").any { it.viseme == PhiViseme.WQ })
        assertTrue(PhiVisemeMapper.mapWordToVisemes("moon").any { it.viseme == PhiViseme.U })
        assertTrue(PhiVisemeMapper.mapWordToVisemes("code").any { it.viseme == PhiViseme.O })
        assertTrue(PhiVisemeMapper.mapWordToVisemes("bump").all { it.viseme in setOf(PhiViseme.MBP, PhiViseme.U) })

        val sentenceFrames = PhiVisemeMapper.mapTextToVisemes("Phi built your private migraine tracker.")
        assertTrue(sentenceFrames.isNotEmpty())
        assertEquals(PhiViseme.REST, sentenceFrames.last().viseme)
        assertTrue(sentenceFrames.all { it.durationMs > 0L })
        assertTrue(PhiVisemeMapper.mapTextToVisemes("   ").isEmpty())
        assertNotNull(PhiMood.fromId("unknown_falls_back_safely"))
        assertFalse(PhiParametricGeometry.sampleHead().isEmpty())
    }
}
