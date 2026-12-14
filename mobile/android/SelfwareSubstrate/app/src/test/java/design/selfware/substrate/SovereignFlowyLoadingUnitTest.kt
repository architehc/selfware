package design.selfware.substrate

import design.selfware.substrate.ui.FreshStylesMaterialKit
import design.selfware.substrate.ui.SovereignFlowyMath
import design.selfware.substrate.ui.SovereignFlowyPoint
import design.selfware.substrate.ui.SovereignLoadingCanvasStyle
import design.selfware.substrate.ui.SovereignWaitingContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SovereignFlowyLoadingUnitTest {
    @Test
    fun allSixCanvasStylesExposeDistinctWireIdsAndHonestPresets() {
        assertEquals(6, SovereignLoadingCanvasStyle.entries.size)
        val wireIds = SovereignLoadingCanvasStyle.entries.map { it.wireId }.toSet()
        assertEquals(
            setOf(
                "model_cold_load_hawq",
                "voice_thinking_morph",
                "pq_signing_attestation",
                "lean4_formal_verification",
                "vision_ocr_sensor_dsp",
                "app_builder_migration"
            ),
            wireIds
        )
        for (style in SovereignLoadingCanvasStyle.entries) {
            assertTrue(style.displayName.isNotBlank())
            assertTrue(style.defaultPhaseTitle.isNotBlank())
            assertTrue(style.defaultSubtitle.isNotBlank())
            assertTrue(style.telemetryTag.isNotBlank())
            assertTrue(style.cycleDurationMs >= 1000)
        }
    }

    @Test
    fun allSixEvaluatorsAreDeterministicAndStrictlyBoundedInUnitSquare() {
        val phases = listOf(0.0, 0.13, 0.25, 0.5, 0.77, 0.99)
        for (style in SovereignLoadingCanvasStyle.entries) {
            for (phase in phases) {
                val first = SovereignFlowyMath.samplePrimaryPath(style, phase, reduceMotion = false)
                val second = SovereignFlowyMath.samplePrimaryPath(style, phase, reduceMotion = false)
                assertEquals("Non-deterministic output for ${style.wireId} at $phase", first, second)
                assertTrue("Too few points for ${style.wireId}", first.size >= 16)
                for (pt in first) {
                    assertTrue("x out of bounds for ${style.wireId}: ${pt.x}", pt.x in 0.0..1.0)
                    assertTrue("y out of bounds for ${style.wireId}: ${pt.y}", pt.y in 0.0..1.0)
                }
            }
        }
    }

    @Test
    fun reduceMotionFreezesAllSixStylesWithZeroOscillation() {
        for (style in SovereignLoadingCanvasStyle.entries) {
            val p0 = SovereignFlowyMath.samplePrimaryPath(style, 0.0, reduceMotion = true)
            val p1 = SovereignFlowyMath.samplePrimaryPath(style, 0.37, reduceMotion = true)
            val p2 = SovereignFlowyMath.samplePrimaryPath(style, 0.89, reduceMotion = true)
            val pNan = SovereignFlowyMath.samplePrimaryPath(style, Double.NaN, reduceMotion = true)
            assertEquals("Reduce motion leaked for ${style.wireId}", p0, p1)
            assertEquals("Reduce motion leaked for ${style.wireId}", p1, p2)
            assertEquals("Reduce motion NaN fallback failed for ${style.wireId}", p0, pNan)
        }
    }

    @Test
    fun activeMotionAdvancesSmoothlyAndAllSixStylesAreGeometricallyDistinct() {
        val signatures = mutableSetOf<List<SovereignFlowyPoint>>()
        for (style in SovereignLoadingCanvasStyle.entries) {
            val t0 = SovereignFlowyMath.samplePrimaryPath(style, 0.0, reduceMotion = false)
            val t1 = SovereignFlowyMath.samplePrimaryPath(style, 0.37, reduceMotion = false)
            assertNotEquals("Expected live motion progression for ${style.wireId}", t0, t1)
            signatures.add(t0)
        }
        assertEquals(6, signatures.size)

        for (orbit in 0 until 3) {
            val node = SovereignFlowyMath.celestialOrreryNode(orbit, 0.42)
            assertTrue(node.x in 0.0..1.0)
            assertTrue(node.y in 0.0..1.0)
        }
    }

    @Test
    fun honestWaitingContextNeverFabricatesProgressOrZeroEgress() {
        val indeterminate = SovereignWaitingContext.preset(SovereignLoadingCanvasStyle.INK_SUMI_BLOOM)
        assertFalse(indeterminate.hasMeasuredByteProgress)
        assertNull(indeterminate.clampedProgressFraction)
        assertTrue(indeterminate.honestProgressSummary.contains("indeterminate"))
        assertTrue(indeterminate.egressBadgeText.contains("0 B"))

        val withElapsed = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.CELESTIAL_ORRERY,
            elapsedSeconds = 2.3
        )
        assertFalse(withElapsed.hasMeasuredByteProgress)
        assertTrue(withElapsed.honestProgressSummary.contains("2.3s"))
        assertTrue(withElapsed.honestProgressSummary.contains("indeterminate"))

        val invalidTotal = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON,
            loadedMiB = 100.0,
            totalMiB = 0.0
        )
        assertFalse(invalidTotal.hasMeasuredByteProgress)
        assertNull(invalidTotal.clampedProgressFraction)

        val measured = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON,
            loadedMiB = 390.0,
            totalMiB = 780.0
        )
        assertTrue(measured.hasMeasuredByteProgress)
        assertEquals(0.5, measured.clampedProgressFraction ?: -1.0, 1e-9)
        assertEquals("390 / 780 MiB (50%)", measured.honestProgressSummary)

        val overByte = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON,
            loadedMiB = 900.0,
            totalMiB = 780.0
        )
        assertEquals(1.0, overByte.clampedProgressFraction ?: -1.0, 1e-9)

        val unverified = SovereignWaitingContext(
            style = SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR,
            zeroEgressVerified = false
        )
        assertFalse(unverified.egressBadgeText.contains("0 B"))
        assertTrue(unverified.egressBadgeText.contains("Unverified"))
    }

    @Test
    fun allSixCanvasPalettesMeetWcagAaAndAaaContrast() {
        for (style in SovereignLoadingCanvasStyle.entries) {
            val inkRatio = FreshStylesMaterialKit.wcagContrastRatio(style.inkHex, style.surfaceHex)
            assertTrue(
                "Primary text contrast for '${style.wireId}' must clear >= 7.0:1 (got $inkRatio)",
                inkRatio >= 7.0
            )
            val mutedRatio = FreshStylesMaterialKit.wcagContrastRatio(style.mutedHex, style.surfaceHex)
            assertTrue(
                "Subtitle contrast for '${style.wireId}' must clear >= 4.5:1 (got $mutedRatio)",
                mutedRatio >= 4.5
            )
            val accentRatio = FreshStylesMaterialKit.wcagContrastRatio(style.primaryAccentHex, style.surfaceHex)
            assertTrue(
                "Primary accent contrast for '${style.wireId}' must clear >= 3.0:1 (got $accentRatio)",
                accentRatio >= 3.0
            )
        }
    }
}
