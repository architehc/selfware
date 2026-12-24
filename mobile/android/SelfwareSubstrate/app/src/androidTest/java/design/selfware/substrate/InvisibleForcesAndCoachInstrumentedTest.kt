package design.selfware.substrate

import android.content.Intent
import android.graphics.Rect
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.util.Log
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.InvisibleForcesConstants
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.util.Locale

@RunWith(AndroidJUnit4::class)
class InvisibleForcesAndCoachInstrumentedTest {

    companion object {
        private const val LOG_TAG = "InvisibleForcesCoachTest"
    }

    @get:Rule
    val composeRule = createEmptyComposeRule()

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

    private fun waitUntilTextContains(
        tag: String,
        expectedSubstring: String,
        timeoutMs: Long = 10_000L,
        scrollFirst: Boolean = true
    ) {
        waitForTag(tag, timeoutMs)
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                val nodes = composeRule.onAllNodesWithTag(tag, useUnmergedTree = false)
                    .fetchSemanticsNodes()
                nodes.any { node ->
                    val texts = buildString {
                        if (SemanticsProperties.Text in node.config) {
                            node.config[SemanticsProperties.Text]
                                .forEach { append(it.text).append(' ') }
                        }
                        if (SemanticsProperties.EditableText in node.config) {
                            append(node.config[SemanticsProperties.EditableText].text)
                        }
                    }
                    texts.contains(expectedSubstring, ignoreCase = false)
                }
            }.getOrDefault(false)
        }
        val node = composeRule.onNodeWithTag(tag)
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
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
            .assertTextContains(expectedSubstring, substring = true)
    }

    private fun assertScrollableDisplayed(tag: String) {
        waitForTag(tag)
        val node = composeRule.onNodeWithTag(tag)
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            runCatching {
                runCatching { node.performScrollTo() }
                node.assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        runCatching { node.performScrollTo() }
        composeRule.waitForIdle()
        node.assertIsDisplayed()
    }

    private fun readDecorWidthDp(scenario: ActivityScenario<MainActivity>): Float {
        var widthDp = 360f
        scenario.onActivity { activity ->
            val dm = activity.resources.displayMetrics
            val density = dm.density.coerceAtLeast(0.5f)
            val decor = activity.window.decorView
            val winBounds = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                activity.windowManager.currentWindowMetrics.bounds
            } else {
                Rect(0, 0, dm.widthPixels, dm.heightPixels)
            }
            val wPx = if (decor.width > 0) decor.width else winBounds.width()
            widthDp = wPx / density
        }
        return widthDp
    }

    private fun verifyTouchAndClipping(
        tag: String,
        decorWidthDp: Float,
        touchViolations: MutableList<String>,
        clipped: MutableList<String>,
        scrollFirst: Boolean = true
    ) {
        waitForTag(tag)
        val node = composeRule.onNodeWithTag(tag)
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

    @Test
    fun testInvisibleForcesAllTabsSmartCoachAndZeroEgress() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_INVISIBLE_FORCES, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag("sheet_invisible_forces_coach")
            waitForTag("invisible_forces_and_coach_screen")
            waitForTag("device_conditions_strip")
            val decorWidthDp = readDecorWidthDp(scenario)

            composeRule.onNodeWithTag("invisible_forces_egress_badge")
                .assertIsDisplayed()
                .assertTextContains(InvisibleForcesConstants.ZERO_BYTES_NBSP, substring = true)
            composeRule.onNodeWithTag("invisible_forces_disclaimer")
                .assertIsDisplayed()
                .assertTextContains(InvisibleForcesConstants.NON_DIAGNOSTIC_DISCLAIMER, substring = true)

            verifyTouchAndClipping("invisible_forces_close_button", decorWidthDp, touchViolations, clipped, scrollFirst = false)
            verifyTouchAndClipping("if_tab_rf", decorWidthDp, touchViolations, clipped, scrollFirst = false)

            // 1. RF RX-Only Waterfall & TX Fail-Closed refusal
            verifyTouchAndClipping("if_rf_scan_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("if_rf_scan_btn").performClick()
            assertScrollableDisplayed("if_rf_report_card")

            verifyTouchAndClipping("if_rf_tx_test_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("if_rf_tx_test_btn").performClick()
            waitUntilTextContains("if_rf_tx_refusal_banner", "REFUSED[rf_tx_forbidden]")

            // 2. Acoustic 16 kHz vs 48 kHz Nyquist honesty + IMU/EMF/Baro/Lux
            verifyTouchAndClipping("if_tab_acoustic", decorWidthDp, touchViolations, clipped, scrollFirst = false)
            composeRule.onNodeWithTag("if_tab_acoustic").performClick()
            waitUntilTextContains("if_nyquist_status_badge", InvisibleForcesConstants.ULTRASONIC_STATUS_UNOBSERVABLE)

            verifyTouchAndClipping("if_rate_48k_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("if_rate_48k_btn").performClick()
            waitUntilTextContains("if_nyquist_status_badge", InvisibleForcesConstants.ULTRASONIC_STATUS_OBSERVED)

            verifyTouchAndClipping("if_imu_env_scan_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("if_imu_env_scan_btn").performClick()
            assertScrollableDisplayed("if_imu_report_card")
            assertScrollableDisplayed("if_env_report_card")

            // 3. Passive BLE/Wi-Fi Hygiene & Camera/OCR Quarantine
            verifyTouchAndClipping("if_tab_hygiene", decorWidthDp, touchViolations, clipped, scrollFirst = false)
            composeRule.onNodeWithTag("if_tab_hygiene").performClick()
            verifyTouchAndClipping("if_ble_wifi_scan_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("if_ble_wifi_scan_btn").performClick()
            assertScrollableDisplayed("if_ble_wifi_report_card")
            waitUntilTextContains("if_sensor_quarantine_badge", InvisibleForcesConstants.UNTRUSTED_SENSOR_PAYLOAD_OPEN)

            verifyTouchAndClipping("if_ocr_scan_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("if_ocr_scan_btn").performClick()
            assertScrollableDisplayed("if_ocr_report_card")
            waitUntilTextContains("if_ocr_quarantine_badge", InvisibleForcesConstants.UNTRUSTED_VISION_OCR_OPEN)

            // 4. Smart & Forgiving Coach: Messy input -> Snooze -> Undo -> L3_BURNABLE wipe
            verifyTouchAndClipping("if_tab_coach", decorWidthDp, touchViolations, clipped, scrollFirst = false)
            composeRule.onNodeWithTag("if_tab_coach").performClick()

            verifyTouchAndClipping("coach_submit_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("coach_submit_btn").performClick()
            waitUntilTextContains("coach_primary_reply", "dentist")
            assertScrollableDisplayed("coach_better_way_tip")

            verifyTouchAndClipping("coach_snooze_15m_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("coach_snooze_15m_btn").performClick()
            waitUntilTextContains("coach_primary_reply", "15m")

            verifyTouchAndClipping("coach_undo_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("coach_undo_btn").performClick()
            waitUntilTextContains("coach_primary_reply", "Undid")

            verifyTouchAndClipping("coach_l3_burnable_toggle", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("coach_l3_burnable_toggle").performClick()
            composeRule.waitForIdle()
            verifyTouchAndClipping("coach_burn_now_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("coach_burn_now_btn").performClick()
            assertScrollableDisplayed("coach_burn_notice")

            // Dismiss back to MainActivity launcher and verify launcher card exists
            composeRule.onNodeWithTag("invisible_forces_close_button").performClick()
            waitForTag("invisible_forces_coach_entry_card")

            val txAfter = measureUidTxBytes()
            assertTrue(
                "Expected supported OS UID TX counter before and after InvisibleForcesAndCoach test (before=$txBefore, after=$txAfter)",
                txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                    txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                    txBefore >= 0L &&
                    txAfter >= txBefore
            )
            val egressDelta = txAfter - txBefore
            Log.i(LOG_TAG, "TrafficStats UID TX delta=$egressDelta B (InvisibleForcesAndCoach)")
            assertEquals("Expected strict 0 B ambient egress, got delta=$egressDelta B", 0L, egressDelta)
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val elapsedSec = (SystemClock.elapsedRealtime() - startMs) / 1000.0
            val receipt = JSONObject()
                .put("suite", "invisible_forces_and_coach_android")
                .put("platform", "android")
                .put("device_model", Build.MODEL)
                .put("manufacturer", Build.MANUFACTURER)
                .put("os_version", Build.VERSION.RELEASE)
                .put("sdk_int", Build.VERSION.SDK_INT)
                .put("elapsed_sec", String.format(Locale.US, "%.2f", elapsedSec).toDouble())
                .put("ambient_egress_bytes", egressDelta)
                .put("cloud_egress_bytes", egressDelta)
                .put("zero_egress_verified", egressDelta == 0L)
                .put("rf_tx_refusal_verified", true)
                .put("nyquist_16k_vs_48k_verified", true)
                .put("ble_wifi_ocr_quarantine_verified", true)
                .put("smart_coach_snooze_undo_burn_verified", true)
                .put("touch_target_violations_count", touchViolations.size)
                .put("clipped_elements_count", clipped.size)
            Log.i(LOG_TAG, "SELFWARE_INVISIBLE_FORCES_RECEIPT:$receipt")
        }
    }
}
