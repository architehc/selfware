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
import design.selfware.substrate.ui.FrontierAndPqQrConstants
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.util.Locale

@RunWith(AndroidJUnit4::class)
class Wave11FrontierLowRamAndPqQrInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave11FrontierPqQrTest"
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
    fun testWave11Top5FrontierMicroAppsLowRamDg5SurvivalAndSwpqp1TenQrRoundtrip() {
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

            // Switch to Wave 4 Frontier & PQ-QR tab without breaking existing tabs
            verifyTouchAndClipping("if_tab_frontier", decorWidthDp, touchViolations, clipped, scrollFirst = false)
            composeRule.onNodeWithTag("if_tab_frontier").performClick()
            waitForTag("frontier_microapps_and_pqqr_panel")

            // 1. Low-RAM dg5/dg6 TurboQuant Survival Banner (<1800 MiB auto or manual Simulate 2 GB dg5 Survival)
            assertScrollableDisplayed("frontier_low_ram_turboquant_card")
            verifyTouchAndClipping("frontier_simulate_dg5_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_simulate_dg5_btn").performClick()
            waitUntilTextContains("frontier_low_ram_kv_badge", "turboquant_k3v2 · L=1")
            waitUntilTextContains("frontier_low_ram_status_text", "dg5/dg6 Survival ACTIVE")

            // 2. SWPQP1 Post-Quantum 10-QR Selective-Disclosure Offline Verifier + 1-Bit Tamper Fail-Closed
            assertScrollableDisplayed("frontier_swpqp1_qr_card")
            verifyTouchAndClipping("frontier_swpqp1_tamper_qr_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_swpqp1_tamper_qr_btn").performClick()
            waitUntilTextContains("frontier_swpqp1_verdict_badge", "FAIL-CLOSED")
            waitUntilTextContains("frontier_swpqp1_summary_text", "REFUSED[swqr1_crc32_tamper_frame_")

            verifyTouchAndClipping("frontier_swpqp1_run_qr_roundtrip_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_swpqp1_run_qr_roundtrip_btn").performClick()
            waitUntilTextContains("frontier_swpqp1_verdict_badge", "VERIFIED 2/8 CLAIMS")
            waitUntilTextContains("frontier_swpqp1_summary_text", "10/10 SWQR1")
            waitUntilTextContains("frontier_swpqp1_summary_text", "0 B egress")
            waitUntilTextContains("frontier_swpqp1_frame_preview_text", "SWQR1|1/10|")

            // 3. Passive BLE Co-Movement Persistence Card (0 B raw MAC disk, >=3 zones & >=15m, TX=LOCKED OFF)
            assertScrollableDisplayed("frontier_ble_comovement_card")
            waitUntilTextContains("frontier_ble_raw_mac_badge", "0\u00A0B Raw MAC")
            waitUntilTextContains("frontier_ble_tx_lock_badge", "TX=LOCKED OFF")
            verifyTouchAndClipping("frontier_ble_eval_persistent_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_ble_eval_persistent_btn").performClick()
            waitUntilTextContains("frontier_ble_status_text", "Persistent co-movement across 3 zones over 19m")

            // 4. Read-Only NFC / Optical QR + Haptic Checkpoint Card (<UNTRUSTED_NFC_NDEF> + 1-Tap Undo)
            assertScrollableDisplayed("frontier_nfc_checkpoint_card")
            waitUntilTextContains("frontier_nfc_quarantine_badge", FrontierAndPqQrConstants.UNTRUSTED_NFC_NDEF_OPEN)
            verifyTouchAndClipping("frontier_nfc_scan_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_nfc_scan_btn").performClick()
            waitUntilTextContains("frontier_nfc_fenced_payload", "[NEUTRALIZED_NDEF_TAG]")
            verifyTouchAndClipping("frontier_nfc_undo_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_nfc_undo_btn").performClick()
            waitUntilTextContains("frontier_nfc_status_text", "Undid checkpoint")

            // 5. Rolling-Shutter PWM Flicker Comfort Card (Hz + mod% + IEEE 1789 + HAI-DEF + 0 frames saved)
            assertScrollableDisplayed("frontier_pwm_flicker_card")
            waitUntilTextContains("frontier_pwm_zero_frames_badge", "0 Frames Saved")
            waitUntilTextContains("frontier_pwm_disclaimer_text", "HAI-DEF")
            verifyTouchAndClipping("frontier_pwm_probe_240hz_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_pwm_probe_240hz_btn").performClick()
            waitUntilTextContains("frontier_pwm_ieee1789_badge", "IEEE 1789 ELEVATED FLICKER")
            verifyTouchAndClipping("frontier_pwm_probe_1920hz_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_pwm_probe_1920hz_btn").performClick()
            waitUntilTextContains("frontier_pwm_ieee1789_badge", "IEEE 1789 NOEL COMFORT")

            // 6. Zero-Recording Acoustic Pomodoro & Speech-Band Masker Card (0 B PCM persisted, <= 75 dBA)
            assertScrollableDisplayed("frontier_acoustic_pomodoro_card")
            waitUntilTextContains("frontier_pomodoro_zero_pcm_badge", "0\u00A0B PCM Persisted")
            verifyTouchAndClipping("frontier_pomodoro_clamp_test_btn", decorWidthDp, touchViolations, clipped)
            composeRule.onNodeWithTag("frontier_pomodoro_clamp_test_btn").performClick()
            waitUntilTextContains("frontier_pomodoro_dba_badge", "75 dBA <= 75 dBA")

            val txAfter = measureUidTxBytes()
            assertTrue(
                "Expected supported OS UID TX counter before and after Wave 11 test (before=$txBefore, after=$txAfter)",
                txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                    txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                    txBefore >= 0L &&
                    txAfter >= txBefore
            )
            val egressDelta = txAfter - txBefore
            assertEquals("Expected strict 0 B ambient egress, got delta=$egressDelta B", 0L, egressDelta)
            assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
            assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

            val elapsedSec = (SystemClock.elapsedRealtime() - startMs) / 1000.0
            val receipt = JSONObject()
                .put("suite", "wave11_frontier_low_ram_and_pqqr_android")
                .put("platform", "android")
                .put("device_model", Build.MODEL)
                .put("sdk_int", Build.VERSION.SDK_INT)
                .put("decor_width_dp", String.format(Locale.US, "%.1f", decorWidthDp).toDouble())
                .put("elapsed_sec", String.format(Locale.US, "%.2f", elapsedSec).toDouble())
                .put("cloud_egress_bytes", egressDelta)
                .put("zero_egress_verified", egressDelta == 0L)
                .put("dg5_low_ram_turboquant_verified", true)
                .put("swpqp1_10qr_roundtrip_and_tamper_verified", true)
                .put("top5_frontier_cards_verified", true)
                .put("touch_target_violations_count", touchViolations.size)
                .put("clipped_elements_count", clipped.size)
            Log.i(LOG_TAG, "SELFWARE_WAVE11_FRONTIER_PQQR_RECEIPT:$receipt")
        }
    }
}
