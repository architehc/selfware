package design.selfware.substrate

import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.graphics.Rect
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.UiNode
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.ui.AutomationDataflowStudioScreen
import design.selfware.substrate.ui.AutomationDataflowStudioState
import design.selfware.substrate.ui.CustomizeAppSheet
import design.selfware.substrate.ui.FullPixelSpatialLayout
import design.selfware.substrate.ui.HardwareExperimentLabStudioScreen
import design.selfware.substrate.ui.HardwareExperimentLabStudioState
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LiveUiSculptorState
import design.selfware.substrate.ui.LiveUiSculptorStudioScreen
import design.selfware.substrate.ui.PaletteGenomeOption
import design.selfware.substrate.ui.SelectedObjectWireContext
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SovereignSaasCoworkStudioScreen
import design.selfware.substrate.ui.SovereignSaasCoworkStudioState
import design.selfware.substrate.ui.UnifiedStudioRoute
import design.selfware.substrate.ui.UnifiedStudioSwitcherSection
import design.selfware.substrate.ui.VisionSelfMaintenanceStudioScreen
import design.selfware.substrate.ui.VisionSelfMaintenanceStudioState
import design.selfware.substrate.ui.ZERO_BYTES_NBSP
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.FileOutputStream
import java.util.Locale
import kotlin.math.abs
import kotlin.math.sqrt

/**
 * BrowserStack Wave 7 Real-Device Visual Validation E2E Suite (Android):
 *
 * 1. App launch + strict `0 B` ambient TrafficStats UID TX egress verification.
 * 2. Unified Studio Rail switching across all registered `UnifiedStudioRoute.entries`
 *    (dynamically covering Studios #1-#8 today and #9 Hardware Experiment Lab /
 *    #10 Sovereign SaaS & Cowork automatically as they are registered), plus live
 *    rendering & distinct screenshot captures for Automation Dataflow and Vision
 *    Self-Maintenance (non-burnable DIY mode so `FLAG_SECURE` never blacks out video).
 * 3. Live UI Sculptor Fresh Styles Dark-vs-Light visual differentiation audit
 *    (dynamically prioritizing `dieter_industrial` vs `nordic_frost` / `eink_monochrome`
 *    and falling back cleanly to `midnight_emerald` / `oled_focus` vs `warm_paper` /
 *    `high_legibility`), asserting luminance delta >= 0.25 and automatic status-bar
 *    polarity flipping (`WindowInsetsControllerCompat.isAppearanceLightStatusBars`).
 * 4. Customize App Sheet direct patch & responsive safe-area / zero-clipping audit
 *    across compact phones, foldables, and tablets.
 *
 * Emits structured `WAVE7_VISUAL_RECEIPT:{...}` JSON lines and `TrafficStats UID TX delta=0 B`
 * log proofs consumed by `scripts/run_browserstack_wave7_apps_and_styles_visual.py`.
 */
@RunWith(AndroidJUnit4::class)
class Wave7AppsAndStylesVisualE2ETest {

    companion object {
        private const val LOG_TAG = "Wave7VisualE2E"
        private const val MIN_DARK_LIGHT_LUMINANCE_DELTA = 0.25

        private val PREFERRED_DARK_STYLE_WIRE_IDS = listOf(
            "dieter_industrial",
            "midnight_emerald",
            "oled_focus",
            "solar_amber"
        )

        private val PREFERRED_LIGHT_STYLE_WIRE_IDS = listOf(
            "nordic_frost",
            "eink_monochrome",
            "warm_paper",
            "high_legibility",
            "tactile_play",
            "swiss_finance"
        )

        private fun classifyDeviceWidthDp(screenWidthDp: Int): String = when {
            screenWidthDp <= 380 -> "compact_phone"
            screenWidthDp <= 599 -> "standard_phone"
            screenWidthDp <= 699 -> "foldable_or_medium"
            else -> "wide_tablet_bento"
        }
    }

    @get:Rule
    val composeRule = createAndroidComposeRule<ComponentActivity>()

    private data class LiveDisplaySnapshot(
        val configScreenWidthDp: Int,
        val configScreenHeightDp: Int,
        val densityDpi: Int,
        val density: Float,
        val fontScale: Float,
        val windowWidthPx: Int,
        val windowHeightPx: Int,
        val decorWidthPx: Int,
        val decorHeightPx: Int,
        val contentOffsetLeftDp: Float,
        val contentOffsetTopDp: Float,
        val safeTopDp: Float,
        val safeBottomDp: Float,
        val safeLeftDp: Float,
        val safeRightDp: Float
    ) {
        val windowWidthDp: Float get() = windowWidthPx / density
        val decorWidthDp: Float get() = decorWidthPx / density
        val decorHeightDp: Float get() = decorHeightPx / density
        val safeContentWidthDp: Float get() = (windowWidthDp - safeLeftDp - safeRightDp).coerceAtLeast(0f)
        val deviceClass: String get() = classifyDeviceWidthDp(configScreenWidthDp)
    }

    private data class BitmapVisualStats(
        val filename: String,
        val width: Int,
        val height: Int,
        val meanLuminance: Double,
        val stdLuminance: Double,
        val lumaBuckets: Int,
        val savedPath: String
    )

    private fun enableLiveEdgeToEdgeAndApplyInsets() {
        composeRule.runOnUiThread {
            val activity = composeRule.activity
            activity.enableEdgeToEdge(
                statusBarStyle = SystemBarStyle.auto(
                    AndroidColor.TRANSPARENT,
                    AndroidColor.TRANSPARENT
                ),
                navigationBarStyle = SystemBarStyle.auto(
                    AndroidColor.TRANSPARENT,
                    AndroidColor.TRANSPARENT
                )
            )
            ViewCompat.requestApplyInsets(activity.window.decorView)
        }
        composeRule.waitForIdle()
    }

    private fun captureLiveDisplaySnapshot(): LiveDisplaySnapshot {
        var snapshot: LiveDisplaySnapshot? = null
        composeRule.runOnUiThread {
            val activity = composeRule.activity
            val config = activity.resources.configuration
            val dm = activity.resources.displayMetrics
            val density = dm.density.coerceAtLeast(0.5f)
            val winBounds = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                activity.windowManager.currentWindowMetrics.bounds
            } else {
                Rect(0, 0, dm.widthPixels, dm.heightPixels)
            }
            val decor = activity.window.decorView
            val content = activity.findViewById<ViewGroup>(android.R.id.content)
            val contentLoc = IntArray(2)
            content.getLocationInWindow(contentLoc)
            val rootInsets = ViewCompat.getRootWindowInsets(decor)
            val safeInsets = rootInsets?.getInsetsIgnoringVisibility(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            snapshot = LiveDisplaySnapshot(
                configScreenWidthDp = config.screenWidthDp,
                configScreenHeightDp = config.screenHeightDp,
                densityDpi = config.densityDpi,
                density = density,
                fontScale = config.fontScale,
                windowWidthPx = winBounds.width(),
                windowHeightPx = winBounds.height(),
                decorWidthPx = if (decor.width > 0) decor.width else winBounds.width(),
                decorHeightPx = if (decor.height > 0) decor.height else winBounds.height(),
                contentOffsetLeftDp = contentLoc[0] / density,
                contentOffsetTopDp = contentLoc[1] / density,
                safeTopDp = (safeInsets?.top ?: 0) / density,
                safeBottomDp = (safeInsets?.bottom ?: 0) / density,
                safeLeftDp = (safeInsets?.left ?: 0) / density,
                safeRightDp = (safeInsets?.right ?: 0) / density
            )
        }
        return requireNotNull(snapshot) { "Failed to capture LiveDisplaySnapshot" }
    }

    private fun readLightStatusBarAppearance(): Boolean {
        var lightStatusBars = false
        composeRule.runOnUiThread {
            val activity = composeRule.activity
            val controller = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
            lightStatusBars = controller.isAppearanceLightStatusBars
        }
        return lightStatusBars
    }

    private fun awaitStatusBarLightAppearance(expectedLight: Boolean, label: String) {
        composeRule.waitForIdle()
        composeRule.waitUntil(timeoutMillis = 3_000L) {
            readLightStatusBarAppearance() == expectedLight
        }
        assertEquals(
            "$label: expected isAppearanceLightStatusBars=$expectedLight",
            expectedLight,
            readLightStatusBarAppearance()
        )
    }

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
        assertEquals(
            "$label: expected strict 0 B UID TX egress, got delta=$delta B (before=$txBefore, after=$txAfter)",
            0L,
            delta
        )
        return delta
    }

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

    private fun assertInteractiveBoundsSafe(
        tag: String,
        display: LiveDisplaySnapshot,
        label: String,
        scrollFirst: Boolean = true,
        minWidthDp: Float = 47.5f,
        minHeightDp: Float = 47.5f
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
            "$label: '$tag' width ${unclipped.width} < ${minWidthDp}dp ($unclipped)",
            unclipped.width.value >= minWidthDp
        )
        assertTrue(
            "$label: '$tag' height ${unclipped.height} < ${minHeightDp}dp ($unclipped)",
            unclipped.height.value >= minHeightDp
        )
        val leftInWin = display.contentOffsetLeftDp + unclipped.left.value
        val rightInWin = display.contentOffsetLeftDp + unclipped.right.value
        assertTrue(
            "$label: '$tag' clips left safe edge ($leftInWin < ${display.safeLeftDp - 1.5f})",
            leftInWin >= display.safeLeftDp - 1.5f
        )
        assertTrue(
            "$label: '$tag' clips right safe edge ($rightInWin > ${display.decorWidthDp - display.safeRightDp + 1.5f})",
            rightInWin <= display.decorWidthDp - display.safeRightDp + 1.5f
        )
        assertTrue(
            "$label: '$tag' horizontally clipped (clipped=${clipped.width} vs unclipped=${unclipped.width})",
            clipped.width >= unclipped.width - 1.5.dp
        )
        return unclipped
    }

    private fun captureAndAuditScreenshot(
        milestoneName: String,
        testStartElapsedMs: Long,
        milestonesOut: MutableList<JSONObject>
    ): BitmapVisualStats {
        composeRule.waitForIdle()
        // Brief settle window so BrowserStack HD screen recorder captures a crisp steady frame.
        SystemClock.sleep(650L)

        val bitmap: Bitmap = runCatching {
            InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
        }.getOrNull() ?: composeRule.onRoot().captureToImage().asAndroidBitmap()

        assertTrue("$milestoneName bitmap width too small: ${bitmap.width}", bitmap.width >= 240)
        assertTrue("$milestoneName bitmap height too small: ${bitmap.height}", bitmap.height >= 320)

        val stepX = (bitmap.width / 48).coerceAtLeast(1)
        val stepY = (bitmap.height / 48).coerceAtLeast(1)
        var count = 0
        var sumY = 0.0
        var sumY2 = 0.0
        val buckets = HashSet<Int>()

        var y = 0
        while (y < bitmap.height) {
            var x = 0
            while (x < bitmap.width) {
                val px = bitmap.getPixel(x, y)
                val r = (px shr 16) and 0xFF
                val g = (px shr 8) and 0xFF
                val b = px and 0xFF
                val luma = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0
                count++
                sumY += luma
                sumY2 += luma * luma
                buckets.add((luma * 16.0).toInt().coerceIn(0, 15))
                x += stepX
            }
            y += stepY
        }

        val meanY = sumY / count.coerceAtLeast(1)
        val stdY = sqrt(((sumY2 / count.coerceAtLeast(1)) - meanY * meanY).coerceAtLeast(0.0))
        assertTrue(
            "$milestoneName appears blank/solid (stdY=${"%.4f".format(Locale.US, stdY)}, buckets=${buckets.size})",
            stdY >= 0.015 && buckets.size >= 3
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val outDir = File(context.getExternalFilesDir(null) ?: context.filesDir, "wave7_visual_captures")
        outDir.mkdirs()
        val filename = "$milestoneName.png"
        val outFile = File(outDir, filename)
        FileOutputStream(outFile).use { fos ->
            bitmap.compress(Bitmap.CompressFormat.PNG, 95, fos)
        }
        assertTrue("Expected PNG saved at ${outFile.absolutePath}", outFile.exists() && outFile.length() > 1024L)

        val elapsedSec = ((SystemClock.elapsedRealtime() - testStartElapsedMs) / 10.0).toInt() / 100.0
        // Hold steady 1.5s after capture so BrowserStack's 1-2 fps MP4 recorder locks crisp frames
        // for every studio and Dark/Light style before the next transition or Activity teardown.
        SystemClock.sleep(1_500L)
        milestonesOut.add(
            JSONObject()
                .put("name", milestoneName)
                .put("elapsed_sec", elapsedSec)
                .put("width", bitmap.width)
                .put("height", bitmap.height)
                .put("mean_luminance", String.format(Locale.US, "%.4f", meanY).toDouble())
                .put("std_luminance", String.format(Locale.US, "%.4f", stdY).toDouble())
        )
        Log.i(
            LOG_TAG,
            "MILESTONE name=$milestoneName t=${"%.2f".format(Locale.US, elapsedSec)}s " +
                "size=${bitmap.width}x${bitmap.height} meanLum=${"%.4f".format(Locale.US, meanY)} " +
                "stdLum=${"%.4f".format(Locale.US, stdY)} buckets=${buckets.size}"
        )

        return BitmapVisualStats(
            filename = filename,
            width = bitmap.width,
            height = bitmap.height,
            meanLuminance = meanY,
            stdLuminance = stdY,
            lumaBuckets = buckets.size,
            savedPath = outFile.absolutePath
        )
    }

    private fun emitWave7Receipt(
        suite: String,
        display: LiveDisplaySnapshot,
        txDeltaBytes: Long,
        milestones: List<JSONObject>,
        assertions: JSONObject
    ) {
        val msArray = JSONArray()
        milestones.forEach { msArray.put(it) }
        val payload = JSONObject()
            .put("suite", suite)
            .put("platform", "android")
            .put("model", Build.MODEL)
            .put("manufacturer", Build.MANUFACTURER)
            .put("sdk_int", Build.VERSION.SDK_INT)
            .put("device_class", display.deviceClass)
            .put("screen_width_dp", display.configScreenWidthDp)
            .put("screen_height_dp", display.configScreenHeightDp)
            .put("density_dpi", display.densityDpi)
            .put("cloud_egress_bytes", txDeltaBytes)
            .put("assertions", assertions)
            .put("milestones", msArray)
        Log.i(LOG_TAG, "WAVE7_VISUAL_RECEIPT:$payload")
        Log.i(
            LOG_TAG,
            "$suite PASS model=${Build.MODEL} class=${display.deviceClass} " +
                "TrafficStats UID TX delta=$txDeltaBytes B (0 B verified, SDK=${Build.VERSION.SDK_INT})"
        )
    }

    private fun resolvePreferredDarkPalette(): PaletteGenomeOption {
        val byWire = PaletteGenomeOption.entries.associateBy { it.wireId.lowercase(Locale.US) }
        for (candidate in PREFERRED_DARK_STYLE_WIRE_IDS) {
            val found = byWire[candidate]
            if (found != null && found.tokens.isDark) return found
        }
        return PaletteGenomeOption.entries.first { it.tokens.isDark }
    }

    private fun resolvePreferredLightPalettes(): List<PaletteGenomeOption> {
        val byWire = PaletteGenomeOption.entries.associateBy { it.wireId.lowercase(Locale.US) }
        val picked = mutableListOf<PaletteGenomeOption>()
        for (candidate in PREFERRED_LIGHT_STYLE_WIRE_IDS) {
            val found = byWire[candidate]
            if (found != null && !found.tokens.isDark && found !in picked) {
                picked.add(found)
            }
        }
        if (picked.isEmpty()) {
            picked.add(PaletteGenomeOption.entries.first { !it.tokens.isDark })
        }
        return picked
    }

    // MARK: - 1. Unified Studio Rail + Studios #7-#10 Visual Switching & Zero Egress Audit

    @Test
    fun unifiedStudioRailSwitchingAutomationVisionAndDynamicStudiosZeroEgress() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        enableLiveEdgeToEdgeAndApplyInsets()

        var activeStudio by mutableStateOf<UnifiedStudioRoute?>(null)
        val clickedStudios = mutableListOf<String>()

        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                val current = activeStudio
                when (current?.wireId) {
                    "automation_dataflow" -> {
                        AutomationDataflowStudioScreen(
                            initialState = AutomationDataflowStudioState.sampleDeterministicState(),
                            onClose = { activeStudio = null }
                        )
                    }
                    "vision_self_maintenance" -> {
                        // Use non-burnable Home/Auto DIY program so FLAG_SECURE never blacks out
                        // BrowserStack HD video or uiAutomation screenshot verification.
                        VisionSelfMaintenanceStudioScreen(
                            initialState = VisionSelfMaintenanceStudioState.sampleDeterministicState(
                                programSlug = "breaker_panel_and_wiring_mapper"
                            ),
                            onClose = { activeStudio = null }
                        )
                    }
                    "hardware_experiment_lab" -> {
                        HardwareExperimentLabStudioScreen(
                            initialState = HardwareExperimentLabStudioState.sampleDeterministicState(),
                            onClose = { activeStudio = null }
                        )
                    }
                    "sovereign_saas_cowork" -> {
                        SovereignSaasCoworkStudioScreen(
                            initialState = SovereignSaasCoworkStudioState.sampleDeterministicState(),
                            onClose = { activeStudio = null }
                        )
                    }
                    else -> {
                        BoxWithConstraints(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(SelfwareColors.Canvas)
                                .safeDrawingPadding()
                                .testTag("wave7_studio_rail_root")
                        ) {
                            val safeWidthDp = maxWidth.value
                            Column(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .verticalScroll(rememberScrollState())
                                    .padding(horizontal = 16.dp, vertical = 14.dp),
                                verticalArrangement = Arrangement.spacedBy(12.dp)
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .testTag("wave7_rail_header"),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Text(
                                        text = "Wave 7 Unified Studio Rail",
                                        style = MaterialTheme.typography.titleMedium,
                                        fontWeight = FontWeight.Bold,
                                        color = SelfwareColors.TextPrimary,
                                        modifier = Modifier.weight(1f)
                                    )
                                    HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
                                }

                                UnifiedStudioSwitcherSection(
                                    availableWidthDp = safeWidthDp,
                                    accentColor = SelfwareColors.Accent,
                                    onSelectStudio = { route ->
                                        clickedStudios.add(route.wireId)
                                        activeStudio = route
                                    }
                                )

                                Text(
                                    text = "active_studio=${current?.wireId ?: "rail"} | registered=${UnifiedStudioRoute.entries.size}",
                                    fontFamily = FontFamily.Monospace,
                                    color = SelfwareColors.TextMuted,
                                    modifier = Modifier.testTag("wave7_active_studio_receipt")
                                )
                            }
                        }
                    }
                }
            }
        }
        composeRule.waitForIdle()

        val display = captureLiveDisplaySnapshot()
        awaitStatusBarLightAppearance(expectedLight = true, label = "Wave7StudioRail_LightMode")

        // Verify header clears physical status bar + display cutout
        val headerRect = composeRule.onNodeWithTag("wave7_rail_header").getUnclippedBoundsInRoot()
        val headerTopInWin = display.contentOffsetTopDp + headerRect.top.value
        assertTrue(
            "Wave 7 header top ($headerTopInWin dp) intrudes into safeTop (${display.safeTopDp} dp)",
            headerTopInWin >= display.safeTopDp - 1.5f
        )

        // Verify all registered UnifiedStudioRoute cards (Studios #1-#8 today, plus #9-#10 once registered!)
        val routes = UnifiedStudioRoute.entries
        assertTrue("Expected at least 8 unified studios registered, got ${routes.size}", routes.size >= 8)

        val cardRects = mutableListOf<Pair<String, DpRect>>()
        composeRule.onNodeWithTag(routes.first().cardTestTag).performScrollTo()
        composeRule.waitForIdle()
        routes.forEach { route ->
            cardRects.add(
                route.cardTestTag to composeRule.onNodeWithTag(route.cardTestTag).getUnclippedBoundsInRoot()
            )
        }
        assertZeroPairwiseOverlap(cardRects, "Wave7UnifiedStudioRail_${display.deviceClass}")

        captureAndAuditScreenshot("01_wave7_unified_studio_rail_light", startMs, milestones)

        // Validate bounds >= 48dp & zero clipping for every registered studio card
        for (route in routes) {
            assertInteractiveBoundsSafe(
                tag = route.cardTestTag,
                display = display,
                label = "Wave7StudioCard_${route.wireId}",
                scrollFirst = true
            )
        }

        // Tap Automation Dataflow Studio (#7) -> verify full screen renders cleanly & capture frame
        val automationRoute = UnifiedStudioRoute.fromWireId("automation_dataflow")
        assertNotNull("Expected automation_dataflow in UnifiedStudioRoute", automationRoute)
        composeRule.onNodeWithTag(automationRoute!!.cardTestTag).performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("automation_dataflow_studio_screen").assertIsDisplayed()
        composeRule.onNodeWithTag("sadg_global_kill_switch_btn").assertIsDisplayed()
        val automationShot = captureAndAuditScreenshot(
            "02_studio_automation_dataflow_light",
            startMs,
            milestones
        )

        // Return to rail -> tap Vision Self-Maintenance Studio (#8) -> verify & capture frame
        composeRule.runOnUiThread { activeStudio = null }
        composeRule.waitForIdle()
        val visionRoute = UnifiedStudioRoute.fromWireId("vision_self_maintenance")
        assertNotNull("Expected vision_self_maintenance in UnifiedStudioRoute", visionRoute)
        composeRule.onNodeWithTag(visionRoute!!.cardTestTag).performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("vision_self_maintenance_studio_screen").assertIsDisplayed()
        composeRule.onNodeWithTag("vsm_prog_breaker_panel_and_wiring_mapper").performScrollTo().assertIsDisplayed()
        val visionShot = captureAndAuditScreenshot(
            "03_studio_vision_self_maintenance_light",
            startMs,
            milestones
        )

        // Return to rail -> tap Studio #9 Hardware Experiment Lab -> verify & capture real-device frame
        composeRule.runOnUiThread { activeStudio = null }
        composeRule.waitForIdle()
        val hwLabRoute = UnifiedStudioRoute.fromWireId("hardware_experiment_lab")
        assertNotNull("Expected hardware_experiment_lab in UnifiedStudioRoute", hwLabRoute)
        composeRule.onNodeWithTag(hwLabRoute!!.cardTestTag).performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("hardware_experiment_lab_studio_screen").assertIsDisplayed()
        composeRule.onNodeWithTag("hwlab_exp_rtl_sdr_adsb_local_radar").performScrollTo().assertIsDisplayed()
        val hwLabShot = captureAndAuditScreenshot(
            "04_studio_hardware_experiment_lab_light",
            startMs,
            milestones
        )

        // Return to rail -> tap Studio #10 Sovereign SaaS & Cowork -> verify & capture real-device frame
        composeRule.runOnUiThread { activeStudio = null }
        composeRule.waitForIdle()
        val saasRoute = UnifiedStudioRoute.fromWireId("sovereign_saas_cowork")
        assertNotNull("Expected sovereign_saas_cowork in UnifiedStudioRoute", saasRoute)
        composeRule.onNodeWithTag(saasRoute!!.cardTestTag).performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sovereign_saas_cowork_studio_screen").assertIsDisplayed()
        composeRule.onNodeWithTag("ssc_sovereign_savings_header").assertIsDisplayed()
        val saasShot = captureAndAuditScreenshot(
            "05_studio_sovereign_saas_cowork_light",
            startMs,
            milestones
        )

        val dynamicStudiosFound = listOf("hardware_experiment_lab", "sovereign_saas_cowork")

        assertTrue(
            "Studios #7-#10 shots must all have non-zero visual richness",
            automationShot.stdLuminance >= 0.015 &&
                visionShot.stdLuminance >= 0.015 &&
                hwLabShot.stdLuminance >= 0.015 &&
                saasShot.stdLuminance >= 0.015
        )

        val txDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "Wave7StudioRailSwitching")
        emitWave7Receipt(
            suite = "wave7_unified_studio_rail",
            display = display,
            txDeltaBytes = txDelta,
            milestones = milestones,
            assertions = JSONObject()
                .put("registered_studios_count", routes.size)
                .put("automation_dataflow_verified", true)
                .put("vision_self_maintenance_verified", true)
                .put("hardware_experiment_lab_verified", true)
                .put("sovereign_saas_cowork_verified", true)
                .put("dynamic_extra_studios_detected", JSONArray(dynamicStudiosFound))
                .put("clicked_studios", JSONArray(clickedStudios))
                .put("zero_cloud_egress", true)
        )
    }

    // MARK: - 2. Fresh Styles Dark vs Light Visual Differentiation & Status-Bar Polarity Audit

    @Test
    fun freshStylesDarkVsLightLuminanceDeltaAndStatusBarContrastAudit() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        enableLiveEdgeToEdgeAndApplyInsets()

        val darkOption = resolvePreferredDarkPalette()
        val lightOptions = resolvePreferredLightPalettes()
        val primaryLight = lightOptions.first()
        val secondaryLight = lightOptions.getOrNull(1)
        var lastWire: SelectedObjectWireContext? = null

        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                LiveUiSculptorStudioScreen(
                    initialState = LiveUiSculptorState.initial(
                        archetypeId = "bevel_recovery_readiness"
                    ),
                    isDualPane = false,
                    onWireContextChanged = { lastWire = it }
                )
            }
        }
        composeRule.waitForIdle()

        val display = captureLiveDisplaySnapshot()

        // Step A: Select Dark Fresh Style (e.g. dieter_industrial / midnight_emerald)
        val darkTag = "sculptor_palette_${darkOption.wireId}"
        assertInteractiveBoundsSafe(
            tag = darkTag,
            display = display,
            label = "Wave7DarkPalette_${darkOption.wireId}",
            scrollFirst = true
        )
        composeRule.onNodeWithTag(darkTag).performClick()
        composeRule.waitForIdle()
        assertEquals(darkOption.wireId, lastWire?.palette?.wireId)

        // Verify Dark-mode status bar polarity (light icons on dark background -> isAppearanceLightStatusBars=false)
        awaitStatusBarLightAppearance(
            expectedLight = false,
            label = "FreshStyle_Dark_${darkOption.wireId}"
        )
        composeRule.onNodeWithTag("sculptor_archetype_title").performScrollTo().assertIsDisplayed()
        val darkShot = captureAndAuditScreenshot(
            "04_sculptor_style_dark_${darkOption.wireId}",
            startMs,
            milestones
        )

        // Step B: Toggle to Light Fresh Style (e.g. nordic_frost / eink_monochrome / warm_paper)
        val lightTag = "sculptor_palette_${primaryLight.wireId}"
        assertInteractiveBoundsSafe(
            tag = lightTag,
            display = display,
            label = "Wave7LightPalette_${primaryLight.wireId}",
            scrollFirst = true
        )
        composeRule.onNodeWithTag(lightTag).performClick()
        composeRule.waitForIdle()
        assertEquals(primaryLight.wireId, lastWire?.palette?.wireId)

        // Verify Light-mode status bar polarity flips cleanly (dark icons on light background -> true!)
        awaitStatusBarLightAppearance(
            expectedLight = true,
            label = "FreshStyle_Light_${primaryLight.wireId}"
        )
        composeRule.onNodeWithTag("sculptor_archetype_title").performScrollTo().assertIsDisplayed()
        val lightShot = captureAndAuditScreenshot(
            "05_sculptor_style_light_${primaryLight.wireId}",
            startMs,
            milestones
        )

        // Verify strict Dark-vs-Light luminance differentiation >= 0.25!
        val lumDelta = lightShot.meanLuminance - darkShot.meanLuminance
        assertTrue(
            "Expected Fresh Styles Light (${primaryLight.wireId}, Y=${"%.3f".format(Locale.US, lightShot.meanLuminance)}) " +
                "minus Dark (${darkOption.wireId}, Y=${"%.3f".format(Locale.US, darkShot.meanLuminance)}) " +
                "luminance delta >= $MIN_DARK_LIGHT_LUMINANCE_DELTA, got ${"%.4f".format(Locale.US, lumDelta)}",
            lumDelta >= MIN_DARK_LIGHT_LUMINANCE_DELTA
        )

        // Step C: If a second distinct Light Fresh Style (e.g. eink_monochrome / high_legibility) exists, capture it too
        var secondaryLightWireId: String? = null
        if (secondaryLight != null) {
            val lightTag2 = "sculptor_palette_${secondaryLight.wireId}"
            assertInteractiveBoundsSafe(
                tag = lightTag2,
                display = display,
                label = "Wave7LightPalette2_${secondaryLight.wireId}",
                scrollFirst = true
            )
            composeRule.onNodeWithTag(lightTag2).performClick()
            composeRule.waitForIdle()
            assertEquals(secondaryLight.wireId, lastWire?.palette?.wireId)
            awaitStatusBarLightAppearance(
                expectedLight = true,
                label = "FreshStyle_Light2_${secondaryLight.wireId}"
            )
            composeRule.onNodeWithTag("sculptor_archetype_title").performScrollTo().assertIsDisplayed()
            captureAndAuditScreenshot(
                "06_sculptor_style_light_${secondaryLight.wireId}",
                startMs,
                milestones
            )
            secondaryLightWireId = secondaryLight.wireId
        }

        val txDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "Wave7FreshStylesPaletteToggle")
        emitWave7Receipt(
            suite = "wave7_fresh_styles_dark_vs_light",
            display = display,
            txDeltaBytes = txDelta,
            milestones = milestones,
            assertions = JSONObject()
                .put("registered_palettes_count", PaletteGenomeOption.entries.size)
                .put("dark_palette_wire_id", darkOption.wireId)
                .put("light_palette_wire_id", primaryLight.wireId)
                .put("secondary_light_palette_wire_id", secondaryLightWireId)
                .put("dark_mean_luminance", String.format(Locale.US, "%.4f", darkShot.meanLuminance).toDouble())
                .put("light_mean_luminance", String.format(Locale.US, "%.4f", lightShot.meanLuminance).toDouble())
                .put("luminance_delta", String.format(Locale.US, "%.4f", lumDelta).toDouble())
                .put("dark_status_bar_polarity_verified", true)
                .put("light_status_bar_polarity_verified", true)
                .put("zero_cloud_egress", true)
        )
    }

    // MARK: - 3. Customize App Sheet Live Direct Edit & Dark/Light Responsive Safe Area Audit

    @Test
    fun customizeAppSheetDirectEditDarkLightAndResponsiveSafeAreaAudit() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val milestones = mutableListOf<JSONObject>()
        enableLiveEdgeToEdgeAndApplyInsets()

        var useDarkTheme by mutableStateOf(false)
        var appliedPatchJson by mutableStateOf<String?>(null)
        val demoBundle = MicroAppBundle(
            appId = "wave7_sovereign_cowork_demo",
            name = "Sovereign Cowork Hub",
            version = 1,
            summary = "Offline local workspace with zero cloud telemetry",
            ui = UiNode(
                id = "root",
                kind = UiNodeKind.VStack,
                title = "Sovereign Cowork Hub"
            ),
            accentHex = "#2563EB"
        )

        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = useDarkTheme) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(SelfwareColors.Canvas)
                        .testTag("wave7_customize_host")
                ) {
                    CustomizeAppSheet(
                        bundle = demoBundle,
                        onApplyPatchJson = { _, patch ->
                            appliedPatchJson = patch
                            null
                        },
                        onRollback = {},
                        onClose = {}
                    )
                }
            }
        }
        composeRule.waitForIdle()

        val display = captureLiveDisplaySnapshot()
        awaitStatusBarLightAppearance(expectedLight = true, label = "CustomizeSheet_LightMode")

        assertInteractiveBoundsSafe(
            tag = "customize_swatch_emerald",
            display = display,
            label = "CustomizeSheet_SwatchEmerald",
            scrollFirst = true,
            minWidthDp = 36.0f,
            minHeightDp = 40.0f
        )
        composeRule.onNodeWithTag("customize_swatch_emerald").performClick()
        composeRule.waitForIdle()

        assertInteractiveBoundsSafe(
            tag = "customize_apply_button",
            display = display,
            label = "CustomizeSheet_ApplyButton",
            scrollFirst = true
        )
        composeRule.onNodeWithTag("customize_apply_button").performClick()
        composeRule.waitForIdle()

        assertNotNull("Expected CustomizeAppSheet to emit patch JSON on Apply", appliedPatchJson)
        assertTrue(
            "Expected applied patch JSON to include emerald hex #059669, got $appliedPatchJson",
            appliedPatchJson!!.contains("#059669", ignoreCase = true)
        )
        val lightCustomizeShot = captureAndAuditScreenshot(
            "07_customize_sheet_style_light",
            startMs,
            milestones
        )

        // Flip to Dark theme & verify polarity + visual luminance delta >= 0.25
        composeRule.runOnUiThread { useDarkTheme = true }
        composeRule.waitForIdle()
        awaitStatusBarLightAppearance(expectedLight = false, label = "CustomizeSheet_DarkMode")
        val darkCustomizeShot = captureAndAuditScreenshot(
            "08_customize_sheet_style_dark",
            startMs,
            milestones
        )

        val customizeDelta = lightCustomizeShot.meanLuminance - darkCustomizeShot.meanLuminance
        assertTrue(
            "Expected CustomizeAppSheet Light-vs-Dark delta >= $MIN_DARK_LIGHT_LUMINANCE_DELTA, got $customizeDelta",
            customizeDelta >= MIN_DARK_LIGHT_LUMINANCE_DELTA
        )

        val expectedBentoCols = FullPixelSpatialLayout.resolveBentoColumns(
            availableWidthDp = display.safeContentWidthDp,
            fontScale = display.fontScale,
            maxColumns = 2
        )
        val txDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "Wave7CustomizeSheetAudit")
        emitWave7Receipt(
            suite = "wave7_customize_sheet_and_safe_area",
            display = display,
            txDeltaBytes = txDelta,
            milestones = milestones,
            assertions = JSONObject()
                .put("patch_applied_emerald", true)
                .put("expected_bento_cols", expectedBentoCols)
                .put("customize_light_dark_delta", String.format(Locale.US, "%.4f", customizeDelta).toDouble())
                .put("zero_cloud_egress", true)
        )
    }
}
