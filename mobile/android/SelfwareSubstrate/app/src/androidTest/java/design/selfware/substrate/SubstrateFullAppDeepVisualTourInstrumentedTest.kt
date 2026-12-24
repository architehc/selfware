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
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.ui.UnifiedStudioRoute
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.util.Locale
import kotlin.math.sqrt

/**
 * Full-Substrate-App 9-Screen Deep Visual Tour & Multi-Device Inspection Suite (Android):
 *
 * Installs and tours the real Selfware Substrate App across physical BrowserStack Android
 * phones & tablets (compact 360dp phones, Ultra flagships, mid-range OEMs, and 11" non-NFC
 * tablets), capturing 9 aligned visual milestones + display/safe-area/luminance/clipping/touch
 * telemetry and enforcing strict 0 B ambient cloud egress (`TrafficStats`).
 */
@RunWith(AndroidJUnit4::class)
class SubstrateFullAppDeepVisualTourInstrumentedTest {

    companion object {
        private const val LOG_TAG = "SubstrateDeepVisualTour"
        private const val MIN_DARK_LIGHT_DELTA = 0.22
    }

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private data class DisplayBounds(
        val screenWidthDp: Int,
        val screenHeightDp: Int,
        val density: Float,
        val decorWidthDp: Float,
        val decorHeightDp: Float,
        val safeTopDp: Float,
        val safeBottomDp: Float
    )

    private data class ShotStats(
        val name: String,
        val meanLuminance: Double,
        val stdLuminance: Double,
        val widthPx: Int,
        val heightPx: Int
    )

    private fun measureUidTxBytes(): Long = TrafficStats.getUidTxBytes(Process.myUid())

    private fun waitForTag(tag: String, timeoutMs: Long = 20_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)
                    .fetchSemanticsNodes()
                    .isNotEmpty()
            }.getOrDefault(false)
        }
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
            result = DisplayBounds(
                screenWidthDp = cfg.screenWidthDp,
                screenHeightDp = cfg.screenHeightDp,
                density = density,
                decorWidthDp = wPx / density,
                decorHeightDp = hPx / density,
                safeTopDp = (bars?.top ?: 0) / density,
                safeBottomDp = (bars?.bottom ?: 0) / density
            )
        }
        return requireNotNull(result)
    }

    private fun checkTouchAndClipping(
        tag: String,
        decorWidthDp: Float,
        clipped: MutableList<String>,
        touchViolations: MutableList<String>,
        scrollFirst: Boolean = true
    ) {
        waitForTag(tag)
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            runCatching {
                if (scrollFirst) {
                    runCatching { node.performScrollTo() }
                }
                node.assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        if (scrollFirst) {
            runCatching { node.performScrollTo() }
            composeRule.waitForIdle()
        }
        node.assertIsDisplayed()
        val unclipped = node.getUnclippedBoundsInRoot()
        val visible = node.getBoundsInRoot()
        if (unclipped.width < 47.5.dp || unclipped.height < 47.5.dp) {
            touchViolations.add("$tag:${unclipped.width}x${unclipped.height}")
        }
        if (unclipped.left < (-1.5).dp || unclipped.right > (decorWidthDp + 1.5f).dp) {
            clipped.add("$tag:x=[${unclipped.left},${unclipped.right}]_vs_${decorWidthDp}dp")
        }
        if (visible.width < unclipped.width - 2.dp) {
            clipped.add("$tag:clipped=${visible.width}_vs_${unclipped.width}")
        }
    }

    private fun captureMilestone(
        name: String,
        detail: String,
        testStartMs: Long,
        milestones: MutableList<JSONObject>
    ): ShotStats {
        composeRule.waitForIdle()
        SystemClock.sleep(1050L)
        val elapsedSec = ((SystemClock.elapsedRealtime() - testStartMs) / 10.0).toLong() / 100.0
        val bitmap: Bitmap = runCatching {
            InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
        }.getOrNull() ?: composeRule.onRoot().captureToImage().asAndroidBitmap()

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
        assertTrue("Milestone '$name' appears blank (mean=$meanY, std=$stdY)", stdY >= 0.015)

        val entry = JSONObject()
            .put("name", name)
            .put("elapsed_sec", elapsedSec)
            .put("mean_luminance", String.format(Locale.US, "%.4f", meanY).toDouble())
            .put("std_luminance", String.format(Locale.US, "%.4f", stdY).toDouble())
            .put("width_px", bitmap.width)
            .put("height_px", bitmap.height)
            .put("detail", detail)
        milestones.add(entry)
        Log.i(LOG_TAG, "SELFWARE_DEEP_TOUR_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail")
        return ShotStats(name, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun pressBackInActivity(scenario: ActivityScenario<MainActivity>) {
        scenario.onActivity { activity ->
            activity.onBackPressedDispatcher.onBackPressed()
        }
        composeRule.waitForIdle()
    }

    @Test
    fun testFullSubstrateAppDeepVisualTourNineScreensZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val clipped = mutableListOf<String>()
        val touchViolations = mutableListOf<String>()
        val context = InstrumentationRegistry.getInstrumentation().targetContext

        ActivityScenario.launch<MainActivity>(Intent(context, MainActivity::class.java)).use { scenario ->
            // 1. Root Home Voice Morph Shell
            waitForTag("floating_phi_orb")
            val bounds = readDisplayBounds(scenario)
            captureMilestone(
                name = "01_tour_home_voice_morph_shell",
                detail = "Root Home Shell (${bounds.screenWidthDp}x${bounds.screenHeightDp}dp, safeTop=${bounds.safeTopDp}dp)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 2. Unified Studio Switcher & New Singularity / Model Doctor Launcher Cards on Home
            checkTouchAndClipping("singularity_journey_entry_card", bounds.decorWidthDp, clipped, touchViolations)
            checkTouchAndClipping("model_health_doctor_entry_card", bounds.decorWidthDp, clipped, touchViolations)
            checkTouchAndClipping("studio_card_live_ui_sculptor", bounds.decorWidthDp, clipped, touchViolations)
            captureMilestone(
                name = "02_tour_studio_switcher_rail",
                detail = "10-Studio Bento Switcher + Singularity & Model Doctor Cards",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 3. Tap into Self-Singularity & Privacy Journey Sheet
            composeRule.onNodeWithTag("singularity_journey_entry_card", useUnmergedTree = true)
                .performScrollTo()
                .performClick()
            waitForTag("singularity_journey_sheet")
            waitForTag("singularity_dual_ring_meter")
            checkTouchAndClipping("singularity_journey_close_button", bounds.decorWidthDp, clipped, touchViolations, scrollFirst = false)
            captureMilestone(
                name = "03_tour_singularity_journey_rank",
                detail = "Self-Singularity Dual-Ring Privacy & Compute Rank Sheet",
                testStartMs = testStartMs,
                milestones = milestones
            )
            composeRule.onNodeWithTag("singularity_journey_close_button", useUnmergedTree = true).performClick()
            composeRule.waitForIdle()

            // 4. Tap into 10-Axis Model Doctor & Safety Passports Sheet
            composeRule.onNodeWithTag("model_health_doctor_entry_card", useUnmergedTree = true)
                .performScrollTo()
                .performClick()
            waitForTag("sovereign_model_health_sheet")
            waitForTag("model_health_loop_meter")
            checkTouchAndClipping("model_health_close_button", bounds.decorWidthDp, clipped, touchViolations, scrollFirst = false)
            captureMilestone(
                name = "04_tour_model_doctor_10axis",
                detail = "10-Axis Model Doctor & swpass-v1 Trust Containment Sheet",
                testStartMs = testStartMs,
                milestones = milestones
            )
            composeRule.onNodeWithTag("model_health_close_button", useUnmergedTree = true).performClick()
            composeRule.waitForIdle()

            // 5. Open All-6 Flowy Artistic Loading Canvases
            scenario.onActivity { activity ->
                activity.dispatchTourIntent(Intent(activity, MainActivity::class.java).apply {
                    putExtra(MainActivity.EXTRA_OPEN_LOADING_GALLERY, true)
                })
            }
            waitForTag("sovereign_flowy_loading_gallery")
            checkTouchAndClipping("loading_gallery_close_button", bounds.decorWidthDp, clipped, touchViolations, scrollFirst = false)
            captureMilestone(
                name = "05_tour_flowy_artistic_canvases",
                detail = "All-6 Flowy Artistic Loading Canvases Live",
                testStartMs = testStartMs,
                milestones = milestones
            )
            composeRule.onNodeWithTag("loading_gallery_close_button", useUnmergedTree = true).performClick()
            composeRule.waitForIdle()

            // 6 & 7. Open 100-App Live UI Sculptor: Dark (cyber_acid) + Fox Seal -> Light (nordic_frost)
            scenario.onActivity { activity ->
                activity.dispatchTourIntent(Intent(activity, MainActivity::class.java).apply {
                    putExtra(MainActivity.EXTRA_OPEN_STUDIO_ROUTE, UnifiedStudioRoute.LIVE_UI_SCULPTOR.wireId)
                })
            }
            waitForTag("sculptor_archetype_title")
            waitForTag("selfware_fox_wax_seal_idle_breathing")
            checkTouchAndClipping("sculptor_palette_cyber_acid", bounds.decorWidthDp, clipped, touchViolations)
            composeRule.onNodeWithTag("sculptor_palette_cyber_acid").performClick()
            checkTouchAndClipping("sculptor_material_tactile_hardware", bounds.decorWidthDp, clipped, touchViolations)
            composeRule.onNodeWithTag("sculptor_material_tactile_hardware").performClick()
            composeRule.onNodeWithTag("sculptor_archetype_title").performScrollTo()
            val darkStats = captureMilestone(
                name = "06_tour_sculptor_dark_fox_seal",
                detail = "100-App Live UI Sculptor Dark (cyber_acid + Fox Wax Seal)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            checkTouchAndClipping("sculptor_palette_nordic_frost", bounds.decorWidthDp, clipped, touchViolations)
            composeRule.onNodeWithTag("sculptor_palette_nordic_frost").performClick()
            checkTouchAndClipping("sculptor_material_frosted_glass", bounds.decorWidthDp, clipped, touchViolations)
            composeRule.onNodeWithTag("sculptor_material_frosted_glass").performClick()
            composeRule.onNodeWithTag("sculptor_archetype_title").performScrollTo()
            val lightStats = captureMilestone(
                name = "07_tour_sculptor_light_nordic",
                detail = "100-App Live UI Sculptor Light (nordic_frost + frosted_glass)",
                testStartMs = testStartMs,
                milestones = milestones
            )
            val lumDelta = lightStats.meanLuminance - darkStats.meanLuminance

            // 8. Open Automation Data-Flow & Cron/Trigger DAG Studio (mutual-exclusion intent dismisses Sculptor ModalBottomSheet cleanly without exiting MainActivity)
            scenario.onActivity { activity ->
                activity.dispatchTourIntent(Intent(activity, MainActivity::class.java).apply {
                    putExtra(MainActivity.EXTRA_OPEN_STUDIO_ROUTE, UnifiedStudioRoute.AUTOMATION_DATAFLOW.wireId)
                })
            }
            waitForTag("automation_dataflow_studio_screen")
            checkTouchAndClipping("sadg_global_kill_switch_btn", bounds.decorWidthDp, clipped, touchViolations, scrollFirst = false)
            captureMilestone(
                name = "08_tour_automation_dataflow_dag",
                detail = "Automation Data-Flow SADG v1 Cron & Trigger DAG Visualizer",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 9. Open Invisible Forces -> Frontier & Wave 5 Shield + Non-NFC Caregiver QR
            scenario.onActivity { activity ->
                activity.dispatchTourIntent(Intent(activity, MainActivity::class.java).apply {
                    putExtra(MainActivity.EXTRA_OPEN_INVISIBLE_FORCES, true)
                })
            }
            waitForTag("invisible_forces_and_coach_screen")
            checkTouchAndClipping("if_tab_frontier", bounds.decorWidthDp, clipped, touchViolations, scrollFirst = false)
            composeRule.onNodeWithTag("if_tab_frontier").performClick()
            waitForTag("wave5_shield_and_outage_section")
            checkTouchAndClipping("wave5_caregiver_scan_qr_btn", bounds.decorWidthDp, clipped, touchViolations)
            composeRule.onNodeWithTag("wave5_caregiver_scan_qr_btn").performClick()
            captureMilestone(
                name = "09_tour_frontier_wave5_care_qr",
                detail = "Wave 5 Frontier Shield & Non-NFC Caregiver QR Check-In",
                testStartMs = testStartMs,
                milestones = milestones
            )

            val txAfter = measureUidTxBytes()
            assertTrue(
                "Expected supported OS UID TX counter before and after visual tour (before=$txBefore, after=$txAfter)",
                txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                    txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                    txBefore >= 0L &&
                    txAfter >= txBefore
            )
            val egressDelta = txAfter - txBefore
            Log.i(LOG_TAG, "TrafficStats UID TX delta=${egressDelta} B")
            assertEquals("Expected strict 0 B ambient egress, got delta=$egressDelta B", 0L, egressDelta)
            assertTrue("Expected Light-Dark luminance delta >= $MIN_DARK_LIGHT_DELTA, got $lumDelta", lumDelta >= MIN_DARK_LIGHT_DELTA)
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val mArr = JSONArray().apply { milestones.forEach { put(it) } }
            val receipt = JSONObject()
                .put("suite", "substrate_full_app_deep_visual_tour_android")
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
                .put("screens_verified_count", milestones.size)
                .put("singularity_journey_verified", true)
                .put("model_doctor_10axis_verified", true)
                .put("flowy_loading_canvases_verified", true)
                .put("live_sculptor_dark_light_verified", true)
                .put("automation_dataflow_verified", true)
                .put("wave5_frontier_care_qr_verified", true)
                .put("dark_light_luminance_delta", String.format(Locale.US, "%.4f", lumDelta).toDouble())
                .put("touch_target_violations_count", touchViolations.size)
                .put("clipped_elements_count", clipped.size)
                .put("ambient_egress_bytes", egressDelta)
                .put("cloud_egress_bytes", egressDelta)
                .put("zero_egress_verified", egressDelta == 0L)
                .put("milestones", mArr)
            Log.i(LOG_TAG, "SELFWARE_SUBSTRATE_DEEP_VISUAL_RECEIPT:$receipt")
        }
    }
}
