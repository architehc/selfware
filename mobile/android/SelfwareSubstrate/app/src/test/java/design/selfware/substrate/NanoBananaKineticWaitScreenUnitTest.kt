package design.selfware.substrate

import design.selfware.substrate.ui.NanoBananaColorAudit
import design.selfware.substrate.ui.NanoBananaHorologicalMath
import design.selfware.substrate.ui.NanoBananaHydrationStage
import design.selfware.substrate.ui.NanoBananaKineticCadence
import design.selfware.substrate.ui.NanoBananaTestTags
import design.selfware.substrate.ui.NanoBananaWaitScene
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NanoBananaKineticWaitScreenUnitTest {
    @Test
    fun allThreeSignatureScenesExposeCanonicalWireIdsAndTestTags() {
        assertEquals(3, NanoBananaWaitScene.entries.size)
        val wireIds = NanoBananaWaitScene.entries.map { it.wireId }
        assertEquals(
            listOf(
                "kaleido_fox_wax_press_day",
                "nocturne_astrolabe_fox_night",
                "tensor_prism_chronograph"
            ),
            wireIds
        )
        assertEquals(
            NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY,
            NanoBananaWaitScene.fromWireId("  KALEIDO_FOX_WAX_PRESS_DAY ")
        )
        assertEquals(
            NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT,
            NanoBananaWaitScene.fromWireId("nocturne_astrolabe_fox_night")
        )
        assertEquals(
            NanoBananaWaitScene.TENSOR_PRISM_CHRONOGRAPH,
            NanoBananaWaitScene.fromWireId("tensor_prism_chronograph")
        )
        assertNull(NanoBananaWaitScene.fromWireId(null))
        assertNull(NanoBananaWaitScene.fromWireId("   "))
        assertNull(NanoBananaWaitScene.fromWireId("neon_slot_machine"))

        assertEquals("nano_banana_wait_studio_root", NanoBananaTestTags.STUDIO_ROOT)
        assertEquals("nano_banana_kinetic_canvas", NanoBananaTestTags.KINETIC_CANVAS)
        assertEquals("nano_banana_tab_day", NanoBananaTestTags.TAB_DAY)
        assertEquals("nano_banana_tab_night", NanoBananaTestTags.TAB_NIGHT)
        assertEquals("nano_banana_tab_prism", NanoBananaTestTags.TAB_PRISM)
        assertEquals("nano_banana_stamp_trigger", NanoBananaTestTags.STAMP_TRIGGER)
        assertEquals("nano_banana_telemetry_strip", NanoBananaTestTags.TELEMETRY_STRIP)
        assertEquals("nano_banana_close_button", NanoBananaTestTags.CLOSE_BUTTON)
        assertEquals(
            "0 B EGRESS · 60/120 HZ VECTOR · REDUCE-MOTION SAFE",
            NanoBananaTestTags.TELEMETRY_STRIP_TEXT
        )
    }

    @Test
    fun kineticCadenceAndHydrationStagesAreMonotonicAndHonest() {
        assertEquals(
            listOf("CALM ARCHIVAL 0.5x", "HOROLOGICAL FLASH 1.0x", "OVERDRIVE STAMP 1.6x"),
            NanoBananaKineticCadence.entries.map { it.badgeLabel }
        )
        assertEquals(0.5, NanoBananaKineticCadence.CALM_ARCHIVAL.speedMultiplier, 1e-9)
        assertEquals(1.0, NanoBananaKineticCadence.HOROLOGICAL_FLASH.speedMultiplier, 1e-9)
        assertEquals(1.6, NanoBananaKineticCadence.OVERDRIVE_STAMP.speedMultiplier, 1e-9)

        assertEquals(NanoBananaHydrationStage.ENDPOINT_RADAR, NanoBananaHydrationStage.forProgress(0.05f))
        assertEquals(NanoBananaHydrationStage.LOCAL_STACK_SPAWN, NanoBananaHydrationStage.forProgress(0.35f))
        assertEquals(NanoBananaHydrationStage.GGUF_TENSOR_HYDRATION, NanoBananaHydrationStage.forProgress(0.72f))
        assertEquals(NanoBananaHydrationStage.ZDR_AIRLOCK_READY, NanoBananaHydrationStage.forProgress(0.95f))
        assertEquals(NanoBananaHydrationStage.GGUF_TENSOR_HYDRATION, NanoBananaHydrationStage.forProgress(null))
        assertEquals(
            "Endpoint Radar -> Local Stack Spawn -> GGUF Tensor Hydration -> ZDR Airlock Ready",
            NanoBananaHydrationStage.CANONICAL_TRAIL
        )
    }

    @Test
    fun wcagAaaContrastLuminanceSeparationAndMineralHsvGuardPassAcrossAllScenes() {
        val lumSep = NanoBananaColorAudit.dayNightLuminanceSeparation()
        assertTrue("Expected Day/Night luminance separation >= 0.72, got $lumSep", lumSep >= 0.72)

        for (scene in NanoBananaWaitScene.entries) {
            val primaryTextRatio = NanoBananaColorAudit.wcagContrastRatio(scene.inkHex, scene.surfaceHex)
            assertTrue(
                "Primary text contrast for ${scene.wireId} must be >= 13.5:1 (got $primaryTextRatio)",
                primaryTextRatio >= 13.5
            )
            val mutedTextRatio = NanoBananaColorAudit.wcagContrastRatio(scene.mutedInkHex, scene.surfaceHex)
            assertTrue(
                "Muted caption contrast for ${scene.wireId} must be >= 7.0:1 (got $mutedTextRatio)",
                mutedTextRatio >= 7.0
            )
            val nonTextTokens = listOf(
                scene.borderRuleHex,
                scene.claspAccentHex,
                scene.primaryAccentHex,
                scene.secondaryAccentHex,
                scene.tertiaryAccentHex
            )
            for (token in nonTextTokens) {
                val geomRatio = NanoBananaColorAudit.wcagContrastRatio(token, scene.surfaceHex)
                assertTrue(
                    "Non-text geometry token $token on ${scene.surfaceHex} for ${scene.wireId} must be >= 3.0:1 (got $geomRatio)",
                    geomRatio >= 3.0
                )
            }

            val allSceneHexes = nonTextTokens + listOf(
                scene.surfaceHex,
                scene.surfaceAltHex,
                scene.inkHex,
                scene.mutedInkHex,
                scene.waxCoreHex,
                scene.waxHighlightHex,
                scene.waxShadowHex
            )
            for (hex in allSceneHexes) {
                assertTrue(
                    "Expected mineral/metallic archival HSV safety for $hex in ${scene.wireId}",
                    NanoBananaColorAudit.isMineralLuxurySafe(hex)
                )
            }
        }

        // Verify neon casino colors are rejected by the HSV luxury guard
        assertFalse(NanoBananaColorAudit.isMineralLuxurySafe("#FF00FF"))
        assertFalse(NanoBananaColorAudit.isMineralLuxurySafe("#39FF14"))
        assertFalse(NanoBananaColorAudit.isMineralLuxurySafe("#00FFFF"))
    }

    @Test
    fun deterministicKeyframeMathAcrossFourQuarterFramesAndReduceMotionFreeze() {
        val keyframes = listOf(0.0, 0.25, 0.50, 0.75)
        for (kf in keyframes) {
            val calipers = NanoBananaHorologicalMath.radialCalipers(kf)
            assertEquals(8, calipers.size)
            assertEquals(calipers, NanoBananaHorologicalMath.radialCalipers(kf))
            calipers.forEach { cal ->
                assertTrue(cal.pivot.x in 0.0..1.0 && cal.pivot.y in 0.0..1.0)
                assertTrue(cal.needleTip.x in 0.0..1.0 && cal.needleTip.y in 0.0..1.0)
            }

            val gears = NanoBananaHorologicalMath.planetaryEscapementGears(kf)
            assertEquals(8, gears.size)
            gears.forEach { g ->
                assertTrue(g.center.x in 0.0..1.0 && g.center.y in 0.0..1.0)
            }

            val facets = NanoBananaHorologicalMath.origamiFoxCrestFacets(kf)
            assertEquals(14, facets.size)
            facets.forEach { f ->
                assertTrue(f.vertices.size >= 3)
                f.vertices.forEach { pt ->
                    assertTrue(pt.x in 0.35..0.65 && pt.y in 0.35..0.65)
                }
            }

            val shockR = NanoBananaHorologicalMath.waxShockwaveRadius(kf)
            assertTrue("Expected shockwave radius inside wax-to-guilloche band, got $shockR", shockR in 0.16..0.36)

            val embers = NanoBananaHorologicalMath.goldLeafEmbers(kf)
            assertEquals(18, embers.size)

            val ribbons = NanoBananaHorologicalMath.prismDispersionRibbons(kf, phaseProgress = 0.8)
            assertEquals(4, ribbons.size)
        }

        // Counter-clockwise orbital progression of planetary gears across t=0.0 -> t=0.25
        val g0 = NanoBananaHorologicalMath.planetaryEscapementGears(0.0).first()
        val g25 = NanoBananaHorologicalMath.planetaryEscapementGears(0.25).first()
        assertNotEquals(g0.center, g25.center)
        assertTrue(g25.orbitAngleRad < g0.orbitAngleRad)

        // Reduce-motion & thermal CRITICAL lock to static horological keyframe with zero jitter
        val frozenA = NanoBananaHorologicalMath.resolvePhase(0.11, reduceMotion = true)
        val frozenB = NanoBananaHorologicalMath.resolvePhase(0.87, reduceMotion = true)
        val thermalFrozen = NanoBananaHorologicalMath.resolvePhase(0.63, reduceMotion = false, thermalCritical = true)
        assertEquals(0.25, frozenA, 1e-9)
        assertEquals(frozenA, frozenB, 1e-9)
        assertEquals(frozenA, thermalFrozen, 1e-9)

        // Explicit deterministicPhaseOverride wins for snapshot / keyframe tests
        assertEquals(
            0.75,
            NanoBananaHorologicalMath.resolvePhase(0.12, reduceMotion = true, deterministicPhaseOverride = 0.75),
            1e-9
        )
    }
}
