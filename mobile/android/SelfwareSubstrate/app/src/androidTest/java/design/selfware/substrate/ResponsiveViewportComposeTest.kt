package design.selfware.substrate

import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.ime
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.UiNode
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.ui.FloatingPhiOrbController
import design.selfware.substrate.ui.FloatingPhiOrbOverlay
import design.selfware.substrate.ui.LocalViewportMetrics
import design.selfware.substrate.ui.OrbActivityState
import design.selfware.substrate.ui.OrbEdge
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.RadialCommandAction
import design.selfware.substrate.ui.SafeAreaInsets
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SubstrateRenderer
import design.selfware.substrate.ui.ViewportMetrics
import org.junit.Assert.assertEquals
import kotlin.math.hypot
import kotlin.math.roundToInt
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ResponsiveViewportComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun sampleGridAndHStackBundle(
        template: AppLayoutTemplate = AppLayoutTemplate.DASHBOARD_GRID
    ): MicroAppBundle {
        val json = """
            {
              "app_id": "responsive-studio",
              "name": "Responsive Studio",
              "version": 2,
              "previous_versions": [1],
              "layout_template": "${template.wireName}",
              "summary": "Adaptive grid & HStack verification bundle",
              "ui": {
                "id": "root",
                "type": "VStack",
                "children": [
                  {
                    "id": "kpi-grid",
                    "type": "Grid",
                    "columns": { "compact": 1, "flagship": 2, "foldable": 3, "tablet": 4 },
                    "min_item_width": 140,
                    "spacing": 12,
                    "spans": [
                      { "compact": 1, "flagship": 2, "foldable": 2, "tablet": 2 },
                      1,
                      1,
                      1
                    ],
                    "children": [
                      { "id": "gm1", "type": "Metric", "title": "Focus", "value": "45", "unit": "min" },
                      { "id": "gm2", "type": "Metric", "title": "Streak", "value": "12", "unit": "days" },
                      { "id": "gm3", "type": "Metric", "title": "Hydration", "value": "2100", "unit": "ml" },
                      { "id": "gm4", "type": "Metric", "title": "Heart", "value": "64", "unit": "bpm" }
                    ]
                  },
                  {
                    "id": "actions-row",
                    "type": "HStack",
                    "wrap_on_compact": true,
                    "spacing": 10,
                    "children": [
                      { "id": "btn1", "type": "Button", "title": "Log Session", "action": "log" },
                      { "id": "btn2", "type": "Button", "title": "Sync Vault", "action": "sync" }
                    ]
                  }
                ]
              }
            }
        """.trimIndent()
        return SelfwareJsonParser.parseMicroAppBundle(json)
    }

    @Test
    fun floatingPhiOrbDragMagneticSnapAndSixActionRadialRingAcrossAllFourViewports() {
        val viewports = listOf(
            360.dp to 760.dp,
            412.dp to 915.dp,
            680.dp to 820.dp,
            840.dp to 1180.dp
        )

        var vpIndex by mutableIntStateOf(0)
        var latestController: FloatingPhiOrbController? = null
        var densityScale = 1f
        var voiceClicks = 0
        var undoClicks = 0
        var appSelected = ""

        composeRule.setContent {
            val (widthDp, heightDp) = viewports[vpIndex]
            densityScale = LocalDensity.current.density
            key(vpIndex) {
                DeviceConfigurationOverride(
                    DeviceConfigurationOverride.ForcedSize(DpSize(widthDp, heightDp))
                ) {
                    SelfwareSubstrateTheme(darkTheme = vpIndex % 2 == 1) {
                        val safeArea = SafeAreaInsets(top = 28f, bottom = 20f, leading = 0f, trailing = 0f)
                        BoxWithConstraints(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(SelfwareColors.Canvas)
                        ) {
                            val vp = ViewportMetrics(maxWidth.value, maxHeight.value, safeArea)
                            val controller = remember { FloatingPhiOrbController(vp) }
                            latestController = controller
                            var selectedApp by remember { mutableStateOf<MicroAppBundle?>(sampleGridAndHStackBundle()) }
                            val apps = remember { listOf(sampleGridAndHStackBundle()) }

                            CompositionLocalProvider(LocalViewportMetrics provides vp) {
                                Box(modifier = Modifier.fillMaxSize()) {
                                    FloatingPhiOrbOverlay(
                                        controller = controller,
                                        phiMood = PhiMood.IDLE,
                                        phiViseme = PhiViseme.REST,
                                        isListening = false,
                                        audioLevel = 0f,
                                        audioBands = emptyList(),
                                        streamingTokenCount = 0,
                                        reduceMotion = true,
                                        thermalThrottled = false,
                                        accentColor = SelfwareColors.Accent,
                                        apps = apps,
                                        activeApp = selectedApp,
                                        canUndo = true,
                                        onToggleVoice = { voiceClicks += 1 },
                                        onUndo = { undoClicks += 1 },
                                        onSelectApp = {
                                            selectedApp = it
                                            appSelected = it.appId
                                        },
                                        onNewMorph = { selectedApp = null },
                                        morphSheetContent = { Text("Morph Sheet Body") },
                                        privacySheetContent = { Text("Privacy Sheet Body") },
                                        modelsSheetContent = { Text("Models Sheet Body") },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        for (idx in 0 until 4) {
            composeRule.runOnUiThread { vpIndex = idx }
            composeRule.waitForIdle()

            val (widthDp, heightDp) = viewports[idx]
            voiceClicks = 0
            undoClicks = 0
            appSelected = ""

            // Verify zero fixed chrome
            assertEquals(0, composeRule.onAllNodesWithText("Canvas").fetchSemanticsNodes().size)

            val dragSpanPx = (widthDp.value * 0.78f) * densityScale

            fun assertRingGeometryAndCaptionNonOverlap(edgeLabel: String) {
                val orbBounds = composeRule.onNodeWithTag("floating_phi_orb").getUnclippedBoundsInRoot()
                assertTrue(orbBounds.left >= 0.dp)
                assertTrue(orbBounds.right <= widthDp)
                assertTrue(orbBounds.top >= 28.dp)
                assertTrue(orbBounds.bottom <= heightDp - 20.dp)

                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                composeRule.waitForIdle()
                composeRule.onNodeWithTag("radial_ring_overlay").assertIsDisplayed()

                fun rectsOverlap(a: DpRect, b: DpRect): Boolean =
                    a.left < b.right - 0.5.dp &&
                        a.right > b.left + 0.5.dp &&
                        a.top < b.bottom - 0.5.dp &&
                        a.bottom > b.top + 0.5.dp

                fun circlesOverlap(a: DpRect, b: DpRect): Boolean {
                    val ax = (a.left.value + a.right.value) * 0.5f
                    val ay = (a.top.value + a.bottom.value) * 0.5f
                    val bx = (b.left.value + b.right.value) * 0.5f
                    val by = (b.top.value + b.bottom.value) * 0.5f
                    val ar = a.width.value * 0.5f
                    val br = b.width.value * 0.5f
                    return hypot(ax - bx, ay - by) < (ar + br - 0.5f)
                }

                val targetBounds = RadialCommandAction.entries.map { action ->
                    val node = composeRule.onNodeWithTag("radial_action_${action.wireId}")
                    node.assertIsDisplayed()
                    val rect = node.getUnclippedBoundsInRoot()
                    assertTrue("Target ${action.wireId} width < 48dp on $widthDp ($edgeLabel): $rect", rect.width >= 47.5.dp)
                    assertTrue("Target ${action.wireId} height < 48dp on $widthDp ($edgeLabel): $rect", rect.height >= 47.5.dp)
                    assertTrue("Target ${action.wireId} left < 0 on $widthDp ($edgeLabel): $rect", rect.left >= 0.dp)
                    assertTrue("Target ${action.wireId} right > $widthDp ($edgeLabel): $rect", rect.right <= widthDp)
                    assertTrue("Target ${action.wireId} top < safe top on $widthDp ($edgeLabel): $rect", rect.top >= 27.5.dp)
                    assertTrue("Target ${action.wireId} bottom > safe bottom on $widthDp ($edgeLabel): $rect", rect.bottom <= heightDp - 19.5.dp)
                    assertTrue("Target ${action.wireId} overlapped orb on $widthDp ($edgeLabel): $rect vs $orbBounds", !circlesOverlap(rect, orbBounds))
                    action to rect
                }

                // Pairwise zero-overlap check across all 6 circular radial ring buttons
                for (i in targetBounds.indices) {
                    for (j in (i + 1) until targetBounds.size) {
                        val (a1, r1) = targetBounds[i]
                        val (a2, r2) = targetBounds[j]
                        assertTrue("Targets ${a1.wireId} and ${a2.wireId} overlapped on $widthDp ($edgeLabel): $r1 vs $r2", !circlesOverlap(r1, r2))
                    }
                }

                // Caption pills: safe-area bounds, zero overlap vs all 6 buttons, orb, and sibling captions
                val captionBounds = RadialCommandAction.entries.map { action ->
                    val capNode = composeRule.onNodeWithTag("radial_caption_${action.wireId}")
                    capNode.assertIsDisplayed()
                    val cRect = capNode.getUnclippedBoundsInRoot()
                    assertTrue("Caption ${action.wireId} left < 0 on $widthDp ($edgeLabel): $cRect", cRect.left >= 0.dp)
                    assertTrue("Caption ${action.wireId} right > $widthDp ($edgeLabel): $cRect", cRect.right <= widthDp)
                    assertTrue("Caption ${action.wireId} top < safe top on $widthDp ($edgeLabel): $cRect", cRect.top >= 27.5.dp)
                    assertTrue("Caption ${action.wireId} bottom > safe bottom on $widthDp ($edgeLabel): $cRect", cRect.bottom <= heightDp - 19.5.dp)
                    assertTrue("Caption ${action.wireId} overlapped orb on $widthDp ($edgeLabel): $cRect vs $orbBounds", !rectsOverlap(cRect, orbBounds))
                    for ((btnAction, btnRect) in targetBounds) {
                        assertTrue(
                            "Caption ${action.wireId} overlapped button ${btnAction.wireId} on $widthDp ($edgeLabel): $cRect vs $btnRect",
                            !rectsOverlap(cRect, btnRect)
                        )
                    }
                    action to cRect
                }
                for (i in captionBounds.indices) {
                    for (j in (i + 1) until captionBounds.size) {
                        val (c1, r1) = captionBounds[i]
                        val (c2, r2) = captionBounds[j]
                        assertTrue("Captions ${c1.wireId} and ${c2.wireId} overlapped on $widthDp ($edgeLabel): $r1 vs $r2", !rectsOverlap(r1, r2))
                    }
                }
            }

            // Drag orb from trailing edge toward top-left corner -> verify corner safe-area snap to LEADING
            val dragUpPx = (heightDp.value * 0.72f) * densityScale
            composeRule.onNodeWithTag("floating_phi_orb").assertIsDisplayed().performTouchInput {
                swipe(
                    start = center,
                    end = Offset(center.x - dragSpanPx, center.y - dragUpPx),
                    durationMillis = 180
                )
            }
            composeRule.waitForIdle()
            val ctrl = requireNotNull(latestController)
            assertEquals("Expected leading snap on $widthDp", OrbEdge.LEADING, ctrl.position.edge)
            assertRingGeometryAndCaptionNonOverlap("LEADING_CORNER")
            composeRule.onNodeWithTag("radial_ring_scrim").performClick()
            composeRule.waitForIdle()

            // Drag orb back to trailing edge -> verify magnetic snap to TRAILING
            composeRule.onNodeWithTag("floating_phi_orb").performTouchInput {
                swipe(
                    start = center,
                    end = Offset(center.x + dragSpanPx, center.y + dragUpPx * 0.4f),
                    durationMillis = 180
                )
            }
            composeRule.waitForIdle()
            assertEquals("Expected trailing snap on $widthDp", OrbEdge.TRAILING, ctrl.position.edge)

            assertRingGeometryAndCaptionNonOverlap("TRAILING")
            assertEquals(OrbActivityState.RING_OPEN, ctrl.activityState)

            // Exercise all 6 actions
            composeRule.onNodeWithTag("radial_action_voice").performClick()
            composeRule.waitForIdle()
            assertEquals(1, voiceClicks)

            composeRule.onNodeWithTag("floating_phi_orb").performClick()
            composeRule.onNodeWithTag("radial_action_undo").performClick()
            composeRule.waitForIdle()
            assertEquals(1, undoClicks)

            for ((wireId, sheetTag, closeDesc) in listOf(
                Triple("morph_type", "sheet_morph_type", "Close Morph / Type"),
                Triple("switch_app", "sheet_switch_app", "Close Switch App"),
                Triple("privacy_peripherals", "sheet_privacy_peripherals", "Close Privacy & Peripherals"),
                Triple("models", "sheet_models", "Close Models")
            )) {
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                composeRule.onNodeWithTag("radial_action_$wireId").performClick()
                composeRule.waitForIdle()
                composeRule.onNodeWithTag(sheetTag).assertIsDisplayed()
                if (wireId == "switch_app") {
                    composeRule.onNodeWithText("Responsive Studio").performClick()
                    composeRule.waitForIdle()
                    assertEquals("responsive-studio", appSelected)
                } else {
                    composeRule.onNodeWithContentDescription(closeDesc).performClick()
                    composeRule.waitForIdle()
                }
            }
        }
    }

    @Test
    fun responsiveGridHStackAndLayoutTemplatesHaveZeroClippedOrOverlappingBoundsAcrossAllViewports() {
        val viewports = listOf(
            360.dp to 760.dp,
            412.dp to 915.dp,
            680.dp to 820.dp,
            840.dp to 1180.dp,
            1160.dp to 900.dp
        )

        var vpIndex by mutableIntStateOf(0)
        var templateState by mutableStateOf(AppLayoutTemplate.DASHBOARD_GRID)

        composeRule.setContent {
            val (widthDp, heightDp) = viewports[vpIndex]
            val currentTemplate = templateState
            key(vpIndex, currentTemplate) {
                DeviceConfigurationOverride(
                    DeviceConfigurationOverride.ForcedSize(DpSize(widthDp, heightDp))
                ) {
                    SelfwareSubstrateTheme(darkTheme = widthDp >= 600.dp) {
                        val safeArea = SafeAreaInsets(top = 28f, bottom = 20f, leading = 0f, trailing = 0f)
                        BoxWithConstraints(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(SelfwareColors.Canvas)
                        ) {
                            val vp = ViewportMetrics(maxWidth.value, maxHeight.value, safeArea)
                            val bundle = remember(currentTemplate) { sampleGridAndHStackBundle(currentTemplate) }
                            CompositionLocalProvider(LocalViewportMetrics provides vp) {
                                SubstrateRenderer(
                                    bundle = bundle,
                                    appState = emptyMap(),
                                    onStateChanged = { _, _ -> },
                                    onDispatchAction = { _, _, _, _ -> },
                                    onVoicePrompt = {},
                                    onRollback = {},
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    viewportMetrics = vp,
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            }
        }

        for (idx in 0 until 4) {
            composeRule.runOnUiThread {
                vpIndex = idx
                templateState = AppLayoutTemplate.DASHBOARD_GRID
            }
            composeRule.waitForIdle()

            val (widthDp, _) = viewports[idx]
            composeRule.onNodeWithTag("substrate_grid_kpi-grid").assertIsDisplayed()
            val itemRects = listOf("gm1", "gm2", "gm3", "gm4").map { id ->
                val node = composeRule.onNodeWithTag("substrate_grid_item_$id")
                node.assertIsDisplayed()
                val rect = node.getUnclippedBoundsInRoot()
                assertTrue("Grid item $id left < safe on $widthDp: $rect", rect.left >= 15.dp)
                assertTrue("Grid item $id right > $widthDp: $rect", rect.right <= widthDp - 15.dp)
                assertTrue("Grid item $id zero width on $widthDp", rect.width > 60.dp)
                assertTrue("Grid item $id zero height on $widthDp", rect.height > 20.dp)
                id to rect
            }

            // Verify zero pairwise overlap among Grid children
            for (i in itemRects.indices) {
                for (j in (i + 1) until itemRects.size) {
                    val (id1, r1) = itemRects[i]
                    val (id2, r2) = itemRects[j]
                    val overlaps = r1.left < r2.right - 0.5.dp &&
                        r1.right > r2.left + 0.5.dp &&
                        r1.top < r2.bottom - 0.5.dp &&
                        r1.bottom > r2.top + 0.5.dp
                    assertTrue("Grid items $id1 & $id2 overlapped on $widthDp: $r1 vs $r2", !overlaps)
                }
            }

            // On 360dp compact, span=1 & 1 column -> items stacked vertically; on >= 680dp, gm1 & gm2 share row
            val gm1 = itemRects[0].second
            val gm2 = itemRects[1].second
            if (widthDp == 360.dp) {
                assertTrue("Expected stacked 1-column grid on 360dp", gm2.top >= gm1.bottom)
            } else if (widthDp >= 680.dp) {
                assertTrue("Expected multi-column row on $widthDp", gm1.top == gm2.top && gm2.left >= gm1.right)
            }

            // HStack wrapOnCompact: stacked on 360dp, horizontal on >= 412dp
            val b1 = composeRule.onNodeWithText("Log Session").getUnclippedBoundsInRoot()
            val b2 = composeRule.onNodeWithText("Sync Vault").getUnclippedBoundsInRoot()
            assertTrue("Button 1 out of bounds on $widthDp", b1.left >= 0.dp && b1.right <= widthDp)
            assertTrue("Button 2 out of bounds on $widthDp", b2.left >= 0.dp && b2.right <= widthDp)
            if (widthDp == 360.dp) {
                assertTrue("Expected HStack stacked vertically on 360dp", b2.top >= b1.bottom)
            } else {
                assertTrue("Expected HStack side-by-side on $widthDp", b2.left >= b1.right)
            }
        }

        // Verify MasterDetailSplit on BOTH Foldable (680dp) and Tablet (840dp): Grid (master) sits side-by-side with HStack (detail)
        for (splitVpIdx in listOf(2, 3)) {
            composeRule.runOnUiThread {
                vpIndex = splitVpIdx
                templateState = AppLayoutTemplate.MASTER_DETAIL_SPLIT
            }
            composeRule.waitForIdle()
            val masterGrid = composeRule.onNodeWithTag("substrate_grid_kpi-grid").getUnclippedBoundsInRoot()
            val detailBtn = composeRule.onNodeWithText("Log Session").getUnclippedBoundsInRoot()
            assertTrue(
                "Expected MasterDetailSplit side-by-side panes on ${viewports[splitVpIdx].first}: master=$masterGrid, detail=$detailBtn",
                detailBtn.left >= masterGrid.right - 0.5.dp
            )
        }

        // Verify FocusStage (<= 720dp), FeedJournal (<= 820dp), and TrackerLog (<= 1040dp) maxContentWidth constraints on 1160dp
        for ((tpl, maxW) in listOf(
            AppLayoutTemplate.FOCUS_STAGE to 720.dp,
            AppLayoutTemplate.FEED_JOURNAL to 820.dp,
            AppLayoutTemplate.TRACKER_LOG to 1040.dp
        )) {
            composeRule.runOnUiThread {
                vpIndex = 4
                templateState = tpl
            }
            composeRule.waitForIdle()
            val gridRect = composeRule.onNodeWithTag("substrate_grid_kpi-grid").getUnclippedBoundsInRoot()
            assertTrue(
                "Expected $tpl grid width <= $maxW on 1160dp, got ${gridRect.width}",
                gridRect.width <= maxW + 0.5.dp
            )
            assertTrue(
                "Expected $tpl centered on 1160dp, left=${gridRect.left}",
                gridRect.left >= 24.dp
            )
        }
    }

    @Test
    fun imeNonOcclusionKeepsInputsButtonOrbAndRadialRingAboveKeyboardWithoutCorruptingSafeArea() {
        val longForm = MicroAppBundle(
            appId = "ime-regression-tracker",
            name = "IME Regression Tracker",
            version = 1,
            summary = "Edge-to-edge IME non-occlusion regression",
            layoutTemplate = AppLayoutTemplate.TRACKER_LOG,
            ui = UiNode(
                id = "reg_form",
                kind = UiNodeKind.Form,
                title = "Long Form",
                action = "submit",
                children = (0 until 10).map { i ->
                    UiNode(id = "reg_ti_$i", kind = UiNodeKind.TextInput, title = "Field $i", stateKey = "f_$i")
                } + listOf(UiNode(id = "reg_btn", kind = UiNodeKind.Button, title = "Commit Tracker Log", action = "submit"))
            )
        )

        var appStateMap by mutableStateOf<Map<String, String>>(emptyMap())
        var insideDensity = Density(1f)
        var hostView: View? = null
        var observedViewport: ViewportMetrics? = null
        var observedImeDp = 0f

        val androidRule = composeRule as AndroidComposeTestRule<*, *>
        composeRule.runOnUiThread {
            WindowCompat.setDecorFitsSystemWindows(androidRule.activity.window, false)
        }

        composeRule.setContent {
            DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                insideDensity = LocalDensity.current
                hostView = LocalView.current
                observedImeDp = with(insideDensity) { WindowInsets.ime.getBottom(this).toDp().value }
                SelfwareSubstrateTheme {
                    val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 59f, bottom = 34f))
                    val controller = remember { FloatingPhiOrbController(vp) }
                    CompositionLocalProvider(LocalViewportMetrics provides vp) {
                        observedViewport = LocalViewportMetrics.current
                        Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                            SubstrateRenderer(
                                bundle = longForm,
                                appState = appStateMap,
                                onStateChanged = { k, v -> appStateMap = appStateMap + (k to v) },
                                onDispatchAction = { _, _, _, _ -> },
                                onVoicePrompt = {},
                                onRollback = {},
                                reduceMotion = true,
                                viewportMetrics = vp,
                                modifier = Modifier.fillMaxSize()
                            )
                            FloatingPhiOrbOverlay(
                                controller = controller,
                                phiMood = PhiMood.IDLE,
                                phiViseme = PhiViseme.REST,
                                isListening = false,
                                audioLevel = 0f,
                                audioBands = emptyList(),
                                streamingTokenCount = 0,
                                reduceMotion = true,
                                thermalThrottled = false,
                                accentColor = SelfwareColors.Accent,
                                apps = listOf(longForm),
                                activeApp = longForm,
                                canUndo = false,
                                onToggleVoice = {},
                                onUndo = {},
                                onSelectApp = {},
                                onNewMorph = {},
                                morphSheetContent = { Text("Morph") },
                                privacySheetContent = { Text("Privacy") },
                                modelsSheetContent = { Text("Models") },
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            }
        }
        composeRule.waitForIdle()

        val imeDp = 280f
        val view = requireNotNull(hostView)
        fun dispatchIme(dp: Float) {
            val px = (dp * insideDensity.density).roundToInt()
            val rootView = view.rootView
            val base = ViewCompat.getRootWindowInsets(rootView) ?: WindowInsetsCompat.CONSUMED
            val updated = WindowInsetsCompat.Builder(base)
                .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, px))
                .build()
            ViewCompat.dispatchApplyWindowInsets(rootView, updated)
        }

        // Phase 1: Pure 280dp IME inset before focusing TextInput -> verify exact non-double-subtraction & ring clamping
        composeRule.runOnUiThread { dispatchIme(imeDp) }
        composeRule.waitForIdle()

        val maxAllowedBottom = (915f - imeDp + 1f).dp
        val orbBoundsPhase1 = composeRule.onNodeWithTag("floating_phi_orb").getUnclippedBoundsInRoot()
        assertTrue("Orb occluded by IME: $orbBoundsPhase1 (observedImeDp=$observedImeDp)", orbBoundsPhase1.bottom <= maxAllowedBottom)
        assertTrue("Orb breached safe top: $orbBoundsPhase1", orbBoundsPhase1.top >= 58.5.dp)
        // Ensure safeArea.bottom (34dp) was NOT double-subtracted on top of 280dp IME
        assertTrue(
            "Orb bottom double-subtracted safeArea.bottom: $orbBoundsPhase1 (observedImeDp=$observedImeDp)",
            orbBoundsPhase1.bottom >= (915f - imeDp - 12f - 2f).dp
        )

        val vpObserved = requireNotNull(observedViewport)
        assertEquals(59f, vpObserved.safeArea.top, 0.01f)
        assertEquals(34f, vpObserved.safeArea.bottom, 0.01f)

        // Open RadialCommandRing while IME is active and confirm all 6 buttons + captions clear IME
        composeRule.onNodeWithTag("floating_phi_orb").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("radial_ring_overlay").assertIsDisplayed()
        for (action in RadialCommandAction.entries) {
            val btnBounds = composeRule.onNodeWithTag("radial_action_${action.wireId}").getUnclippedBoundsInRoot()
            assertTrue("Radial action ${action.wireId} breached top: $btnBounds", btnBounds.top >= 58.5.dp)
            assertTrue("Radial action ${action.wireId} occluded by IME: $btnBounds", btnBounds.bottom <= maxAllowedBottom)

            val capBounds = composeRule.onNodeWithTag("radial_caption_${action.wireId}").getUnclippedBoundsInRoot()
            assertTrue("Radial caption ${action.wireId} breached top: $capBounds", capBounds.top >= 58.5.dp)
            assertTrue("Radial caption ${action.wireId} occluded by IME: $capBounds", capBounds.bottom <= maxAllowedBottom)
        }

        // Dismiss ring and clear IME -> orb restores cleanly below IME threshold
        composeRule.onNodeWithTag("radial_ring_scrim").performClick()
        composeRule.waitForIdle()
        composeRule.runOnUiThread { dispatchIme(0f) }
        composeRule.waitForIdle()

        val restoredOrbBounds = composeRule.onNodeWithTag("floating_phi_orb").getUnclippedBoundsInRoot()
        assertTrue("Orb failed to restore after IME dismissal: $restoredOrbBounds", restoredOrbBounds.bottom > maxAllowedBottom)
        assertTrue("Orb breached safe bottom after restore: $restoredOrbBounds", restoredOrbBounds.bottom <= (915f - 34f + 1f).dp)

        // Phase 2: Focus Field 9, type input, dispatch 280dp IME, and confirm Field 9 + Commit button + Orb clear IME
        composeRule.onNodeWithText("Field 9").performScrollTo().performClick()
        composeRule.onNodeWithText("Field 9").performTextInput("ime test")
        composeRule.waitForIdle()
        assertEquals("ime test", appStateMap["f_9"])

        composeRule.runOnUiThread { dispatchIme(imeDp) }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("Commit Tracker Log").performScrollTo().assertIsDisplayed()
        val commitBounds = composeRule.onNodeWithText("Commit Tracker Log").getUnclippedBoundsInRoot()
        val field9Bounds = composeRule.onNodeWithText("Field 9").getUnclippedBoundsInRoot()
        val orbBoundsPhase2 = composeRule.onNodeWithTag("floating_phi_orb").getUnclippedBoundsInRoot()

        assertTrue("Commit button occluded by IME: $commitBounds", commitBounds.bottom <= maxAllowedBottom)
        assertTrue("Field 9 occluded by IME: $field9Bounds", field9Bounds.bottom <= maxAllowedBottom)
        assertTrue("Orb occluded by IME: $orbBoundsPhase2", orbBoundsPhase2.bottom <= maxAllowedBottom)
        assertTrue("Orb breached safe top: $orbBoundsPhase2", orbBoundsPhase2.top >= 58.5.dp)
    }
}
