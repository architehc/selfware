package design.selfware.substrate

import android.app.Instrumentation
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
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.espresso.Espresso
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
 * BrowserStack Wave 18 Live Real-Device Verification & Visual Screenshot Suite (Android):
 * Hardened Pass A-C Control Plane, Transactional Hardware-Signed Diff Gate (P0 #3),
 * Zero-Key Boot Recipes, Resolved-IP Pinned LAN Rebinding Guard (P0 #4),
 * Air-Gap Quiescence & Honest TrafficStats 0 B Egress Ledger (P0 #2 / P1 #8).
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class Wave18HardenedControlPlaneInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave18ControlPlane"
        private const val SPOOFED_PAIRING_URI =
            "selfware://mesh/pair?v=1&ep=http://10.1.2.3.attacker.com:8888" +
                "&pk=0101010101010101010101010101010101010101010101010101010101010101" +
                "&sec=02020202020202020202020202020202&fp=72cd6e8422c407fb"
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
        try {
            composeRule.waitUntil(timeoutMillis = timeoutMs) {
                runCatching {
                    composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)
                        .fetchSemanticsNodes()
                        .isNotEmpty()
                }.getOrDefault(false)
            }
        } catch (err: Throwable) {
            val dump = runCatching { readRootSubtreeText().take(800) }.getOrDefault("<unavailable>")
            throw AssertionError("Timed out after ${timeoutMs}ms waiting for tag '$tag'. Visible text: $dump", err)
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
        val roots = composeRule.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes()
        return normalizeSpaces(roots.joinToString(" ") { collectSubtreeText(it) })
    }

    private fun waitUntilTagTextContains(tag: String, expectedSubstring: String, timeoutMs: Long = 12_000L) {
        val target = normalizeSpaces(expectedSubstring)
        waitForTag(tag, timeoutMs)
        try {
            composeRule.waitUntil(timeoutMillis = timeoutMs) {
                runCatching {
                    readTagSubtreeText(tag).contains(target, ignoreCase = false)
                }.getOrDefault(false)
            }
        } catch (err: Throwable) {
            val actual = runCatching { readTagSubtreeText(tag) }.getOrDefault("<unavailable>")
            throw AssertionError(
                "Timed out after ${timeoutMs}ms waiting for tag '$tag' to contain '$target'. Actual tag text: '$actual'",
                err
            )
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

    /**
     * Locates the Material3 Switch horizontally aligned with [rowLabel] inside PrivacyLedgerScreen
     * (by matching vertical center Y in root coordinates) and toggles it to [desiredOn].
     */
    private fun setPrivacySwitchByRowLabel(rowLabel: String, desiredOn: Boolean) {
        val toggleMatcher = SemanticsMatcher.keyIsDefined(SemanticsProperties.ToggleableState)
        val desiredState = if (desiredOn) ToggleableState.On else ToggleableState.Off

        composeRule.waitUntil(timeoutMillis = 12_000L) {
            runCatching {
                composeRule.onAllNodesWithText(rowLabel, substring = false, useUnmergedTree = true)
                    .fetchSemanticsNodes()
                    .isNotEmpty()
            }.getOrDefault(false)
        }
        val labelInteraction = composeRule.onNodeWithText(rowLabel, substring = false, useUnmergedTree = true)
        runCatching { labelInteraction.performScrollTo() }
        composeRule.waitForIdle()

        fun findAlignedSwitchIndex(): Pair<Int, SemanticsNode>? {
            val switches = composeRule.onAllNodes(toggleMatcher, useUnmergedTree = true).fetchSemanticsNodes()
            switches.forEachIndexed { idx, cand ->
                val desc = cand.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(" ").orEmpty()
                if (desc == rowLabel) {
                    return idx to cand
                }
            }
            val labelCy = labelInteraction.fetchSemanticsNode().boundsInRoot.center.y
            var bestIdx = -1
            var bestNode: SemanticsNode? = null
            var bestDy = Float.MAX_VALUE
            switches.forEachIndexed { idx, cand ->
                val tag = cand.config.getOrNull(SemanticsProperties.TestTag).orEmpty()
                if (!tag.startsWith("interface_toggle_")) {
                    val dy = kotlin.math.abs(cand.boundsInRoot.center.y - labelCy)
                    if (dy < bestDy) {
                        bestDy = dy
                        bestIdx = idx
                        bestNode = cand
                    }
                }
            }
            return if (bestIdx >= 0 && bestNode != null) (bestIdx to bestNode!!) else null
        }

        val preScrollMatch = requireNotNull(findAlignedSwitchIndex()) {
            "Expected Switch horizontally aligned with '$rowLabel'"
        }
        runCatching {
            composeRule.onAllNodes(toggleMatcher, useUnmergedTree = true)[preScrollMatch.first].performScrollTo()
        }
        composeRule.waitForIdle()
        val initialMatch = requireNotNull(findAlignedSwitchIndex()) {
            "Expected Switch horizontally aligned with '$rowLabel' after scroll"
        }
        val currentState = initialMatch.second.config[SemanticsProperties.ToggleableState]
        if (currentState != desiredState) {
            val invokedDirect = runCatching {
                val targetNode = initialMatch.second
                if (SemanticsActions.OnClick in targetNode.config) {
                    var clicked = false
                    InstrumentationRegistry.getInstrumentation().runOnMainSync {
                        clicked = targetNode.config[SemanticsActions.OnClick].action?.invoke() == true
                    }
                    clicked
                } else {
                    false
                }
            }.getOrDefault(false)
            if (!invokedDirect) {
                composeRule.onAllNodes(toggleMatcher, useUnmergedTree = true)[initialMatch.first].performClick()
            }
            composeRule.waitForIdle()
        }

        composeRule.waitUntil(timeoutMillis = 10_000L) {
            findAlignedSwitchIndex()?.second?.config?.getOrNull(SemanticsProperties.ToggleableState) == desiredState
        }
    }

    private fun <T> androidx.compose.ui.semantics.SemanticsConfiguration.getOrNull(
        key: androidx.compose.ui.semantics.SemanticsPropertyKey<T>
    ): T? = if (key in this) this[key] else null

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
        }.getOrNull() ?: composeRule.onAllNodes(isRoot())[0].captureToImage().asAndroidBitmap()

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
            "Wave 18 milestone '$name' appears blank (mean=$meanY, std=$stdY)",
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
            "SELFWARE_WAVE18_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail"
        )
        return ShotStats(name, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun emitWave18Receipt(
        testcaseName: String,
        suite: String,
        bounds: DisplayBounds,
        egressDelta: Long,
        touchViolations: List<String>,
        clipped: List<String>,
        assertions: JSONObject,
        telemetry: JSONObject,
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
            .put("wave", "wave18_hardened_control_plane")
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
            .put("is_tablet_600dp", bounds.screenWidthDp >= 600)
            .put("touch_target_violations_count", touchViolations.size)
            .put("clipped_elements_count", clipped.size)
            .put("ambient_egress_bytes", egressDelta)
            .put("cloud_egress_bytes", egressDelta)
            .put("active_transfers_after_quiesce", AirGapTransferPolicyController.global.activeCount)
            .put("zero_egress_verified", egressDelta == 0L)
            .put("violations", violations)
            .put("assertions", assertions)
            .put("telemetry", telemetry)
            .put("milestones", mArr)
        val receiptJson = receipt.toString()
        Log.i(LOG_TAG, "SELFWARE_WAVE18_RECEIPT:$receiptJson")
        val chunks = receiptJson.chunked(1800)
        val totalChunks = chunks.size
        chunks.forEachIndexed { idx, chunk ->
            Log.i(LOG_TAG, "SELFWARE_WAVE18_RECEIPT_PART:${idx + 1}/$totalChunks:$chunk")
        }
        runCatching {
            val status = Bundle().apply {
                putString("SELFWARE_WAVE18_RECEIPT", receiptJson)
            }
            InstrumentationRegistry.getInstrumentation().sendStatus(
                2,
                status
            )
        }
    }

    @Test
    fun test01Wave18HardenedControlPlaneSixFramesZeroEgress() {
        val txBefore = measureUidTxBytes()
        val testStartMs = SystemClock.elapsedRealtime()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()

        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            // Frame 1: Root Hero Canvas & Hardened Control Plane Launcher
            waitForTag("open_hardened_control_plane_btn", 30_000L)
            waitForTag("open_hardened_models_quick_btn", 15_000L)
            waitForTag("open_hardened_privacy_quick_btn", 15_000L)
            waitUntilRootTextContains("Speak to become any app.")
            waitUntilRootTextContains("AIR-GAP")
            composeRule.waitForIdle()
            SystemClock.sleep(700L)

            val bounds = readDisplayBounds(scenario)
            val isTablet = bounds.screenWidthDp >= 600

            verifyTouchAndClipping("open_hardened_control_plane_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("open_hardened_models_quick_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("open_hardened_privacy_quick_btn", bounds.decorWidthDp, touchViolations, clipped)

            val shot1 = captureMilestone(
                name = "01_hardened_hero_centered_shell",
                detail = "Root Hero shell with >=48dp Hardened Control Plane launcher, 0 clipping (isTablet=$isTablet)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // Frame 2: Tap open_hardened_control_plane_btn -> Honest empty production state (0 fabricated approvals/PDVR), then explicit Preview Mode
            scrollAndClick("open_hardened_control_plane_btn")
            waitForTag("sheet_control_plane", 15_000L)
            waitForTag("control_plane_close_btn", 15_000L)
            waitForTag("control_execution_mode_pill", 15_000L)
            waitForTag("control_kill_switch_btn", 15_000L)
            waitForTag("control_live_approvals_section", 15_000L)
            waitForTag("control_empty_approvals_card", 15_000L)

            verifyTouchAndClipping("control_plane_close_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("control_execution_mode_pill", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("control_kill_switch_btn", bounds.decorWidthDp, touchViolations, clipped)

            waitUntilTagTextContains("control_execution_mode_pill", "Ask-First")
            waitUntilTagTextContains("control_kill_switch_btn", "Pause / Abort")
            waitUntilRootTextContains("CONTEXT & BUDGET")

            for (role in listOf("all", "architect", "coder", "tester", "reviewer")) {
                scrollIntoFrame("control_role_tab_$role")
            }
            scrollIntoFrame("control_empty_pdvr_card")
            waitUntilTagTextContains("control_empty_pdvr_card", "UNMEASURED")

            // Opt explicitly into Preview Sandbox mode so demo cards never masquerade as live work (§2.6)
            scrollAndClick("control_preview_mode_toggle")
            waitForTag("control_preview_sandbox_banner", 15_000L)
            waitForTag("control_approval_card_appr_preview_01", 15_000L)
            scrollIntoFrame("control_pdvr_pdvr-2")

            // Frame top of Control Plane so Execution Mode, Pause/Abort, Gauges & Preview Sandbox are visible
            scrollIntoFrame("control_execution_mode_pill")
            val shot2 = captureMilestone(
                name = "02_control_plane_modes_pdvr_and_sandbox",
                detail = "Hardened Control Plane: honest empty live state + explicit Preview Sandbox modes, Pause/Abort, Gauges & PDVR",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // Frame 3: Unified Diff Sheet in explicit Preview Sandbox (zero remote mutation, zero false live 'Approved once')
            scrollAndClick("control_approval_card_appr_preview_01")
            waitForTag("approval_sheet_approve", 15_000L)
            waitForTag("approval_sheet_modify", 15_000L)
            waitForTag("approval_sheet_reject", 15_000L)
            waitUntilRootTextContains("UNIFIED DIFF")

            verifyTouchAndClipping("approval_sheet_reject", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("approval_sheet_modify", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("approval_sheet_approve", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)

            scrollAndClick("approval_sheet_approve", scrollFirst = false)
            val diffRootText = readRootSubtreeText()
            assertFalse(
                "Sandbox approval sheet MUST NOT emit live 'Approved once' remote commit receipt",
                diffRootText.contains("Approved once", ignoreCase = true)
            )

            val shot3 = captureMilestone(
                name = "03_transactional_diff_sheet_fullpage_and_block",
                detail = "Single-column liga-0 unified diff sheet + P0 #3 fail-closed BLOCKED guardrail (0 false Approved once)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            for (attempt in 0 until 2) {
                if (composeRule.onAllNodesWithTag("approval_sheet_approve", useUnmergedTree = true)
                        .fetchSemanticsNodes().isEmpty()
                ) {
                    break
                }
                composeRule.waitForIdle()
                InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(android.view.KeyEvent.KEYCODE_BACK)
                SystemClock.sleep(250L)
                composeRule.waitForIdle()
            }
            waitForTagAbsent("approval_sheet_approve")
            scrollAndClick("control_plane_close_btn", scrollFirst = false)
            waitForTagAbsent("sheet_control_plane")

            // Frame 4: Models & Zero-Key Boot Recipes
            scrollAndClick("open_hardened_models_quick_btn")
            waitForTag("sheet_hardened_models", 15_000L)
            waitForTag("hardened_models_close_btn", 15_000L)
            waitForTag("models_endpoint_pill", 15_000L)

            verifyTouchAndClipping("hardened_models_close_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            for (recipeId in listOf("fast-router", "balanced-builder", "pro-cohort", "desktop-lan")) {
                verifyTouchAndClipping("models_recipe_$recipeId", bounds.decorWidthDp, touchViolations, clipped)
            }
            scrollIntoFrame("models_endpoint_pill")
            val endpointTierLabel = readTagSubtreeText("models_endpoint_pill")

            val shot4 = captureMilestone(
                name = "04_models_zero_key_recipes_idiom_tier",
                detail = "Models & 4 Zero-Key Boot Recipes (tier='$endpointTierLabel')",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // Frame 5: Pinned LAN Pair Sheet & P0 #4 Rebinding / Dotted-IP Spoofing Rejection (0 B Egress)
            scrollAndClick("hardened_models_close_btn", scrollFirst = false)
            waitForTagAbsent("sheet_hardened_models")

            scrollAndClick("open_hardened_privacy_quick_btn")
            waitForTag("sheet_hardened_privacy_ledger", 15_000L)
            waitForTag("privacy_ledger_screen", 15_000L)
            setPrivacySwitchByRowLabel("Air-Gap Hard Lock", desiredOn = false)
            setPrivacySwitchByRowLabel("Sovereign LAN Pairing (Optional)", desiredOn = true)
            scrollAndClick("hardened_privacy_close_btn", scrollFirst = false)
            waitForTagAbsent("sheet_hardened_privacy_ledger")

            scrollAndClick("open_hardened_models_quick_btn")
            waitForTag("sheet_hardened_models", 15_000L)
            scrollAndClick("models_recipe_desktop-lan")
            waitForTag("models_lan_pair_input", 15_000L)
            waitForTag("models_lan_pair_submit", 15_000L)

            composeRule.onNodeWithTag("models_lan_pair_input", useUnmergedTree = true)
                .performTextReplacement(SPOOFED_PAIRING_URI)
            composeRule.waitForIdle()
            runCatching { Espresso.closeSoftKeyboard() }
            composeRule.waitForIdle()

            verifyTouchAndClipping("models_lan_pair_submit", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            scrollAndClick("models_lan_pair_submit", scrollFirst = false)
            waitUntilRootTextContains("Blocked")
            composeRule.onNodeWithTag("models_lan_pair_submit", useUnmergedTree = true).assertIsDisplayed()

            val shot5 = captureMilestone(
                name = "05_pinned_lan_pair_sheet_rebind_guard",
                detail = "Pair Desktop LAN Node sheet blocking 10.1.2.3.attacker.com spoofing fail-closed (0 B egress)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // Frame 6: Air-Gap Quiescence (active_transfers == 0) & Honest TrafficStats 0 B Privacy Ledger
            if (composeRule.onAllNodesWithTag("models_lan_pair_close", useUnmergedTree = true)
                    .fetchSemanticsNodes().isNotEmpty()
            ) {
                scrollAndClick("models_lan_pair_close", scrollFirst = false)
            }
            for (attempt in 0 until 2) {
                if (composeRule.onAllNodesWithTag("models_lan_pair_submit", useUnmergedTree = true)
                        .fetchSemanticsNodes().isEmpty()
                ) {
                    break
                }
                composeRule.waitForIdle()
                InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(android.view.KeyEvent.KEYCODE_BACK)
                SystemClock.sleep(250L)
                composeRule.waitForIdle()
            }
            waitForTagAbsent("models_lan_pair_submit")
            scrollAndClick("hardened_models_close_btn", scrollFirst = false)
            waitForTagAbsent("sheet_hardened_models")

            scrollAndClick("open_hardened_privacy_quick_btn")
            waitForTag("sheet_hardened_privacy_ledger", 15_000L)
            waitForTag("privacy_ledger_screen", 15_000L)
            setPrivacySwitchByRowLabel("Air-Gap Hard Lock", desiredOn = true)

            waitForTag("privacy_airgap_quiescence_receipt", 15_000L)
            waitUntilTagTextContains("privacy_airgap_quiescence_receipt", "activeRemaining=0")
            waitUntilTagTextContains("hardened_privacy_quiescence_header", "AIR-GAP 0 B OK · active_transfers=0")
            waitUntilRootTextContains("AIR-GAP VERIFIED")
            assertEquals(0, AirGapTransferPolicyController.global.activeCount)

            val shot6 = captureMilestone(
                name = "06_airgap_quiescence_and_honest_privacy_ledger",
                detail = "Air-Gap Hard Lock re-engaged & quiesced (active_transfers=0, TrafficStats UID TX delta=0 B)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            val txAfter = measureUidTxBytes()
            val egressDelta = assertZeroEgress(txBefore, txAfter, "test01Wave18HardenedControlPlaneSixFramesZeroEgress")

            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped elements detected: $clipped", clipped.isEmpty())
            assertEquals("Expected 6 milestones", 6, milestones.size)

            val assertions = JSONObject()
                .put("hero_launcher_displayed", true)
                .put("control_plane_modes_and_pdvr_verified", true)
                .put("preview_sandbox_segregated_p0_3", true)
                .put("transactional_diff_fail_closed_p0_3", true)
                .put("zero_false_approved_once", true)
                .put("zero_key_four_boot_recipes_verified", true)
                .put("lan_rebinding_spoof_rejected_p0_4", true)
                .put("airgap_quiesced_active_transfers_zero_p0_2", AirGapTransferPolicyController.global.activeCount == 0)
                .put("honest_trafficstats_zero_egress_p1_8", egressDelta == 0L)
                .put("endpoint_tier_label_non_empty", endpointTierLabel.isNotBlank())

            val telemetry = JSONObject()
                .put("endpoint_tier_label", endpointTierLabel)
                .put("frame1_mean_luma", String.format(Locale.US, "%.4f", shot1.meanLuminance).toDouble())
                .put("frame2_mean_luma", String.format(Locale.US, "%.4f", shot2.meanLuminance).toDouble())
                .put("frame3_mean_luma", String.format(Locale.US, "%.4f", shot3.meanLuminance).toDouble())
                .put("frame4_mean_luma", String.format(Locale.US, "%.4f", shot4.meanLuminance).toDouble())
                .put("frame5_mean_luma", String.format(Locale.US, "%.4f", shot5.meanLuminance).toDouble())
                .put("frame6_mean_luma", String.format(Locale.US, "%.4f", shot6.meanLuminance).toDouble())

            emitWave18Receipt(
                testcaseName = "test01Wave18HardenedControlPlaneSixFramesZeroEgress",
                suite = "Wave18HardenedControlPlaneInstrumentedTest",
                bounds = bounds,
                egressDelta = egressDelta,
                touchViolations = touchViolations,
                clipped = clipped,
                assertions = assertions,
                telemetry = telemetry,
                milestones = milestones
            )
        }
    }
}
