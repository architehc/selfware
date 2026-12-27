package design.selfware.substrate

import android.view.HapticFeedbackConstants
import design.selfware.substrate.ui.AndroidSemanticHapticsContract
import design.selfware.substrate.ui.BasicEnvelopeControlPoint
import design.selfware.substrate.ui.BasicEnvelopeSpec
import design.selfware.substrate.ui.HooberErgonomicsValidator
import design.selfware.substrate.ui.HooberScreenZone
import design.selfware.substrate.ui.HooberTouchTargetSpec
import design.selfware.substrate.ui.MultimodalColorAudit
import design.selfware.substrate.ui.MultimodalMotionTokens
import design.selfware.substrate.ui.MultimodalResolvedPaletteTokens
import design.selfware.substrate.ui.MultimodalRgbaPixelOracle
import design.selfware.substrate.ui.MultimodalSoftwareFrameRasterizer
import design.selfware.substrate.ui.MultimodalViewportBucket
import design.selfware.substrate.ui.MultimodalVisualStyle
import design.selfware.substrate.ui.NotificationRiskCategory
import design.selfware.substrate.ui.NotificationSummarySafetyPolicy
import design.selfware.substrate.ui.SemanticHapticAction
import design.selfware.substrate.ui.VibratorEnvelopeCapabilities
import design.selfware.substrate.ui.WaveformEnvelopeControlPoint
import design.selfware.substrate.ui.WaveformEnvelopeSpec
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

/**
 * JVM Visual Oracle & Multimodal UX Verification Suite:
 * - Verifies all 6 Day/Night visual presets across Compact 360dp, Flagship 412dp, and Tablet 840dp
 *   viewports through [MultimodalRgbaPixelOracle].
 * - Proves fail-closed rejection of deliberate 1.5:1 translucent Glass, blinding night renders,
 *   grayscale chroma leaks, and non-opaque alpha leaks.
 * - Verifies Hoober Inverted-Fitts's-Law (48dp/52dp/56dp) touch ergonomics, Android 16/17 semantic
 *   haptics & `WaveformEnvelopeBuilder` (`>= 20 ms` spacing / `>= 16` control-point gate), Material 3
 *   Expressive spring physics tokens, and BBC 19% high-stakes AI Notification Summary Shield blocks.
 */
class MultimodalVisualOracleAndUxUnitTest {

    @Test
    fun allSixStylesAcrossAllThreeViewportsPassPixelOracleAndReportExactMetrics() {
        assertEquals(6, MultimodalVisualStyle.entries.size)
        assertEquals(3, MultimodalViewportBucket.entries.size)

        for (viewport in MultimodalViewportBucket.entries) {
            val expectedCols = if (viewport == MultimodalViewportBucket.TABLET_840) 2 else 1
            assertEquals(expectedCols, viewport.bentoColumns)
            assertEquals(expectedCols, MultimodalViewportBucket.resolveBentoColumns(viewport.widthDp.toFloat()))

            for (style in MultimodalVisualStyle.entries) {
                val frame = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(
                    style = style,
                    viewport = viewport
                )
                assertEquals(expectedCols, frame.bentoColumns)

                val expectation = MultimodalRgbaPixelOracle.expectationFor(style)
                val report = MultimodalRgbaPixelOracle.evaluate(
                    pixels = frame.pixels,
                    width = frame.width,
                    height = frame.height,
                    expectation = expectation
                )

                println(
                    "PIXEL_ORACLE_METRIC style=${style.wireId} viewport=${viewport.wireId} " +
                        "size=${report.width}x${report.height} cols=${frame.bentoColumns} " +
                        "p10=${"%.4f".format(Locale.US, report.p10Luminance)} " +
                        "p50=${"%.4f".format(Locale.US, report.p50Luminance)} " +
                        "p90=${"%.4f".format(Locale.US, report.p90Luminance)} " +
                        "p95=${"%.4f".format(Locale.US, report.p95Luminance)} " +
                        "mean=${"%.4f".format(Locale.US, report.meanLuminance)} " +
                        "glare=${"%.4f".format(Locale.US, report.glareFraction)} " +
                        "contrast=${"%.2f".format(Locale.US, report.renderedContrastRatio)} " +
                        "maxChroma8=${report.maxChromaSpread8Bit} " +
                        "allOpaque=${report.allOpaque} " +
                        "sha256=${report.pixelHashSha256.take(16)} " +
                        "passed=${report.passed}"
                )

                assertTrue(
                    "Oracle failed for ${style.wireId} @ ${viewport.wireId}: ${report.failures}",
                    report.passed
                )
                assertTrue("Expected 100% opaque pixels for ${style.wireId}", report.allOpaque)
                assertEquals(0, report.nonOpaquePixelCount)
                assertTrue(
                    "Expected rendered contrast >= 4.5:1 for ${style.wireId}, got ${report.renderedContrastRatio}",
                    report.renderedContrastRatio >= 4.5
                )

                if (style.isNight) {
                    assertTrue(
                        "Night style ${style.wireId} p50=${report.p50Luminance} must be <= 0.04",
                        report.p50Luminance <= 0.04
                    )
                    assertTrue(
                        "Night style ${style.wireId} glareFraction=${report.glareFraction} must be < 0.02",
                        report.glareFraction < 0.02
                    )
                } else {
                    assertTrue(
                        "Day style ${style.wireId} p50=${report.p50Luminance} must be >= 0.50",
                        report.p50Luminance >= 0.50
                    )
                }

                if (style == MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT) {
                    assertTrue(
                        "Bedtime Grayscale maxChroma8=${report.maxChromaSpread8Bit} must be <= 12/255",
                        report.maxChromaSpread8Bit <= 12
                    )
                    assertTrue(
                        "Bedtime Grayscale maxChroma=${report.maxChromaSpread} must be <= 0.06",
                        report.maxChromaSpread <= 0.06
                    )
                }

                if (style == MultimodalVisualStyle.ARCHIVAL_EINK_SUNLIGHT_DAY) {
                    assertTrue(
                        "Archival E-Ink p50=${report.p50Luminance} must be >= 0.88",
                        report.p50Luminance >= 0.88
                    )
                    assertTrue(
                        "Archival E-Ink contrast=${report.renderedContrastRatio} must be >= 9.0:1",
                        report.renderedContrastRatio >= 9.0
                    )
                }
            }
        }

        // Also validate Bedtime Grayscale with Sunrise Warm Ramp enabled: stays <= 12/255 and <= 0.06
        val sunriseFrame = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(
            style = MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT,
            viewport = MultimodalViewportBucket.FLAGSHIP_412,
            sunriseWarmRamp = true
        )
        val sunriseReport = MultimodalRgbaPixelOracle.evaluate(
            pixels = sunriseFrame.pixels,
            width = sunriseFrame.width,
            height = sunriseFrame.height,
            expectation = MultimodalRgbaPixelOracle.expectationFor(MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT)
        )
        assertTrue("Bedtime sunrise warm ramp must pass oracle: ${sunriseReport.failures}", sunriseReport.passed)
        assertTrue("Bedtime sunrise maxChroma8=${sunriseReport.maxChromaSpread8Bit} must be <= 12", sunriseReport.maxChromaSpread8Bit <= 12)
        assertTrue("Bedtime sunrise maxChroma=${sunriseReport.maxChromaSpread} must be <= 0.06", sunriseReport.maxChromaSpread <= 0.06)
        assertTrue("Bedtime sunrise p50=${sunriseReport.p50Luminance} must be <= 0.04", sunriseReport.p50Luminance <= 0.04)
        assertTrue("Bedtime sunrise glare=${sunriseReport.glareFraction} must be < 0.02", sunriseReport.glareFraction < 0.02)
    }

    @Test
    fun allSixStylesProduceDistinctRenderedPixelHashesAcrossEveryViewport() {
        for (viewport in MultimodalViewportBucket.entries) {
            val hashes = MultimodalVisualStyle.entries.map { style ->
                val frame = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(style, viewport)
                val report = MultimodalRgbaPixelOracle.evaluate(
                    pixels = frame.pixels,
                    width = frame.width,
                    height = frame.height,
                    expectation = MultimodalRgbaPixelOracle.expectationFor(style)
                )
                assertEquals(64, report.pixelHashSha256.length)
                style to report.pixelHashSha256
            }
            val uniqueHashes = hashes.map { it.second }.toSet()
            assertEquals(
                "Expected 6 distinct pixel hashes at ${viewport.wireId}, got collisions: $hashes",
                6,
                uniqueHashes.size
            )
        }
    }

    @Test
    fun tintedLiquidGlassOpacityClampOverridesAndLowContrastNegativeControlRejection() {
        // 1. Clamping guarantees opacity stays in [0.72, 0.96]
        assertEquals(0.72f, MultimodalVisualStyle.clampGlassTintOpacity(0.10f), 1e-5f)
        assertEquals(0.72f, MultimodalVisualStyle.clampGlassTintOpacity(-1.0f), 1e-5f)
        assertEquals(0.84f, MultimodalVisualStyle.clampGlassTintOpacity(0.84f), 1e-5f)
        assertEquals(0.96f, MultimodalVisualStyle.clampGlassTintOpacity(1.00f), 1e-5f)
        assertEquals(0.84f, MultimodalVisualStyle.clampGlassTintOpacity(Float.NaN), 1e-5f)

        // 2. Reduce Transparency & Increase Contrast force full opaque 1.0f tint and >= 5.5:1 contrast
        for (glassStyle in listOf(
            MultimodalVisualStyle.TINTED_LIQUID_GLASS_DAY,
            MultimodalVisualStyle.TINTED_LIQUID_GLASS_NOCTURNE
        )) {
            val minOpacityTokens = MultimodalResolvedPaletteTokens.resolve(
                style = glassStyle,
                glassTintOpacity = 0.20f // clamped up to 0.72f
            )
            assertEquals(0.72f, minOpacityTokens.effectiveGlassTintOpacity, 1e-5f)
            val minAudit = MultimodalColorAudit.auditStylePalette(minOpacityTokens)
            assertTrue("${glassStyle.wireId} @ 0.72f failed audit: ${minAudit.failures}", minAudit.passed)
            assertTrue(minAudit.worstCaseGlassPrimaryContrast >= 4.5)

            val reducedTransTokens = MultimodalResolvedPaletteTokens.resolve(
                style = glassStyle,
                glassTintOpacity = 0.75f,
                reduceTransparency = true
            )
            assertEquals(1.0f, reducedTransTokens.effectiveGlassTintOpacity, 1e-5f)

            val highContrastTokens = MultimodalResolvedPaletteTokens.resolve(
                style = glassStyle,
                glassTintOpacity = 0.72f,
                increaseContrast = true
            )
            assertEquals(1.0f, highContrastTokens.effectiveGlassTintOpacity, 1e-5f)
            val hcAudit = MultimodalColorAudit.auditStylePalette(highContrastTokens)
            assertTrue("${glassStyle.wireId} high-contrast failed audit: ${hcAudit.failures}", hcAudit.passed)
            assertTrue(hcAudit.primaryOnSurfaceContrast >= 5.5)
            assertTrue(hcAudit.worstCaseGlassPrimaryContrast >= 5.5)

            // Distinct rendered pixels between 0.72f and 0.96f frosted tint
            val frame72 = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(
                style = glassStyle,
                viewport = MultimodalViewportBucket.FLAGSHIP_412,
                glassTintOpacity = 0.72f
            )
            val frame96 = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(
                style = glassStyle,
                viewport = MultimodalViewportBucket.FLAGSHIP_412,
                glassTintOpacity = 0.96f
            )
            val r72 = MultimodalRgbaPixelOracle.evaluate(frame72.pixels, frame72.width, frame72.height, MultimodalRgbaPixelOracle.expectationFor(glassStyle))
            val r96 = MultimodalRgbaPixelOracle.evaluate(frame96.pixels, frame96.width, frame96.height, MultimodalRgbaPixelOracle.expectationFor(glassStyle))
            assertTrue(r72.passed)
            assertTrue(r96.passed)
            assertNotEquals(
                "Changing Tinted Liquid Glass opacity 0.72 -> 0.96 must change rendered pixels",
                r72.pixelHashSha256,
                r96.pixelHashSha256
            )
        }

        // 3. Deliberate 1.5:1 translucent Glass negative control MUST be rejected by pixel oracle!
        val badGlassFrame = MultimodalSoftwareFrameRasterizer.rasterizeLowContrastGlassNegativeControl()
        val badGlassReport = MultimodalRgbaPixelOracle.evaluate(
            pixels = badGlassFrame.pixels,
            width = badGlassFrame.width,
            height = badGlassFrame.height,
            expectation = MultimodalRgbaPixelOracle.expectationFor(MultimodalVisualStyle.TINTED_LIQUID_GLASS_DAY)
        )
        println(
            "NEGATIVE_CONTROL_1_5_GLASS contrast=${"%.2f".format(Locale.US, badGlassReport.renderedContrastRatio)}:1 " +
                "passed=${badGlassReport.passed} failures=${badGlassReport.failures}"
        )
        assertFalse("Oracle MUST reject 1.5:1 translucent Glass failure fixture", badGlassReport.passed)
        assertTrue(
            "Expected negative control contrast near ~1.5:1 (< 2.0:1), got ${badGlassReport.renderedContrastRatio}",
            badGlassReport.renderedContrastRatio in 1.2..2.0
        )
        assertTrue(badGlassReport.failures.any { it.contains("contrast", ignoreCase = true) })
    }

    @Test
    fun pixelOracleFailsClosedOnBlindingNightChromaLeakAndNonOpaqueAlpha() {
        // 1. Blinding night render (day frame evaluated against night expectation)
        val brightDayFrame = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(
            style = MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY,
            viewport = MultimodalViewportBucket.FLAGSHIP_412
        )
        val blindingNightReport = MultimodalRgbaPixelOracle.evaluate(
            pixels = brightDayFrame.pixels,
            width = brightDayFrame.width,
            height = brightDayFrame.height,
            expectation = MultimodalRgbaPixelOracle.expectationFor(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_NIGHT)
        )
        assertFalse("Oracle MUST fail closed on blinding night render", blindingNightReport.passed)
        assertTrue(blindingNightReport.failures.any { it.contains("Blinding night", ignoreCase = true) })
        assertTrue(blindingNightReport.failures.any { it.contains("glare", ignoreCase = true) })

        // 2. Chromatic cyan pixel injected into Bedtime Grayscale buffer
        val bedtimeFrame = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(
            style = MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT,
            viewport = MultimodalViewportBucket.COMPACT_360
        )
        val mutatedChroma = bedtimeFrame.pixels.copyOf()
        mutatedChroma[mutatedChroma.size / 2] = 0xFF00E5FF.toInt()
        val chromaLeakReport = MultimodalRgbaPixelOracle.evaluate(
            pixels = mutatedChroma,
            width = bedtimeFrame.width,
            height = bedtimeFrame.height,
            expectation = MultimodalRgbaPixelOracle.expectationFor(MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT)
        )
        assertFalse("Oracle MUST reject chroma leak in Bedtime Grayscale", chromaLeakReport.passed)
        assertEquals(255, chromaLeakReport.maxChromaSpread8Bit)
        assertTrue(chromaLeakReport.failures.any { it.contains("chroma", ignoreCase = true) })

        // 3. Non-opaque alpha leak (`alpha = 0x80`)
        val mutatedAlpha = bedtimeFrame.pixels.copyOf()
        mutatedAlpha[0] = 0x80121212.toInt()
        val alphaLeakReport = MultimodalRgbaPixelOracle.evaluate(
            pixels = mutatedAlpha,
            width = bedtimeFrame.width,
            height = bedtimeFrame.height,
            expectation = MultimodalRgbaPixelOracle.expectationFor(MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT)
        )
        assertFalse("Oracle MUST reject non-opaque pixels", alphaLeakReport.passed)
        assertFalse(alphaLeakReport.allOpaque)
        assertEquals(1, alphaLeakReport.nonOpaquePixelCount)
        assertEquals(0x80, alphaLeakReport.minAlpha)
    }

    @Test
    fun paletteAuditAndMaterial3ExpressiveSpringPhysicsContracts() {
        for (style in MultimodalVisualStyle.entries) {
            val defaultTokens = MultimodalResolvedPaletteTokens.resolve(style)
            val defaultAudit = MultimodalColorAudit.auditStylePalette(defaultTokens)
            assertTrue("Default palette audit failed for ${style.wireId}: ${defaultAudit.failures}", defaultAudit.passed)

            val hcTokens = MultimodalResolvedPaletteTokens.resolve(style, increaseContrast = true)
            val hcAudit = MultimodalColorAudit.auditStylePalette(hcTokens)
            assertTrue("High-contrast palette audit failed for ${style.wireId}: ${hcAudit.failures}", hcAudit.passed)
        }

        // Exact surface luminance thresholds
        val m3Night = MultimodalColorAudit.auditStylePalette(
            MultimodalResolvedPaletteTokens.resolve(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_NIGHT)
        )
        assertTrue("M3 Night surface L=${m3Night.surfaceLuminance} must be <= 0.022", m3Night.surfaceLuminance <= 0.022)

        val bedtime = MultimodalColorAudit.auditStylePalette(
            MultimodalResolvedPaletteTokens.resolve(MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT)
        )
        assertTrue("Bedtime surface L=${bedtime.surfaceLuminance} must be <= 0.018", bedtime.surfaceLuminance <= 0.018)
        assertTrue("Bedtime chroma spread=${bedtime.maxChromaSpread} must be <= 0.06", bedtime.maxChromaSpread <= 0.06)

        val eink = MultimodalColorAudit.auditStylePalette(
            MultimodalResolvedPaletteTokens.resolve(MultimodalVisualStyle.ARCHIVAL_EINK_SUNLIGHT_DAY)
        )
        assertTrue("Archival E-Ink canvas L=${eink.canvasLuminance} must be >= 0.88", eink.canvasLuminance >= 0.88)
        assertTrue("Archival E-Ink surface L=${eink.surfaceLuminance} must be >= 0.88", eink.surfaceLuminance >= 0.88)
        assertTrue("Archival E-Ink primary contrast=${eink.primaryOnSurfaceContrast} must be >= 9.0", eink.primaryOnSurfaceContrast >= 9.0)

        // Material 3 Expressive spring physics tokens
        assertTrue(MultimodalMotionTokens.ExpressiveFast.stiffness > MultimodalMotionTokens.ExpressiveDefault.stiffness)
        assertTrue(MultimodalMotionTokens.ExpressiveDefault.stiffness > MultimodalMotionTokens.StandardCalm.stiffness)
        assertTrue(MultimodalMotionTokens.ExpressiveFast.allowsOvershoot)
        assertTrue(MultimodalMotionTokens.ExpressiveDefault.allowsOvershoot)
        assertFalse(MultimodalMotionTokens.StandardCalm.allowsOvershoot)

        assertEquals(
            MultimodalMotionTokens.ExpressiveDefault,
            MultimodalMotionTokens.resolveSpatial(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY, reduceMotion = false)
        )
        assertEquals(
            MultimodalMotionTokens.StandardCalm,
            MultimodalMotionTokens.resolveSpatial(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY, reduceMotion = true)
        )
        assertEquals(
            MultimodalMotionTokens.StandardCalm,
            MultimodalMotionTokens.resolveSpatial(MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT, reduceMotion = false)
        )
        assertEquals(
            MultimodalMotionTokens.StandardCalm,
            MultimodalMotionTokens.resolveSpatial(MultimodalVisualStyle.ARCHIVAL_EINK_SUNLIGHT_DAY, reduceMotion = false)
        )
    }

    @Test
    fun hooberInvertedFittsLawTouchErgonomicsValidator() {
        assertEquals(48f, HooberErgonomicsValidator.minimumTargetDpFor(HooberScreenZone.CENTER), 1e-4f)
        assertEquals(52f, HooberErgonomicsValidator.minimumTargetDpFor(HooberScreenZone.EDGE), 1e-4f)
        assertEquals(56f, HooberErgonomicsValidator.minimumTargetDpFor(HooberScreenZone.CORNER), 1e-4f)

        // Zone classification
        assertEquals(HooberScreenZone.CENTER, HooberErgonomicsValidator.classifyZone(0.50f, 0.50f))
        assertEquals(HooberScreenZone.EDGE, HooberErgonomicsValidator.classifyZone(0.50f, 0.92f))
        assertEquals(HooberScreenZone.EDGE, HooberErgonomicsValidator.classifyZone(0.08f, 0.50f))
        assertEquals(HooberScreenZone.CORNER, HooberErgonomicsValidator.classifyZone(0.08f, 0.92f))
        assertEquals(HooberScreenZone.CORNER, HooberErgonomicsValidator.classifyZone(0.92f, 0.10f))

        // Boundary validations: Center >= 48dp, Edge >= 52dp, Corner >= 56dp
        assertTrue(HooberErgonomicsValidator.validate(HooberTouchTargetSpec("c_ok", HooberScreenZone.CENTER, 48f, 48f)).valid)
        assertFalse(HooberErgonomicsValidator.validate(HooberTouchTargetSpec("c_small", HooberScreenZone.CENTER, 44f, 48f)).valid)

        assertTrue(HooberErgonomicsValidator.validate(HooberTouchTargetSpec("e_ok", HooberScreenZone.EDGE, 52f, 52f)).valid)
        assertFalse(HooberErgonomicsValidator.validate(HooberTouchTargetSpec("e_small", HooberScreenZone.EDGE, 48f, 48f)).valid)

        assertTrue(HooberErgonomicsValidator.validate(HooberTouchTargetSpec("k_ok", HooberScreenZone.CORNER, 56f, 56f)).valid)
        assertFalse(HooberErgonomicsValidator.validate(HooberTouchTargetSpec("k_small", HooberScreenZone.CORNER, 52f, 52f)).valid)

        // Spacing violation
        assertFalse(HooberErgonomicsValidator.validate(HooberTouchTargetSpec("tight", HooberScreenZone.CENTER, 48f, 48f, spacingDp = 4f)).valid)

        // Canonical Thumb-Arc bottom bar passes 100%
        val barAudit = HooberErgonomicsValidator.validateAll(HooberErgonomicsValidator.canonicalThumbArcTargets)
        assertEquals(3, barAudit.size)
        assertTrue("Canonical Thumb-Arc bar failed Hoober audit: $barAudit", barAudit.all { it.valid })
    }

    @Test
    fun android16And17SemanticHapticsAndWaveformEnvelopeContract() {
        // 1. Canonical HapticFeedbackConstants mapping
        assertEquals(HapticFeedbackConstants.CONFIRM, AndroidSemanticHapticsContract.resolveConstant(SemanticHapticAction.COMMIT_CONFIRMATION))
        assertEquals(HapticFeedbackConstants.REJECT, AndroidSemanticHapticsContract.resolveConstant(SemanticHapticAction.ERROR_OR_BLOCKED))
        assertEquals(HapticFeedbackConstants.TOGGLE_ON, AndroidSemanticHapticsContract.resolveConstant(SemanticHapticAction.SWITCH_ENABLE))
        assertEquals(HapticFeedbackConstants.TOGGLE_OFF, AndroidSemanticHapticsContract.resolveConstant(SemanticHapticAction.SWITCH_DISABLE))
        assertEquals(HapticFeedbackConstants.SEGMENT_TICK, AndroidSemanticHapticsContract.resolveConstant(SemanticHapticAction.DISCRETE_STEP_TICK))
        assertEquals(HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE, AndroidSemanticHapticsContract.resolveConstant(SemanticHapticAction.GESTURE_THRESHOLD_CROSS))

        // Every action passes with its canonical constant
        for (action in SemanticHapticAction.entries) {
            val ok = AndroidSemanticHapticsContract.validateHapticBinding(action, action.canonicalConstant)
            assertTrue("Canonical binding should pass for $action: ${ok.reason}", ok.valid)
        }

        // 2. Reject CONFIRM misuse on generic taps and non-commit actions
        val genericConfirmMisuse = AndroidSemanticHapticsContract.validateHapticBinding(
            SemanticHapticAction.GENERIC_TAP,
            HapticFeedbackConstants.CONFIRM
        )
        assertFalse("CONFIRM on generic tap MUST be rejected", genericConfirmMisuse.valid)
        assertTrue(genericConfirmMisuse.reason.contains("CONFIRM misuse", ignoreCase = true))

        val tickConfirmMisuse = AndroidSemanticHapticsContract.validateHapticBinding(
            SemanticHapticAction.DISCRETE_STEP_TICK,
            HapticFeedbackConstants.CONFIRM
        )
        assertFalse("CONFIRM on discrete step tick MUST be rejected", tickConfirmMisuse.valid)

        val toggleConfirmMisuse = AndroidSemanticHapticsContract.validateHapticBinding(
            SemanticHapticAction.SWITCH_ENABLE,
            HapticFeedbackConstants.CONFIRM
        )
        assertFalse("CONFIRM on switch enable MUST be rejected", toggleConfirmMisuse.valid)

        // 3. BasicEnvelopeSpec validation (>= 20ms spacing)
        val validBasic = AndroidSemanticHapticsContract.ambientDimmerBasicEnvelope(0.65f)
        val basicPass = AndroidSemanticHapticsContract.validateBasicEnvelope(validBasic)
        assertTrue("Valid BasicEnvelopeSpec must pass: ${basicPass.violations}", basicPass.valid)

        val tooFastBasic = BasicEnvelopeSpec(
            initialSharpness = 0.4f,
            controlPoints = listOf(BasicEnvelopeControlPoint(intensity = 0.6f, sharpness = 0.5f, durationMs = 12L))
        )
        val basicFail = AndroidSemanticHapticsContract.validateBasicEnvelope(tooFastBasic)
        assertFalse("BasicEnvelopeSpec with < 20ms spacing must fail", basicFail.valid)
        assertTrue(basicFail.violations.any { it.contains("20ms") })

        // 4. WaveformEnvelopeSpec validation (>= 20ms spacing AND >= 16 hardware control-point gate)
        val validWaveform = AndroidSemanticHapticsContract.ambientDimmerWaveformEnvelope(0.75f)
        val capableHardware = VibratorEnvelopeCapabilities(
            supportsEnvelopeEffects = true,
            minControlPointDurationMs = 20L,
            maxEnvelopeControlPoints = 16,
            minFrequencyHz = 50f,
            maxFrequencyHz = 300f
        )
        val waveformPass = AndroidSemanticHapticsContract.validateWaveformEnvelope(validWaveform, capableHardware)
        assertTrue("Valid WaveformEnvelopeSpec on 16-pt hardware must pass: ${waveformPass.violations}", waveformPass.valid)

        // Reject < 20ms inter-point spacing
        val fastWaveform = WaveformEnvelopeSpec(
            initialFrequencyHz = 120f,
            controlPoints = listOf(
                WaveformEnvelopeControlPoint(amplitude = 0.5f, frequencyHz = 150f, durationMs = 24L),
                WaveformEnvelopeControlPoint(amplitude = 0.0f, frequencyHz = 110f, durationMs = 19L)
            )
        )
        val fastFail = AndroidSemanticHapticsContract.validateWaveformEnvelope(fastWaveform, capableHardware)
        assertFalse("WaveformEnvelopeSpec with 19ms spacing must fail", fastFail.valid)
        assertTrue(fastFail.violations.any { it.contains("20ms") })

        // Reject hardware reporting < 16 control points on WaveformEnvelopeBuilder
        val lowPointHardware = capableHardware.copy(maxEnvelopeControlPoints = 15)
        val lowPointFail = AndroidSemanticHapticsContract.validateWaveformEnvelope(validWaveform, lowPointHardware)
        assertFalse("Hardware with < 16 control points MUST fail WaveformEnvelopeBuilder gate", lowPointFail.valid)
        assertTrue(lowPointFail.violations.any { it.contains("16") })

        // Reject hardware without envelope support
        val unsupportedHardware = capableHardware.copy(supportsEnvelopeEffects = false)
        val unsupportedFail = AndroidSemanticHapticsContract.validateWaveformEnvelope(validWaveform, unsupportedHardware)
        assertFalse("Unsupported envelope hardware must fail", unsupportedFail.valid)
    }

    @Test
    fun highStakesAiNotificationSummaryShieldBlocksBbcRiskCategories() {
        val blockedCanonical = listOf("breaking_news", "banking", "medical", "legal")
        assertEquals(blockedCanonical.toSet(), NotificationSummarySafetyPolicy.HARD_BLOCKED_CATEGORIES)
        assertEquals(19, NotificationSummarySafetyPolicy.BBC_FACTUAL_ERROR_BENCHMARK_PCT)

        for (category in blockedCanonical) {
            assertTrue("$category must be hard-blocked", NotificationSummarySafetyPolicy.isHardBlocked(category))
            val decision = NotificationSummarySafetyPolicy.evaluate(category, userRequestedAiSummary = true)
            assertFalse("AI summary MUST remain blocked for $category even when requested", decision.aiSummaryAllowed)
            assertTrue("Shield MUST be locked OFF for $category", decision.shieldLockedOff)
            assertEquals("verbatim_original_notification", decision.fallbackMode)
            assertTrue(decision.rationale.contains("19%"))
        }

        // Aliases & unknown categories fail closed
        for (alias in listOf("NEWS", "financial", "clinical", "court", "unclassified_category", "")) {
            assertTrue("Alias/unknown '$alias' must fail closed", NotificationSummarySafetyPolicy.isHardBlocked(alias))
            val decision = NotificationSummarySafetyPolicy.evaluate(alias, userRequestedAiSummary = true)
            assertFalse(decision.aiSummaryAllowed)
            assertTrue(decision.shieldLockedOff)
        }

        // Low-stakes categories respect explicit opt-in / opt-out
        for (safeCat in listOf(
            NotificationRiskCategory.SOCIAL_CHAT,
            NotificationRiskCategory.DELIVERY_LOGISTICS,
            NotificationRiskCategory.CALENDAR_REMINDER,
            NotificationRiskCategory.SMART_HOME
        )) {
            assertFalse(NotificationSummarySafetyPolicy.isHardBlocked(safeCat.wireId))
            val enabled = NotificationSummarySafetyPolicy.evaluate(safeCat, userRequestedAiSummary = true)
            assertTrue(enabled.aiSummaryAllowed)
            assertFalse(enabled.shieldLockedOff)
            assertEquals("local_on_device_summary", enabled.fallbackMode)

            val disabled = NotificationSummarySafetyPolicy.evaluate(safeCat, userRequestedAiSummary = false)
            assertFalse(disabled.aiSummaryAllowed)
            assertFalse(disabled.shieldLockedOff)
        }
    }

    @Test
    fun allSixStylesPassColorVisionDeficiencyAuditAndEmitDatasetReceiptJson() {
        for (style in MultimodalVisualStyle.entries) {
            val frame = MultimodalSoftwareFrameRasterizer.rasterizeStudioFrame(
                style = style,
                viewport = MultimodalViewportBucket.FLAGSHIP_412
            )
            val expectation = MultimodalRgbaPixelOracle.expectationFor(style)
            val baseReport = MultimodalRgbaPixelOracle.evaluate(
                pixels = frame.pixels,
                width = frame.width,
                height = frame.height,
                expectation = expectation
            )
            assertTrue("Base report failed for ${style.wireId}: ${baseReport.failures}", baseReport.passed)

            val cvdReports = MultimodalRgbaPixelOracle.ColorVisionDeficiencyProfile.entries.map { profile ->
                MultimodalRgbaPixelOracle.evaluateColorVisionDeficiency(
                    pixels = frame.pixels,
                    width = frame.width,
                    height = frame.height,
                    expectation = expectation,
                    profile = profile
                )
            }
            for (cvd in cvdReports) {
                assertTrue(
                    "CVD ${cvd.profile.wireId} failed for ${style.wireId}: ${cvd.failures} " +
                        "(contrast=${cvd.renderedContrastRatio}, p50=${cvd.p50Luminance})",
                    cvd.passed
                )
            }

            val receiptJson = MultimodalRgbaPixelOracle.formatDatasetReceiptJson(
                deviceModel = "HostJvmReference",
                sdkInt = 36,
                styleWireId = style.wireId,
                fontScale = 1.0f,
                layoutDirection = "ltr",
                report = baseReport,
                cvdReports = cvdReports
            )
            assertTrue(receiptJson.contains("\"schema\":\"selfware.visual_oracle_receipt.v1\""))
            assertTrue(receiptJson.contains("\"deuteranopia\""))
            assertTrue(receiptJson.contains("\"protanopia\""))
            assertTrue(receiptJson.contains("\"tritanopia\""))
        }

        // Negative proof: isoluminant red/green alert collapses under Deuteranopia & MUST fail CVD oracle
        val badPixels = IntArray(120 * 80) { idx ->
            if ((idx / 120) in 25..55 && (idx % 120) in 20..100) {
                0xFF6B851F.toInt()
            } else {
                0xFF8F701F.toInt()
            }
        }
        val badCvd = MultimodalRgbaPixelOracle.evaluateColorVisionDeficiency(
            pixels = badPixels,
            width = 120,
            height = 80,
            expectation = MultimodalRgbaPixelOracle.expectationFor(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY),
            profile = MultimodalRgbaPixelOracle.ColorVisionDeficiencyProfile.DEUTERANOPIA
        )
        assertFalse("CVD oracle MUST reject isoluminant red/green alert", badCvd.passed)
        assertTrue(badCvd.failures.any { it.contains("deuteranopia", ignoreCase = true) })
    }
}
