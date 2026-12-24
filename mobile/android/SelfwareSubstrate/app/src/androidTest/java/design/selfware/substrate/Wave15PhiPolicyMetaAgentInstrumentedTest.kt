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
 * BrowserStack Wave 15 Live Real-Device Verification & Visual Screenshot Suite (Android):
 * Sovereign Phi Policy Meta-Agent (`Phi-Meta`) & Lean #35 Simplex Governor HUD.
 *
 * Exercises 6 canonical interactive scenarios and captures 6 named crisp milestones across
 * physical Android phones (`Google Pixel 9 Pro`) and wide `>= 600dp` 2-column Tablet Folio Spread
 * tablets (`Samsung Galaxy Tab A9 Plus`) with strict `0 B` cloud egress:
 *   01. `01_phi_voc_tier_escalation_day`
 *   02. `02_phi_simplex_taint_clamp_day`
 *   03. `03_phi_18lora_subspace_router_night`
 *   04. `04_phi_portfolio_splice_and_hibernate_night`
 *   05. `05_phi_16kib_bandit_and_focus_lock_day`
 *   06. `06_phi_airgap_zero_egress_ledger_verified`
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class Wave15PhiPolicyMetaAgentInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave15PhiPolicyMetaAgent"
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

    private fun waitUntilRootTextContains(
        expectedSubstring: String,
        timeoutMs: Long = 12_000L
    ) {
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

    private fun captureMilestone(
        name: String,
        detail: String,
        testStartMs: Long,
        milestones: MutableList<JSONObject>
    ): ShotStats {
        composeRule.waitForIdle()
        // Settle 1350ms before capture and 550ms after capture so BrowserStack video has a 1.9s crisp plateau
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
            "Wave 15 milestone '$name' appears blank (mean=$meanY, std=$stdY)",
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
            "SELFWARE_WAVE15_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail"
        )
        return ShotStats(name, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun emitWave15Receipt(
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
            .put("wave", "wave15_phi_policy_meta_agent")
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
        Log.i(LOG_TAG, "SELFWARE_WAVE15_RECEIPT:$receipt")
    }

    @Test
    fun test01Wave15PhiPolicyMetaAgentSixFramesZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val context = InstrumentationRegistry.getInstrumentation().targetContext

        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_PHI_META_AGENT, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag("phi_meta_studio_sheet")
            waitForTag("phi_voc_tier_card")
            waitForTag("phi_voc_cycle_workload_btn")
            composeRule.waitForIdle()
            SystemClock.sleep(800L)

            val bounds = readDisplayBounds(scenario)
            val isTabletWidth = bounds.screenWidthDp >= 600

            verifyTouchAndClipping("phi_meta_close_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("phi_meta_edition_toggle_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("phi_meta_tab_voc_simplex_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("phi_meta_tab_lora_subspace_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("phi_meta_tab_portfolio_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("phi_meta_tab_bandit_trust_btn", bounds.decorWidthDp, touchViolations, clipped)

            val vocBtnRect = verifyTouchAndClipping("phi_voc_cycle_workload_btn", bounds.decorWidthDp, touchViolations, clipped)
            val taintBtnRect = verifyTouchAndClipping("phi_simplex_inject_taint_btn", bounds.decorWidthDp, touchViolations, clipped)

            val tabletSpreadDetected = taintBtnRect.left > vocBtnRect.left + 120.dp
            if (isTabletWidth) {
                assertTrue(
                    "Expected >=600dp 2-column Tablet Folio Spread in Phi Policy Meta-Agent Studio, got vocBtn=$vocBtnRect taintBtn=$taintBtnRect",
                    tabletSpreadDetected
                )
            }

            // Verify initial 0-token z_ctx in S^127 (<100 us) Tier-0 JEPA reflex state before stepping escalation
            waitUntilTagTextContains("phi_voc_tier_card", "z_ctx ∈ S^127")
            waitUntilTagTextContains("phi_voc_tier_card", "0 TOK")
            waitUntilTagTextContains("phi_voc_tier_card", "ACTIVE TIER: TIER-0 JEPA 0-TOKEN")

            // 1. 01_phi_voc_tier_escalation_day: Step z_ctx in S^127 (<100 us, 0 tokens -> VoC Tier-1 escalation) in Kaleido Archival Day (#F4EFE4)
            scrollAndClick("phi_voc_cycle_workload_btn")
            waitUntilTagTextContains("phi_voc_tier_card", "ACTIVE TIER: TIER-1 FG-270M")
            waitUntilTagTextContains("phi_voc_tier_card", "< 100 µs")
            waitUntilTagTextContains("phi_voc_tier_card", "Multi-Tool Router")

            scrollIntoFrame("phi_meta_tab_voc_simplex_btn")
            scrollIntoFrame("phi_voc_cycle_workload_btn")
            val dayVocShot = captureMilestone(
                name = "01_phi_voc_tier_escalation_day",
                detail = "VoC Compute Escalation Ladder stepped z_ctx in S^127 (<100 us, 0-token Tier-0 -> Tier-1 FG-270M) in Kaleido Archival Day (#F4EFE4)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 2. 02_phi_simplex_taint_clamp_day: Simulate <UNTRUSTED_OCR_TEXT> and <UNTRUSTED_AUDIO_TRANSCRIPT> taint -> Lean #35 Simplex clamp
            scrollAndClick("phi_simplex_inject_taint_btn")
            waitUntilTagTextContains("phi_simplex_shield_card", "<UNTRUSTED_OCR_TEXT>")
            waitUntilTagTextContains("phi_simplex_shield_card", "READ-ONLY DRAFT · TOOLS DISABLED · 0 B EGRESS")

            scrollAndClick("phi_simplex_inject_taint_btn")
            waitUntilTagTextContains("phi_simplex_shield_card", "<UNTRUSTED_AUDIO_TRANSCRIPT>")
            waitUntilTagTextContains("phi_simplex_shield_card", "READ-ONLY DRAFT · TOOLS DISABLED · 0 B EGRESS")

            scrollIntoFrame("phi_simplex_inject_taint_btn")
            captureMilestone(
                name = "02_phi_simplex_taint_clamp_day",
                detail = "Lean #35 Simplex Shield clamping <UNTRUSTED_OCR_TEXT>/<UNTRUSTED_AUDIO_TRANSCRIPT> to READ-ONLY DRAFT · TOOLS DISABLED · 0 B EGRESS",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 3. 03_phi_18lora_subspace_router_night: Toggle Nocturne Intaglio Night (#101210), open Tab 2 18-LoRA Router, reproject subspace
            scrollAndClick("phi_meta_edition_toggle_btn", scrollFirst = false)
            scrollAndClick("phi_meta_tab_lora_subspace_btn")
            waitForTag("phi_lora_subspace_card")
            waitForTag("phi_lora_orthogonality_card")
            verifyTouchAndClipping("phi_lora_reproject_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("phi_lora_reproject_btn")
            waitUntilTagTextContains("phi_lora_subspace_card", "Intent #2 · Frontier Sensor Lab + Kinetic Wait-Screen")
            waitUntilTagTextContains("phi_lora_subspace_card", "Σ=1000‰")
            waitUntilTagTextContains("phi_lora_orthogonality_card", "b08 Safety Vaccine 98.42% >= 97.0% ORTHOGONAL")

            scrollIntoFrame("phi_lora_orthogonality_card")
            val nightLoraShot = captureMilestone(
                name = "03_phi_18lora_subspace_router_night",
                detail = "Nocturne Intaglio Night (#101210): 18-LoRA Grassmannian 20-tick vernier projection & b08 Safety Vaccine 98.42% >= 97.0% ORTHOGONAL seal",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Day (#F4EFE4) vs Night (#101210) luminance drop, got day=${dayVocShot.meanLuminance} night=${nightLoraShot.meanLuminance}",
                dayVocShot.meanLuminance > nightLoraShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 4. 04_phi_portfolio_splice_and_hibernate_night: Tab 3 Multi-App Portfolio Governor — Gear-3 Splice & AES-256-GCM Zero-Loss Hibernate
            scrollAndClick("phi_meta_tab_portfolio_btn")
            waitForTag("phi_portfolio_governor_card")
            waitForTag("phi_portfolio_hibernate_card")
            verifyTouchAndClipping("phi_portfolio_splice_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("phi_portfolio_hibernate_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("phi_portfolio_splice_btn")
            waitUntilTagTextContains("phi_portfolio_governor_card", "Things 3 Magic-Plus (+) × Timeblock Ribbon")
            waitUntilTagTextContains("phi_portfolio_governor_card", "GEAR-3 PREVIEW ACTIVE")

            scrollAndClick("phi_portfolio_hibernate_btn")
            waitUntilTagTextContains("phi_portfolio_hibernate_card", "HIBERNATED · AES-256-GCM snapshots/v4.enc SEALED")
            waitUntilTagTextContains("phi_portfolio_hibernate_card", "0 SILENT DELETES")

            scrollIntoFrame("phi_portfolio_hibernate_btn")
            val nightPortfolioShot = captureMilestone(
                name = "04_phi_portfolio_splice_and_hibernate_night",
                detail = "Nocturne Intaglio Night: Gear-3 Magic-Plus x Timeblock Ribbon splice & AES-256-GCM snapshots/v4.enc zero-loss hibernation (Rule 2)",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 5. 05_phi_16kib_bandit_and_focus_lock_day: Toggle Kaleido Archival Day (#F4EFE4), Tab 4 <16 KiB Bandit + <=75 dBA Focus Lock
            scrollAndClick("phi_meta_edition_toggle_btn", scrollFirst = false)
            scrollAndClick("phi_meta_tab_bandit_trust_btn")
            waitForTag("phi_bandit_trust_card")
            waitForTag("phi_attention_sovereignty_card")
            verifyTouchAndClipping("phi_bandit_accept_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("phi_bandit_undo_btn", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("phi_focus_shield_toggle_btn", bounds.decorWidthDp, touchViolations, clipped)

            scrollAndClick("phi_bandit_accept_btn")
            waitUntilTagTextContains("phi_bandit_trust_card", "12.00 KiB < 16 KiB · 0 B EGRESS")
            waitUntilTagTextContains("phi_bandit_trust_card", "TRUST CAPITAL: 73/100")

            scrollAndClick("phi_focus_shield_toggle_btn")
            waitUntilTagTextContains("phi_attention_sovereignty_card", "FOCUS LOCK ACTIVE · 68.0 dBA <= 75.0 dBA MASKER · 0 POPUPS · QuietPhiOrbHint36")
            waitUntilTagTextContains("phi_attention_sovereignty_card", "POPUPS: 0")

            scrollIntoFrame("phi_focus_shield_toggle_btn")
            val dayBanditShot = captureMilestone(
                name = "05_phi_16kib_bandit_and_focus_lock_day",
                detail = "Kaleido Archival Day (#F4EFE4): <16 KiB LinUCB Bandit (73/100 trust, 0 B egress) + <=75 dBA Focus Lock (0 popups)",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Night (#101210) -> Day (#F4EFE4) luminance rise, got night=${nightPortfolioShot.meanLuminance} day=${dayBanditShot.meanLuminance}",
                dayBanditShot.meanLuminance > nightPortfolioShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 6. 06_phi_airgap_zero_egress_ledger_verified: Dismiss studio & verify root Sovereign Air-Gap ledger + TrafficStats TX delta == 0 B
            scrollAndClick("phi_meta_close_btn", scrollFirst = false)
            waitForTagAbsent("phi_meta_studio_sheet")
            waitUntilRootTextContains("AIR-GAP · 0 B CLOUD")

            val egressDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "test01Wave15PhiPolicyMetaAgentSixFramesZeroEgress")
            captureMilestone(
                name = "06_phi_airgap_zero_egress_ledger_verified",
                detail = "Studio dismissed -> Root Sovereign Air-Gap PrivacyLedger (AIR-GAP · 0 B CLOUD) & TrafficStats UID TX delta=${egressDelta} B",
                testStartMs = testStartMs,
                milestones = milestones
            )

            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val assertions = JSONObject()
                .put("phi_voc_tier_escalation_day_verified", true)
                .put("phi_simplex_taint_clamp_day_verified", true)
                .put("phi_18lora_subspace_router_night_verified", true)
                .put("phi_portfolio_splice_and_hibernate_night_verified", true)
                .put("phi_16kib_bandit_and_focus_lock_day_verified", true)
                .put("phi_airgap_zero_egress_ledger_verified", egressDelta == 0L)

            emitWave15Receipt(
                testcaseName = "test01Wave15PhiPolicyMetaAgentSixFramesZeroEgress",
                suite = "wave15_phi_policy_meta_agent_android",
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
