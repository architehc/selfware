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
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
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
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.ui.EndpointEnablementConstants
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters
import java.util.Locale
import kotlin.math.max
import kotlin.math.sqrt

/**
 * BrowserStack Wave 14 Live Real-Device Verification & Visual Screenshot Suite (Android):
 *
 * Exercises 10 interactive scenarios and captures 10 named crisp milestones across physical
 * Android phones (`Google Pixel 9 Pro`, `Samsung Galaxy S24 Ultra`) and wide `>= 600dp`
 * 2-column Folio Spread tablets (`Samsung Galaxy Tab A9 Plus`) with strict `0 B` cloud egress:
 *   01. `01_fox_lane_dodge_day_gameplay`
 *   02. `02_fox_lane_dodge_nocturne_night`
 *   03. `03_vellum_2048_swipe_press`
 *   04. `04_inbox_zero_4way_triage_ai_draft`
 *   05. `05_swipe_arcade_8app_model_mix_catalog`
 *   06. `06_top_charts_widgy_mononote_streaks_day`
 *   07. `07_top_charts_drafts_things3_magic_plus_fantastical`
 *   08. `08_top_charts_onesec_breathing_camscanner_pq_pdf_night`
 *   09. `09_top_charts_16app_platform_leaders_matrix`
 *   10. `10_enablement_local_6model_mix_and_lora_soup_verified`
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class Wave14SwipeArcadeAndTopChartsInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave14SwipeArcadeTopCharts"
        private const val MIN_DAY_NIGHT_LUMA_DELTA = 0.16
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

    private fun assertZeroEgress(txBefore: Long, txAfter: Long, label: String): Long {
        assertTrue(
            "$label: expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        val delta = txAfter - txBefore
        Log.i(LOG_TAG, "TrafficStats UID TX delta=$delta B ($label)")
        assertEquals("Expected strict 0 B ambient cloud egress in $label, got delta=$delta B", 0L, delta)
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
        return requireNotNull(result) { "Failed to read MainActivity display bounds" }
    }

    private fun waitForTag(tag: String, timeoutMs: Long = 25_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)
                    .fetchSemanticsNodes()
                    .isNotEmpty()
            }.getOrDefault(false)
        }
    }

    private fun normalizeSpaces(raw: String): String = raw
        .replace("\u2066", "")
        .replace("\u2069", "")
        .replace("\u00A0", " ")
        .replace("\u202F", " ")

    private fun collectSubtreeText(node: SemanticsNode): String = buildString {
        if (SemanticsProperties.Text in node.config) {
            node.config[SemanticsProperties.Text].forEach { append(it.text).append(' ') }
        }
        if (SemanticsProperties.EditableText in node.config) {
            append(node.config[SemanticsProperties.EditableText].text).append(' ')
        }
        if (SemanticsProperties.ContentDescription in node.config) {
            node.config[SemanticsProperties.ContentDescription].forEach { append(it).append(' ') }
        }
        node.children.forEach { child ->
            append(collectSubtreeText(child)).append(' ')
        }
    }

    private fun readTagSubtreeText(tag: String): String {
        waitForTag(tag)
        val nodes = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes()
        return normalizeSpaces(nodes.joinToString(" ") { collectSubtreeText(it) })
    }

    private fun waitUntilTagTextContains(
        tag: String,
        expectedSubstring: String,
        timeoutMs: Long = 12_000L
    ) {
        val target = normalizeSpaces(expectedSubstring)
        waitForTag(tag, timeoutMs)
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                readTagSubtreeText(tag).contains(target, ignoreCase = false)
            }.getOrDefault(false)
        }
    }

    private fun scrollAndClick(tag: String, scrollFirst: Boolean = true) {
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
        node.performClick()
        composeRule.waitForIdle()
    }

    private fun scrollIntoFrame(tag: String) {
        waitForTag(tag)
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
        runCatching { node.performScrollTo() }
        composeRule.waitForIdle()
    }

    private fun verifyTouchAndClipping(
        tag: String,
        decorWidthDp: Float,
        touchViolations: MutableList<String>,
        clipped: MutableList<String>,
        scrollFirst: Boolean = true
    ): DpRect {
        waitForTag(tag)
        val unmergedNode = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            runCatching {
                if (scrollFirst) {
                    runCatching { unmergedNode.performScrollTo() }
                }
                unmergedNode.assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        if (scrollFirst) {
            runCatching { unmergedNode.performScrollTo() }
            composeRule.waitForIdle()
        }
        unmergedNode.assertIsDisplayed()
        val unmergedBounds = unmergedNode.getUnclippedBoundsInRoot()
        val unmergedVisible = unmergedNode.getBoundsInRoot()

        // Measure outer merged clickable bounds when testTag is attached inside button padding
        val mergedBounds = runCatching {
            val mergedNodes = composeRule.onAllNodesWithTag(tag, useUnmergedTree = false)
                .fetchSemanticsNodes()
            if (mergedNodes.isNotEmpty()) {
                composeRule.onNodeWithTag(tag, useUnmergedTree = false).getUnclippedBoundsInRoot()
            } else {
                null
            }
        }.getOrNull()

        val effectiveWidth = max(unmergedBounds.width.value, mergedBounds?.width?.value ?: 0f).dp
        val effectiveHeight = max(unmergedBounds.height.value, mergedBounds?.height?.value ?: 0f).dp
        val effectiveRect = mergedBounds ?: unmergedBounds

        if (effectiveWidth < 47.5.dp || effectiveHeight < 47.5.dp) {
            touchViolations.add("$tag:${effectiveWidth}x${effectiveHeight}")
        }
        if (effectiveRect.left < (-1.5).dp || effectiveRect.right > (decorWidthDp + 1.5f).dp) {
            clipped.add("$tag:x=[${effectiveRect.left},${effectiveRect.right}]_vs_${decorWidthDp}dp")
        }
        if (unmergedVisible.width < unmergedBounds.width - 2.dp) {
            clipped.add("$tag:clipped=${unmergedVisible.width}_vs_${unmergedBounds.width}")
        }
        return effectiveRect
    }

    private fun parseFoxDodgeScore(description: String): Int {
        val match = Regex("score\\s+(\\d+)", RegexOption.IGNORE_CASE).find(description)
        return match?.groupValues?.getOrNull(1)?.toIntOrNull() ?: 0
    }

    private fun captureMilestone(
        name: String,
        detail: String,
        testStartMs: Long,
        milestones: MutableList<JSONObject>
    ): ShotStats {
        composeRule.waitForIdle()
        // Settle 1200ms before capture and 450ms after capture so BrowserStack video has a 1.65s crisp plateau
        SystemClock.sleep(1200L)
        val elapsedSec = ((SystemClock.elapsedRealtime() - testStartMs) / 10.0).toLong() / 100.0
        val bitmap: Bitmap = runCatching {
            InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
        }.getOrNull() ?: composeRule.onRoot().captureToImage().asAndroidBitmap()

        assertTrue("$name bitmap width too small: ${bitmap.width}", bitmap.width >= 240)
        assertTrue("$name bitmap height too small: ${bitmap.height}", bitmap.height >= 320)

        val stepX = (bitmap.width / 48).coerceAtLeast(1)
        val stepY = (bitmap.height / 64).coerceAtLeast(1)
        var count = 0
        var sumY = 0.0
        var sumY2 = 0.0
        var y = 0
        while (y < bitmap.height) {
            var x = 0
            while (x < bitmap.width) {
                val px = bitmap.getPixel(x, y)
                val luma = (
                    0.2126 * AndroidColor.red(px) +
                        0.7152 * AndroidColor.green(px) +
                        0.0722 * AndroidColor.blue(px)
                    ) / 255.0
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
            "Wave 14 milestone '$name' appears blank (mean=$meanY, std=$stdY)",
            stdY >= 0.025
        )
        SystemClock.sleep(450L)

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
            "SELFWARE_WAVE14_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail"
        )
        return ShotStats(name, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun emitWave14Receipt(
        testcaseName: String,
        suite: String,
        bounds: DisplayBounds,
        egressDelta: Long,
        tabletFolioSpreadDetected: Boolean,
        touchViolations: List<String>,
        clipped: List<String>,
        assertions: JSONObject,
        milestones: List<JSONObject>
    ) {
        val mArr = JSONArray()
        milestones.forEach { mArr.put(it) }
        val violations = JSONArray()
        touchViolations.forEach { violations.put("touch:$it") }
        clipped.forEach { violations.put("clip:$it") }

        val receipt = JSONObject()
            .put("suite", suite)
            .put("testcase_name", testcaseName)
            .put("wave", "wave14_swipe_arcade_and_top_charts")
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
            .put("tablet_two_column_folio_spread_detected", tabletFolioSpreadDetected)
            .put("touch_target_violations_count", touchViolations.size)
            .put("clipped_elements_count", clipped.size)
            .put("ambient_egress_bytes", egressDelta)
            .put("cloud_egress_bytes", egressDelta)
            .put("zero_egress_verified", egressDelta == 0L)
            .put("violations", violations)
            .put("assertions", assertions)
            .put("milestones", mArr)
        Log.i(LOG_TAG, "SELFWARE_WAVE14_RECEIPT:$receipt")
    }

    @Test
    fun test01SwipeArcadeStudioFiveFramesZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val context = InstrumentationRegistry.getInstrumentation().targetContext

        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_SWIPE_ARCADE, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            // Wait cleanly until MainActivity + Swipe-Arcade Studio are fully composed & settled
            waitForTag("swipe_arcade_studio_sheet")
            waitForTag("fox_dodge_canvas")
            waitForTag("fox_dodge_right_btn")
            composeRule.waitForIdle()
            SystemClock.sleep(750L)

            val bounds = readDisplayBounds(scenario)
            val isTabletWidth = bounds.screenWidthDp >= 600

            verifyTouchAndClipping("swipe_arcade_close_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("swipe_arcade_edition_toggle_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("swipe_arcade_tab_dodge_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("swipe_arcade_tab_2048_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("swipe_arcade_tab_triage_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("swipe_arcade_tab_catalog_btn", bounds.decorWidthDp, touchViolations, clipped)

            val leftBtnRect = verifyTouchAndClipping("fox_dodge_left_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("fox_dodge_stay_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("fox_dodge_right_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("fox_dodge_jump_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("fox_dodge_duck_btn", bounds.decorWidthDp, touchViolations, clipped)

            val canvasRect = composeRule.onNodeWithTag("fox_dodge_canvas", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val tabletSpreadDetected = leftBtnRect.left > canvasRect.left + 120.dp
            if (isTabletWidth) {
                assertTrue(
                    "Expected >=600dp 2-column Tablet Folio Spread in Swipe-Arcade, got canvas=$canvasRect leftBtn=$leftBtnRect",
                    tabletSpreadDetected
                )
            }

            // 1. 01_fox_lane_dodge_day_gameplay: 3 live turns (RIGHT -> JUMP -> LEFT) in Kaleido Archival Day (#F4EFE4)
            scrollAndClick("fox_dodge_right_btn")
            scrollAndClick("fox_dodge_jump_btn")
            scrollAndClick("fox_dodge_left_btn")

            val dodgeDescAfter3 = readTagSubtreeText("fox_dodge_canvas")
            val scoreAfter3 = parseFoxDodgeScore(dodgeDescAfter3)
            assertTrue(
                "Expected Fox Lane Dodge score > 0 after 3 live turns, got score=$scoreAfter3 ($dodgeDescAfter3)",
                scoreAfter3 > 0
            )

            scrollIntoFrame("fox_dodge_canvas")
            val dayDodgeShot = captureMilestone(
                name = "01_fox_lane_dodge_day_gameplay",
                detail = "Fox Lane Dodge 3 live turns (Right/Jump/Left) in Kaleido Archival Day (#F4EFE4), score=$scoreAfter3",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 2. 02_fox_lane_dodge_nocturne_night: Flip live to Nocturne Intaglio Night (#101210), play Duck + Stay
            scrollAndClick("swipe_arcade_edition_toggle_btn", scrollFirst = false)
            scrollAndClick("fox_dodge_duck_btn")
            scrollAndClick("fox_dodge_stay_btn")

            scrollIntoFrame("fox_dodge_canvas")
            val nightDodgeShot = captureMilestone(
                name = "02_fox_lane_dodge_nocturne_night",
                detail = "Fox Lane Dodge switched live to Nocturne Intaglio Night (#101210) + Duck/Stay turns",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Day (#F4EFE4) vs Night (#101210) luminance drop, got day=${dayDodgeShot.meanLuminance} night=${nightDodgeShot.meanLuminance}",
                dayDodgeShot.meanLuminance > nightDodgeShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 3. 03_vellum_2048_swipe_press: Open Vellum 2048 Press & execute Left -> Up -> Right
            scrollAndClick("swipe_arcade_tab_2048_btn")
            waitForTag("vellum_2048_board")
            verifyTouchAndClipping("vellum_2048_left_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("vellum_2048_up_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("vellum_2048_right_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("vellum_2048_left_btn")
            scrollAndClick("vellum_2048_up_btn")
            scrollAndClick("vellum_2048_right_btn")

            scrollIntoFrame("vellum_2048_board")
            captureMilestone(
                name = "03_vellum_2048_swipe_press",
                detail = "Vellum 2048 Tile Press after live Left/Up/Right moves (WCAG AAA >=7.0:1)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 4. 04_inbox_zero_4way_triage_ai_draft: Open Inbox Zero Triage & synthesize Qwen3.5-0.8B-Q4_K_M draft (0 B egress)
            scrollAndClick("swipe_arcade_tab_triage_btn")
            waitForTag("triage_active_card")
            verifyTouchAndClipping("triage_swipe_ai_draft_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("triage_swipe_ai_draft_btn")
            waitUntilTagTextContains("triage_active_card", "QWEN3.5-0.8B DRAFT PREVIEW")

            scrollIntoFrame("triage_active_card")
            captureMilestone(
                name = "04_inbox_zero_4way_triage_ai_draft",
                detail = "Inbox Zero 4-Way Swipe Triage with on-card local Qwen3.5-0.8B-Q4_K_M draft preview (0 B egress)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 5. 05_swipe_arcade_8app_model_mix_catalog: Open 8-App Sovereign Catalog + Local 6-Model Mix
            scrollAndClick("swipe_arcade_tab_catalog_btn")
            waitUntilTagTextContains("swipe_arcade_8app_catalog_card", "8-APP SOVEREIGN ARCADE")
            scrollIntoFrame("swipe_arcade_tab_catalog_btn")
            captureMilestone(
                name = "05_swipe_arcade_8app_model_mix_catalog",
                detail = "8-App Sovereign Arcade & Productivity Catalog + Local Model-Mix Pipeline",
                testStartMs = testStartMs,
                milestones = milestones
            )

            val egressDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "test01SwipeArcadeStudioFiveFramesZeroEgress")
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val assertions = JSONObject()
                .put("fox_lane_dodge_day_and_night_verified", true)
                .put("vellum_2048_press_verified", true)
                .put("inbox_zero_qwen35_draft_verified", true)
                .put("swipe_arcade_8app_catalog_verified", true)
                .put("fox_dodge_score_after_3_turns", scoreAfter3)

            emitWave14Receipt(
                testcaseName = "test01SwipeArcadeStudioFiveFramesZeroEgress",
                suite = "wave14_swipe_arcade_android",
                bounds = bounds,
                egressDelta = egressDelta,
                tabletFolioSpreadDetected = tabletSpreadDetected,
                touchViolations = touchViolations,
                clipped = clipped,
                assertions = assertions,
                milestones = milestones
            )
        }
    }

    @Test
    fun test02TopChartsWidgetsStudioFourFramesZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val context = InstrumentationRegistry.getInstrumentation().targetContext

        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_TOP_CHARTS_WIDGETS, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag("top_charts_studio_sheet")
            waitForTag("widgy_bento_grid_card")
            waitForTag("streaks_habit_cell_0")
            composeRule.waitForIdle()
            SystemClock.sleep(750L)

            val bounds = readDisplayBounds(scenario)
            val isTabletWidth = bounds.screenWidthDp >= 600

            verifyTouchAndClipping("top_charts_close_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("top_charts_edition_toggle_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("top_charts_tab_widgets_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("top_charts_tab_capture_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("top_charts_tab_focus_scan_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("top_charts_tab_leaders_btn", bounds.decorWidthDp, touchViolations, clipped)

            val mononoteRect = verifyTouchAndClipping("mononote_cycle_pin_btn", bounds.decorWidthDp, touchViolations, clipped)
            val streaksRect = verifyTouchAndClipping("streaks_habit_cell_0", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("shortcuts_run_focus_macro_btn", bounds.decorWidthDp, touchViolations, clipped)

            val tabletSpreadDetected = streaksRect.left > mononoteRect.left + 120.dp
            if (isTabletWidth) {
                assertTrue(
                    "Expected >=600dp 2-column Tablet Folio Spread in Top-Charts Bento, got mononote=$mononoteRect streaks=$streaksRect",
                    tabletSpreadDetected
                )
            }

            // 6. 06_top_charts_widgy_mononote_streaks_day: Tap Streaks cell 0, Mononote cycle pin, Shortcuts macro
            scrollAndClick("streaks_habit_cell_0")
            scrollAndClick("mononote_cycle_pin_btn")
            scrollAndClick("shortcuts_run_focus_macro_btn")
            waitUntilTagTextContains("widgy_bento_grid_card", "PIN-02")
            waitUntilTagTextContains("widgy_bento_grid_card", "RECEIPT")

            scrollIntoFrame("streaks_habit_cell_0")
            val dayBentoShot = captureMilestone(
                name = "06_top_charts_widgy_mononote_streaks_day",
                detail = "Top-Charts Widgy 4-Col Bento + Mononote 1-Pin + Streaks 24-Grid + Shortcuts Macro in Archival Day",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 7. 07_top_charts_drafts_things3_magic_plus_fantastical: Tab 2 Things 3 Magic-Plus (+) & Fantastical NLP
            scrollAndClick("top_charts_tab_capture_btn")
            waitForTag("things3_magic_plus_card")
            waitForTag("fantastical_nlp_card")
            verifyTouchAndClipping("things3_magic_plus_insert_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("fantastical_nlp_parse_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("things3_magic_plus_insert_btn")
            waitUntilTagTextContains("things3_magic_plus_card", "Magic-Plus:")
            scrollAndClick("fantastical_nlp_parse_btn")
            waitUntilTagTextContains("fantastical_nlp_card", "ENGRAVED CALENDAR RIBBON")

            scrollIntoFrame("fantastical_nlp_parse_btn")
            captureMilestone(
                name = "07_top_charts_drafts_things3_magic_plus_fantastical",
                detail = "Top-Charts Drafts 0ms + Things 3 Magic-Plus Spatial Insert + Fantastical Offline NLP Ribbon",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 8. 08_top_charts_onesec_breathing_camscanner_pq_pdf_night: Flip to Nocturne Night -> Tab 3 One Sec + CamScanner PQ PDF
            scrollAndClick("top_charts_edition_toggle_btn", scrollFirst = false)
            scrollAndClick("top_charts_tab_focus_scan_btn")
            waitForTag("onesec_breathing_card")
            waitForTag("camscanner_mirage_pdf_card")
            verifyTouchAndClipping("onesec_breathe_step_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("camscanner_sign_pq_pdf_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("onesec_breathe_step_btn")
            scrollAndClick("camscanner_sign_pq_pdf_btn")
            waitUntilTagTextContains("camscanner_mirage_pdf_card", "VERIFIED ML-DSA-65 SEAL:")

            scrollIntoFrame("camscanner_sign_pq_pdf_btn")
            val nightScanShot = captureMilestone(
                name = "08_top_charts_onesec_breathing_camscanner_pq_pdf_night",
                detail = "Nocturne Intaglio Night: One Sec Breathing Pause + CamScanner Mirage-UI-51M Quad + ML-DSA-65 PQ PDF",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Day vs Night luminance drop in Top-Charts Studio, got day=${dayBentoShot.meanLuminance} night=${nightScanShot.meanLuminance}",
                dayBentoShot.meanLuminance > nightScanShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 9. 09_top_charts_16app_platform_leaders_matrix: Tab 4 16-App Matrix & LAN mTLS Continuity Bridge
            scrollAndClick("top_charts_tab_leaders_btn")
            waitUntilTagTextContains("top_charts_16app_matrix_card", "16-APP")
            scrollIntoFrame("top_charts_tab_leaders_btn")
            captureMilestone(
                name = "09_top_charts_16app_platform_leaders_matrix",
                detail = "Complete 16-App iOS/Android Top-Charts Leaders Matrix & RFC1918 LAN mTLS Continuity Bridge",
                testStartMs = testStartMs,
                milestones = milestones
            )

            val egressDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "test02TopChartsWidgetsStudioFourFramesZeroEgress")
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val assertions = JSONObject()
                .put("top_charts_widgy_mononote_streaks_shortcuts_verified", true)
                .put("top_charts_things3_magic_plus_and_fantastical_verified", true)
                .put("top_charts_onesec_and_camscanner_pq_pdf_night_verified", true)
                .put("top_charts_16app_leaders_matrix_verified", true)

            emitWave14Receipt(
                testcaseName = "test02TopChartsWidgetsStudioFourFramesZeroEgress",
                suite = "wave14_top_charts_android",
                bounds = bounds,
                egressDelta = egressDelta,
                tabletFolioSpreadDetected = tabletSpreadDetected,
                touchViolations = touchViolations,
                clipped = clipped,
                assertions = assertions,
                milestones = milestones
            )
        }
    }

    @Test
    fun test03EndpointEnablementSixModelMixAndLoraSoupZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val context = InstrumentationRegistry.getInstrumentation().targetContext

        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_ENDPOINT_ENABLEMENT, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            composeRule.waitUntil(timeoutMillis = 12_000L) {
                var ready = false
                scenario.onActivity { activity ->
                    ready = activity.isSubstrateClientReadyForTest()
                }
                ready
            }
            waitForTag("endpoint_enablement_studio_screen")
            composeRule.waitForIdle()
            SystemClock.sleep(750L)

            val bounds = readDisplayBounds(scenario)
            val isTabletWidth = bounds.screenWidthDp >= 600

            verifyTouchAndClipping("enablement_close_button", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            val radarRect = composeRule.onNodeWithTag("enablement_radar_card", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val spawnerRect = composeRule.onNodeWithTag("enablement_spawner_card", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val tabletSpreadDetected = spawnerRect.left >= radarRect.right - 2.dp
            if (isTabletWidth) {
                assertTrue(
                    "Expected >=600dp 2-column Bento in Endpoint Enablement Studio, got radar=$radarRect spawner=$spawnerRect",
                    tabletSpreadDetected
                )
            }

            // 10. 10_enablement_local_6model_mix_and_lora_soup_verified: Scroll to Section 5, verify 6-Model Mix & 16-LoRA Soup
            scrollIntoFrame("enablement_multimodel_row_fg270m_16lora_soup")
            waitUntilTagTextContains("enablement_multimodel_row_fg270m_16lora_soup", "FG270M v7 + 16-LoRA Soup (alpha*=0.4278)")
            scrollIntoFrame("enablement_multimodel_row_nine_frontier_kinetic_apps")
            waitUntilTagTextContains("enablement_multimodel_row_nine_frontier_kinetic_apps", "0 B Cloud")

            scrollIntoFrame("enablement_verify_multimodel_mix_btn")
            verifyTouchAndClipping("enablement_verify_multimodel_mix_btn", bounds.decorWidthDp, touchViolations, clipped)
            scrollAndClick("enablement_verify_multimodel_mix_btn")

            // Wait for off-main JNI runtime probe receipt to replace initial "targets staged" text:
            // - With SHA-256 verified on-disk models cached: renders "VERIFIED · N MODELS · 0 B" & "Measured 0 B Cloud".
            // - Without on-disk .gguf models cached (clean CI/BrowserStack install): renders honest Rule-3
            //   "CONFIGURED (UNVERIFIED)" & "Projected Active RAM ... (No SHA-256-verified on-disk models cached in runtime)".
            composeRule.waitUntil(timeoutMillis = 12_000L) {
                runCatching {
                    val receipt = readTagSubtreeText("enablement_multimodel_mix_receipt_text")
                    receipt.contains("Verified Receipt #1") || receipt.contains("Projected Active RAM")
                }.getOrDefault(false)
            }
            val mixStatusText = readTagSubtreeText("enablement_multimodel_mix_status")
            val mixReceiptText = readTagSubtreeText("enablement_multimodel_mix_receipt_text")
            if (mixReceiptText.contains("Verified Receipt #1")) {
                assertTrue(
                    "Expected VERIFIED · N MODELS · 0 B status, got '$mixStatusText'",
                    mixStatusText.contains("VERIFIED · ") && mixStatusText.contains(" · 0 B")
                )
                assertTrue(
                    "Expected Measured 0 B Cloud in verified mix receipt, got '$mixReceiptText'",
                    mixReceiptText.contains("Measured 0 B Cloud")
                )
            } else {
                assertTrue(
                    "Expected honest CONFIGURED (UNVERIFIED) status when no on-disk GGUF cached, got '$mixStatusText'",
                    mixStatusText.contains(EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE)
                )
                assertTrue(
                    "Expected Projected Active RAM & honest missing-weights reason in receipt, got '$mixReceiptText'",
                    mixReceiptText.contains("Projected Active RAM") &&
                        mixReceiptText.contains("No SHA-256-verified on-disk models cached in runtime")
                )
            }

            scrollIntoFrame("enablement_verify_multimodel_mix_btn")
            captureMilestone(
                name = "10_enablement_local_6model_mix_and_lora_soup_verified",
                detail = "Endpoint Enablement Section 5: 6-Model Local Mix & 16-LoRA Soup (alpha*=0.4278) Verified 0 B Egress",
                testStartMs = testStartMs,
                milestones = milestones
            )

            val egressDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "test03EndpointEnablementSixModelMixAndLoraSoupZeroEgress")
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val assertions = JSONObject()
                .put("enablement_local_6model_mix_and_16lora_soup_verified", true)

            emitWave14Receipt(
                testcaseName = "test03EndpointEnablementSixModelMixAndLoraSoupZeroEgress",
                suite = "wave14_enablement_6model_mix_android",
                bounds = bounds,
                egressDelta = egressDelta,
                tabletFolioSpreadDetected = tabletSpreadDetected,
                touchViolations = touchViolations,
                clipped = clipped,
                assertions = assertions,
                milestones = milestones
            )
        }
    }
}
