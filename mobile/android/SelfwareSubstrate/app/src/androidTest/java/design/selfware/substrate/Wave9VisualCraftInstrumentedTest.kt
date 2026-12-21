package design.selfware.substrate

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.graphics.Rect
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.ViewGroup
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.ui.AndroidDeviceMotionSignature
import design.selfware.substrate.ui.PaletteGenomeOption
import design.selfware.substrate.ui.SovereignLoadingCanvasStyle
import design.selfware.substrate.ui.SurfaceMaterial
import design.selfware.substrate.ui.UnifiedStudioRoute
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.FileOutputStream
import java.util.Locale
import kotlin.math.sqrt

/**
 * BrowserStack Wave 9 Live Real-Device Visual Craft Instrumented Test (Android):
 *
 * Verifies on physical Android hardware (Google Pixel 10 Pro Android 16, Samsung Galaxy S25
 * Ultra Android 15, Samsung Galaxy Tab S10 Plus Android 15):
 *   1. Live `MainActivity` launch with `EXTRA_OPEN_LOADING_GALLERY=true`: renders All-6 Artistic
 *      Flowy Loading Canvases (`sovereign_flowy_loading_gallery`), cycles through all 6 canvases,
 *      verifies safe-area clearance & zero blank frames, dismisses cleanly back to root launcher.
 *   2. Live `MainActivity` launch with `EXTRA_OPEN_STUDIO_ROUTE=live_ui_sculptor`: exercises the
 *      Animated Selfware Fox Wax Seal (`FoxWaxSealStamp`), Per-Device Silicon Motion Badge
 *      (`DeviceSiliconMotionBadge`), all 16 Fresh Styles palettes, and all 6 Surface Materials,
 *      checking Material 3 >= 48dp touch bounds, zero horizontal clipping, Dark-vs-Light luminance
 *      delta >= 0.25, and strict `ambient_egress_bytes=0` via Android TrafficStats.
 *
 * Emits structured `SELFWARE_WAVE9_RECEIPT:{...}` JSON and `TrafficStats UID TX delta=0 B`
 * log lines consumed by `scripts/run_browserstack_wave9_visual_craft.py`.
 */
@RunWith(AndroidJUnit4::class)
class Wave9VisualCraftInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave9VisualCraft"
        private const val MIN_DARK_LIGHT_DELTA = 0.25
    }

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private data class DisplayBounds(
        val screenWidthDp: Int,
        val screenHeightDp: Int,
        val density: Float,
        val decorWidthDp: Float,
        val decorHeightDp: Float,
        val contentOffsetTopDp: Float,
        val safeTopDp: Float,
        val safeBottomDp: Float,
        val safeLeftDp: Float,
        val safeRightDp: Float
    )

    private data class ShotStats(
        val name: String,
        val meanLuminance: Double,
        val stdLuminance: Double,
        val widthPx: Int,
        val heightPx: Int
    )

    private fun measureUidTxBytes(): Long = TrafficStats.getUidTxBytes(Process.myUid())

    private fun computeZeroEgressDelta(txBefore: Long, txAfter: Long, label: String): Long {
        assertTrue(
            "$label: expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        val delta = txAfter - txBefore
        Log.i(LOG_TAG, "TrafficStats UID TX delta=$delta B ($label)")
        assertEquals(
            "$label: expected strict 0 B ambient egress, got delta=$delta B",
            0L,
            delta
        )
        return delta
    }

    private fun readDisplayBounds(scenario: ActivityScenario<MainActivity>): DisplayBounds {
        var result: DisplayBounds? = null
        scenario.onActivity { activity ->
            val cfg = activity.resources.configuration
            val dm = activity.resources.displayMetrics
            val density = dm.density.coerceAtLeast(0.5f)
            val decor = activity.window.decorView
            val winBounds = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                activity.windowManager.currentWindowMetrics.bounds
            } else {
                Rect(0, 0, dm.widthPixels, dm.heightPixels)
            }
            val rootInsets = ViewCompat.getRootWindowInsets(decor)
            val bars = rootInsets?.getInsetsIgnoringVisibility(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val wPx = if (decor.width > 0) decor.width else winBounds.width()
            val hPx = if (decor.height > 0) decor.height else winBounds.height()
            val content = activity.findViewById<ViewGroup>(android.R.id.content)
            val contentLoc = IntArray(2)
            content.getLocationInWindow(contentLoc)
            result = DisplayBounds(
                screenWidthDp = cfg.screenWidthDp,
                screenHeightDp = cfg.screenHeightDp,
                density = density,
                decorWidthDp = wPx / density,
                decorHeightDp = hPx / density,
                contentOffsetTopDp = contentLoc[1] / density,
                safeTopDp = (bars?.top ?: 0) / density,
                safeBottomDp = (bars?.bottom ?: 0) / density,
                safeLeftDp = (bars?.left ?: 0) / density,
                safeRightDp = (bars?.right ?: 0) / density
            )
        }
        return requireNotNull(result) { "Failed to inspect MainActivity display bounds" }
    }

    private fun waitForTag(tag: String, timeoutMs: Long = 20_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                composeRule.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
            }.getOrDefault(false)
        }
    }

    private fun captureMilestone(
        name: String,
        detail: String,
        testStartMs: Long,
        milestones: MutableList<JSONObject>
    ): ShotStats {
        SystemClock.sleep(950L)
        val elapsedSec = ((SystemClock.elapsedRealtime() - testStartMs) / 10.0).toLong() / 100.0
        val bitmap: Bitmap = runCatching {
            InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
        }.getOrNull() ?: composeRule.onRoot().captureToImage().asAndroidBitmap()

        assertTrue("$name bitmap width too small: ${bitmap.width}", bitmap.width >= 240)
        assertTrue("$name bitmap height too small: ${bitmap.height}", bitmap.height >= 320)

        val stepX = (bitmap.width / 48).coerceAtLeast(1)
        val stepY = (bitmap.height / 48).coerceAtLeast(1)
        var count = 0
        var sumY = 0.0
        var sumY2 = 0.0
        var y = 0
        while (y < bitmap.height) {
            var x = 0
            while (x < bitmap.width) {
                val px = bitmap.getPixel(x, y)
                val luma = (0.2126 * AndroidColor.red(px) + 0.7152 * AndroidColor.green(px) + 0.0722 * AndroidColor.blue(px)) / 255.0
                sumY += luma
                sumY2 += luma * luma
                count++
                x += stepX
            }
            y += stepY
        }
        val meanY = if (count > 0) sumY / count else 0.5
        val stdY = if (count > 0) sqrt(((sumY2 / count) - meanY * meanY).coerceAtLeast(0.0)) else 0.0
        assertTrue(
            "Wave 9 milestone '$name' appears blank/solid crash frame (mean=$meanY, std=$stdY)",
            stdY >= 0.015
        )

        val outDir = File(InstrumentationRegistry.getInstrumentation().targetContext.cacheDir, "wave9_shots").apply { mkdirs() }
        val outFile = File(outDir, "$name.png")
        runCatching {
            FileOutputStream(outFile).use { fos ->
                bitmap.compress(Bitmap.CompressFormat.PNG, 92, fos)
            }
        }

        val entry = JSONObject()
            .put("name", name)
            .put("elapsed_sec", elapsedSec)
            .put("mean_luminance", String.format(Locale.US, "%.4f", meanY).toDouble())
            .put("std_luminance", String.format(Locale.US, "%.4f", stdY).toDouble())
            .put("width_px", bitmap.width)
            .put("height_px", bitmap.height)
            .put("detail", detail)
        milestones.add(entry)
        Log.i(
            LOG_TAG,
            "SELFWARE_WAVE9_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail"
        )
        return ShotStats(name, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun emitReceipt(
        suite: String,
        bounds: DisplayBounds,
        ambientEgressBytes: Long,
        assertions: JSONObject,
        milestones: List<JSONObject>
    ) {
        val mArr = JSONArray()
        milestones.forEach { mArr.put(it) }
        val payload = JSONObject()
            .put("suite", suite)
            .put("wave", "wave9_visual_craft")
            .put("platform", "android")
            .put("device_model", Build.MODEL)
            .put("manufacturer", Build.MANUFACTURER)
            .put("os_version", Build.VERSION.RELEASE)
            .put("sdk_int", Build.VERSION.SDK_INT)
            .put("viewport_width_dp", bounds.screenWidthDp)
            .put("viewport_height_dp", bounds.screenHeightDp)
            .put("decor_width_dp", String.format(Locale.US, "%.2f", bounds.decorWidthDp).toDouble())
            .put("decor_height_dp", String.format(Locale.US, "%.2f", bounds.decorHeightDp).toDouble())
            .put("safe_top_dp", String.format(Locale.US, "%.2f", bounds.safeTopDp).toDouble())
            .put("safe_bottom_dp", String.format(Locale.US, "%.2f", bounds.safeBottomDp).toDouble())
            .put("ambient_egress_bytes", ambientEgressBytes)
            .put("cloud_egress_bytes", ambientEgressBytes)
            .put("zero_egress_verified", ambientEgressBytes == 0L)
            .put("assertions", assertions)
            .put("milestones", mArr)
        Log.i(LOG_TAG, "SELFWARE_WAVE9_RECEIPT:$payload")
    }

    private fun checkTouchAndClipping(
        tag: String,
        bounds: DisplayBounds,
        clipped: MutableList<String>,
        touchViolations: MutableList<String>,
        scrollFirst: Boolean = true
    ): DpRect {
        val node = composeRule.onNodeWithTag(tag)
        if (scrollFirst) {
            node.performScrollTo()
            composeRule.waitForIdle()
        }
        node.assertIsDisplayed()
        val unclipped = node.getUnclippedBoundsInRoot()
        val visible = node.getBoundsInRoot()
        if (unclipped.width < 47.5.dp || unclipped.height < 47.5.dp) {
            touchViolations.add("$tag:${unclipped.width}x${unclipped.height}")
        }
        if (unclipped.left < (-1.5).dp || unclipped.right > (bounds.decorWidthDp + 1.5f).dp) {
            clipped.add("$tag:x=[${unclipped.left},${unclipped.right}]_vs_${bounds.decorWidthDp}dp")
        }
        if (visible.width < unclipped.width - 2.dp) {
            clipped.add("$tag:clipped=${visible.width}_vs_${unclipped.width}")
        }
        return unclipped
    }

    // MARK: - 1. Live MainActivity Loading Gallery (EXTRA_OPEN_LOADING_GALLERY=true)

    @Test
    fun testLoadingGalleryAllSixFlowyCanvasesAndZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val verifiedStyles = JSONArray()
        val clipped = mutableListOf<String>()
        val touchViolations = mutableListOf<String>()

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_LOADING_GALLERY, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag("sovereign_flowy_loading_gallery")
            waitForTag("loading_gallery_tab_all")
            val bounds = readDisplayBounds(scenario)

            val closeRect = checkTouchAndClipping(
                tag = "loading_gallery_close_button",
                bounds = bounds,
                clipped = clipped,
                touchViolations = touchViolations,
                scrollFirst = false
            )
            val closeTopInWin = bounds.contentOffsetTopDp + closeRect.top.value
            val safeAreaCleared = closeTopInWin >= bounds.safeTopDp - 2.0f

            captureMilestone(
                name = "01_wave9_loading_gallery_all6",
                detail = "All 6 artistic flowy loading canvases (${bounds.screenWidthDp}x${bounds.screenHeightDp}dp)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // Cycle through every single one of the 6 artistic flowy loading canvases
            val milestoneStyles = mapOf(
                SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON to "02_wave9_loading_aurora_silk",
                SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR to "03_wave9_loading_molten_wax_pour",
                SovereignLoadingCanvasStyle.CELESTIAL_ORRERY to "04_wave9_loading_celestial_orrery",
                SovereignLoadingCanvasStyle.KINETIC_PAPER_FOLD to "05_wave9_loading_kinetic_paper_fold"
            )
            for (style in SovereignLoadingCanvasStyle.entries) {
                val tabTag = "loading_gallery_tab_${style.wireId}"
                val canvasTag = "sovereign_flowy_loading_${style.wireId}"
                checkTouchAndClipping(
                    tag = tabTag,
                    bounds = bounds,
                    clipped = clipped,
                    touchViolations = touchViolations,
                    scrollFirst = true
                )
                composeRule.onNodeWithTag(tabTag).performClick()
                waitForTag(canvasTag)
                composeRule.onNodeWithTag(canvasTag).assertIsDisplayed()
                verifiedStyles.put(style.wireId)
                milestoneStyles[style]?.let { msName ->
                    captureMilestone(
                        name = msName,
                        detail = "Flowy Canvas '${style.displayName}' (${style.wireId}) live",
                        testStartMs = testStartMs,
                        milestones = milestones
                    )
                }
            }

            // Dismiss gallery back to live MainActivity root launcher and confirm 0 B root renders
            composeRule.onNodeWithTag("loading_gallery_close_button").performClick()
            composeRule.waitUntil(timeoutMillis = 15_000L) {
                val galleryGone = composeRule.onAllNodesWithTag("sovereign_flowy_loading_gallery", useUnmergedTree = true)
                    .fetchSemanticsNodes().isEmpty()
                val rootVisible = composeRule.onAllNodesWithTag("floating_phi_orb", useUnmergedTree = true)
                    .fetchSemanticsNodes().isNotEmpty()
                galleryGone && rootVisible
            }

            val txAfter = measureUidTxBytes()
            val egressDelta = computeZeroEgressDelta(txBefore, txAfter, "Wave9LoadingGallery")

            assertEquals("Expected all 6 flowy loading canvases verified", 6, verifiedStyles.length())
            assertTrue("Gallery clipped controls: $clipped", clipped.isEmpty())
            assertTrue("Gallery M3 touch violations: $touchViolations", touchViolations.isEmpty())
            assertTrue("Gallery header intruded into safeTop (${bounds.safeTopDp}dp): top=${closeRect.top}", safeAreaCleared)

            val assertions = JSONObject()
                .put("loading_gallery_opened_via_intent_extra", true)
                .put("loading_canvases_verified_count", verifiedStyles.length())
                .put("loading_canvases_verified", verifiedStyles)
                .put("safe_area_cleared", safeAreaCleared)
                .put("dismiss_to_root_verified", true)
                .put("clipped_elements_count", clipped.size)
                .put("touch_target_violations_count", touchViolations.size)
                .put("zero_cloud_egress", egressDelta == 0L)
            emitReceipt("wave9_loading_gallery_android", bounds, egressDelta, assertions, milestones)
        }
    }

    // MARK: - 2. Live MainActivity Fox Wax Seal, Silicon Motion Badge & 16x6 Fresh Styles Sculptor

    @Test
    fun testFoxWaxSealSiliconBadgeAnd16x6FreshStylesSculptorZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val clipped = mutableListOf<String>()
        val touchViolations = mutableListOf<String>()

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_STUDIO_ROUTE, UnifiedStudioRoute.LIVE_UI_SCULPTOR.wireId)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag("sculptor_egress_badge")
            waitForTag("sculptor_archetype_title")
            val bounds = readDisplayBounds(scenario)

            // 2A. Verify Animated Fox Wax Seal Stamp is mounted and visible
            waitForTag("selfware_fox_wax_seal_idle_breathing")
            composeRule.onNodeWithTag("selfware_fox_wax_seal_idle_breathing", useUnmergedTree = true).assertIsDisplayed()
            val foxBounds = composeRule.onNodeWithTag("selfware_fox_wax_seal_idle_breathing", useUnmergedTree = true)
                .getUnclippedBoundsInRoot()
            assertTrue("Fox Wax Seal width must be >= 44dp, got ${foxBounds.width}", foxBounds.width >= 44.dp)
            assertTrue("Fox Wax Seal height must be >= 44dp, got ${foxBounds.height}", foxBounds.height >= 44.dp)

            // 2B. Verify Per-Device Silicon Motion Badge is mounted and record exact signature
            var detectedSig: String? = null
            for (sig in AndroidDeviceMotionSignature.entries) {
                val nodes = composeRule.onAllNodesWithTag(
                    "device_silicon_motion_${sig.wireId}",
                    useUnmergedTree = true
                ).fetchSemanticsNodes()
                if (nodes.isNotEmpty()) {
                    detectedSig = sig.wireId
                    break
                }
            }
            assertNotNull("Expected DeviceSiliconMotionBadge in LiveUiSculptor header", detectedSig)
            composeRule.onNodeWithTag("device_silicon_motion_$detectedSig", useUnmergedTree = true).assertIsDisplayed()

            captureMilestone(
                name = "06_wave9_sculptor_fox_seal_silicon_badge",
                detail = "Fox Wax Seal (idle_breathing) + Silicon Badge ($detectedSig) at 0 B CLOUD",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 2C. Verify ALL 16 Fresh Styles palette chips exist and meet M3 bounds
            val palettesFound = mutableListOf<String>()
            for (option in PaletteGenomeOption.entries) {
                val tag = "sculptor_palette_${option.wireId}"
                val found = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
                assertTrue("Expected Fresh Style palette chip '$tag'", found)
                palettesFound.add(option.wireId)
            }
            assertEquals("Expected all 16 Fresh Styles palettes", 16, palettesFound.size)

            // Select Dark Fresh Style 'cyber_acid' (carbon midnight + electric lime) + Tactile Hardware material
            checkTouchAndClipping("sculptor_palette_cyber_acid", bounds, clipped, touchViolations, scrollFirst = true)
            composeRule.onNodeWithTag("sculptor_palette_cyber_acid").performClick()
            composeRule.waitForIdle()

            // 2D. Verify ALL 6 Surface Materials exist and meet M3 bounds
            val materialsFound = mutableListOf<String>()
            for (mat in SurfaceMaterial.entries) {
                val tag = "sculptor_material_${mat.wireId}"
                val found = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
                assertTrue("Expected SurfaceMaterial chip '$tag'", found)
                materialsFound.add(mat.wireId)
            }
            assertEquals("Expected all 6 Surface Materials", 6, materialsFound.size)

            checkTouchAndClipping("sculptor_material_tactile_hardware", bounds, clipped, touchViolations, scrollFirst = true)
            composeRule.onNodeWithTag("sculptor_material_tactile_hardware").performClick()
            composeRule.waitForIdle()
            val darkStats = captureMilestone(
                name = "07_wave9_sculptor_16_styles_dark_tactile",
                detail = "Dark Fresh Style 'cyber_acid' + SurfaceMaterial 'tactile_hardware'",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 2E. Switch to Light Fresh Style 'nordic_frost' + 'frosted_glass' and scroll back to header
            checkTouchAndClipping("sculptor_palette_nordic_frost", bounds, clipped, touchViolations, scrollFirst = true)
            composeRule.onNodeWithTag("sculptor_palette_nordic_frost").performClick()
            composeRule.waitForIdle()

            checkTouchAndClipping("sculptor_material_frosted_glass", bounds, clipped, touchViolations, scrollFirst = true)
            composeRule.onNodeWithTag("sculptor_material_frosted_glass").performClick()
            composeRule.waitForIdle()

            composeRule.onNodeWithTag("sculptor_archetype_title").performScrollTo()
            composeRule.waitForIdle()
            val lightStats = captureMilestone(
                name = "08_wave9_sculptor_light_nordic_frosted",
                detail = "Light Fresh Style 'nordic_frost' + SurfaceMaterial 'frosted_glass' with Fox Seal",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // Also smoke-verify E-Ink Monochrome + E-Ink Flat material
            composeRule.onNodeWithTag("sculptor_palette_eink_monochrome").performScrollTo().performClick()
            composeRule.onNodeWithTag("sculptor_material_eink_flat").performScrollTo().performClick()
            composeRule.waitForIdle()

            val lumDelta = lightStats.meanLuminance - darkStats.meanLuminance
            val txAfter = measureUidTxBytes()
            val egressDelta = computeZeroEgressDelta(txBefore, txAfter, "Wave9Sculptor16x6")

            assertTrue(
                "Expected Light ('nordic_frost' Y=${lightStats.meanLuminance}) - Dark ('cyber_acid' Y=${darkStats.meanLuminance}) >= $MIN_DARK_LIGHT_DELTA, got $lumDelta",
                lumDelta >= MIN_DARK_LIGHT_DELTA
            )
            assertTrue("Sculptor clipped controls: $clipped", clipped.isEmpty())
            assertTrue("Sculptor M3 touch violations: $touchViolations", touchViolations.isEmpty())

            val assertions = JSONObject()
                .put("fox_wax_seal_detected", true)
                .put("fox_wax_seal_wire_id", "idle_breathing")
                .put("silicon_motion_badge_detected", true)
                .put("silicon_motion_signature", detectedSig)
                .put("palettes_verified_count", palettesFound.size)
                .put("surface_materials_verified_count", materialsFound.size)
                .put("dark_mean_luminance", String.format(Locale.US, "%.4f", darkStats.meanLuminance).toDouble())
                .put("light_mean_luminance", String.format(Locale.US, "%.4f", lightStats.meanLuminance).toDouble())
                .put("luminance_delta", String.format(Locale.US, "%.4f", lumDelta).toDouble())
                .put("clipped_elements_count", clipped.size)
                .put("touch_target_violations_count", touchViolations.size)
                .put("zero_cloud_egress", egressDelta == 0L)
            emitReceipt("wave9_fox_seal_and_16x6_sculptor_android", bounds, egressDelta, assertions, milestones)
        }
    }
}
