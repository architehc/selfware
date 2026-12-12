package design.selfware.substrate

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import kotlin.math.hypot

/**
 * Compose UI instrumented tests for `MainActivity`.
 * Non-Compose JNI, peripheral, and STT/TTS probes live in `HardwareProbeInstrumentedTest`.
 */
@RunWith(AndroidJUnit4::class)
class SelfwareSubstrateInstrumentedTest {

    @get:Rule
    val composeTestRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun mainActivityLaunchesWithAnimatedPhiWithoutCrash() {
        // Verify Hero animated Phi the Fox + mood status pill + Voice Morph Canvas render cleanly
        // with zero fixed NavigationBar / chip strip / input dock chrome.
        waitUntilContentDescriptionDisplayed("Phi the Fox", substring = true)
        waitUntilTextDisplayed("Phi · ", substring = true)
        composeTestRule
            .onNodeWithText("Speak to become any app.")
            .performScrollTo()
            .assertIsDisplayed()

        assertEquals(0, composeTestRule.onAllNodesWithText("Canvas").fetchSemanticsNodes().size)
        assertEquals(0, composeTestRule.onAllNodesWithText("Privacy").fetchSemanticsNodes().size)
        assertEquals(0, composeTestRule.onAllNodesWithText("Models").fetchSemanticsNodes().size)

        // Open the Floating Phi Orb Radial Command Ring and verify all 6 canonical targets
        // fit cleanly within the live device screen without overlapping orb or siblings.
        val orbNode = composeTestRule.onNodeWithTag("floating_phi_orb").assertIsDisplayed()
        val orbBounds = orbNode.getUnclippedBoundsInRoot()
        val dm = composeTestRule.activity.resources.displayMetrics
        val winBounds = if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
            composeTestRule.activity.windowManager.currentWindowMetrics.bounds
        } else {
            android.graphics.Rect(0, 0, dm.widthPixels, dm.heightPixels)
        }
        val screenWidthDp = winBounds.width().toFloat() / dm.density
        val screenHeightDp = winBounds.height().toFloat() / dm.density
        assertTrue("Orb clipped left on live device: $orbBounds", orbBounds.left.value >= -0.5f)
        assertTrue("Orb clipped right on live device ($screenWidthDp dp): $orbBounds", orbBounds.right.value <= screenWidthDp + 0.5f)
        assertTrue("Orb clipped top on live device: $orbBounds", orbBounds.top.value >= -0.5f)
        assertTrue("Orb clipped bottom on live device ($screenHeightDp dp): $orbBounds", orbBounds.bottom.value <= screenHeightDp + 0.5f)

        orbNode.performClick()
        composeTestRule.waitUntil(timeoutMillis = 5_000L) {
            runCatching {
                composeTestRule.onNodeWithTag("radial_ring_overlay").assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        fun circlesOverlap(a: DpRect, b: DpRect): Boolean {
            val ax = (a.left.value + a.right.value) * 0.5f
            val ay = (a.top.value + a.bottom.value) * 0.5f
            val bx = (b.left.value + b.right.value) * 0.5f
            val by = (b.top.value + b.bottom.value) * 0.5f
            val ar = a.width.value * 0.5f
            val br = b.width.value * 0.5f
            return hypot(ax - bx, ay - by) < (ar + br - 0.5f)
        }
        val wireIds = listOf("voice", "morph_type", "undo", "switch_app", "privacy_peripherals", "models")
        val targetRects = wireIds.map { wireId ->
            val node = composeTestRule.onNodeWithTag("radial_action_$wireId").assertIsDisplayed()
            val rect = node.getUnclippedBoundsInRoot()
            assertTrue("Target $wireId width < 44dp: $rect", rect.width.value >= 44f)
            assertTrue("Target $wireId height < 44dp: $rect", rect.height.value >= 44f)
            assertTrue("Target $wireId clipped left: $rect", rect.left.value >= -0.5f)
            assertTrue("Target $wireId clipped right ($screenWidthDp dp): $rect", rect.right.value <= screenWidthDp + 0.5f)
            assertTrue("Target $wireId clipped top: $rect", rect.top.value >= -0.5f)
            assertTrue("Target $wireId clipped bottom ($screenHeightDp dp): $rect", rect.bottom.value <= screenHeightDp + 0.5f)
            assertTrue("Target $wireId overlaps orb: $rect vs $orbBounds", !circlesOverlap(rect, orbBounds))
            wireId to rect
        }
        for (i in targetRects.indices) {
            for (j in (i + 1) until targetRects.size) {
                val (idA, rectA) = targetRects[i]
                val (idB, rectB) = targetRects[j]
                assertTrue("Targets $idA and $idB overlapped: $rectA vs $rectB", !circlesOverlap(rectA, rectB))
            }
        }

        // Open Privacy & Peripherals sheet via Radial Ring, verify Guard Phi, then dismiss back to canvas.
        composeTestRule.onNodeWithTag("radial_action_privacy_peripherals").performClick()
        composeTestRule.waitUntil(timeoutMillis = 5_000L) {
            runCatching {
                composeTestRule.onNodeWithTag("sheet_privacy_peripherals").assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        waitUntilTextDisplayed("Phi · Guarding")

        composeTestRule.onNodeWithContentDescription("Close Privacy & Peripherals").performClick()
        waitUntilContentDescriptionDisplayed("Phi the Fox", substring = true)
    }

    @Test
    fun mainActivityColdLaunchInitializesNativeSubstrateWithoutMissingLibError() {
        assertTrue(
            "Native JNI library failed to load: ${design.selfware.substrate.bridge.SelfwareCoreJni.loadError}",
            design.selfware.substrate.bridge.SelfwareCoreJni.isLoaded
        )
        assertTrue(
            "MainActivity native substrate client failed to initialize on cold launch",
            composeTestRule.activity.isSubstrateClientReadyForTest()
        )
        waitUntilContentDescriptionDisplayed("Phi the Fox", substring = true)
        assertEquals(
            "Cold launch must not boot into Phi · Concerned error state",
            0,
            composeTestRule.onAllNodesWithText("Phi · Concerned", substring = true).fetchSemanticsNodes().size
        )
        assertEquals(
            "Cold launch must never show missing native library error",
            0,
            composeTestRule.onAllNodesWithText("libselfware_mobile.so is not loaded", substring = true).fetchSemanticsNodes().size
        )

        composeTestRule
            .onNodeWithText("\"Become a Pomodoro focus timer\"")
            .performScrollTo()
            .performClick()

        composeTestRule.waitUntil(timeoutMillis = 10_000L) {
            runCatching {
                composeTestRule.onAllNodesWithText("libselfware_mobile.so is not loaded", substring = true)
                    .fetchSemanticsNodes().isEmpty() &&
                    composeTestRule.onAllNodesWithText("Pomodoro", substring = true)
                        .fetchSemanticsNodes().isNotEmpty()
            }.getOrDefault(false)
        }
        assertEquals(
            "Morphing must never surface missing native library error",
            0,
            composeTestRule.onAllNodesWithText("libselfware_mobile.so is not loaded", substring = true).fetchSemanticsNodes().size
        )
        assertEquals(
            "Morphing must not drop into Phi · Concerned error state",
            0,
            composeTestRule.onAllNodesWithText("Phi · Concerned", substring = true).fetchSemanticsNodes().size
        )
    }

    private fun waitUntilTextDisplayed(
        text: String,
        substring: Boolean = false,
        timeoutMillis: Long = 5_000L
    ) {
        composeTestRule.waitUntil(timeoutMillis = timeoutMillis) {
            runCatching {
                if (substring) {
                    composeTestRule
                        .onAllNodesWithText(text, substring = true)
                        .onFirst()
                        .assertIsDisplayed()
                } else {
                    composeTestRule
                        .onNodeWithText(text, substring = false)
                        .assertIsDisplayed()
                }
                true
            }.getOrDefault(false)
        }
        if (substring) {
            composeTestRule
                .onAllNodesWithText(text, substring = true)
                .onFirst()
                .assertIsDisplayed()
        } else {
            composeTestRule
                .onNodeWithText(text, substring = false)
                .assertIsDisplayed()
        }
    }

    private fun waitUntilContentDescriptionDisplayed(
        description: String,
        substring: Boolean = false,
        timeoutMillis: Long = 5_000L
    ) {
        composeTestRule.waitUntil(timeoutMillis = timeoutMillis) {
            runCatching {
                composeTestRule
                    .onNodeWithContentDescription(description, substring = substring)
                    .assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        composeTestRule
            .onNodeWithContentDescription(description, substring = substring)
            .assertIsDisplayed()
    }
}
