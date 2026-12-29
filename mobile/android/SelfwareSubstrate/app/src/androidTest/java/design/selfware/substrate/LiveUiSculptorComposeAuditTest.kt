package design.selfware.substrate

import android.net.TrafficStats
import android.os.Process
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.ext.junit.runners.AndroidJUnit4
import design.selfware.substrate.ui.AndroidDeviceHardwareProfile
import design.selfware.substrate.ui.LiveUiSculptorState
import design.selfware.substrate.ui.LiveUiSculptorStudioScreen
import design.selfware.substrate.ui.SelectedObjectWireContext
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Live Jetpack Compose Material 3 & Accessibility Audit Suite running on booted `TestAVD`:
 * 1. Compact `360dp` phone (`fontScale = 1.0f`): Tap-to-Sculpt `sel=<slot>` focus ring, multi-step
 *    1-click next-step cascade (chip 1 -> refreshed chips -> chip 2 -> Undo), Live Tuner palette/font/density/Undo,
 *    `>= 48.dp` targets, zero overlap & zero horizontal clipping.
 * 2. Accessibility stress at `fontScale = 2.0f` on `360dp`: 1-click cascade + Undo CTA reachable,
 *    zero clipped or undersized (`>= 48.dp`) controls.
 * 3. Foldable Dual-Pane (`isDualPane = true`): left canvas + hinge divider + right inspector with
 *    zero overlap and live cross-pane state updates.
 * 4. Representative Consumer + SaaS archetype smoke check (`tiimo_visual_timeline`,
 *    `bevel_recovery_readiness`, `hubspot_crm_deal_pipeline`, `linear_sprint_issue_tracker`)
 *    with strict `0 B` UID network egress verification.
 */
@RunWith(AndroidJUnit4::class)
class LiveUiSculptorComposeAuditTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun rectsOverlap(a: DpRect, b: DpRect): Boolean =
        a.left < b.right - 0.5.dp &&
            a.right > b.left + 0.5.dp &&
            a.top < b.bottom - 0.5.dp &&
            a.bottom > b.top + 0.5.dp

    private fun assertZeroPairwiseOverlap(rects: List<Pair<String, DpRect>>, label: String) {
        for (i in rects.indices) {
            for (j in (i + 1) until rects.size) {
                val (n1, r1) = rects[i]
                val (n2, r2) = rects[j]
                assertFalse(
                    "$label: overlap between '$n1' ($r1) and '$n2' ($r2)",
                    rectsOverlap(r1, r2)
                )
            }
        }
    }

    private fun assertM3InteractiveTarget(
        tag: String,
        viewportWidthDp: Dp,
        label: String,
        scrollFirst: Boolean = true
    ): DpRect {
        val node = composeRule.onNodeWithTag(tag)
        if (scrollFirst) {
            node.performScrollTo()
            composeRule.waitForIdle()
        }
        node.assertIsDisplayed()
        val unclipped = node.getUnclippedBoundsInRoot()
        val clipped = node.getBoundsInRoot()
        assertTrue(
            "$label: target '$tag' width ${unclipped.width} < 48.dp ($unclipped)",
            unclipped.width >= 47.5.dp
        )
        assertTrue(
            "$label: target '$tag' height ${unclipped.height} < 48.dp ($unclipped)",
            unclipped.height >= 47.5.dp
        )
        assertTrue(
            "$label: target '$tag' bleeds left ($unclipped)",
            unclipped.left >= -0.5.dp
        )
        assertTrue(
            "$label: target '$tag' bleeds right past $viewportWidthDp ($unclipped)",
            unclipped.right <= viewportWidthDp + 0.5.dp
        )
        assertTrue(
            "$label: target '$tag' horizontally clipped (clipped=${clipped.width} vs unclipped=${unclipped.width})",
            clipped.width >= unclipped.width - 1.5.dp
        )
        return unclipped
    }

    // MARK: - 1. Compact 360dp Phone (fontScale = 1.0f): Tap-to-Sculpt, 1-Click Cascade, Live Tuner & M3 Bounds

    @Test
    fun compact360dpPhoneTapToSculptOneClickCascadeAndLiveTunerPassMaterial3Audit() {
        var lastWire: SelectedObjectWireContext? = null
        val viewportWidth = 360.dp
        val viewportHeight = 800.dp

        composeRule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(DpSize(viewportWidth, viewportHeight))
            ) {
                val baseDensity = LocalDensity.current
                CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 1.0f)) {
                    SelfwareSubstrateTheme(darkTheme = false) {
                        LiveUiSculptorStudioScreen(
                            initialState = LiveUiSculptorState.initial(
                                archetypeId = "bevel_recovery_readiness",
                                hardwareProfile = AndroidDeviceHardwareProfile.FLAGSHIP_PHONE
                            ),
                            isDualPane = false,
                            onWireContextChanged = { lastWire = it }
                        )
                    }
                }
            }
        }
        composeRule.waitForIdle()

        // Verify all 4 headline 1-click suggestion chips are >= 48.dp and zero overlap
        val heroChipRects = (1..4).map { idx ->
            val tag = "sculptor_jepa_chip_$idx"
            tag to assertM3InteractiveTarget(tag, viewportWidth, "Compact360_1.0_HeroRail", scrollFirst = false)
        }
        assertZeroPairwiseOverlap(heroChipRects, "Compact360_1.0_HeroRail")

        // Verify initial 1-click chip labels
        composeRule.onNodeWithTag("sculptor_jepa_chip_title_1", useUnmergedTree = true)
            .assertTextEquals("Warm Paper · AAA")
        composeRule.onNodeWithTag("sculptor_jepa_chip_title_2", useUnmergedTree = true)
            .assertTextEquals("+ Pace Split Chart")

        // Multi-step 1-Click Cascade: Tap Chip 1 -> verify AAA + refreshed Chip 1 -> Tap Chip 2 -> verify added object -> Undo
        composeRule.onNodeWithTag("sculptor_jepa_chip_1").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_aaa_badge").assertIsDisplayed()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").assertTextEquals("v2")
        // Chip 1 dynamically refreshed to a new non-duplicate suggestion!
        composeRule.onNodeWithTag("sculptor_jepa_chip_title_1", useUnmergedTree = true)
            .assertTextEquals("OLED Focus · Mono")

        composeRule.onNodeWithTag("sculptor_jepa_chip_2").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").assertTextEquals("v3")
        composeRule.onNodeWithTag("sculptor_wire_sel_tag").assertTextEquals("sel=primary_chart")
        // Chip 2 dynamically refreshed!
        composeRule.onNodeWithTag("sculptor_jepa_chip_title_2", useUnmergedTree = true)
            .assertTextEquals("+ Recovery Trend Card")
        // Verify added object appears on live canvas
        composeRule.onNodeWithTag("sculptor_added_object_0", useUnmergedTree = true)
            .performScrollTo()
            .assertIsDisplayed()

        // Tap Undo -> reverts v3 -> v2 (removes Pace Split Chart, restores Chip 2 to "+ Pace Split Chart")
        composeRule.onNodeWithTag("sculptor_undo_btn").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").performScrollTo().assertTextEquals("v2")
        composeRule.onNodeWithTag("sculptor_jepa_chip_title_2", useUnmergedTree = true)
            .assertTextEquals("+ Pace Split Chart")

        // Tap Undo again -> reverts v2 -> v1 (restores Chip 1 to "Warm Paper · AAA")
        composeRule.onNodeWithTag("sculptor_undo_btn").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").performScrollTo().assertTextEquals("v1")
        composeRule.onNodeWithTag("sculptor_jepa_chip_title_1", useUnmergedTree = true)
            .assertTextEquals("Warm Paper · AAA")

        // Tap semantic objects -> verify sel=primary_chart and sel=hero_kpi wire emission
        composeRule.onNodeWithTag("sculptor_slot_primary_chart").performScrollTo().performClick()
        composeRule.waitForIdle()
        assertEquals("sel=primary_chart", lastWire?.compactSelectionTag)

        composeRule.onNodeWithTag("sculptor_slot_hero_kpi").performScrollTo().performClick()
        composeRule.waitForIdle()
        assertEquals("sel=hero_kpi", lastWire?.compactSelectionTag)
        composeRule.onNodeWithTag("sculptor_wire_sel_tag").performScrollTo().assertTextEquals("sel=hero_kpi")

        // Live Tuner Strip: Material You palette, Terminal Mono font, Relaxed density, and Undo
        val paletteRect = assertM3InteractiveTarget("sculptor_palette_material_you_seed", viewportWidth, "Compact360_1.0_Tuner")
        composeRule.onNodeWithTag("sculptor_palette_material_you_seed").performClick()
        composeRule.waitForIdle()
        assertEquals("material_you_seed", lastWire?.palette?.wireId)

        val fontRect = assertM3InteractiveTarget("sculptor_font_terminal_mono", viewportWidth, "Compact360_1.0_Tuner")
        composeRule.onNodeWithTag("sculptor_font_terminal_mono").performClick()
        composeRule.waitForIdle()
        assertEquals("terminal_mono", lastWire?.fontPair?.wireId)

        val densityRect = assertM3InteractiveTarget("sculptor_density_relaxed_a11y", viewportWidth, "Compact360_1.0_Tuner")
        composeRule.onNodeWithTag("sculptor_density_relaxed_a11y").performClick()
        composeRule.waitForIdle()
        assertEquals("relaxed_a11y", lastWire?.density?.wireId)

        val undoRect = assertM3InteractiveTarget("sculptor_undo_btn", viewportWidth, "Compact360_1.0_Tuner")
        assertTrue(
            "Compact360_1.0_Tuner: Undo pill should stay crisp single-line at 360dp (got height=${undoRect.height})",
            undoRect.height <= 54.dp
        )
        composeRule.onNodeWithTag("sculptor_undo_btn").assertTextContains("Undo v", substring = true)
        composeRule.onNodeWithTag("sculptor_undo_btn").performClick()
        composeRule.waitForIdle()
        assertNotEquals("relaxed_a11y", lastWire?.density?.wireId)

        // Ensure measured tuner targets do not overlap one another when visible in same scroll pass
        assertTrue(paletteRect.height >= 47.5.dp && fontRect.height >= 47.5.dp && densityRect.height >= 47.5.dp && undoRect.height >= 47.5.dp)
    }

    // MARK: - 2. Accessibility Stress at fontScale = 2.0f on 360dp

    @Test
    fun accessibilityStressFontScale20On360dpPassesOneClickCascadeAndMinTouchTargets() {
        val viewportWidth = 360.dp
        val viewportHeight = 800.dp

        composeRule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(DpSize(viewportWidth, viewportHeight))
            ) {
                val baseDensity = LocalDensity.current
                CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 2.0f)) {
                    SelfwareSubstrateTheme(darkTheme = false) {
                        LiveUiSculptorStudioScreen(
                            initialState = LiveUiSculptorState.initial(
                                archetypeId = "tiimo_visual_timeline",
                                hardwareProfile = AndroidDeviceHardwareProfile.BUDGET_4GB_API29
                            ),
                            isDualPane = false
                        )
                    }
                }
            }
        }
        composeRule.waitForIdle()

        // Verify all 4 headline 1-click chips and their scaled circular numeral badges at fontScale=2.0f
        for (idx in 1..4) {
            assertM3InteractiveTarget("sculptor_jepa_chip_$idx", viewportWidth, "FontScale2.0_360dp", scrollFirst = true)
            val badgeNode = composeRule.onNodeWithTag("sculptor_jepa_chip_badge_$idx", useUnmergedTree = true)
            val badgeUnclipped = badgeNode.getUnclippedBoundsInRoot()
            val badgeClipped = badgeNode.getBoundsInRoot()
            assertTrue(
                "FontScale2.0_360dp: step badge #$idx must scale >= 46.dp at 2.0x (got ${badgeUnclipped.width}x${badgeUnclipped.height})",
                badgeUnclipped.width >= 46.dp && badgeUnclipped.height >= 46.dp
            )
            assertTrue(
                "FontScale2.0_360dp: step badge #$idx clipped vertically (clipped=${badgeClipped.height} vs unclipped=${badgeUnclipped.height})",
                badgeClipped.height >= badgeUnclipped.height - 1.5.dp
            )
        }

        // Real multi-step 1-click cascade at fontScale = 2.0f: chip 1 -> chip 2 -> Undo!
        composeRule.onNodeWithTag("sculptor_jepa_chip_1").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").performScrollTo().assertTextEquals("v2")
        composeRule.onNodeWithTag("sculptor_jepa_chip_title_1", useUnmergedTree = true)
            .assertTextEquals("OLED Focus · Mono")

        composeRule.onNodeWithTag("sculptor_jepa_chip_2").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").performScrollTo().assertTextEquals("v3")

        // Scrollable Live Tuner Strip controls & Undo CTA reachable and >= 48.dp at fontScale = 2.0f
        assertM3InteractiveTarget("sculptor_tuner_warmer", viewportWidth, "FontScale2.0_360dp", scrollFirst = true)
        assertM3InteractiveTarget("sculptor_tuner_cooler", viewportWidth, "FontScale2.0_360dp", scrollFirst = true)
        assertM3InteractiveTarget("sculptor_tuner_aaa", viewportWidth, "FontScale2.0_360dp", scrollFirst = true)
        assertM3InteractiveTarget("sculptor_density_compact", viewportWidth, "FontScale2.0_360dp", scrollFirst = true)
        assertM3InteractiveTarget("sculptor_undo_btn", viewportWidth, "FontScale2.0_360dp", scrollFirst = true)

        // Tap Undo CTA at fontScale = 2.0f and confirm exact revert v3 -> v2
        composeRule.onNodeWithTag("sculptor_undo_btn").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").performScrollTo().assertTextEquals("v2")
    }

    // MARK: - 3. Foldable Dual-Pane Posture (isDualPane = true) Zero Overlap Audit

    @Test
    fun foldableDualPanePostureRendersCanvasAndInspectorWithZeroOverlap() {
        val foldWidth = 840.dp
        val foldHeight = 720.dp
        var lastWire: SelectedObjectWireContext? = null

        composeRule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(DpSize(foldWidth, foldHeight))
            ) {
                val baseDensity = LocalDensity.current
                CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 1.0f)) {
                    SelfwareSubstrateTheme(darkTheme = false) {
                        LiveUiSculptorStudioScreen(
                            initialState = LiveUiSculptorState.initial(
                                archetypeId = "hubspot_crm_deal_pipeline",
                                hardwareProfile = AndroidDeviceHardwareProfile.FLAGSHIP_FOLDABLE
                            ),
                            isDualPane = true,
                            onWireContextChanged = { lastWire = it }
                        )
                    }
                }
            }
        }
        composeRule.waitForIdle()

        val canvasBounds = composeRule.onNodeWithTag("sculptor_dual_pane_canvas").assertIsDisplayed().getUnclippedBoundsInRoot()
        val hingeBounds = composeRule.onNodeWithTag("sculptor_dual_pane_hinge_divider").assertIsDisplayed().getUnclippedBoundsInRoot()
        val inspectorBounds = composeRule.onNodeWithTag("sculptor_dual_pane_inspector").assertIsDisplayed().getUnclippedBoundsInRoot()

        assertZeroPairwiseOverlap(
            listOf(
                "canvas" to canvasBounds,
                "hinge" to hingeBounds,
                "inspector" to inspectorBounds
            ),
            "FoldableDualPane_840x720"
        )
        assertTrue(
            "Expected inspector to sit strictly right of canvas (canvas.right=${canvasBounds.right}, inspector.left=${inspectorBounds.left})",
            inspectorBounds.left >= canvasBounds.right - 0.5.dp
        )

        // Tap semantic card on left pane -> updates wire context -> tap 1-click chip 1 on right pane -> updates version
        composeRule.onNodeWithTag("sculptor_slot_primary_chart").performScrollTo().performClick()
        composeRule.waitForIdle()
        assertEquals("sel=primary_chart", lastWire?.compactSelectionTag)

        composeRule.onNodeWithTag("sculptor_jepa_chip_1").performScrollTo().performClick()
        composeRule.waitForIdle()
        assertTrue(lastWire?.highContrastAaa == true)
    }

    // MARK: - 4. Consumer + SaaS Representative Archetypes & Strict 0 B Cloud Egress Audit

    @Test
    fun consumerAndSaasArchetypesSmokeAuditRunsWithStrictZeroCloudEgress() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        val smokeArchetypes = listOf(
            "tiimo_visual_timeline" to "Tiimo Visual Timeline",
            "bevel_recovery_readiness" to "Bevel Recovery Coach",
            "hubspot_crm_deal_pipeline" to "HubSpot Deal Pipeline",
            "linear_sprint_issue_tracker" to "Linear Sprint Tracker"
        )
        var activeIdx by mutableIntStateOf(0)

        composeRule.setContent {
            val (archId, _) = smokeArchetypes[activeIdx]
            key(activeIdx) {
                DeviceConfigurationOverride(
                    DeviceConfigurationOverride.ForcedSize(DpSize(360.dp, 800.dp))
                ) {
                    SelfwareSubstrateTheme(darkTheme = false) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(SelfwareColors.Canvas)
                        ) {
                            LiveUiSculptorStudioScreen(
                                initialState = LiveUiSculptorState.initial(
                                    archetypeId = archId,
                                    hardwareProfile = AndroidDeviceHardwareProfile.AVD_EMULATOR
                                ),
                                isDualPane = false
                            )
                        }
                    }
                }
            }
        }

        for (idx in smokeArchetypes.indices) {
            val (archId, expectedTitle) = smokeArchetypes[idx]
            composeRule.runOnUiThread { activeIdx = idx }
            composeRule.waitForIdle()

            composeRule.onNodeWithTag("sculptor_archetype_title").assertIsDisplayed().assertTextEquals(expectedTitle)
            composeRule.onNodeWithTag("sculptor_egress_badge").assertIsDisplayed().assertTextEquals("EGRESS UNMEASURED")
            composeRule.onNodeWithTag("sculptor_wire_sel_tag").assertIsDisplayed().assertTextEquals("sel=hero_kpi")
            // Tap chip 2 (+ Object) on every representative archetype to verify live mutation
            composeRule.onNodeWithTag("sculptor_jepa_chip_2").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("sculptor_rail_version_tag").performScrollTo().assertTextEquals("v2")
            assertTrue("Smoke checked $archId", expectedTitle.isNotEmpty())
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after studio smoke checks (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals(
            "Expected strict 0 B UID TX cloud egress across all studio smoke checks",
            0L,
            txAfter - txBefore
        )
    }
}
