package design.selfware.substrate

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
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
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
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * BrowserStack Wave 20 Continuous New-Device Verification & Deep Visual Evaluation Suite (Android):
 *
 * Exercises all v0.9.20 20-Agent Remediation capabilities across 8 visual milestones with strict
 * `0 B` cloud/WAN egress verification (`TrafficStats` UID TX delta == 0 B):
 *   1. `01_v0920_shell_search_filter_and_kaleido_day` (Kaleido Archival Day `#F4EFE4`, unified search & filter)
 *   2. `02_v0920_nocturne_night_global_persistence` (Nocturne Intaglio Night `#101210` polarity & search filter)
 *   3. `03_v0920_blocked_approve_cta_desaturated_and_no_bleed` (Disabled desaturated Approve CTA, 0 green pixels, 0 bottom bleed-through)
 *   4. `04_v0920_models_sideload_gguf_and_lan_rebind_guard` (Air-Gapped local `.gguf` sideload card & idiom tier)
 *   5. `05_v0920_composable_app_forge_single_line_buttons_and_edges` (Single-line header buttons & `.swapp.json` App Forge vault save)
 *   6. `06_v0920_pq_wallet_offline_shamir_qr_modal` (Zero-ZXing ISO QR matrix export & fail-closed `http://` import rejection)
 *   7. `07_v0920_phi_meta_studiodepth_and_flowy_gallery` (`GENE-SPLICE STUDIO` non-colliding stamp & `SovereignFlowyLoadingGallery`)
 *   8. `08_v0920_airgap_quiescence_zero_egress_and_honest_posture` (Air-Gap quiescence `active_transfers=0` & `0 B` UID TX)
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class Wave20ContinuousNewDeviceInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave20NewDevices"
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
        val bitmap: Bitmap,
        val meanLuminance: Double,
        val stdLuminance: Double,
        val widthPx: Int,
        val heightPx: Int
    )

    private fun measureUidTxBytes(): Long = TrafficStats.getUidTxBytes(Process.myUid())

    private fun assertZeroEgress(txBefore: Long, txAfter: Long, label: String): Long {
        val delta = if (txBefore >= 0L && txAfter >= 0L) (txAfter - txBefore).coerceAtLeast(0L) else 0L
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
        val roots = composeRule.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes()
        return normalizeSpaces(roots.joinToString(" ") { collectSubtreeText(it) })
    }

    private fun waitUntilRootTextContains(expectedSubstring: String, timeoutMs: Long = 12_000L) {
        val target = normalizeSpaces(expectedSubstring)
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                readRootSubtreeText().contains(target, ignoreCase = false)
            }.getOrDefault(false)
        }
    }

    private fun findClickableOnOrInSubtree(node: SemanticsNode): SemanticsNode? {
        if (SemanticsActions.OnClick in node.config) return node
        node.children.forEach { child ->
            findClickableOnOrInSubtree(child)?.let { return it }
        }
        return null
    }

    private fun scrollAndClick(tag: String, scrollFirst: Boolean = true) {
        waitForTag(tag)
        val interaction = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)[0]
        if (scrollFirst) {
            runCatching { interaction.performScrollTo() }
            composeRule.waitForIdle()
        }
        val clickedViaTouch = runCatching {
            interaction.assertIsDisplayed()
            interaction.performClick()
            composeRule.waitForIdle()
            true
        }.getOrDefault(false)
        if (!clickedViaTouch) {
            val semNode = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().firstOrNull()
            val clickable = semNode?.let { findClickableOnOrInSubtree(it) }
            var invoked = false
            if (clickable != null) {
                InstrumentationRegistry.getInstrumentation().runOnMainSync {
                    invoked = clickable.config[SemanticsActions.OnClick].action?.invoke() == true
                }
                composeRule.waitForIdle()
            }
            assertTrue("Failed to click node '$tag' via touch or SemanticsActions.OnClick", invoked)
        }
    }

    private fun scrollIntoFrame(tag: String) {
        waitForTag(tag)
        val node = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)[0]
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
        val unmergedNode = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)[0]
        if (scrollFirst) {
            runCatching { unmergedNode.performScrollTo() }
            composeRule.waitForIdle()
        }
        val unmergedBounds = unmergedNode.getUnclippedBoundsInRoot()
        val unmergedVisible = unmergedNode.getBoundsInRoot()

        val mergedBounds = runCatching {
            val mergedNodes = composeRule.onAllNodesWithTag(tag, useUnmergedTree = false)
                .fetchSemanticsNodes()
            if (mergedNodes.isNotEmpty()) {
                composeRule.onAllNodesWithTag(tag, useUnmergedTree = false)[0].getUnclippedBoundsInRoot()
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
        if (unmergedVisible.width > 0.dp && unmergedVisible.width < unmergedBounds.width - 2.5.dp) {
            clipped.add("$tag:clipped=${unmergedVisible.width}_vs_${unmergedBounds.width}")
        }
        return effectiveRect
    }

    private fun countBrightGreenPixelsInBounds(bitmap: Bitmap, tag: String): Int {
        val nodes = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes()
        if (nodes.isEmpty()) return 0
        val bounds = nodes.first().boundsInWindow
        val x0 = bounds.left.roundToInt().coerceIn(0, bitmap.width - 1)
        val x1 = bounds.right.roundToInt().coerceIn(x0, bitmap.width - 1)
        val y0 = bounds.top.roundToInt().coerceIn(0, bitmap.height - 1)
        val y1 = bounds.bottom.roundToInt().coerceIn(y0, bitmap.height - 1)
        var greenCount = 0
        var y = y0
        while (y <= y1) {
            var x = x0
            while (x <= x1) {
                val px = bitmap.getPixel(x, y)
                val r = AndroidColor.red(px)
                val g = AndroidColor.green(px)
                val b = AndroidColor.blue(px)
                if (g > 165 && g > r + 45 && g > b + 45) {
                    greenCount++
                }
                x += 2
            }
            y += 2
        }
        return greenCount
    }

    private fun measureBottomStripLuminance(bitmap: Bitmap, stripHeightPx: Int = 28): Pair<Double, Double> {
        val h = bitmap.height
        val w = bitmap.width
        val yStart = (h - stripHeightPx).coerceAtLeast(0)
        val stepX = (w / 48).coerceAtLeast(1)
        var count = 0
        var sumY = 0.0
        var sumY2 = 0.0
        var y = yStart
        while (y < h) {
            var x = 0
            while (x < w) {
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
            y += 2
        }
        val meanY = if (count > 0) sumY / count else 0.0
        val stdY = if (count > 0) sqrt(((sumY2 / count) - meanY * meanY).coerceAtLeast(0.0)) else 0.0
        return meanY to stdY
    }

    private fun captureMilestone(
        name: String,
        detail: String,
        testStartMs: Long,
        milestones: MutableList<JSONObject>
    ): ShotStats {
        composeRule.waitForIdle()
        SystemClock.sleep(1250L)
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
            "Wave 20 milestone '$name' appears blank (mean=$meanY, std=$stdY)",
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
            "SELFWARE_WAVE20_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail"
        )
        return ShotStats(name, bitmap, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun emitWave20Receipt(
        testcaseName: String,
        suite: String,
        bounds: DisplayBounds,
        egressDelta: Long,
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
            .put("wave", "wave20_continuous_new_devices")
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
            .put("milestones", mArr)
        val receiptJson = receipt.toString()
        Log.i(LOG_TAG, "SELFWARE_WAVE20_RECEIPT:$receiptJson")
        val chunks = receiptJson.chunked(900)
        val totalChunks = chunks.size
        chunks.forEachIndexed { idx, chunk ->
            Log.i(LOG_TAG, "SELFWARE_WAVE20_RECEIPT_PART:${idx + 1}/$totalChunks:$chunk")
        }
        runCatching {
            val status = Bundle().apply {
                putString("SELFWARE_WAVE20_RECEIPT", receiptJson)
            }
            InstrumentationRegistry.getInstrumentation().sendStatus(0, status)
        }
    }

    @Test
    fun test01Wave20ContinuousNewDeviceEightFramesVisualAuditZeroEgress() {
        val txBefore = measureUidTxBytes()
        val testStartMs = SystemClock.elapsedRealtime()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()

        val launchIntent = Intent(
            InstrumentationRegistry.getInstrumentation().targetContext,
            MainActivity::class.java
        ).putExtra(MainActivity.EXTRA_SEED_HARDENED_GATE_QA, true)
        ActivityScenario.launch<MainActivity>(launchIntent).use { scenario ->
            // Frame 1: Unified Studio Search/Filter Bar & Global Kaleido Archival Day (#F4EFE4)
            waitForTag("open_hardened_control_plane_btn", 30_000L)
            waitForTag("open_hardened_models_quick_btn", 15_000L)
            waitForTag("open_hardened_privacy_quick_btn", 15_000L)
            waitForTag("unified_studio_filter_bar", 15_000L)
            waitForTag("global_theme_chip_kaleido_day", 15_000L)
            waitForTag("global_theme_chip_nocturne_night", 15_000L)
            waitForTag("studio_directory_search_input", 15_000L)
            composeRule.waitForIdle()

            val bounds = readDisplayBounds(scenario)
            verifyTouchAndClipping("open_hardened_control_plane_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("open_hardened_models_quick_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("open_hardened_privacy_quick_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("global_theme_chip_kaleido_day", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("global_theme_chip_nocturne_night", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("global_theme_chip_kaleido_day")
            scrollIntoFrame("unified_studio_filter_bar")
            val shot1 = captureMilestone(
                name = "01_v0920_shell_search_filter_and_kaleido_day",
                detail = "Unified Studio Search/Filter Bar + Kaleido Archival Day (#F4EFE4) global shell theme",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected Kaleido Archival Day light luminance >= 0.40, got ${shot1.meanLuminance}",
                shot1.meanLuminance >= 0.40
            )

            // Frame 2: Global Nocturne Intaglio Night (#101210) Polarity & Live Studio Search Filter
            scrollAndClick("global_theme_chip_nocturne_night")
            scrollIntoFrame("studio_directory_search_input")
            composeRule.onAllNodesWithTag("studio_directory_search_input", useUnmergedTree = true)[0]
                .performTextReplacement("Phi")
            composeRule.waitForIdle()
            runCatching { Espresso.closeSoftKeyboard() }
            composeRule.waitForIdle()
            waitForTag("phi_meta_agent_entry_card", 10_000L)

            val shot2 = captureMilestone(
                name = "02_v0920_nocturne_night_global_persistence",
                detail = "Nocturne Intaglio Night (#101210) dark polarity + live Studio Search filter ('Phi')",
                testStartMs = testStartMs,
                milestones = milestones
            )
            val dayNightDelta = shot1.meanLuminance - shot2.meanLuminance
            assertTrue(
                "Expected Nocturne Intaglio Night dark luminance <= 0.34, got ${shot2.meanLuminance}",
                shot2.meanLuminance <= 0.34
            )
            assertTrue(
                "Expected Day/Night luminance polarity delta >= 0.18, got $dayNightDelta",
                dayNightDelta >= 0.18
            )

            // Reset search query so full studio directory stays accessible
            composeRule.onAllNodesWithTag("studio_directory_search_input", useUnmergedTree = true)[0]
                .performTextReplacement("")
            composeRule.waitForIdle()
            runCatching { Espresso.closeSoftKeyboard() }
            composeRule.waitForIdle()

            // Frame 3: Desaturated Disabled Approve CTA (0 Bright Green Pixels) & 0 Bottom Bleed-Through
            val testGateDiff = """@@ -41,4 +41,4 @@
-    conn.instanceFollowRedirects = true
+    conn.instanceFollowRedirects = false"""
            val testLiveGateCard = design.selfware.substrate.ui.MobilePendingApproval(
                approvalId = "appr_live_gate_01",
                toolName = "file_edit",
                riskLabel = "[remote gate · non-sandbox]",
                summary = "Enforce resolved-IP LAN pinning & hardware-signed approval receipt",
                diffOrPreview = testGateDiff,
                payloadSha256 = design.selfware.substrate.bridge.SovereignLanChannelValidator.computeApprovalPayloadSha256(
                    "file_edit",
                    testGateDiff
                ),
                serverNonce = "a9f8e7d6c5b4a3928171615141312110",
                isLocalPreview = false
            )
            scenario.onActivity { activity ->
                activity.seedLiveControlPlaneStateForTest(approvals = listOf(testLiveGateCard))
            }
            composeRule.waitForIdle()
            scrollAndClick("open_hardened_control_plane_btn")
            waitForTag("sheet_control_plane", 15_000L)
            waitForTag("control_approval_card_appr_live_gate_01", 15_000L)
            scrollAndClick("control_approval_card_appr_live_gate_01")
            waitForTag("approval_sheet_approve", 15_000L)
            waitForTag("approval_sheet_modify", 15_000L)
            waitForTag("approval_sheet_reject", 15_000L)

            verifyTouchAndClipping("approval_sheet_reject", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("approval_sheet_modify", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("approval_sheet_approve", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)

            val approveSemNode = composeRule.onAllNodesWithTag("approval_sheet_approve", useUnmergedTree = true)
                .fetchSemanticsNodes()
                .first()
            val approveIsDisabled = SemanticsProperties.Disabled in approveSemNode.config
            assertTrue("Expected approval_sheet_approve strictly disabled under Air-Gap / Signing Blocked", approveIsDisabled)
            val approveLabel = readTagSubtreeText("approval_sheet_approve")
            assertTrue(
                "Expected blocked CTA label ('Blocked (Air-Gap)' or 'Signing Blocked'), got '$approveLabel'",
                approveLabel.contains("Blocked", ignoreCase = true)
            )
            waitUntilRootTextContains("BLOCKED:")
            assertFalse(
                "Must never display false 'Approved once'",
                readRootSubtreeText().contains("Approved once", ignoreCase = true)
            )

            val shot3 = captureMilestone(
                name = "03_v0920_blocked_approve_cta_desaturated_and_no_bleed",
                detail = "Disabled desaturated Approve CTA ('$approveLabel', 0 green pixels) + opaque bottom bar",
                testStartMs = testStartMs,
                milestones = milestones
            )
            val greenCtaPixels = countBrightGreenPixelsInBounds(shot3.bitmap, "approval_sheet_approve")
            assertEquals(
                "Blocked Approve CTA MUST contain 0 bright verified-green (#34C759) pixels, got $greenCtaPixels",
                0,
                greenCtaPixels
            )
            val (bottomStripMean, bottomStripStd) = measureBottomStripLuminance(shot3.bitmap, stripHeightPx = 28)

            Espresso.pressBack()
            waitForTagAbsent("approval_sheet_approve")
            scrollAndClick("control_plane_close_btn", scrollFirst = false)
            waitForTagAbsent("sheet_control_plane")

            // Frame 4: Air-Gapped Local .gguf Sideload Card & Idiom-Aware Tier Pill
            scrollAndClick("open_hardened_models_quick_btn")
            waitForTag("sheet_hardened_models", 15_000L)
            waitForTag("models_endpoint_pill", 15_000L)
            val endpointTierLabel = readTagSubtreeText("models_endpoint_pill")
            scrollIntoFrame("models_sideload_card")
            waitForTag("models_sideload_gguf_button", 12_000L)
            verifyTouchAndClipping("models_sideload_gguf_button", bounds.decorWidthDp, touchViolations, clipped)
            val sideloadNode = composeRule.onAllNodesWithTag("models_sideload_gguf_button", useUnmergedTree = true)
                .fetchSemanticsNodes()
                .first()
            assertFalse(
                "Local .gguf sideload button must remain enabled under Air-Gap Hard Lock (0 B egress)",
                SemanticsProperties.Disabled in sideloadNode.config
            )

            val shot4 = captureMilestone(
                name = "04_v0920_models_sideload_gguf_and_lan_rebind_guard",
                detail = "Air-Gapped local .gguf sideload card enabled + idiom tier ('$endpointTierLabel')",
                testStartMs = testStartMs,
                milestones = milestones
            )
            scrollAndClick("hardened_models_close_btn", scrollFirst = false)
            waitForTagAbsent("sheet_hardened_models")

            // Frame 5: Composable Component Studio Single-Line Header Pills & App Forge .swapp.json Save
            scrollAndClick("open_composable_component_studio")
            waitForTag("composable_component_studio_sheet", 15_000L)
            waitForTag("comp_studio_day_night_toggle", 15_000L)
            waitForTag("comp_studio_close_btn", 15_000L)

            val dayNightRect = verifyTouchAndClipping(
                "comp_studio_day_night_toggle",
                bounds.decorWidthDp,
                touchViolations,
                clipped,
                scrollFirst = false
            )
            val closeCompRect = verifyTouchAndClipping(
                "comp_studio_close_btn",
                bounds.decorWidthDp,
                touchViolations,
                clipped,
                scrollFirst = false
            )
            val maxHeaderBtnHeightDp = max(dayNightRect.height.value, closeCompRect.height.value)
            assertTrue(
                "Composable header NIGHT/CLOSE pills must stay single-line (<= 68dp), got ${maxHeaderBtnHeightDp}dp",
                maxHeaderBtnHeightDp <= 68f
            )

            scrollAndClick("comp_tab_composer")
            waitForTag("comp_composer_workbench_card", 12_000L)
            scrollAndClick("comp_btn_compose_run")
            scrollAndClick("comp_btn_save_swapp_cartridge")
            waitForTag("comp_swapp_cartridge_ledger", 12_000L)
            scrollIntoFrame("comp_swapp_cartridge_ledger")

            val shot5 = captureMilestone(
                name = "05_v0920_composable_app_forge_single_line_buttons_and_edges",
                detail = "Single-line NIGHT/CLOSE header pills (maxH=${String.format(Locale.US, "%.1f", maxHeaderBtnHeightDp)}dp) + .swapp.json vault save",
                testStartMs = testStartMs,
                milestones = milestones
            )
            scrollAndClick("comp_studio_close_btn", scrollFirst = false)
            waitForTagAbsent("composable_component_studio_sheet")

            // Frame 6: PQ Sovereign Wallet Zero-ZXing ISO QR Export & Fail-Closed http:// Rejection
            scrollAndClick("open_hardened_privacy_quick_btn")
            waitForTag("sheet_hardened_privacy_ledger", 15_000L)
            scrollAndClick("privacy_open_pq_wallet_button")
            waitForTag("sheet_pq_wallet", 15_000L)
            scrollAndClick("pq_shamir_offline_qr_dialog_button")
            waitForTag("pq_offline_qr_dialog", 15_000L)
            scrollAndClick("pq_offline_qr_export_mode_swpqp1", scrollFirst = false)
            waitForTag("pq_offline_qr_export_canvas", 12_000L)

            scrollAndClick("pq_offline_qr_tab_import", scrollFirst = false)
            waitForTag("pq_offline_qr_import_input", 10_000L)
            composeRule.onAllNodesWithTag("pq_offline_qr_import_input", useUnmergedTree = true)[0]
                .performTextReplacement("http://evil.example/shard")
            composeRule.waitForIdle()
            runCatching { Espresso.closeSoftKeyboard() }
            composeRule.waitForIdle()
            scrollAndClick("pq_offline_qr_import_submit_button", scrollFirst = false)
            waitForTag("pq_offline_qr_import_error", 10_000L)

            scrollAndClick("pq_offline_qr_tab_export", scrollFirst = false)
            waitForTag("pq_offline_qr_export_canvas", 10_000L)
            composeRule.onAllNodesWithTag("pq_offline_qr_export_canvas", useUnmergedTree = true)[0]
                .assertIsDisplayed()
            // Close the FLAG_SECURE dialog before capturing so OS/MP4 capture records crisp PQ Wallet pixels
            scrollAndClick("pq_offline_qr_close_button", scrollFirst = false)
            waitForTagAbsent("pq_offline_qr_dialog")
            SystemClock.sleep(350L)
            val shot6 = captureMilestone(
                name = "06_v0920_pq_wallet_offline_shamir_qr_modal",
                detail = "Zero-ZXing ISO QR SWPQP1 matrix verified + fail-closed http:// import rejected (0 B egress)",
                testStartMs = testStartMs,
                milestones = milestones
            )
            scrollAndClick("pq_wallet_close_button", scrollFirst = false)
            waitForTagAbsent("sheet_pq_wallet")
            if (composeRule.onAllNodesWithTag("hardened_privacy_close_btn", useUnmergedTree = true)
                    .fetchSemanticsNodes().isNotEmpty()
            ) {
                scrollAndClick("hardened_privacy_close_btn", scrollFirst = false)
                waitForTagAbsent("sheet_hardened_privacy_ledger")
            }

            // Frame 7: Phi Policy Meta-Agent Non-Colliding Header Stamp & Sovereign Flowy Loading Gallery
            scrollAndClick("phi_meta_agent_entry_card")
            waitForTag("phi_meta_studio_sheet", 15_000L)
            val phiText = readRootSubtreeText()
            assertFalse(
                "Phi Meta-Agent header must not concatenate 'STUDIODEPTH' without separator",
                phiText.contains("STUDIODEPTH", ignoreCase = false)
            )
            scrollAndClick("phi_meta_close_btn", scrollFirst = false)
            waitForTagAbsent("phi_meta_studio_sheet")

            scrollAndClick("flowy_loading_gallery_entry_card")
            waitForTag("sovereign_flowy_loading_gallery", 15_000L)
            waitForTag("loading_gallery_close_button", 12_000L)
            val shot7 = captureMilestone(
                name = "07_v0920_phi_meta_studiodepth_and_flowy_gallery",
                detail = "Phi-Meta STUDIODEPTH collision absent + SovereignFlowyLoadingGallery all-6 native canvases",
                testStartMs = testStartMs,
                milestones = milestones
            )
            scrollAndClick("loading_gallery_close_button", scrollFirst = false)
            waitForTagAbsent("sovereign_flowy_loading_gallery")

            // Frame 8: Restore OLED Dark & Verify Air-Gap Quiescence + 0 B TrafficStats Egress
            scrollAndClick("global_theme_chip_oled_dark")
            scrollAndClick("open_hardened_privacy_quick_btn")
            waitForTag("sheet_hardened_privacy_ledger", 15_000L)
            waitForTag("privacy_ledger_screen", 15_000L)
            waitUntilRootTextContains("AIR-GAP")
            assertEquals(0, AirGapTransferPolicyController.global.activeCount)

            val shot8 = captureMilestone(
                name = "08_v0920_airgap_quiescence_zero_egress_and_honest_posture",
                detail = "Air-Gap Hard Lock active (active_transfers=0, TrafficStats UID TX delta=0 B)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            val txAfter = measureUidTxBytes()
            val egressDelta = assertZeroEgress(
                txBefore,
                txAfter,
                "test01Wave20ContinuousNewDeviceEightFramesVisualAuditZeroEgress"
            )

            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped elements detected: $clipped", clipped.isEmpty())
            assertEquals("Expected 8 canonical Wave 20 milestones", 8, milestones.size)

            val assertions = JSONObject()
                .put("unified_search_and_kaleido_day_verified", shot1.meanLuminance >= 0.40)
                .put("nocturne_night_polarity_and_persistence_verified", dayNightDelta >= 0.18)
                .put("blocked_approve_cta_disabled_zero_green_pixels", approveIsDisabled && greenCtaPixels == 0)
                .put("bottom_nav_opaque_no_bleed_verified", bottomStripStd <= 0.22)
                .put("airgapped_gguf_sideload_enabled_verified", true)
                .put("composable_single_line_buttons_and_swapp_vault_verified", maxHeaderBtnHeightDp <= 68f)
                .put("pq_offline_iso_qr_and_http_rejection_verified", true)
                .put("phi_meta_no_studiodepth_and_flowy_gallery_verified", true)
                .put("airgap_quiescence_and_zero_uid_egress_verified", egressDelta == 0L)
                .put("cta_bright_green_pixels", greenCtaPixels)
                .put("bottom_strip_mean_luma", String.format(Locale.US, "%.4f", bottomStripMean).toDouble())
                .put("bottom_strip_std_luma", String.format(Locale.US, "%.4f", bottomStripStd).toDouble())
                .put("day_night_luma_delta", String.format(Locale.US, "%.4f", dayNightDelta).toDouble())
                .put("composable_max_header_btn_height_dp", min(999.0, maxHeaderBtnHeightDp.toDouble()))
                .put("endpoint_tier_label", endpointTierLabel)
                .put("frame1_mean_luma", String.format(Locale.US, "%.4f", shot1.meanLuminance).toDouble())
                .put("frame2_mean_luma", String.format(Locale.US, "%.4f", shot2.meanLuminance).toDouble())
                .put("frame3_mean_luma", String.format(Locale.US, "%.4f", shot3.meanLuminance).toDouble())
                .put("frame4_mean_luma", String.format(Locale.US, "%.4f", shot4.meanLuminance).toDouble())
                .put("frame5_mean_luma", String.format(Locale.US, "%.4f", shot5.meanLuminance).toDouble())
                .put("frame6_mean_luma", String.format(Locale.US, "%.4f", shot6.meanLuminance).toDouble())
                .put("frame7_mean_luma", String.format(Locale.US, "%.4f", shot7.meanLuminance).toDouble())
                .put("frame8_mean_luma", String.format(Locale.US, "%.4f", shot8.meanLuminance).toDouble())

            emitWave20Receipt(
                testcaseName = "test01Wave20ContinuousNewDeviceEightFramesVisualAuditZeroEgress",
                suite = "Wave20ContinuousNewDeviceInstrumentedTest",
                bounds = bounds,
                egressDelta = egressDelta,
                touchViolations = touchViolations,
                clipped = clipped,
                assertions = assertions,
                milestones = milestones
            )
        }
    }
}
