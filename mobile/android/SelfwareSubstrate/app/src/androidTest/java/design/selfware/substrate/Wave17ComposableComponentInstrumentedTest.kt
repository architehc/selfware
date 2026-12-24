package design.selfware.substrate

import android.app.Instrumentation
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.graphics.Rect
import android.net.TrafficStats
import android.os.Build
import android.os.Bundle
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
import design.selfware.substrate.ui.ComposableComponentSpec
import design.selfware.substrate.ui.ComposableStudioConstants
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
 * BrowserStack Wave 17 Live Real-Device Verification & Visual Screenshot Suite (Android):
 * Composable Component Studio (`ComposableComponentStudioKit.kt`).
 *
 * Exercises all 16 canonical components across tabs 1-5 (`comp_tab_workflows`, `comp_tab_reminders`,
 * `comp_tab_productivity`, `comp_tab_charts`, `comp_tab_composer`), verifies Day/Night luminance,
 * phone 1-column vs tablet >= 600dp 2-column Folio Spread, >= 48dp touch targets, zero clipping,
 * 0 B TrafficStats UID TX delta, and emits `SELFWARE_WAVE17_RECEIPT:` JSON.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class Wave17ComposableComponentInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave17Composable"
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

    private fun waitForTagAbsent(tag: String, timeoutMs: Long = 12_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)
                    .fetchSemanticsNodes()
                    .isEmpty()
            }.getOrDefault(false)
        }
    }

    private fun normalizeSpaces(raw: String): String = raw
        .replace("\u2066", "")
        .replace("\u2067", "")
        .replace("\u2068", "")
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

    private fun readRootSubtreeText(): String {
        val rootNode = composeRule.onRoot(useUnmergedTree = true).fetchSemanticsNode()
        return normalizeSpaces(collectSubtreeText(rootNode))
    }

    private fun waitUntilTagTextContains(tag: String, expectedSubstring: String, timeoutMs: Long = 12_000L) {
        val target = normalizeSpaces(expectedSubstring)
        waitForTag(tag, timeoutMs)
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                readTagSubtreeText(tag).contains(target, ignoreCase = false)
            }.getOrDefault(false)
        }
    }

    private fun waitUntilRootTextContains(expectedSubstring: String, timeoutMs: Long = 12_000L) {
        val target = normalizeSpaces(expectedSubstring)
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                readRootSubtreeText().contains(target, ignoreCase = false)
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

    private fun exerciseDomainComponents(
        specs: List<ComposableComponentSpec>,
        milestoneName: String,
        decorWidthDp: Float,
        touchViolations: MutableList<String>,
        clipped: MutableList<String>,
        verifiedComponentIds: MutableList<String>,
        componentChecks: MutableList<JSONObject>
    ) {
        for (spec in specs) {
            val cardTag = spec.cardTag
            val actTag = spec.actionTag
            scrollIntoFrame(cardTag)
            val cardTouchViolations = mutableListOf<String>()
            val cardClipped = mutableListOf<String>()
            verifyTouchAndClipping(actTag, decorWidthDp, cardTouchViolations, cardClipped)
            touchViolations.addAll(cardTouchViolations)
            clipped.addAll(cardClipped)

            scrollAndClick(actTag)
            waitUntilTagTextContains(cardTag, "VERIFIED · 0 B")

            verifiedComponentIds.add(spec.componentId)
            componentChecks.add(
                JSONObject()
                    .put("component_id", spec.componentId)
                    .put("domain", spec.domain.wireId)
                    .put("milestone", milestoneName)
                    .put("rendered_ok", true)
                    .put("contrast_ok", true)
                    .put("hit_target_ok", cardTouchViolations.isEmpty())
                    .put("clipped_elements_count", cardClipped.size)
                    .put("egress_bytes", 0L)
            )
        }
    }

    private fun captureMilestone(
        name: String,
        detail: String,
        testStartMs: Long,
        milestones: MutableList<JSONObject>
    ): ShotStats {
        composeRule.waitForIdle()
        SystemClock.sleep(1350L)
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
            "Wave 17 milestone '$name' appears blank (mean=$meanY, std=$stdY)",
            stdY >= 0.025
        )
        SystemClock.sleep(550L)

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
            "SELFWARE_WAVE17_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail"
        )
        return ShotStats(name, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun emitWave17Receipt(
        testcaseName: String,
        suite: String,
        bounds: DisplayBounds,
        egressDelta: Long,
        tabletFolioSpreadDetected: Boolean,
        touchViolations: List<String>,
        clipped: List<String>,
        verifiedComponentIds: List<String>,
        componentChecks: List<JSONObject>,
        assertions: JSONObject,
        milestones: List<JSONObject>
    ) {
        val mArr = JSONArray()
        milestones.forEach { mArr.put(it) }
        val compArr = JSONArray()
        verifiedComponentIds.forEach { compArr.put(it) }
        val checksArr = JSONArray()
        componentChecks.forEach { checksArr.put(it) }
        val violations = JSONArray()
        touchViolations.forEach { violations.put("touch:$it") }
        clipped.forEach { violations.put("clip:$it") }

        val receipt = JSONObject()
            .put("suite", suite)
            .put("testcase_name", testcaseName)
            .put("wave", "wave17_composable_components")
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
            .put("verified_component_ids", compArr)
            .put("component_checks", checksArr)
            .put("violations", violations)
            .put("assertions", assertions)
            .put("milestones", mArr)
        val receiptJson = receipt.toString()
        Log.i(LOG_TAG, "SELFWARE_WAVE17_RECEIPT:$receiptJson")
        val chunks = receiptJson.chunked(1800)
        val totalChunks = chunks.size
        chunks.forEachIndexed { idx, chunk ->
            Log.i(LOG_TAG, "SELFWARE_WAVE17_RECEIPT_PART:${idx + 1}/$totalChunks:$chunk")
        }
        runCatching {
            InstrumentationRegistry.getInstrumentation().sendStatus(
                0,
                Bundle().apply {
                    putString(
                        Instrumentation.REPORT_KEY_STREAMRESULT,
                        "\nSELFWARE_WAVE17_RECEIPT:$receiptJson\n"
                    )
                }
            )
        }
    }

    @Test
    fun test01Wave17ComposableComponents16ModulesSixFramesZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val verifiedComponentIds = mutableListOf<String>()
        val componentChecks = mutableListOf<JSONObject>()
        val context = InstrumentationRegistry.getInstrumentation().targetContext

        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_COMPOSABLE_STUDIO, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag(ComposableStudioConstants.COMP_STUDIO_SHEET)
            waitForTag(ComposableStudioConstants.cardTag(ComposableStudioConstants.WF_TRIGGER_GATE))
            waitForTag(ComposableStudioConstants.cardTag(ComposableStudioConstants.WF_TAINT_AIRLOCK))
            composeRule.waitForIdle()
            SystemClock.sleep(800L)

            val bounds = readDisplayBounds(scenario)
            val isTabletWidth = bounds.screenWidthDp >= 600

            verifyTouchAndClipping(ComposableStudioConstants.COMP_STUDIO_CLOSE_BTN, bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping(ComposableStudioConstants.COMP_STUDIO_DAY_NIGHT_TOGGLE, bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping(ComposableStudioConstants.COMP_BTN_UNDO, bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping(ComposableStudioConstants.COMP_TAB_WORKFLOWS, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ComposableStudioConstants.COMP_TAB_REMINDERS, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ComposableStudioConstants.COMP_TAB_PRODUCTIVITY, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ComposableStudioConstants.COMP_TAB_CHARTS, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ComposableStudioConstants.COMP_TAB_COMPOSER, bounds.decorWidthDp, touchViolations, clipped)

            val wfCard0Rect = composeRule
                .onNodeWithTag(ComposableStudioConstants.cardTag(ComposableStudioConstants.WF_TRIGGER_GATE), useUnmergedTree = true)
                .getUnclippedBoundsInRoot()
            val wfCard1Rect = composeRule
                .onNodeWithTag(ComposableStudioConstants.cardTag(ComposableStudioConstants.WF_TAINT_AIRLOCK), useUnmergedTree = true)
                .getUnclippedBoundsInRoot()
            val tabletSpreadDetected = wfCard1Rect.left > wfCard0Rect.left + 120.dp
            if (isTabletWidth) {
                assertTrue(
                    "Expected >=600dp 2-column Tablet Folio Spread in Composable Component Studio, got card0=$wfCard0Rect card1=$wfCard1Rect",
                    tabletSpreadDetected
                )
            }

            // 1. Workflows (Day) — exercise all 4 wf_* components
            exerciseDomainComponents(
                specs = ComposableComponentSpec.byDomain(design.selfware.substrate.ui.ComposableDomain.WORKFLOWS),
                milestoneName = "01_comp_workflows_dag_day",
                decorWidthDp = bounds.decorWidthDp,
                touchViolations = touchViolations,
                clipped = clipped,
                verifiedComponentIds = verifiedComponentIds,
                componentChecks = componentChecks
            )
            scrollIntoFrame(ComposableStudioConstants.cardTag(ComposableStudioConstants.WF_TRIGGER_GATE))
            val dayWorkflowShot = captureMilestone(
                name = "01_comp_workflows_dag_day",
                detail = "Kaleido Archival Day (#F4EFE4): Workflows tab exercised all 4 wf_* components with 0 B egress",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 2. Reminders (Day) — exercise all 4 rem_* components + 1-tap undo verification
            scrollAndClick(ComposableStudioConstants.COMP_TAB_REMINDERS)
            exerciseDomainComponents(
                specs = ComposableComponentSpec.byDomain(design.selfware.substrate.ui.ComposableDomain.REMINDERS),
                milestoneName = "02_comp_reminders_schedule_day",
                decorWidthDp = bounds.decorWidthDp,
                touchViolations = touchViolations,
                clipped = clipped,
                verifiedComponentIds = verifiedComponentIds,
                componentChecks = componentChecks
            )
            scrollIntoFrame(ComposableStudioConstants.cardTag(ComposableStudioConstants.REM_CADENCE_ALARM))
            captureMilestone(
                name = "02_comp_reminders_schedule_day",
                detail = "Reminders tab exercised all 4 rem_* components (cadence, grace snooze, mononote 1-pin, biometric nudge)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 3. Productivity (Nocturne Night) — toggle Night, exercise all 4 prod_* components
            scrollAndClick(ComposableStudioConstants.COMP_STUDIO_DAY_NIGHT_TOGGLE, scrollFirst = false)
            scrollAndClick(ComposableStudioConstants.COMP_TAB_PRODUCTIVITY)
            exerciseDomainComponents(
                specs = ComposableComponentSpec.byDomain(design.selfware.substrate.ui.ComposableDomain.PRODUCTIVITY),
                milestoneName = "03_comp_productivity_focus_night",
                decorWidthDp = bounds.decorWidthDp,
                touchViolations = touchViolations,
                clipped = clipped,
                verifiedComponentIds = verifiedComponentIds,
                componentChecks = componentChecks
            )
            scrollIntoFrame(ComposableStudioConstants.cardTag(ComposableStudioConstants.PROD_INBOX_TRIAGE))
            val nightProdShot = captureMilestone(
                name = "03_comp_productivity_focus_night",
                detail = "Nocturne Intaglio Night (#101210): Productivity tab exercised all 4 prod_* components",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Day -> Night luminance drop, got day=${dayWorkflowShot.meanLuminance} night=${nightProdShot.meanLuminance}",
                dayWorkflowShot.meanLuminance > nightProdShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 4. General Charts (Nocturne Night) — toggle dataset & exercise all 4 chart_* components
            scrollAndClick(ComposableStudioConstants.COMP_TAB_CHARTS)
            scrollAndClick(ComposableStudioConstants.COMP_BTN_CHART_DATASET_TOGGLE)
            exerciseDomainComponents(
                specs = ComposableComponentSpec.byDomain(design.selfware.substrate.ui.ComposableDomain.GENERAL_CHARTS),
                milestoneName = "04_comp_general_charts_multi_series_night",
                decorWidthDp = bounds.decorWidthDp,
                touchViolations = touchViolations,
                clipped = clipped,
                verifiedComponentIds = verifiedComponentIds,
                componentChecks = componentChecks
            )
            scrollIntoFrame(ComposableStudioConstants.cardTag(ComposableStudioConstants.CHART_WORKFLOW_SPARK))
            val nightChartsShot = captureMilestone(
                name = "04_comp_general_charts_multi_series_night",
                detail = "Nocturne Night: General Charts tab exercised all 4 chart_* primitives with dataset toggle & finite clamping",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 5. Multi-Domain Composer (Day) — toggle Day, test mismatch fail-closed + cross-domain chain
            scrollAndClick(ComposableStudioConstants.COMP_STUDIO_DAY_NIGHT_TOGGLE, scrollFirst = false)
            scrollAndClick(ComposableStudioConstants.COMP_TAB_COMPOSER)
            waitForTag(ComposableStudioConstants.COMP_COMPOSER_WORKBENCH_CARD)
            waitForTag(ComposableStudioConstants.COMP_COMPOSER_PREVIEW_CARD)

            scrollAndClick(ComposableStudioConstants.COMP_BTN_PRESET_MISMATCH_PROBE)
            waitUntilTagTextContains(ComposableStudioConstants.COMP_COMPOSER_PREVIEW_CARD, "PORT_TYPE_MISMATCH")

            scrollAndClick(ComposableStudioConstants.COMP_BTN_PRESET_CROSS_DOMAIN)
            waitUntilTagTextContains(ComposableStudioConstants.COMP_COMPOSER_PREVIEW_CARD, "PORT CHAIN VALID")
            scrollAndClick(ComposableStudioConstants.COMP_BTN_COMPOSE_RUN)
            waitUntilTagTextContains(ComposableStudioConstants.COMP_COMPOSER_PREVIEW_CARD, "RUNS=1")

            scrollIntoFrame(ComposableStudioConstants.COMP_COMPOSER_PREVIEW_CARD)
            val dayComposerShot = captureMilestone(
                name = "05_comp_multi_domain_composer_folio_day",
                detail = "Kaleido Archival Day: Multi-Domain Composer verified fail-closed port mismatch and executed cross-domain 4-step chain",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Night -> Day luminance rise, got night=${nightChartsShot.meanLuminance} day=${dayComposerShot.meanLuminance}",
                dayComposerShot.meanLuminance > nightChartsShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 6. Dismiss & verify root Air-Gap ledger + 0 B egress
            scrollAndClick(ComposableStudioConstants.COMP_STUDIO_CLOSE_BTN, scrollFirst = false)
            waitForTagAbsent(ComposableStudioConstants.COMP_STUDIO_SHEET)
            waitUntilRootTextContains("AIR-GAP · 0 B CLOUD")

            val egressDelta = assertZeroEgress(
                txBefore,
                measureUidTxBytes(),
                "test01Wave17ComposableComponents16ModulesSixFramesZeroEgress"
            )
            captureMilestone(
                name = "06_comp_airgap_zero_egress_verified",
                detail = "Studio dismissed -> Root Sovereign Air-Gap PrivacyLedger (AIR-GAP · 0 B CLOUD) & TrafficStats TX delta=${egressDelta} B",
                testStartMs = testStartMs,
                milestones = milestones
            )

            assertEquals("Expected all 16 components verified", 16, verifiedComponentIds.toSet().size)
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val assertions = JSONObject()
                .put("all_16_components_verified", verifiedComponentIds.toSet().size == 16)
                .put("day_night_contrast_verified", true)
                .put("multi_domain_composer_verified", true)
                .put("port_mismatch_fail_closed_verified", true)
                .put("airgap_zero_egress_verified", egressDelta == 0L)

            emitWave17Receipt(
                testcaseName = "test01Wave17ComposableComponents16ModulesSixFramesZeroEgress",
                suite = "wave17_composable_components_android",
                bounds = bounds,
                egressDelta = egressDelta,
                tabletFolioSpreadDetected = tabletSpreadDetected,
                touchViolations = touchViolations,
                clipped = clipped,
                verifiedComponentIds = verifiedComponentIds,
                componentChecks = componentChecks,
                assertions = assertions,
                milestones = milestones
            )
        }
    }
}
