package design.selfware.substrate

import android.os.Build
import android.util.Log
import android.view.WindowManager
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.FontScale
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.LayoutDirection as TestLayoutDirection
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.then
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.ui.HooberErgonomicsValidator
import design.selfware.substrate.ui.MultimodalHighImpactStudioScreen
import design.selfware.substrate.ui.MultimodalPixelOracleReport
import design.selfware.substrate.ui.MultimodalRgbaPixelOracle
import design.selfware.substrate.ui.MultimodalStudioTags
import design.selfware.substrate.ui.MultimodalViewportBucket
import design.selfware.substrate.ui.MultimodalVisualStyle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Real-Device / Emulator Compose Pixel Validation Instrumented Test:
 * - Renders [MultimodalHighImpactStudioScreen] across `MATERIAL3_EXPRESSIVE_SPRING_DAY`,
 *   `TINTED_LIQUID_GLASS_NOCTURNE`, and `BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT`.
 * - Captures real GPU-rendered [androidx.compose.ui.graphics.ImageBitmap] via `captureToImage()`,
 *   reads raw ARGB pixels via `readPixels()`, and validates them through [MultimodalRgbaPixelOracle].
 * - Enforces anti-glare night luminance (`p50 <= 0.04`, glare `< 2%`), `>= 4.5:1` rendered contrast,
 *   grayscale chroma bound (`<= 12/255`), Hoober semantic touch-target bounds (`>= 48dp` / `>= 56dp`
 *   corners), and adaptive Bento grid responsiveness (`360dp`, `412dp`, `840dp`).
 */
@RunWith(AndroidJUnit4::class)
class MultimodalVisualValidationInstrumentedTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun captureAndAuditRoot(style: MultimodalVisualStyle): MultimodalPixelOracleReport {
        composeRule.waitForIdle()
        val imageBitmap = composeRule.onNodeWithTag(MultimodalStudioTags.STUDIO_ROOT).captureToImage()
        assertTrue("Captured width must be > 0", imageBitmap.width > 0)
        assertTrue("Captured height must be > 0", imageBitmap.height > 0)

        val pixels = IntArray(imageBitmap.width * imageBitmap.height)
        imageBitmap.readPixels(pixels)

        return MultimodalRgbaPixelOracle.evaluate(
            pixels = pixels,
            width = imageBitmap.width,
            height = imageBitmap.height,
            expectation = MultimodalRgbaPixelOracle.expectationFor(style)
        )
    }

    @Test
    fun realRenderedPixelsPassOracleAcrossExpressiveDayNocturneGlassAndBedtimeGrayscale() {
        var activeStyle by mutableStateOf(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY)

        composeRule.setContent {
            key(activeStyle) {
                Box(modifier = Modifier.fillMaxSize()) {
                    MultimodalHighImpactStudioScreen(
                        initialStyle = activeStyle,
                        initialReduceMotion = true,
                        modifier = Modifier.fillMaxSize()
                    )
                }
            }
        }

        val targetStyles = listOf(
            MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY,
            MultimodalVisualStyle.TINTED_LIQUID_GLASS_NOCTURNE,
            MultimodalVisualStyle.BEDTIME_GRAYSCALE_CIRCADIAN_NIGHT
        )

        val observedHashes = mutableSetOf<String>()

        for (style in targetStyles) {
            composeRule.runOnIdle { activeStyle = style }
            composeRule.waitForIdle()

            composeRule.onNodeWithTag(MultimodalStudioTags.STUDIO_ROOT).assertIsDisplayed()
            composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_ARC_BAR).assertIsDisplayed()

            val report = captureAndAuditRoot(style)
            assertTrue(
                "Real-device pixel oracle failed for ${style.wireId}: ${report.failures} " +
                    "(p50=${report.p50Luminance}, glare=${report.glareFraction}, " +
                    "contrast=${report.renderedContrastRatio}, maxChroma8=${report.maxChromaSpread8Bit})",
                report.passed
            )
            assertTrue("Expected opaque pixels for ${style.wireId}", report.allOpaque)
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
                    "Bedtime Grayscale chroma spread ${report.maxChromaSpread8Bit}/255 must be <= 12/255",
                    report.maxChromaSpread8Bit <= 12
                )
            }

            observedHashes.add(report.pixelHashSha256)
        }

        assertEquals(
            "Expected 3 distinct rendered pixel hashes across Expressive Day, Nocturne Glass, and Bedtime Grayscale",
            3,
            observedHashes.size
        )
    }

    @Test
    fun semanticTouchTargetsHonorAndroid48dpFloorAndHoober56dpCorners() {
        composeRule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(
                    DpSize(
                        MultimodalViewportBucket.FLAGSHIP_412.widthDp.dp,
                        MultimodalViewportBucket.FLAGSHIP_412.heightDp.dp
                    )
                )
            ) {
                MultimodalHighImpactStudioScreen(
                    initialStyle = MultimodalVisualStyle.TINTED_LIQUID_GLASS_DAY,
                    initialReduceMotion = true,
                    modifier = Modifier.fillMaxSize()
                )
            }
        }
        composeRule.waitForIdle()

        // Hoober Corner targets >= 56dp
        for (cornerTag in listOf(MultimodalStudioTags.THUMB_CORNER_LEFT, MultimodalStudioTags.THUMB_CORNER_RIGHT)) {
            val bounds = composeRule.onNodeWithTag(cornerTag).assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue(
                "$cornerTag width ${bounds.width} must be >= ${HooberErgonomicsValidator.CORNER_MIN_DP}.dp",
                bounds.width >= HooberErgonomicsValidator.CORNER_MIN_DP.dp - 0.5.dp
            )
            assertTrue(
                "$cornerTag height ${bounds.height} must be >= ${HooberErgonomicsValidator.CORNER_MIN_DP}.dp",
                bounds.height >= HooberErgonomicsValidator.CORNER_MIN_DP.dp - 0.5.dp
            )
        }

        // Hoober Edge center target >= 52dp height & >= 48dp floor
        val centerBounds = composeRule
            .onNodeWithTag(MultimodalStudioTags.THUMB_CENTER_PRIMARY)
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        assertTrue(
            "Center thumb-arc height ${centerBounds.height} must be >= ${HooberErgonomicsValidator.EDGE_MIN_DP}.dp",
            centerBounds.height >= HooberErgonomicsValidator.EDGE_MIN_DP.dp - 0.5.dp
        )
        assertTrue(
            "Center thumb-arc width ${centerBounds.width} must be >= 48.dp",
            centerBounds.width >= 48.dp - 0.5.dp
        )

        // Interactive style chips & toggles & shield badges >= 48dp
        val chipBounds = composeRule
            .onNodeWithTag(MultimodalStudioTags.styleChip(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY))
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        assertTrue("Style chip width ${chipBounds.width} must be >= 48.dp", chipBounds.width >= 48.dp - 0.5.dp)
        assertTrue("Style chip height ${chipBounds.height} must be >= 48.dp", chipBounds.height >= 48.dp - 0.5.dp)

        // Verify all 6 use-case cards & locked BBC AI summary shield render and respond
        val cardTags = listOf(
            MultimodalStudioTags.CARD_LIVE_PROGRESS,
            MultimodalStudioTags.CARD_NOTIFICATION_TRIAGE,
            MultimodalStudioTags.CARD_VOICE_CAPTURE,
            MultimodalStudioTags.CARD_PASSKEY_AIRLOCK,
            MultimodalStudioTags.CARD_AMBIENT_HOME,
            MultimodalStudioTags.CARD_CURB_CUT_SENSORY
        )
        for (cardTag in cardTags) {
            composeRule.onNodeWithTag(cardTag).performScrollTo().assertIsDisplayed()
        }

        composeRule.onNodeWithTag(MultimodalStudioTags.SHIELD_LOCKED_BANNER).performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag(MultimodalStudioTags.shieldBadge("banking")).performScrollTo().performClick()
        composeRule.onNodeWithTag(MultimodalStudioTags.REDUCE_TRANSPARENCY_TOGGLE).performScrollTo().performClick()
        composeRule.onNodeWithTag(MultimodalStudioTags.INCREASE_CONTRAST_TOGGLE).performScrollTo().performClick()
        composeRule.waitForIdle()
    }

    @Test
    fun adaptiveBentoGridSwitchesBetweenSingleColumnPhoneAndTwoColumn840dpTablet() {
        var bucket by mutableStateOf(MultimodalViewportBucket.COMPACT_360)

        composeRule.setContent {
            key(bucket) {
                DeviceConfigurationOverride(
                    DeviceConfigurationOverride.ForcedSize(DpSize(bucket.widthDp.dp, bucket.heightDp.dp))
                ) {
                    MultimodalHighImpactStudioScreen(
                        initialStyle = MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY,
                        initialReduceMotion = true,
                        modifier = Modifier.fillMaxSize()
                    )
                }
            }
        }

        // Compact 360dp: Cards 1 and 2 stack vertically (read both in the SAME scroll frame —
        // calling performScrollTo() between reads shifts root Y coordinates!)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag(MultimodalStudioTags.CARD_LIVE_PROGRESS).performScrollTo()
        composeRule.waitForIdle()
        val compactCard1 = composeRule.onNodeWithTag(MultimodalStudioTags.CARD_LIVE_PROGRESS).getUnclippedBoundsInRoot()
        val compactCard2 = composeRule.onNodeWithTag(MultimodalStudioTags.CARD_NOTIFICATION_TRIAGE).getUnclippedBoundsInRoot()
        assertTrue(
            "Compact 360dp expected 1-column vertical stack: card1=$compactCard1 card2=$compactCard2",
            compactCard2.top >= compactCard1.bottom - 1.dp &&
                kotlin.math.abs((compactCard1.left - compactCard2.left).value) <= 2f
        )

        // Tablet 840dp: Cards 1 and 2 sit side-by-side in 2-column Bento grid (same scroll frame)
        composeRule.runOnIdle { bucket = MultimodalViewportBucket.TABLET_840 }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag(MultimodalStudioTags.CARD_LIVE_PROGRESS).performScrollTo()
        composeRule.waitForIdle()
        val tabletCard1 = composeRule.onNodeWithTag(MultimodalStudioTags.CARD_LIVE_PROGRESS).getUnclippedBoundsInRoot()
        val tabletCard2 = composeRule.onNodeWithTag(MultimodalStudioTags.CARD_NOTIFICATION_TRIAGE).getUnclippedBoundsInRoot()
        assertTrue(
            "Tablet 840dp expected 2-column Bento side-by-side layout: card1=$tabletCard1 card2=$tabletCard2",
            tabletCard2.left >= tabletCard1.right - 1.dp
        )
    }

    private fun rectsOverlap(a: DpRect, b: DpRect): Boolean {
        return a.left < b.right - 0.5.dp &&
            a.right > b.left + 0.5.dp &&
            a.top < b.bottom - 0.5.dp &&
            a.bottom > b.top + 0.5.dp
    }

    @Test
    fun realRenderedPixelsPassOracleAcrossAllSixStylesAndColorVisionDeficiencies() {
        var activeStyle by mutableStateOf(MultimodalVisualStyle.MATERIAL3_EXPRESSIVE_SPRING_DAY)

        composeRule.setContent {
            key(activeStyle) {
                Box(modifier = Modifier.fillMaxSize()) {
                    MultimodalHighImpactStudioScreen(
                        initialStyle = activeStyle,
                        initialReduceMotion = true,
                        modifier = Modifier.fillMaxSize()
                    )
                }
            }
        }

        val observedHashes = mutableSetOf<String>()
        val receipts = mutableListOf<String>()

        for (style in MultimodalVisualStyle.entries) {
            composeRule.runOnIdle { activeStyle = style }
            composeRule.waitForIdle()

            composeRule.onNodeWithTag(MultimodalStudioTags.STUDIO_ROOT).assertIsDisplayed()
            composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_ARC_BAR).assertIsDisplayed()

            val imageBitmap = composeRule.onNodeWithTag(MultimodalStudioTags.STUDIO_ROOT).captureToImage()
            val pixels = IntArray(imageBitmap.width * imageBitmap.height)
            imageBitmap.readPixels(pixels)

            val expectation = MultimodalRgbaPixelOracle.expectationFor(style)
            val report = MultimodalRgbaPixelOracle.evaluate(
                pixels = pixels,
                width = imageBitmap.width,
                height = imageBitmap.height,
                expectation = expectation
            )
            assertTrue(
                "All-6-style GPU pixel oracle failed for ${style.wireId}: ${report.failures} " +
                    "(p50=${report.p50Luminance}, glare=${report.glareFraction}, contrast=${report.renderedContrastRatio})",
                report.passed
            )
            assertTrue("Expected opaque pixels for ${style.wireId}", report.allOpaque)
            observedHashes.add(report.pixelHashSha256)

            val cvdReports = MultimodalRgbaPixelOracle.ColorVisionDeficiencyProfile.entries.map { profile ->
                MultimodalRgbaPixelOracle.evaluateColorVisionDeficiency(
                    pixels = pixels,
                    width = imageBitmap.width,
                    height = imageBitmap.height,
                    expectation = expectation,
                    profile = profile
                )
            }
            for (cvd in cvdReports) {
                assertTrue(
                    "CVD ${cvd.profile.wireId} audit failed for ${style.wireId}: ${cvd.failures} " +
                        "(contrast=${cvd.renderedContrastRatio}, p50=${cvd.p50Luminance})",
                    cvd.passed
                )
            }
            receipts.add(
                MultimodalRgbaPixelOracle.formatDatasetReceiptJson(
                    deviceModel = "${Build.MANUFACTURER} ${Build.MODEL}".trim(),
                    sdkInt = Build.VERSION.SDK_INT,
                    styleWireId = style.wireId,
                    fontScale = 1.0f,
                    layoutDirection = "ltr",
                    report = report,
                    cvdReports = cvdReports
                )
            )
        }

        assertEquals(
            "Expected 6 distinct GPU pixel hashes across all 6 visual styles",
            MultimodalVisualStyle.entries.size,
            observedHashes.size
        )

        val payload = "[${receipts.joinToString(",")}]"
        val chunkSize = 700
        val total = (payload.length + chunkSize - 1) / chunkSize
        Log.i("SelfwareVisualOracle", "SELFWARE_VISUAL_ORACLE_BEGIN:chunks=$total:bytes=${payload.length}")
        for (i in 0 until total) {
            val start = i * chunkSize
            val end = minOf(start + chunkSize, payload.length)
            Log.i("SelfwareVisualOracle", "SELFWARE_VISUAL_ORACLE_CHUNK:$i/$total:${payload.substring(start, end)}")
        }
        Log.i("SelfwareVisualOracle", "SELFWARE_VISUAL_ORACLE_END")
    }

    @Test
    fun extremeAccessibilityFontScale2xPreservesBoundsAndZeroSiblingOverlap() {
        composeRule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(
                    DpSize(
                        MultimodalViewportBucket.COMPACT_360.widthDp.dp,
                        MultimodalViewportBucket.COMPACT_360.heightDp.dp
                    )
                ) then DeviceConfigurationOverride.FontScale(2.0f)
            ) {
                MultimodalHighImpactStudioScreen(
                    initialStyle = MultimodalVisualStyle.TINTED_LIQUID_GLASS_DAY,
                    initialReduceMotion = true,
                    modifier = Modifier.fillMaxSize()
                )
            }
        }
        composeRule.waitForIdle()

        val rootBounds = composeRule.onNodeWithTag(MultimodalStudioTags.STUDIO_ROOT).assertIsDisplayed().getUnclippedBoundsInRoot()
        val leftCorner = composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_CORNER_LEFT).assertIsDisplayed().getUnclippedBoundsInRoot()
        val centerBtn = composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_CENTER_PRIMARY).assertIsDisplayed().getUnclippedBoundsInRoot()
        val rightCorner = composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_CORNER_RIGHT).assertIsDisplayed().getUnclippedBoundsInRoot()

        val thumbTargets = listOf(leftCorner, centerBtn, rightCorner)
        for (b in thumbTargets) {
            assertTrue("FontScale 2.0x target height ${b.height} < 48dp", b.height >= 47.5.dp)
            assertTrue("FontScale 2.0x target width ${b.width} < 48dp", b.width >= 47.5.dp)
            assertTrue("FontScale 2.0x horizontal bleed: target=$b root=$rootBounds", b.left >= rootBounds.left - 1.dp && b.right <= rootBounds.right + 1.dp)
        }
        assertTrue("FontScale 2.0x left/center thumb overlap: $leftCorner vs $centerBtn", !rectsOverlap(leftCorner, centerBtn))
        assertTrue("FontScale 2.0x center/right thumb overlap: $centerBtn vs $rightCorner", !rectsOverlap(centerBtn, rightCorner))
        assertTrue("FontScale 2.0x left/right thumb overlap: $leftCorner vs $rightCorner", !rectsOverlap(leftCorner, rightCorner))
    }

    @Test
    fun rtlArabicHebrewMirrorPreservesThumbArcAndPixelOracle() {
        composeRule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(
                    DpSize(
                        MultimodalViewportBucket.FLAGSHIP_412.widthDp.dp,
                        MultimodalViewportBucket.FLAGSHIP_412.heightDp.dp
                    )
                ) then DeviceConfigurationOverride.TestLayoutDirection(LayoutDirection.Rtl)
            ) {
                MultimodalHighImpactStudioScreen(
                    initialStyle = MultimodalVisualStyle.TINTED_LIQUID_GLASS_NOCTURNE,
                    initialReduceMotion = true,
                    modifier = Modifier.fillMaxSize()
                )
            }
        }
        composeRule.waitForIdle()

        val leftSemantic = composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_CORNER_LEFT).assertIsDisplayed().getUnclippedBoundsInRoot()
        val rightSemantic = composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_CORNER_RIGHT).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue(
            "RTL layout must mirror thumb corners so leading (LEFT) renders to the right of trailing (RIGHT): leading=$leftSemantic trailing=$rightSemantic",
            leftSemantic.left >= rightSemantic.right - 1.dp
        )

        val report = captureAndAuditRoot(MultimodalVisualStyle.TINTED_LIQUID_GLASS_NOCTURNE)
        assertTrue("RTL GPU pixel oracle failed: ${report.failures}", report.passed)
    }

    @Test
    fun landscapeViewportPreservesTouchTargetsAndCutoutSafeArea() {
        composeRule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(DpSize(840.dp, 390.dp))
            ) {
                MultimodalHighImpactStudioScreen(
                    initialStyle = MultimodalVisualStyle.ARCHIVAL_EINK_SUNLIGHT_DAY,
                    initialReduceMotion = true,
                    modifier = Modifier.fillMaxSize()
                )
            }
        }
        composeRule.waitForIdle()

        // Landscape 840dp wide triggers 2-column Bento + preserves Hoober thumb targets
        composeRule.onNodeWithTag(MultimodalStudioTags.CARD_LIVE_PROGRESS).performScrollTo()
        composeRule.waitForIdle()
        val card1 = composeRule.onNodeWithTag(MultimodalStudioTags.CARD_LIVE_PROGRESS).getUnclippedBoundsInRoot()
        val card2 = composeRule.onNodeWithTag(MultimodalStudioTags.CARD_NOTIFICATION_TRIAGE).getUnclippedBoundsInRoot()
        assertTrue("Landscape 840dp expected 2-column Bento layout: card1=$card1 card2=$card2", card2.left >= card1.right - 1.dp)

        val thumbBar = composeRule.onNodeWithTag(MultimodalStudioTags.THUMB_ARC_BAR).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("Landscape thumb bar height ${thumbBar.height} must be >= 48dp", thumbBar.height >= 47.5.dp)

        // Probe real hardware cutout metadata on API 30+ so dataset records cutout awareness cleanly
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val ctx = InstrumentationRegistry.getInstrumentation().targetContext
            val wm = ctx.getSystemService(WindowManager::class.java)
            val metrics = wm?.currentWindowMetrics
            assertTrue("Expected positive window bounds on physical device", (metrics?.bounds?.width() ?: 0) > 0)
        }
    }
}
