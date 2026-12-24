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
 * BrowserStack Wave 16 Live Real-Device Verification & Visual Screenshot Suite (Android):
 * Sovereign LAN P2P Mesh & Cross-Device Micro-Apps Studio (`SovereignLanMeshStudioKit`).
 *
 * Exercises 6 canonical interactive scenarios and captures 6 named crisp milestones across
 * physical Android phones (`Google Pixel 9 Pro`) and wide `>= 600dp` 2-column Tablet Folio Spread
 * tablets (`Samsung Galaxy Tab A9 Plus`) with strict `0 B` cloud/WAN egress:
 *   01. `01_mesh_pq_sas_pairing_day`
 *   02. `02_mesh_public_wan_blocked_day`
 *   03. `03_mesh_airlock_drop_quarantine_night`
 *   04. `04_mesh_duo_folio_crdt_board_night`
 *   05. `05_mesh_silicon_booster_42ms_fallback_day`
 *   06. `06_mesh_airgap_zero_egress_ledger_verified`
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class Wave16SovereignLanMeshInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave16SovereignLanMesh"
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
        // Settle 1350ms before capture and 550ms after capture so BrowserStack video has a 1.9s stationary plateau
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
            "Wave 16 milestone '$name' appears blank (mean=$meanY, std=$stdY)",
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
            "SELFWARE_WAVE16_MILESTONE:$name t=${elapsedSec}s meanLum=${String.format(Locale.US, "%.4f", meanY)} stdLum=${String.format(Locale.US, "%.4f", stdY)} $detail"
        )
        return ShotStats(name, meanY, stdY, bitmap.width, bitmap.height)
    }

    private fun emitWave16Receipt(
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
            .put("wave", "wave16_sovereign_lan_mesh")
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
        Log.i(LOG_TAG, "SELFWARE_WAVE16_RECEIPT:$receipt")
    }

    @Test
    fun test01Wave16SovereignLanMeshSixFramesZeroEgress() {
        val testStartMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val context = InstrumentationRegistry.getInstrumentation().targetContext

        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_SOVEREIGN_LAN_MESH, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag("sovereign_lan_mesh_studio_sheet")
            waitForTag("mesh_pq_attestation_card")
            waitForTag("mesh_wan_egress_guard_card")
            composeRule.waitForIdle()
            SystemClock.sleep(800L)

            val bounds = readDisplayBounds(scenario)
            val isTabletWidth = bounds.screenWidthDp >= 600

            verifyTouchAndClipping("mesh_studio_close_btn", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("mesh_studio_day_night_toggle", bounds.decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("mesh_tab_pq_pairing", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("mesh_tab_airlock_drop", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("mesh_tab_duo_crdt", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("mesh_tab_silicon_booster", bounds.decorWidthDp, touchViolations, clipped)

            scrollIntoFrame("mesh_pq_attestation_card")
            val pqCardRect = composeRule
                .onNodeWithTag("mesh_pq_attestation_card", useUnmergedTree = true)
                .getUnclippedBoundsInRoot()
            val wanBtnRect = verifyTouchAndClipping(
                "mesh_btn_simulate_wan_block",
                bounds.decorWidthDp,
                touchViolations,
                clipped
            )
            val wanCardRect = composeRule
                .onNodeWithTag("mesh_wan_egress_guard_card", useUnmergedTree = true)
                .getUnclippedBoundsInRoot()

            val tabletSpreadDetected =
                wanCardRect.left > pqCardRect.left + 120.dp || wanBtnRect.left > pqCardRect.left + 120.dp
            if (isTabletWidth) {
                assertTrue(
                    "Expected >=600dp 2-column Tablet Folio Spread in Sovereign LAN Mesh Studio, got pqCard=$pqCardRect wanCard=$wanCardRect wanBtn=$wanBtnRect",
                    tabletSpreadDetected
                )
            }

            // 1. 01_mesh_pq_sas_pairing_day: Verify ML-KEM-768 + ML-DSA-65 mutual pairing (192.168.12.14 <-> 192.168.12.21) & 6-word horological SAS seal
            waitUntilTagTextContains("mesh_pq_attestation_card", "SUITE: ML-KEM-768 + ML-DSA-65")
            waitUntilTagTextContains("mesh_pq_attestation_card", "192.168.12.14")
            waitUntilTagTextContains("mesh_pq_attestation_card", "192.168.12.21")
            waitUntilTagTextContains(
                "mesh_pq_attestation_card",
                "ASTROLABE · VELLUM · CHRONO · BRASS · PINION · QUARTZ"
            )
            waitUntilTagTextContains(
                "mesh_wan_egress_guard_card",
                "LAN BOUNDARY ARMED · RFC1918 ONLY · 0 B WAN EGRESS"
            )

            scrollIntoFrame("mesh_tab_pq_pairing")
            scrollIntoFrame("mesh_pq_attestation_card")
            val dayPqShot = captureMilestone(
                name = "01_mesh_pq_sas_pairing_day",
                detail = "Kaleido Archival Day (#F4EFE4): ML-KEM-768 + ML-DSA-65 mutual pairing (192.168.12.14 <-> 192.168.12.21) & 6-word horological SAS seal",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 2. 02_mesh_public_wan_blocked_day: Tap mesh_btn_simulate_wan_block -> 8.8.8.8 clamped fail-closed (0 B egress)
            scrollAndClick("mesh_btn_simulate_wan_block")
            waitUntilTagTextContains(
                "mesh_wan_egress_guard_card",
                "DENIED · PUBLIC WAN FORBIDDEN · 0 B EGRESS"
            )
            waitUntilTagTextContains(
                "mesh_wan_egress_guard_card",
                "TESTED TARGET: 8.8.8.8 · WAN EGRESS: 0 B"
            )
            waitUntilTagTextContains("mesh_wan_egress_guard_card", "BLOCKED PROBES: 1")

            scrollIntoFrame("mesh_btn_simulate_wan_block")
            captureMilestone(
                name = "02_mesh_public_wan_blocked_day",
                detail = "Public WAN probe 8.8.8.8 clamped fail-closed: DENIED · PUBLIC WAN FORBIDDEN · 0 B EGRESS",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 3. 03_mesh_airlock_drop_quarantine_night: Toggle Nocturne Intaglio Night (#101210), open Tab II Airlock Drop, verify Simplex quarantine & accept sanitized drop
            scrollAndClick("mesh_studio_day_night_toggle", scrollFirst = false)
            scrollAndClick("mesh_tab_airlock_drop")
            waitForTag("mesh_airlock_quarantine_card")
            waitForTag("mesh_universal_clipboard_ledger_card")
            verifyTouchAndClipping("mesh_btn_accept_sanitized_drop", bounds.decorWidthDp, touchViolations, clipped)
            verifyTouchAndClipping("mesh_btn_burn_drop", bounds.decorWidthDp, touchViolations, clipped)

            waitUntilTagTextContains("mesh_airlock_quarantine_card", "<UNTRUSTED_LAN_PEER_PAYLOAD>")
            waitUntilTagTextContains("mesh_airlock_quarantine_card", "READ-ONLY PREVIEW · TOOLS DISARMED")
            waitUntilTagTextContains("mesh_airlock_quarantine_card", "TOOLS ARMED FOR PEER PAYLOAD: false")

            scrollAndClick("mesh_btn_accept_sanitized_drop")
            waitUntilTagTextContains(
                "mesh_airlock_quarantine_card",
                "SANITIZED PLAIN-TEXT ACCEPTED · TOOLS DISARMED · 0 B WAN"
            )
            waitUntilTagTextContains(
                "mesh_universal_clipboard_ledger_card",
                "Family camp packing note (UTF-8 plain text · 0 executable directives · 0 B WAN)"
            )
            waitUntilTagTextContains("mesh_universal_clipboard_ledger_card", "SANITIZED ACCEPTED: 1")

            scrollIntoFrame("mesh_btn_accept_sanitized_drop")
            val nightAirlockShot = captureMilestone(
                name = "03_mesh_airlock_drop_quarantine_night",
                detail = "Nocturne Intaglio Night (#101210): <UNTRUSTED_LAN_PEER_PAYLOAD> Simplex quarantine (TOOLS DISARMED) -> sanitized plain-text drop accepted",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Day (#F4EFE4) vs Night (#101210) luminance drop, got day=${dayPqShot.meanLuminance} night=${nightAirlockShot.meanLuminance}",
                dayPqShot.meanLuminance > nightAirlockShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 4. 04_mesh_duo_folio_crdt_board_night: Switch to Tab III Duo & CRDT in Nocturne Night, verify topology + L3_BURNABLE (0 B) & merge CRDT delta
            scrollAndClick("mesh_tab_duo_crdt")
            waitForTag("mesh_duo_folio_companion_card")
            waitForTag("mesh_family_crdt_board_card")
            verifyTouchAndClipping("mesh_btn_merge_crdt_delta", bounds.decorWidthDp, touchViolations, clipped)

            waitUntilTagTextContains(
                "mesh_duo_folio_companion_card",
                "Phone 1-Thumb Palette <-> 13\" Folio Canvas"
            )
            waitUntilTagTextContains(
                "mesh_duo_folio_companion_card",
                "L3_BURNABLE NON-REPLICATED (0 B)"
            )
            waitUntilTagTextContains("mesh_duo_folio_companion_card", "LayoutLock PROTECTED")
            waitUntilTagTextContains("mesh_family_crdt_board_card", "HLC t=1765865400.004")

            scrollAndClick("mesh_btn_merge_crdt_delta")
            waitUntilTagTextContains("mesh_family_crdt_board_card", "ACTIVE HLC t=1765865400.005")
            waitUntilTagTextContains("mesh_family_crdt_board_card", "3/3 SYNCED · Δ=1")
            waitUntilTagTextContains("mesh_duo_folio_companion_card", "L3_BURNABLE=0 B")

            scrollIntoFrame("mesh_btn_merge_crdt_delta")
            val nightCrdtShot = captureMilestone(
                name = "04_mesh_duo_folio_crdt_board_night",
                detail = "Nocturne Intaglio Night: Duo Folio Companion (Phone 1-Thumb Palette <-> 13\" Folio Canvas), L3_BURNABLE NON-REPLICATED (0 B), HLC CRDT merged -> t=1765865400.005",
                testStartMs = testStartMs,
                milestones = milestones
            )

            // 5. 05_mesh_silicon_booster_42ms_fallback_day: Toggle back to Kaleido Archival Day, open Tab IV Silicon Boost, verify 9.4 -> 39.8 tok/s & simulate Wi-Fi drop (42 ms < 150 ms fallback)
            scrollAndClick("mesh_studio_day_night_toggle", scrollFirst = false)
            scrollAndClick("mesh_tab_silicon_booster")
            waitForTag("mesh_silicon_booster_telemetry_card")
            waitForTag("mesh_silicon_fallback_guard_card")
            verifyTouchAndClipping("mesh_btn_simulate_wifi_drop", bounds.decorWidthDp, touchViolations, clipped)

            waitUntilTagTextContains("mesh_silicon_booster_telemetry_card", "Ouro-1.4B L=4 (9.4 -> 39.8 tok/s)")
            waitUntilTagTextContains("mesh_silicon_booster_telemetry_card", "DH2 gsq_q4_0")
            waitUntilTagTextContains("mesh_silicon_booster_telemetry_card", "swpass-v1")
            waitUntilTagTextContains("mesh_silicon_fallback_guard_card", "42 ms < 150 ms")

            scrollAndClick("mesh_btn_simulate_wifi_drop")
            waitUntilTagTextContains(
                "mesh_silicon_fallback_guard_card",
                "WIFI DROP -> 42 ms (<150 ms) ZERO-LOSS LOCAL FALLBACK"
            )
            waitUntilTagTextContains(
                "mesh_silicon_fallback_guard_card",
                "ACTIVE ENGINE: FunctionGemma-270M + 21-LoRA Safe-Soup"
            )
            waitUntilTagTextContains("mesh_silicon_fallback_guard_card", "DROPPED TOKENS: 0")
            waitUntilTagTextContains("mesh_silicon_fallback_guard_card", "FAILOVERS: 1")

            scrollIntoFrame("mesh_btn_simulate_wifi_drop")
            val dayBoosterShot = captureMilestone(
                name = "05_mesh_silicon_booster_42ms_fallback_day",
                detail = "Kaleido Archival Day (#F4EFE4): Paired Silicon Booster (9.4 -> 39.8 tok/s Ouro-1.4B L=4, DH2 gsq_q4_0, swpass-v1) & 42 ms < 150 ms zero-loss local fallback to FunctionGemma-270M",
                testStartMs = testStartMs,
                milestones = milestones
            )
            assertTrue(
                "Expected clear Night (#101210) -> Day (#F4EFE4) luminance rise, got night=${nightCrdtShot.meanLuminance} day=${dayBoosterShot.meanLuminance}",
                dayBoosterShot.meanLuminance > nightCrdtShot.meanLuminance + MIN_DAY_NIGHT_LUMA_DELTA
            )

            // 6. 06_mesh_airgap_zero_egress_ledger_verified: Dismiss studio & verify root Sovereign Air-Gap PrivacyLedger + TrafficStats TX delta == 0 B
            scrollAndClick("mesh_studio_close_btn", scrollFirst = false)
            waitForTagAbsent("sovereign_lan_mesh_studio_sheet")
            waitUntilRootTextContains("AIR-GAP · 0 B CLOUD")

            val egressDelta = assertZeroEgress(
                txBefore,
                measureUidTxBytes(),
                "test01Wave16SovereignLanMeshSixFramesZeroEgress"
            )
            captureMilestone(
                name = "06_mesh_airgap_zero_egress_ledger_verified",
                detail = "Studio dismissed -> Root Sovereign Air-Gap PrivacyLedger (AIR-GAP · 0 B CLOUD) & TrafficStats UID TX delta=${egressDelta} B",
                testStartMs = testStartMs,
                milestones = milestones
            )

            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val assertions = JSONObject()
                .put("mesh_pq_sas_pairing_day_verified", true)
                .put("mesh_public_wan_blocked_day_verified", true)
                .put("mesh_airlock_drop_quarantine_night_verified", true)
                .put("mesh_duo_folio_crdt_board_night_verified", true)
                .put("mesh_silicon_booster_42ms_fallback_day_verified", true)
                .put("mesh_airgap_zero_egress_ledger_verified", egressDelta == 0L)

            emitWave16Receipt(
                testcaseName = "test01Wave16SovereignLanMeshSixFramesZeroEgress",
                suite = "wave16_sovereign_lan_mesh_android",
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
