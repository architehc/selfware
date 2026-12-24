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
import design.selfware.substrate.ui.FrontierWave5Constants
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.util.Locale

@RunWith(AndroidJUnit4::class)
class Wave12FrontierShieldOutageAndCareInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave12FrontierShieldTest"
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
                val nodes = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)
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
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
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
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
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

    @Test
    fun testWave12FrontierShieldOutageNonNfcCaregiverAndBearingInspectorZeroEgress() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val intent = Intent(context, MainActivity::class.java).apply {
            putExtra(MainActivity.EXTRA_OPEN_INVISIBLE_FORCES, true)
        }

        ActivityScenario.launch<MainActivity>(intent).use { scenario ->
            waitForTag("invisible_forces_and_coach_screen")
            val decorWidthDp = readDecorWidthDp(scenario)

            // Open Frontier & PQ-QR tab where Wave 5 cards are mounted below Wave 4 cards
            verifyTouchAndClipping("if_tab_frontier", decorWidthDp, touchViolations, clipped, scrollFirst = false)
            composeRule.onNodeWithTag("if_tab_frontier").performClick()
            waitForTag("frontier_microapps_and_pqqr_panel")
            waitForTag("wave5_shield_and_outage_section")

            // 1. Card #06: Dark-Pattern & Fine-Print Roachtel Shield
            assertScrollableDisplayed("wave5_roachtel_shield_card")
            waitUntilTextContains("wave5_roachtel_quarantine_badge", FrontierWave5Constants.UNTRUSTED_VISION_OCR_OPEN)
            verifyTouchAndClipping("wave5_roachtel_scan_trap_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_roachtel_scan_trap_btn").performClick()
            waitUntilTextContains("wave5_roachtel_fenced_payload", "[NEUTRALIZED_OCR_BREAKOUT]")
            waitUntilTextContains("wave5_roachtel_status_badge", "ROACHTEL TRAP FLAGGED")

            verifyTouchAndClipping("wave5_roachtel_arm_cancel_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_roachtel_arm_cancel_btn").performClick()
            waitUntilTextContains("wave5_roachtel_status_badge", "3-Day Cancel Armed")
            waitUntilTextContains("wave5_roachtel_summary_text", "0 B egress")

            verifyTouchAndClipping("wave5_roachtel_undo_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_roachtel_undo_btn").performClick()
            waitUntilTextContains("wave5_roachtel_summary_text", "Undid Roachtel action")

            // 2. Card #08: 48 kHz Ultrasonic Retail/TV Beacon & Voice Quarantine
            assertScrollableDisplayed("wave5_ultrasonic_quarantine_card")
            verifyTouchAndClipping("wave5_ultrasonic_probe_16k_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_ultrasonic_probe_16k_btn").performClick()
            waitUntilTextContains("wave5_ultrasonic_verdict_badge", "UNOBSERVABLE_NYQUIST_NEEDS_48KHZ")

            verifyTouchAndClipping("wave5_ultrasonic_scan_48k_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_ultrasonic_scan_48k_btn").performClick()
            waitUntilTextContains("wave5_ultrasonic_verdict_badge", "WHISPER_LOCAL QUARANTINE")
            waitUntilTextContains("wave5_ultrasonic_zero_pcm_badge", "0 B PCM Persisted")
            waitUntilTextContains("wave5_ultrasonic_summary_text", "19.8 kHz")

            // 3. Card #09: Barometric dP/dt Storm-Front & 60 Hz Mains-Dropout Outage Kit
            assertScrollableDisplayed("wave5_storm_outage_card")
            verifyTouchAndClipping("wave5_storm_outage_simulate_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_storm_outage_simulate_btn").performClick()
            waitUntilTextContains("wave5_storm_outage_alert_badge", "STORM + OUTAGE ALERT")
            waitUntilTextContains("wave5_storm_outage_vault_badge", "Offline Vault Shelters Ready (0 B Cloud)")
            waitUntilTextContains("wave5_storm_outage_summary_text", "Offline Vault Shelters Ready (0 B Cloud)")

            // 4. Card #10: Non-NFC Tablet Honest QR Caregiver Check-In
            assertScrollableDisplayed("wave5_caregiver_qr_card")
            waitUntilTextContains("wave5_caregiver_fallback_badge", "NFC Prompt Suppressed · QR Optical Fallback")
            waitUntilTextContains("wave5_caregiver_quarantine_badge", FrontierWave5Constants.UNTRUSTED_QR_PAYLOAD_OPEN)
            waitUntilTextContains("wave5_caregiver_wcag_badge", "WCAG AAA >= 7.0:1")

            verifyTouchAndClipping("wave5_caregiver_scan_qr_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_caregiver_scan_qr_btn").performClick()
            waitUntilTextContains("wave5_caregiver_fenced_payload", "[NEUTRALIZED_QR_TAG]")
            waitUntilTextContains("wave5_caregiver_dose_log_text", "Check-In #1 Logged")

            verifyTouchAndClipping("wave5_caregiver_undo_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_caregiver_undo_btn").performClick()
            waitUntilTextContains("wave5_caregiver_dose_log_text", "Undid Check-In")

            // 5. Card #11: IMU + Magnetometer + 16 kHz Bearing Harmonic Inspector
            assertScrollableDisplayed("wave5_bearing_inspector_card")
            verifyTouchAndClipping("wave5_bearing_inspect_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("wave5_bearing_inspect_btn").performClick()
            waitUntilTextContains("wave5_bearing_warning_badge", "EARLY-WARNING BEARING WEAR")
            waitUntilTextContains("wave5_bearing_zero_raw_badge", "0 B Raw Saved")
            waitUntilTextContains("wave5_bearing_metrics_text", "Crest Factor 5.42")
            waitUntilTextContains("wave5_bearing_metrics_text", "Slip 1.80 Hz")
            waitUntilTextContains("wave5_bearing_disclaimer_text", "non-diagnostic")

            val txAfter = measureUidTxBytes()
            assertTrue(
                "Expected supported OS UID TX counter before and after Wave 12 test (before=$txBefore, after=$txAfter)",
                txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                    txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                    txBefore >= 0L &&
                    txAfter >= txBefore
            )
            val egressDelta = txAfter - txBefore
            Log.i(LOG_TAG, "TrafficStats UID TX delta=${egressDelta} B")
            assertEquals("Expected strict 0 B ambient egress, got delta=$egressDelta B", 0L, egressDelta)
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val elapsedSec = (SystemClock.elapsedRealtime() - startMs) / 1000.0
            val receipt = JSONObject()
                .put("suite", "wave12_frontier_shield_outage_and_care_android")
                .put("platform", "android")
                .put("device_model", Build.MODEL)
                .put("sdk_int", Build.VERSION.SDK_INT)
                .put("decor_width_dp", String.format(Locale.US, "%.1f", decorWidthDp).toDouble())
                .put("elapsed_sec", String.format(Locale.US, "%.2f", elapsedSec).toDouble())
                .put("roachtel_dark_pattern_verified", true)
                .put("ultrasonic_48k_and_16k_nyquist_verified", true)
                .put("baro_mains_outage_kit_verified", true)
                .put("non_nfc_tablet_qr_care_verified", true)
                .put("imu_mag_bearing_inspector_verified", true)
                .put("touch_target_violations_count", touchViolations.size)
                .put("clipped_elements_count", clipped.size)
                .put("ambient_egress_bytes", egressDelta)
                .put("cloud_egress_bytes", egressDelta)
                .put("zero_egress_verified", egressDelta == 0L)
            Log.i(LOG_TAG, "SELFWARE_WAVE12_FRONTIER_SHIELD_RECEIPT:$receipt")
        }
    }
}
