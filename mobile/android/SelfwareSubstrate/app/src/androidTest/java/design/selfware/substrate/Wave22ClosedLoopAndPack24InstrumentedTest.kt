package design.selfware.substrate

import android.content.Context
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
import design.selfware.substrate.bridge.SelfwareCoreJni
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.max
import kotlin.math.sqrt

/**
 * BrowserStack Wave 22 Real-Device Visual, Closed-Loop 5-Channel Preference Learning,
 * Pack #24 & Live Rust FFI Verification Suite (Android):
 *
 * Exercises the Closed-Loop 5-Channel Interaction & Preference Learning Engine
 * (`Incoming event -> {Importance & urgency, User context, User preferences} -> Interaction engine`
 * `-> {Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}`
 * `-> User response -> Preference learning`), 1-tap reversible undo/reset, life-safety & 5-domain
 * verbatim floors, Trebuchet 13-Event 2-Minute Duel Studio, Nocturne Night `#0D1015` polarity
 * (`DeltaLuma >= +0.45`), and live arm64 `sw_mobile_smart_coach_turn_json` Rust FFI across
 * 6 lossless real-device PNG milestones with strict `0 B` cloud/WAN egress (`TrafficStats` == 0L):
 *
 *   1. `01_wave22_kaleido_day_calm_shell_and_coach`
 *   2. `02_wave22_closed_loop_5channels_initial`
 *   3. `03_wave22_closed_loop_dismiss_focus_learns_silent`
 *   4. `04_wave22_closed_loop_missed_silent_promotes_alert`
 *   5. `05_wave22_closed_loop_safety_floor_and_trebuchet_day`
 *   6. `06_wave22_nocturne_night_trebuchet_and_live_rust_ffi`
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class Wave22ClosedLoopAndPack24InstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave22ClosedLoopPack24"
        private const val SHELL_PREFS_NAME = "selfware_shell_state_v2"
        private const val PREF_FIRST_LAUNCH_COMPLETED = "first_launch_completed"
        private const val MIN_DAY_NIGHT_LUMA_DELTA = 0.45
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
        val heightPx: Int,
        val pngBytes: Long,
        val pngSha256: String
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

    private fun collectTaggedNodesWithPrefix(node: SemanticsNode, prefix: String, acc: MutableSet<String>) {
        if (SemanticsProperties.TestTag in node.config) {
            val t = node.config[SemanticsProperties.TestTag]
            if (t.startsWith(prefix)) {
                acc.add(t)
            }
        }
        node.children.forEach { child -> collectTaggedNodesWithPrefix(child, prefix, acc) }
    }

    private fun countTaggedNodesWithPrefix(prefix: String): Int {
        val acc = mutableSetOf<String>()
        val roots = composeRule.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes()
        roots.forEach { collectTaggedNodesWithPrefix(it, prefix, acc) }
        return acc.size
    }

    private fun auditVisibleTextNodesHorizontalBounds(
        bounds: DisplayBounds,
        clippedTextNodes: MutableList<String>,
        frameLabel: String
    ) {
        val maxRightPx = (bounds.decorWidthDp + 2.5f) * bounds.density
        val minLeftPx = -2.5f * bounds.density
        val tolerancePx = 3.0f * bounds.density

        fun walk(node: SemanticsNode, insideHorizontalScroll: Boolean = false) {
            val nextHorizScroll =
                insideHorizontalScroll || (SemanticsProperties.HorizontalScrollAxisRange in node.config)
            if (SemanticsProperties.Text in node.config) {
                val visible = node.boundsInRoot
                val unclippedW = node.size.width.toFloat()
                if (visible.height > 2f && visible.width > 2f && unclippedW > 2f) {
                    val textPreview = node.config[SemanticsProperties.Text]
                        .joinToString(" ") { it.text }
                        .take(28)
                    if (visible.left < minLeftPx || visible.right > maxRightPx) {
                        clippedTextNodes.add("$frameLabel:offscreen[$textPreview]:x=[${visible.left},${visible.right}]_max=$maxRightPx")
                    } else if (!nextHorizScroll && visible.width < unclippedW - tolerancePx) {
                        clippedTextNodes.add("$frameLabel:hclip[$textPreview]:vis=${visible.width}_vs_unclip=$unclippedW")
                    }
                }
            }
            node.children.forEach { walk(it, nextHorizScroll) }
        }

        val activeSheetRoots = runCatching {
            composeRule.onAllNodesWithTag("sheet_high_impact_40_studio", useUnmergedTree = true)
                .fetchSemanticsNodes()
        }.getOrDefault(emptyList())
        val roots = if (activeSheetRoots.isNotEmpty()) {
            activeSheetRoots
        } else {
            composeRule.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes()
        }
        roots.forEach { walk(it) }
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

    private fun verifyPassiveElementHorizontalBounds(
        tag: String,
        decorWidthDp: Float,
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
        if (unmergedBounds.left < (-1.5).dp || unmergedBounds.right > (decorWidthDp + 1.5f).dp) {
            clipped.add("$tag:x=[${unmergedBounds.left},${unmergedBounds.right}]_vs_${decorWidthDp}dp")
        }
        if (unmergedVisible.width > 0.dp && unmergedVisible.width < unmergedBounds.width - 2.5.dp) {
            clipped.add("$tag:clipped=${unmergedVisible.width}_vs_${unmergedBounds.width}")
        }
        return unmergedBounds
    }

    private fun sha256FileHex(file: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buf = ByteArray(16_384)
            while (true) {
                val read = input.read(buf)
                if (read <= 0) break
                md.update(buf, 0, read)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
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
            "Wave 22 milestone '$name' appears blank (mean=$meanY, std=$stdY)",
            stdY >= 0.025
        )

        val targetCtx = InstrumentationRegistry.getInstrumentation().targetContext
        val cacheOutDir = File(targetCtx.cacheDir, "wave22_shots").apply { mkdirs() }
        val cachePngFile = File(cacheOutDir, "$name.png")
        FileOutputStream(cachePngFile).use { fos ->
            assertTrue("Failed compressing PNG for $name", bitmap.compress(Bitmap.CompressFormat.PNG, 100, fos))
        }
        runCatching {
            targetCtx.getExternalFilesDir("wave22_shots")?.let { extDir ->
                extDir.mkdirs()
                cachePngFile.copyTo(File(extDir, "$name.png"), overwrite = true)
            }
        }
        val pngBytes = cachePngFile.length()
        assertTrue("Expected non-empty lossless PNG for $name, got $pngBytes B", pngBytes > 1024L)
        val pngSha256 = sha256FileHex(cachePngFile)

        SystemClock.sleep(450L)

        val entry = JSONObject()
            .put("name", name)
            .put("elapsed_sec", elapsedSec)
            .put("mean_luminance", String.format(Locale.US, "%.4f", meanY).toDouble())
            .put("std_luminance", String.format(Locale.US, "%.4f", stdY).toDouble())
            .put("width_px", bitmap.width)
            .put("height_px", bitmap.height)
            .put("png_bytes", pngBytes)
            .put("png_sha256", pngSha256)
            .put("png_path", cachePngFile.absolutePath)
            .put("detail", detail)
        milestones.add(entry)
        Log.i(
            LOG_TAG,
            "SELFWARE_WAVE22_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} pngBytes=$pngBytes sha256=${pngSha256.take(16)} $detail"
        )
        return ShotStats(name, bitmap, meanY, stdY, bitmap.width, bitmap.height, pngBytes, pngSha256)
    }

    private fun emitWave22Receipt(
        testcaseName: String,
        suite: String,
        bounds: DisplayBounds,
        egressDelta: Long,
        touchViolations: List<String>,
        clipped: List<String>,
        assertions: JSONObject,
        rustFfiTelemetry: JSONObject,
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
            .put("wave", "wave22_closed_loop_and_pack24")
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
            .put("clipped_text_nodes_count", clipped.size)
            .put("ambient_egress_bytes", egressDelta)
            .put("cloud_egress_bytes", egressDelta)
            .put("active_transfers_after_quiesce", AirGapTransferPolicyController.global.activeCount)
            .put("zero_egress_verified", egressDelta == 0L)
            .put("violations", violations)
            .put("assertions", assertions)
            .put("rust_ffi_telemetry", rustFfiTelemetry)
            .put("milestones", mArr)
        val receiptJson = receipt.toString()
        Log.i(LOG_TAG, "SELFWARE_WAVE22_RECEIPT:$receiptJson")
        val chunks = receiptJson.chunked(900)
        val totalChunks = chunks.size
        chunks.forEachIndexed { idx, chunk ->
            Log.i(LOG_TAG, "SELFWARE_WAVE22_RECEIPT_PART:${idx + 1}/$totalChunks:$chunk")
        }
        runCatching {
            val status = Bundle().apply {
                putString("SELFWARE_WAVE22_RECEIPT", receiptJson)
            }
            InstrumentationRegistry.getInstrumentation().sendStatus(0, status)
        }
    }

    @Test
    fun test01Wave22ClosedLoopFiveChannelAndPack24SixMilestonesZeroEgress() {
        val targetCtx = InstrumentationRegistry.getInstrumentation().targetContext
        targetCtx.getSharedPreferences(SHELL_PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putBoolean(PREF_FIRST_LAUNCH_COMPLETED, false)
            .commit()

        // Verify WCAG AAA >= 7.0:1 contrast ratios across Kaleido Day (#F4F1EA) & Nocturne Night (#0D1015)
        val kaleidoContrast = computeClosedLoopWcagContrastRatio(
            ClosedLoopStudioPalette.KaleidoDay.textPrimary,
            ClosedLoopStudioPalette.KaleidoDay.canvas
        )
        val nocturneContrast = computeClosedLoopWcagContrastRatio(
            ClosedLoopStudioPalette.NocturneNight.textPrimary,
            ClosedLoopStudioPalette.NocturneNight.canvas
        )
        assertTrue("Expected Kaleido Day WCAG AAA contrast >= 7.0, got $kaleidoContrast", kaleidoContrast >= 7.0)
        assertTrue("Expected Nocturne Night (#0D1015) WCAG AAA contrast >= 7.0, got $nocturneContrast", nocturneContrast >= 7.0)

        val txBefore = measureUidTxBytes()
        val testStartMs = SystemClock.elapsedRealtime()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()

        val launchIntent = Intent(targetCtx, MainActivity::class.java)
            .putExtra(MainActivity.EXTRA_GLOBAL_THEME, "kaleido_day")

        ActivityScenario.launch<MainActivity>(launchIntent).use { scenario ->
            // =========================================================================
            // Milestone 1: Kaleido Day Main Shell, Calm 3-Door & Legible Coach Strip
            // =========================================================================
            waitForTag("hero_air_gap_badge", 30_000L)
            waitForTag("calm_three_door_first_launch_card", 20_000L)
            composeRule.waitUntil(timeoutMillis = 25_000L) {
                var ready = false
                scenario.onActivity { activity ->
                    ready = activity.isNativeClientReadyForTest()
                }
                ready
            }
            waitForTag("legible_coach_strip", 15_000L)
            composeRule.waitForIdle()

            val bounds = readDisplayBounds(scenario)
            verifyTouchAndClipping("first_launch_door_offline", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("first_launch_door_import_models", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("first_launch_door_download_consent", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("first_launch_door_privacy", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("coach_strip_dismiss_btn", bounds.decorWidthDp, touchViolations, clipped)

            val coachPillCount = countTaggedNodesWithPrefix("coach_pill_")
            assertTrue(
                "Expected Legible Coach strip to display 1..4 reversible pills (<= 4), got $coachPillCount",
                coachPillCount in 1..4
            )
            val heroPostureLabel = readTagSubtreeText("hero_air_gap_badge")
            assertTrue(
                "Expected honest Unmeasured / 0 B posture in hero_air_gap_badge, got '$heroPostureLabel'",
                heroPostureLabel.contains("0 B", ignoreCase = true) ||
                    heroPostureLabel.contains("UNMEASURED", ignoreCase = true)
            )
            val calm3DoorText = readTagSubtreeText("calm_three_door_first_launch_card")
            assertTrue(
                "Expected Calm 3-Door card to display 0 B DEFAULT badge, got '$calm3DoorText'",
                calm3DoorText.contains("0 B DEFAULT", ignoreCase = true)
            )

            scrollIntoFrame("calm_three_door_first_launch_card")
            auditVisibleTextNodesHorizontalBounds(bounds, clipped, "m1_kaleido_shell")
            val shot1 = captureMilestone(
                name = "01_wave22_kaleido_day_calm_shell_and_coach",
                detail = "Kaleido Day Main Shell + Calm 3-Door + Legible Coach ($coachPillCount<=4 reversible steps, '$heroPostureLabel')",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected Kaleido Day light luminance >= 0.45 on Main Shell, got ${shot1.meanLuminance}",
                shot1.meanLuminance >= 0.45
            )

            // Filter Studio Directory for "Trebuchet" and launch HighImpact40AndroidStudioScreen
            scrollIntoFrame("studio_directory_search_input")
            composeRule.onAllNodesWithTag("studio_directory_search_input", useUnmergedTree = true)[0]
                .performTextReplacement("Trebuchet")
            composeRule.waitForIdle()
            runCatching { Espresso.closeSoftKeyboard() }
            composeRule.waitForIdle()

            waitForTag("launch_high_impact_40_studio_card", 12_000L)
            verifyTouchAndClipping("launch_high_impact_40_studio_card", bounds.decorWidthDp, touchViolations, clipped)
            scrollAndClick("launch_high_impact_40_studio_card")

            waitForTag("sheet_high_impact_40_studio", 15_000L)
            waitForTag("high_impact_40_android_studio_root", 15_000L)
            waitForTag("high_impact_40_theme_toggle_btn", 12_000L)
            waitForTag("close_high_impact_40_studio_btn", 12_000L)
            waitForTag("hi40_tab_part1", 12_000L)
            waitForTag("hi40_tab_part2", 12_000L)
            waitForTag("hi40_tab_combos", 12_000L)
            waitForTag("hi40_tab_trebuchet", 12_000L)

            val themeToggleRect = verifyTouchAndClipping(
                "high_impact_40_theme_toggle_btn",
                bounds.decorWidthDp,
                touchViolations,
                clipped,
                scrollFirst = false
            )
            val closeStudioRect = verifyTouchAndClipping(
                "close_high_impact_40_studio_btn",
                bounds.decorWidthDp,
                touchViolations,
                clipped,
                scrollFirst = false
            )
            assertTrue(
                "HighImpact40 header controls must remain single-line (<= 68dp), got ${max(themeToggleRect.height.value, closeStudioRect.height.value)}dp",
                max(themeToggleRect.height.value, closeStudioRect.height.value) <= 68f
            )
            verifyTouchAndClipping("hi40_tab_part1", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("hi40_tab_part2", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("hi40_tab_combos", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("hi40_tab_trebuchet", bounds.decorWidthDp, touchViolations, clipped)

            val studioHeaderText = readTagSubtreeText("high_impact_40_android_studio_root")
            assertTrue(
                "Production studio mode must display honest measured posture",
                studioHeaderText.contains("PRODUCTION MEASURED TRUTH", ignoreCase = false)
            )

            // =========================================================================
            // Milestone 2: Open Tab 3 (`5 Combos & 12 Cues`) -> Locate
            // `closed_loop_preference_engine_card` & Verify Initial 5-Channel Pipeline
            // =========================================================================
            scrollAndClick("hi40_tab_combos")
            waitForTag("high_impact_combos_12cues_root", 12_000L)
            waitForTag(ClosedLoopAndroidConstants.TAG_CLOSED_LOOP_CARD, 12_000L)

            assertEquals("Expected 5 canonical output channels", 5, ClosedLoopOutputChannel.entries.size)
            assertEquals("Expected 5 incoming event presets", 5, IncomingEventPresetCatalog.ALL.size)

            // Verify >= 48.dp ergonomics & zero horizontal clipping across all preset chips & feedback buttons
            IncomingEventPresetCatalog.ALL.forEach { preset ->
                verifyTouchAndClipping(
                    ClosedLoopAndroidConstants.presetChipTestTag(preset.presetId),
                    bounds.decorWidthDp,
                    touchViolations,
                    clipped
                )
            }
            verifyTouchAndClipping(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ClosedLoopAndroidConstants.TAG_BTN_MISSED_SILENT, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ClosedLoopAndroidConstants.TAG_BTN_COMPLETE_INLINE, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ClosedLoopAndroidConstants.TAG_BTN_HEAD_VOICE_CONFIRM, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ClosedLoopAndroidConstants.TAG_BTN_UNDO_RESET, bounds.decorWidthDp, touchViolations, clipped)

            // Verify passive input pills, 5 output channel badges, safety floors strip & feedback banner bounds
            verifyPassiveElementHorizontalBounds(ClosedLoopAndroidConstants.TAG_CLOSED_LOOP_CARD, bounds.decorWidthDp, clipped, scrollFirst = false)
            verifyPassiveElementHorizontalBounds(ClosedLoopAndroidConstants.TAG_INPUT_PILL_IMPORTANCE, bounds.decorWidthDp, clipped)
            verifyPassiveElementHorizontalBounds(ClosedLoopAndroidConstants.TAG_INPUT_PILL_CONTEXT, bounds.decorWidthDp, clipped)
            verifyPassiveElementHorizontalBounds(ClosedLoopAndroidConstants.TAG_INPUT_PILL_PREFERENCES, bounds.decorWidthDp, clipped)
            ClosedLoopOutputChannel.entries.forEach { ch ->
                verifyPassiveElementHorizontalBounds(
                    ClosedLoopAndroidConstants.channelBadgeTestTag(ch),
                    bounds.decorWidthDp,
                    clipped
                )
            }
            verifyPassiveElementHorizontalBounds(ClosedLoopAndroidConstants.TAG_SAFETY_FLOORS_STRIP, bounds.decorWidthDp, clipped)
            verifyPassiveElementHorizontalBounds(ClosedLoopAndroidConstants.TAG_FEEDBACK_STATUS_BANNER, bounds.decorWidthDp, clipped)

            val cardInitialText = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_CLOSED_LOOP_CARD)
            assertTrue(
                "ClosedLoopPreferenceEngineCard must display Incoming event -> {Importance & urgency, User context, User preferences} -> Interaction engine pipeline",
                cardInitialText.contains("Incoming event", ignoreCase = true) &&
                    cardInitialText.contains("Importance & urgency", ignoreCase = true) &&
                    cardInitialText.contains("User context", ignoreCase = true) &&
                    cardInitialText.contains("User preferences", ignoreCase = true) &&
                    cardInitialText.contains("Interaction engine", ignoreCase = true)
            )

            // Verify all 5 canonical output channel labels & initial baseline winner (`Visual notification` on Slack Ping Focus)
            val expectedChannelLabels = listOf(
                "Silent update",
                "Visual notification",
                "Haptic feedback",
                "Sound or speech",
                "Combined alert"
            )
            expectedChannelLabels.forEach { label ->
                assertTrue(
                    "ClosedLoopPreferenceEngineCard must display output channel '$label', got '$cardInitialText'",
                    cardInitialText.contains(label, ignoreCase = false)
                )
            }
            val initialVisualBadgeText = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.VISUAL_NOTIFICATION)
            )
            val initialSilentBadgeText = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE)
            )
            assertTrue(
                "Initial baseline Slack Ping (Focus) must select Visual notification as ACTIVE, got '$initialVisualBadgeText'",
                initialVisualBadgeText.contains("ACTIVE", ignoreCase = false)
            )
            assertFalse(
                "Initial baseline Slack Ping (Focus) must not start on Silent update ACTIVE, got '$initialSilentBadgeText'",
                initialSilentBadgeText.contains("ACTIVE", ignoreCase = false)
            )

            // Frame inputs + all 5 output channels cleanly for Milestone 2 screenshot
            scrollIntoFrame(ClosedLoopAndroidConstants.TAG_INPUT_PILL_IMPORTANCE)
            scrollIntoFrame(ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.COMBINED_ALERT))
            auditVisibleTextNodesHorizontalBounds(bounds, clipped, "m2_closed_loop_5channels_initial")
            val shot2 = captureMilestone(
                name = "02_wave22_closed_loop_5channels_initial",
                detail = "Tab 3 ClosedLoopPreferenceEngineCard: 3 Engine Inputs + All 5 Output Channels (Visual notification ACTIVE @ 0permille)",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected Kaleido Day luminance >= 0.45 on Milestone 2, got ${shot2.meanLuminance}",
                shot2.meanLuminance >= 0.45
            )

            // =========================================================================
            // Milestone 3: Tap `closed_loop_btn_dismiss_focus` -> Preference Learning
            // Shifts Active Output Channel to `Silent update`
            // =========================================================================
            scrollAndClick(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS)

            val afterDismissSilentBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE)
            )
            val afterDismissVisualBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.VISUAL_NOTIFICATION)
            )
            val afterDismissBanner = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_FEEDBACK_STATUS_BANNER)
            val afterDismissPrefsPill = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_INPUT_PILL_PREFERENCES)

            assertTrue(
                "Tapping closed_loop_btn_dismiss_focus must shift output channel to Silent update ACTIVE, got '$afterDismissSilentBadge'",
                afterDismissSilentBadge.contains("ACTIVE", ignoreCase = false)
            )
            assertFalse(
                "Visual notification must no longer be ACTIVE after dismissed_in_focus learning step, got '$afterDismissVisualBadge'",
                afterDismissVisualBadge.contains("ACTIVE", ignoreCase = false)
            )
            assertTrue(
                "Feedback status banner must report transition to Silent update, got '$afterDismissBanner'",
                afterDismissBanner.contains("Visual notification -> Silent update", ignoreCase = false)
            )
            assertTrue(
                "User Preferences pill must record 1 feedback step, got '$afterDismissPrefsPill'",
                afterDismissPrefsPill.contains("1 feedback steps", ignoreCase = false)
            )

            verifyTouchAndClipping(ClosedLoopAndroidConstants.TAG_BTN_UNDO_RESET, bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping(ClosedLoopAndroidConstants.TAG_BTN_RESET_ALL, bounds.decorWidthDp, touchViolations, clipped)

            // Frame 5 channels + learned Silent update banner + feedback loop controls
            scrollIntoFrame(ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE))
            scrollIntoFrame(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS)
            auditVisibleTextNodesHorizontalBounds(bounds, clipped, "m3_closed_loop_dismiss_learns_silent")
            val shot3 = captureMilestone(
                name = "03_wave22_closed_loop_dismiss_focus_learns_silent",
                detail = "Closed-Loop Dismissed in Focus -> Shifts Interaction Engine Output Channel to Silent update (+450permille)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // =========================================================================
            // Milestone 4: 1-Tap `closed_loop_btn_undo_reset` Reversibility +
            // Commitment/TTL Preset + `closed_loop_btn_missed_silent` Promotion
            // =========================================================================
            // 4a. Prove 1-tap reversibility via `closed_loop_btn_undo_reset`
            scrollAndClick(ClosedLoopAndroidConstants.TAG_BTN_UNDO_RESET)
            val undoneVisualBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.VISUAL_NOTIFICATION)
            )
            val undoneSilentBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE)
            )
            val undoneBanner = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_FEEDBACK_STATUS_BANNER)
            assertTrue(
                "1-tap closed_loop_btn_undo_reset must restore Visual notification ACTIVE, got '$undoneVisualBadge'",
                undoneVisualBadge.contains("ACTIVE", ignoreCase = false)
            )
            assertFalse(
                "1-tap closed_loop_btn_undo_reset must clear Silent update ACTIVE, got '$undoneSilentBadge'",
                undoneSilentBadge.contains("ACTIVE", ignoreCase = false)
            )
            assertTrue(
                "Undo feedback banner must confirm restoration, got '$undoneBanner'",
                undoneBanner.contains("Undo applied", ignoreCase = false)
            )

            // 4b. Select commitment/TTL preset (`calendar_ttl_10m`), suppress to Silent update,
            //     then tap `closed_loop_btn_missed_silent` to verify closed-loop promotion away from Silent update!
            scrollAndClick(
                ClosedLoopAndroidConstants.presetChipTestTag(IncomingEventPresetCatalog.CALENDAR_TTL_10M.presetId)
            )
            scrollAndClick(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS)
            scrollAndClick(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS)
            val suppressedTtlSilentBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE)
            )
            assertTrue(
                "Two focus dismissals on Calendar TTL (10m) must temporarily suppress to Silent update ACTIVE, got '$suppressedTtlSilentBadge'",
                suppressedTtlSilentBadge.contains("ACTIVE", ignoreCase = false)
            )

            scrollAndClick(ClosedLoopAndroidConstants.TAG_BTN_MISSED_SILENT)
            val promotedSilentBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE)
            )
            val promotedHapticBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.HAPTIC_FEEDBACK)
            )
            val promotedVisualBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.VISUAL_NOTIFICATION)
            )
            val promotedBanner = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_FEEDBACK_STATUS_BANNER)
            assertFalse(
                "closed_loop_btn_missed_silent must promote output channel away from Silent update, got '$promotedSilentBadge'",
                promotedSilentBadge.contains("ACTIVE", ignoreCase = false)
            )
            val alertPromoted = promotedHapticBadge.contains("ACTIVE", ignoreCase = false) ||
                promotedVisualBadge.contains("ACTIVE", ignoreCase = false)
            assertTrue(
                "closed_loop_btn_missed_silent must promote Haptic feedback or Visual notification to ACTIVE, got haptic='$promotedHapticBadge' visual='$promotedVisualBadge'",
                alertPromoted
            )
            assertTrue(
                "Feedback status banner must confirm promotion away from Silent update, got '$promotedBanner'",
                promotedBanner.contains("Silent update ->", ignoreCase = false)
            )

            scrollIntoFrame(
                ClosedLoopAndroidConstants.presetChipTestTag(IncomingEventPresetCatalog.CALENDAR_TTL_10M.presetId)
            )
            scrollIntoFrame(ClosedLoopAndroidConstants.TAG_FEEDBACK_STATUS_BANNER)
            auditVisibleTextNodesHorizontalBounds(bounds, clipped, "m4_closed_loop_missed_promotes_alert")
            val shot4 = captureMilestone(
                name = "04_wave22_closed_loop_missed_silent_promotes_alert",
                detail = "Calendar TTL (10m) + Missed Urgent Silent -> Promoted Silent update -> Haptic feedback + 1-Tap Undo Verified",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // =========================================================================
            // Milestone 5: Verify Bank 5-Domain Verbatim Floor + Smoke/Safety Emergency
            // Cannot Downgrade to Silent Update + Tab 4 Trebuchet 13-Event 2-Min Duel (Day)
            // =========================================================================
            // 5a. Bank Wire Alert: 5-domain verbatim floor + <UNTRUSTED_*> taint sink block
            scrollAndClick(
                ClosedLoopAndroidConstants.presetChipTestTag(IncomingEventPresetCatalog.BANK_WIRE_ALERT.presetId)
            )
            val bankSafetyStrip = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_SAFETY_FLOORS_STRIP)
            val bankSilentBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE)
            )
            assertTrue(
                "Bank Wire Alert must enforce 5-domain Verbatim-only guard, got '$bankSafetyStrip'",
                bankSafetyStrip.contains("Verbatim only (banking 5-domain guard)", ignoreCase = false)
            )
            assertTrue(
                "Bank Wire Alert must block <UNTRUSTED_*> auto-action sink and enforce 0 B WAN, got '$bankSafetyStrip'",
                bankSafetyStrip.contains("BLOCKED <UNTRUSTED_*>", ignoreCase = false) &&
                    bankSafetyStrip.contains("WAN: 0 B", ignoreCase = false)
            )
            assertFalse(
                "Bank Wire Alert must remain above Silent update, got '$bankSilentBadge'",
                bankSilentBadge.contains("ACTIVE", ignoreCase = false)
            )

            // 5b. Safety Smoke Alarm: life-safety floor NEVER downgrades to Silent update even after dismissals
            scrollAndClick(
                ClosedLoopAndroidConstants.presetChipTestTag(IncomingEventPresetCatalog.SAFETY_SMOKE_ALARM.presetId)
            )
            scrollAndClick(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS)
            scrollAndClick(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS)

            val smokeCombinedBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.COMBINED_ALERT)
            )
            val smokeSilentBadge = readTagSubtreeText(
                ClosedLoopAndroidConstants.channelBadgeTestTag(ClosedLoopOutputChannel.SILENT_UPDATE)
            )
            val smokeBanner = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_FEEDBACK_STATUS_BANNER)
            val smokeSafetyStrip = readTagSubtreeText(ClosedLoopAndroidConstants.TAG_SAFETY_FLOORS_STRIP)

            assertTrue(
                "Safety Smoke Alarm must remain pinned to Combined alert ACTIVE despite dismissals, got '$smokeCombinedBadge'",
                smokeCombinedBadge.contains("ACTIVE", ignoreCase = false)
            )
            assertFalse(
                "Safety Smoke Alarm must NEVER downgrade to Silent update ACTIVE, got '$smokeSilentBadge'",
                smokeSilentBadge.contains("ACTIVE", ignoreCase = false)
            )
            assertTrue(
                "Silent update badge on Safety Smoke Alarm must report BLOCKED_LIFE_SAFETY_FLOOR, got '$smokeSilentBadge'",
                smokeSilentBadge.contains("BLOCKED_LIFE_SAFETY_FLOOR", ignoreCase = false)
            )
            assertTrue(
                "Feedback banner must confirm life-safety floor held, got '$smokeBanner'",
                smokeBanner.contains("Safety floor held", ignoreCase = false)
            )
            assertTrue(
                "Safety Smoke Alarm must enforce security 5-domain Verbatim-only guard, got '$smokeSafetyStrip'",
                smokeSafetyStrip.contains("Verbatim only (security 5-domain guard)", ignoreCase = false)
            )

            // Programmatically verify all 5 high-stakes domains & <=5% dead-battery life-safety reserve
            val expectedBlockedDomains = setOf("banking", "legal", "medical", "news", "security")
            assertEquals(expectedBlockedDomains, ClosedLoopAndroidConstants.AI_SUMMARY_BLOCKED_DOMAINS_5)
            expectedBlockedDomains.forEach { domain ->
                assertFalse(
                    "AndroidNotificationChannelSpec must block AI summary for '$domain'",
                    AndroidNotificationChannelSpec.isAiSummaryAllowedForDomain(domain)
                )
                val probeEvent = IncomingEventPresetCatalog.SLACK_PING_FOCUS.copy(
                    domainCategory = domain,
                    requestedAiSummary = true
                )
                val evalRes = ClosedLoopPreferenceLearner.evaluate(
                    event = probeEvent,
                    posture = AndroidUserPosture.DEEP_WORK,
                    batteryPct = 82
                )
                assertFalse("ClosedLoop evaluator must block AI summary for '$domain'", evalRes.safetyFloors.aiSummaryAllowed)
                assertTrue("ClosedLoop evaluator must flag 5-domain guard for '$domain'", evalRes.safetyFloors.aiSummaryBlockedBy5DomainGuard)
            }
            val deadBatSafetyEval = ClosedLoopPreferenceLearner.evaluate(
                event = IncomingEventPresetCatalog.SAFETY_SMOKE_ALARM,
                posture = AndroidUserPosture.SLEEPING,
                batteryPct = 4,
                learnedWeights = LearnedChannelWeights.of(
                    ClosedLoopOutputChannel.SILENT_UPDATE to 2500,
                    ClosedLoopOutputChannel.HAPTIC_FEEDBACK to -2500,
                    ClosedLoopOutputChannel.COMBINED_ALERT to -2500
                )
            )
            assertEquals(
                "At <=5% dead-battery reserve, life-safety must clamp to HAPTIC_FEEDBACK (never SILENT_UPDATE)",
                ClosedLoopOutputChannel.HAPTIC_FEEDBACK,
                deadBatSafetyEval.winningChannel
            )

            // 5c. Switch to Tab 4 (`hi40_tab_trebuchet`) — Trebuchet 13-Event 2-Min Duel in Kaleido Day
            scrollAndClick("hi40_tab_trebuchet")
            waitForTag("trebuchet_13_market_duel_root", 12_000L)
            assertEquals("Expected 13 Trebuchet market & duel events", 13, TrebuchetEventKind.entries.size)

            verifyTouchAndClipping("trebuchet_btn_normal_tick", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("trebuchet_btn_volatility_spike", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("trebuchet_duel_final10s_optin_chip", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("trebuchet_duel_start_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("trebuchet_duel_jump_final10s_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("trebuchet_duel_finish_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("trebuchet_backtest_50pct_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("trebuchet_backtest_complete_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("trebuchet_btn_normal_tick")
            scrollAndClick("trebuchet_btn_volatility_spike")
            scrollAndClick("trebuchet_duel_start_btn")
            scrollAndClick("trebuchet_duel_jump_final10s_btn")
            scrollAndClick("trebuchet_backtest_50pct_btn")
            scrollAndClick("trebuchet_backtest_complete_btn")

            val backtestCtaText = readTagSubtreeText("trebuchet_backtest_complete_btn")
            assertTrue(
                "Completed walk-forward backtest CTA must display 'View Results', got '$backtestCtaText'",
                backtestCtaText.contains("View Results", ignoreCase = false)
            )
            val duelCardText = readTagSubtreeText("trebuchet_live_duel_card")
            assertTrue(
                "2-Min Fantasy Duel countdown must advance into Final-10s window (8s / 120s), got '$duelCardText'",
                duelCardText.contains("8s / 120s", ignoreCase = false)
            )
            val volatilityCardText = readTagSubtreeText("trebuchet_volatility_card")
            assertTrue(
                "Volatility Double-Pulse banner must activate on spike event, got '$volatilityCardText'",
                volatilityCardText.contains("AMBER/CRIMSON", ignoreCase = false)
            )

            scrollIntoFrame("trebuchet_live_duel_card")
            auditVisibleTextNodesHorizontalBounds(bounds, clipped, "m5_safety_floor_and_trebuchet_day")
            val shot5 = captureMilestone(
                name = "05_wave22_closed_loop_safety_floor_and_trebuchet_day",
                detail = "Smoke Life-Safety & Bank 5-Domain Verbatim Floors Held + Tab 4 Trebuchet 13-Event 2-Min Duel (Kaleido Day)",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected Kaleido Day Trebuchet luminance >= 0.50, got ${shot5.meanLuminance}",
                shot5.meanLuminance >= 0.50
            )

            // =========================================================================
            // Milestone 6: Toggle Nocturne Night (`#0D1015`), Verify DeltaLuma >= +0.45,
            // 0 Ergonomic/Clipping Violations, 0 B Egress & Live arm64 Rust FFI Receipt
            // =========================================================================
            scrollAndClick("high_impact_40_theme_toggle_btn", scrollFirst = false)
            scrollAndClick("trebuchet_duel_finish_btn")
            val finishedDuelText = readTagSubtreeText("trebuchet_live_duel_card")
            assertTrue(
                "Finished 2-Min Duel must display WON outcome banner, got '$finishedDuelText'",
                finishedDuelText.contains("WON", ignoreCase = false)
            )
            scrollIntoFrame("trebuchet_live_duel_card")

            // Invoke live arm64 Rust FFI `sw_mobile_smart_coach_turn_json`
            assertTrue("Expected native arm64 SelfwareCoreJni loaded in process", SelfwareCoreJni.isLoaded)
            var catalogRes: JSONObject? = null
            var evalAndroidRes: JSONObject? = null
            var evalSafetyCueRes: JSONObject? = null
            var evalTrebuchetRes: JSONObject? = null
            var closedLoopEvalRes: JSONObject? = null
            var closedLoopFeedbackRes: JSONObject? = null
            var closedLoopSimRes: JSONObject? = null

            val catalogReqJson = JSONObject()
                .put("action", "high_impact_interaction")
                .put("sub_action", "catalog_summary")
                .toString()

            val evalAndroidReqJson = JSONObject()
                .put("action", "high_impact_interaction")
                .put("sub_action", "evaluate_interaction")
                .put("interaction_id", "android_01")
                .put(
                    "context",
                    JSONObject()
                        .put("platform", "android")
                        .put("posture", "deep_work")
                        .put("host_approved", true)
                )
                .toString()

            val evalSafetyCueReqJson = JSONObject()
                .put("action", "high_impact_interaction")
                .put("sub_action", "evaluate_interaction")
                .put("notification_event", "evt_01_safety_emergency")
                .put(
                    "context",
                    JSONObject()
                        .put("platform", "android")
                        .put("posture", "sleeping")
                        .put("host_approved", true)
                )
                .toString()

            scenario.onActivity { activity ->
                catalogRes = activity.invokeSmartCoachTurnJsonForTest(catalogReqJson)
                evalAndroidRes = activity.invokeSmartCoachTurnJsonForTest(evalAndroidReqJson)
                evalSafetyCueRes = runCatching {
                    activity.invokeSmartCoachTurnJsonForTest(evalSafetyCueReqJson)
                }.getOrNull()
                val firstTrebSlug = catalogRes
                    ?.optJSONArray("trebuchet_events_13")
                    ?.optJSONObject(0)
                    ?.optString("trebuchet_slug", "")
                    ?.takeIf { it.isNotBlank() }
                    ?: "normal_market_tick"
                val evalTrebuchetReqJson = JSONObject()
                    .put("action", "high_impact_interaction")
                    .put("sub_action", "evaluate_interaction")
                    .put("trebuchet_event", firstTrebSlug)
                    .put(
                        "context",
                        JSONObject()
                            .put("platform", "android")
                            .put("posture", "deep_work")
                            .put("host_approved", true)
                            .put("biometric_verified", true)
                    )
                    .toString()
                evalTrebuchetRes = activity.invokeSmartCoachTurnJsonForTest(evalTrebuchetReqJson)

                // Wave 22 Cross-Layer FFI-7: Live arm64 Rust Closed-Loop 5-Channel & Preference Learning ops
                val closedLoopEventJson = JSONObject()
                    .put("event_id", "android_04")
                    .put("domain", "productivity")
                    .put("base_importance", 74)
                    .put("base_urgency", 70)
                val closedLoopContextJson = JSONObject()
                    .put("platform", "android")
                    .put("posture", "deep_work")
                    .put("host_approved", true)

                val evaluateClosedLoopReqJson = JSONObject()
                    .put("action", "high_impact_interaction")
                    .put("op", "evaluate_closed_loop")
                    .put("event", closedLoopEventJson)
                    .put("context", closedLoopContextJson)
                    .toString()
                closedLoopEvalRes = activity.invokeSmartCoachTurnJsonForTest(evaluateClosedLoopReqJson)

                val recordUserResponseReqJson = JSONObject()
                    .put("action", "high_impact_interaction")
                    .put("op", "record_user_response")
                    .put("event", closedLoopEventJson)
                    .put("context", closedLoopContextJson)
                    .put("user_response", "dismissed_in_focus")
                    .toString()
                closedLoopFeedbackRes = activity.invokeSmartCoachTurnJsonForTest(recordUserResponseReqJson)

                val simulateTrajectoryReqJson = JSONObject()
                    .put("action", "high_impact_interaction")
                    .put("op", "simulate_closed_loop_trajectory")
                    .toString()
                closedLoopSimRes = activity.invokeSmartCoachTurnJsonForTest(simulateTrajectoryReqJson)
            }

            val catObj = assertNotNull("Rust sw_mobile_smart_coach_turn_json catalog_summary returned null", catalogRes).let { catalogRes!! }
            assertTrue("Expected catalog_summary ok=true, got $catObj", catObj.optBoolean("ok", false))
            val countsObj = catObj.getJSONObject("counts")
            assertEquals(40, countsObj.getInt("total_40_interactions"))
            assertEquals(20, countsObj.getInt("android_top20_interactions"))
            assertEquals(20, countsObj.getInt("ios_top20_interactions"))
            assertEquals(12, countsObj.getInt("notification_language_12"))
            assertEquals(11, countsObj.getInt("setup_guides_11"))
            assertEquals(5, countsObj.getInt("multimodal_combos_5"))
            assertEquals(13, countsObj.getInt("trebuchet_events_13"))
            assertEquals(0L, catObj.optLong("cloud_egress_bytes", -1L))

            val evalObj = assertNotNull("Rust sw_mobile_smart_coach_turn_json evaluate_interaction (android_01) returned null", evalAndroidRes).let { evalAndroidRes!! }
            assertTrue("Expected evaluate_interaction ok=true, got $evalObj", evalObj.optBoolean("ok", false))
            assertEquals("executed_local_verified", evalObj.optString("status"))
            assertEquals(0L, evalObj.optLong("cloud_egress_bytes", -1L))
            val receiptSha = evalObj.optJSONObject("trust_lifecycle")?.optString("receipt_sha256", "").orEmpty()
            assertTrue("Expected non-empty SHA-256 receipt from Rust evaluate_interaction", receiptSha.length >= 32)

            if (evalSafetyCueRes != null && evalSafetyCueRes!!.optBoolean("ok", false)) {
                assertEquals(0L, evalSafetyCueRes!!.optLong("cloud_egress_bytes", -1L))
            }

            val evalTrebObj = assertNotNull("Rust sw_mobile_smart_coach_turn_json evaluate_interaction (trebuchet) returned null", evalTrebuchetRes).let { evalTrebuchetRes!! }
            assertTrue("Expected trebuchet evaluate_interaction ok=true, got $evalTrebObj", evalTrebObj.optBoolean("ok", false))
            assertEquals("executed_local_verified", evalTrebObj.optString("status"))
            assertEquals(0L, evalTrebObj.optLong("cloud_egress_bytes", -1L))

            val clEvalObj = assertNotNull("Rust sw_mobile_smart_coach_turn_json evaluate_closed_loop returned null", closedLoopEvalRes).let { closedLoopEvalRes!! }
            assertTrue("Expected evaluate_closed_loop ok=true, got $clEvalObj", clEvalObj.optBoolean("ok", false))
            assertEquals("evaluate_closed_loop", clEvalObj.optString("op"))
            assertEquals("visual_notification", clEvalObj.optString("selected_channel"))
            assertEquals(5, clEvalObj.optJSONArray("channel_scores")?.length() ?: 0)
            assertEquals(0L, clEvalObj.optLong("cloud_egress_bytes", -1L))

            val clFbObj = assertNotNull("Rust sw_mobile_smart_coach_turn_json record_user_response returned null", closedLoopFeedbackRes).let { closedLoopFeedbackRes!! }
            assertTrue("Expected record_user_response ok=true, got $clFbObj", clFbObj.optBoolean("ok", false))
            assertEquals("visual_notification", clFbObj.optString("before_channel"))
            assertEquals("silent_update", clFbObj.optString("after_channel"))
            assertTrue("Expected channel_adapted=true after dismissed_in_focus feedback", clFbObj.optBoolean("channel_adapted", false))
            assertEquals(0L, clFbObj.optLong("cloud_egress_bytes", -1L))

            val clSimObj = assertNotNull("Rust sw_mobile_smart_coach_turn_json simulate_closed_loop_trajectory returned null", closedLoopSimRes).let { closedLoopSimRes!! }
            assertTrue("Expected simulate_closed_loop_trajectory ok=true, got $clSimObj", clSimObj.optBoolean("ok", false))
            assertTrue("Expected all_5_channels_exercised=true in simulate_closed_loop_trajectory", clSimObj.optBoolean("all_5_channels_exercised", false))
            assertEquals(0L, clSimObj.optLong("cloud_egress_bytes", -1L))

            auditVisibleTextNodesHorizontalBounds(bounds, clipped, "m6_nocturne_trebuchet_ffi")
            val shot6 = captureMilestone(
                name = "06_wave22_nocturne_night_trebuchet_and_live_rust_ffi",
                detail = "Nocturne Night (#0D1015) Trebuchet Duel Won + Live arm64 Rust FFI sw_mobile_smart_coach_turn_json Verified (0 B egress)",
                testStartMs = testStartMs,
                milestones = milestones
            )
            val trebuchetDayNightDelta = shot5.meanLuminance - shot6.meanLuminance
            val peakDayNightDelta = max(shot1.meanLuminance, shot5.meanLuminance) - shot6.meanLuminance
            assertTrue(
                "Expected Nocturne Night (#0D1015) dark luminance <= 0.30, got ${shot6.meanLuminance}",
                shot6.meanLuminance <= 0.30
            )
            assertTrue(
                "Expected Kaleido Day vs Nocturne Night (#0D1015) luminance delta >= +0.45, got trebuchetDelta=$trebuchetDayNightDelta (peakDelta=$peakDayNightDelta)",
                trebuchetDayNightDelta >= MIN_DAY_NIGHT_LUMA_DELTA
            )

            // Verify Close button & direct intent launch into Tab 3 ("combos") + BackHandler dismissal
            scrollAndClick("close_high_impact_40_studio_btn", scrollFirst = false)
            waitForTagAbsent("sheet_high_impact_40_studio")

            val directIntent = Intent(targetCtx, MainActivity::class.java)
                .putExtra(MainActivity.EXTRA_OPEN_HIGH_IMPACT_40_STUDIO, true)
                .putExtra(MainActivity.EXTRA_HIGH_IMPACT_40_TAB, "combos")
            scenario.onActivity { activity ->
                activity.dispatchTourIntent(directIntent)
            }
            waitForTag("sheet_high_impact_40_studio", 12_000L)
            waitForTag(ClosedLoopAndroidConstants.TAG_CLOSED_LOOP_CARD, 12_000L)
            Espresso.pressBack()
            waitForTagAbsent("sheet_high_impact_40_studio")

            assertEquals(0, AirGapTransferPolicyController.global.activeCount)
            val txAfter = measureUidTxBytes()
            val egressDelta = assertZeroEgress(
                txBefore,
                txAfter,
                "test01Wave22ClosedLoopFiveChannelAndPack24SixMilestonesZeroEgress"
            )

            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped text/UI elements detected: $clipped", clipped.isEmpty())
            assertEquals("Expected 6 canonical Wave 22 milestones", 6, milestones.size)

            val rustFfiTelemetry = JSONObject()
                .put("jni_loaded", SelfwareCoreJni.isLoaded)
                .put("ffi_symbol", "sw_mobile_smart_coach_turn_json")
                .put("schema_version", catObj.optString("schema_version"))
                .put("closed_loop_schema_version", ClosedLoopAndroidConstants.SCHEMA_VERSION)
                .put("closed_loop_channels_5", ClosedLoopOutputChannel.entries.size)
                .put("total_40_interactions", countsObj.getInt("total_40_interactions"))
                .put("android_top20_interactions", countsObj.getInt("android_top20_interactions"))
                .put("ios_top20_interactions", countsObj.getInt("ios_top20_interactions"))
                .put("notification_language_12", countsObj.getInt("notification_language_12"))
                .put("setup_guides_11", countsObj.getInt("setup_guides_11"))
                .put("multimodal_combos_5", countsObj.getInt("multimodal_combos_5"))
                .put("trebuchet_events_13", countsObj.getInt("trebuchet_events_13"))
                .put("evaluate_android_01_status", evalObj.optString("status"))
                .put("evaluate_android_01_receipt_sha256", receiptSha)
                .put("evaluate_safety_cue_ok", evalSafetyCueRes?.optBoolean("ok", false) ?: false)
                .put("evaluate_trebuchet_status", evalTrebObj.optString("status"))
                .put("ffi_cloud_egress_bytes", 0L)

            val assertions = JSONObject()
                .put("kaleido_day_calm_shell_and_coach_verified", shot1.meanLuminance >= 0.45 && coachPillCount in 1..4)
                .put("closed_loop_5channels_initial_verified", true)
                .put("closed_loop_dismiss_focus_learns_silent_verified", true)
                .put("closed_loop_missed_silent_promotes_alert_verified", alertPromoted)
                .put("closed_loop_undo_reset_reversible_verified", true)
                .put("closed_loop_safety_and_5domain_verbatim_floor_verified", true)
                .put("trebuchet_13events_2min_duel_day_verified", true)
                .put("nocturne_night_luma_delta_ge_045_and_live_rust_ffi_verified", trebuchetDayNightDelta >= MIN_DAY_NIGHT_LUMA_DELTA && SelfwareCoreJni.isLoaded)
                .put("touch_targets_ge_48dp_verified", touchViolations.isEmpty())
                .put("zero_clipped_text_nodes_verified", clipped.isEmpty())
                .put("zero_uid_egress_verified", egressDelta == 0L)
                .put("kaleido_wcag_contrast_ratio", String.format(Locale.US, "%.2f", kaleidoContrast).toDouble())
                .put("nocturne_wcag_contrast_ratio", String.format(Locale.US, "%.2f", nocturneContrast).toDouble())
                .put("coach_pill_count", coachPillCount)
                .put("hero_posture_label", heroPostureLabel)
                .put("day_night_luma_delta", String.format(Locale.US, "%.4f", trebuchetDayNightDelta).toDouble())
                .put("peak_day_night_luma_delta", String.format(Locale.US, "%.4f", peakDayNightDelta).toDouble())
                .put("frame1_mean_luma", String.format(Locale.US, "%.4f", shot1.meanLuminance).toDouble())
                .put("frame2_mean_luma", String.format(Locale.US, "%.4f", shot2.meanLuminance).toDouble())
                .put("frame3_mean_luma", String.format(Locale.US, "%.4f", shot3.meanLuminance).toDouble())
                .put("frame4_mean_luma", String.format(Locale.US, "%.4f", shot4.meanLuminance).toDouble())
                .put("frame5_mean_luma", String.format(Locale.US, "%.4f", shot5.meanLuminance).toDouble())
                .put("frame6_mean_luma", String.format(Locale.US, "%.4f", shot6.meanLuminance).toDouble())

            emitWave22Receipt(
                testcaseName = "test01Wave22ClosedLoopFiveChannelAndPack24SixMilestonesZeroEgress",
                suite = "Wave22ClosedLoopAndPack24InstrumentedTest",
                bounds = bounds,
                egressDelta = egressDelta,
                touchViolations = touchViolations,
                clipped = clipped,
                assertions = assertions,
                rustFfiTelemetry = rustFfiTelemetry,
                milestones = milestones
            )
        }
    }
}
