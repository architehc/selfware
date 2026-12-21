package design.selfware.substrate

import android.Manifest
import android.content.pm.FeatureInfo
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.graphics.Color as AndroidColor
import android.graphics.Rect
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.util.Log
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.AndroidBiometricGateManager
import design.selfware.substrate.ui.FullPixelSpatialLayout
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LiveUiSculptorState
import design.selfware.substrate.ui.LiveUiSculptorStudioScreen
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.UnifiedStudioRoute
import design.selfware.substrate.ui.UnifiedStudioSwitcherSection
import design.selfware.substrate.ui.ZERO_BYTES_NBSP
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import kotlin.math.abs

/**
 * Wave 6 Real-Hardware Blindspots Audit Suite:
 * 1. Manifest & Necessary Permissions Audit (API 31 BLE neverForLocation, API 33 POST_NOTIFICATIONS,
 *    USE_BIOMETRIC, NFC, RECORD_AUDIO, CAMERA; strict absence of AD_ID & GPS location; optional
 *    hardware features required=false so tablets & non-NFC hardware remain Play-eligible; zero crash
 *    when runtime permissions are denied).
 * 2. Denied-Permissions Interactive Fallback Audit (quick-voice-morph chips + all 4 local studios
 *    in UnifiedStudioSwitcherSection stay 100% interactive with >= 48dp touch targets, 0 clipping,
 *    Bento adaptation, Light-mode status-bar polarity, and strict 0 B UID TX egress).
 * 3. Native Physical Screen Size, DPI, DisplayCutout, Status-Bar Polarity & Bento Breakpoint Audit
 *    (NO ForcedSize — measures the live physical display on compact phones, standard phones,
 *    QHD+ Ultra phablets, and >= 700dp tablets, proving cutout/status-bar clearance, >= 48dp targets,
 *    0 clipped bounds, SyncSystemBarAppearance dark->light polarity toggle, and strict 0 B egress).
 */
@RunWith(AndroidJUnit4::class)
class ScreenSizeAndPermissionsInstrumentedTest {

    companion object {
        private const val LOG_TAG = "ScreenSizePermAudit"

        private val REQUIRED_DECLARED_PERMISSIONS = listOf(
            Manifest.permission.RECORD_AUDIO,
            Manifest.permission.CAMERA,
            Manifest.permission.USE_BIOMETRIC,
            "android.permission.POST_NOTIFICATIONS",
            "android.permission.BLUETOOTH_SCAN",
            "android.permission.BLUETOOTH_CONNECT",
            Manifest.permission.NFC,
            Manifest.permission.VIBRATE,
            Manifest.permission.INTERNET
        )

        private val FORBIDDEN_DECLARED_PERMISSIONS = listOf(
            "com.google.android.gms.permission.AD_ID",
            Manifest.permission.ACCESS_FINE_LOCATION,
            Manifest.permission.ACCESS_COARSE_LOCATION
        )

        private val OPTIONAL_HARDWARE_FEATURES = listOf(
            PackageManager.FEATURE_CAMERA,
            PackageManager.FEATURE_CAMERA_ANY,
            PackageManager.FEATURE_MICROPHONE,
            PackageManager.FEATURE_NFC,
            PackageManager.FEATURE_BLUETOOTH_LE
        )

        fun classifyDeviceWidthDp(screenWidthDp: Int): String = when {
            screenWidthDp <= 380 -> "compact_phone"
            screenWidthDp <= 599 -> "standard_phone"
            screenWidthDp <= 699 -> "medium_600_699"
            else -> "wide_tablet_bento"
        }
    }

    @get:Rule
    val composeRule = createAndroidComposeRule<ComponentActivity>()

    private data class LiveDisplaySnapshot(
        val configScreenWidthDp: Int,
        val configScreenHeightDp: Int,
        val smallestScreenWidthDp: Int,
        val densityDpi: Int,
        val density: Float,
        val fontScale: Float,
        val windowWidthPx: Int,
        val windowHeightPx: Int,
        val decorWidthPx: Int,
        val decorHeightPx: Int,
        val contentWidthPx: Int,
        val contentHeightPx: Int,
        val contentOffsetLeftDp: Float,
        val contentOffsetTopDp: Float,
        val statusBarTopDp: Float,
        val navBarBottomDp: Float,
        val cutoutTopDp: Float,
        val cutoutBottomDp: Float,
        val cutoutLeftDp: Float,
        val cutoutRightDp: Float,
        val cutoutRectCount: Int,
        val safeTopDp: Float,
        val safeBottomDp: Float,
        val safeLeftDp: Float,
        val safeRightDp: Float
    ) {
        val windowWidthDp: Float get() = windowWidthPx / density
        val windowHeightDp: Float get() = windowHeightPx / density
        val decorWidthDp: Float get() = decorWidthPx / density
        val decorHeightDp: Float get() = decorHeightPx / density
        val safeContentWidthDp: Float get() = (windowWidthDp - safeLeftDp - safeRightDp).coerceAtLeast(0f)

        val deviceClass: String
            get() = classifyDeviceWidthDp(configScreenWidthDp)
    }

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
            val statusInsets = rootInsets?.getInsetsIgnoringVisibility(WindowInsetsCompat.Type.statusBars())
            val navInsets = rootInsets?.getInsetsIgnoringVisibility(WindowInsetsCompat.Type.navigationBars())
            val cutoutInsets = rootInsets?.getInsetsIgnoringVisibility(WindowInsetsCompat.Type.displayCutout())
            val safeInsets = rootInsets?.getInsetsIgnoringVisibility(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val cutoutRects = rootInsets?.displayCutout?.boundingRects?.size ?: 0

            snapshot = LiveDisplaySnapshot(
                configScreenWidthDp = config.screenWidthDp,
                configScreenHeightDp = config.screenHeightDp,
                smallestScreenWidthDp = config.smallestScreenWidthDp,
                densityDpi = config.densityDpi,
                density = density,
                fontScale = config.fontScale,
                windowWidthPx = winBounds.width(),
                windowHeightPx = winBounds.height(),
                decorWidthPx = if (decor.width > 0) decor.width else winBounds.width(),
                decorHeightPx = if (decor.height > 0) decor.height else winBounds.height(),
                contentWidthPx = if (content.width > 0) content.width else winBounds.width(),
                contentHeightPx = if (content.height > 0) content.height else winBounds.height(),
                contentOffsetLeftDp = contentLoc[0] / density,
                contentOffsetTopDp = contentLoc[1] / density,
                statusBarTopDp = (statusInsets?.top ?: 0) / density,
                navBarBottomDp = (navInsets?.bottom ?: 0) / density,
                cutoutTopDp = (cutoutInsets?.top ?: 0) / density,
                cutoutBottomDp = (cutoutInsets?.bottom ?: 0) / density,
                cutoutLeftDp = (cutoutInsets?.left ?: 0) / density,
                cutoutRightDp = (cutoutInsets?.right ?: 0) / density,
                cutoutRectCount = cutoutRects,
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

    private fun awaitStatusBarLightAppearance(expectedLightIconsOnDarkBgFalse: Boolean, label: String) {
        composeRule.waitForIdle()
        composeRule.waitUntil(timeoutMillis = 3_000L) {
            readLightStatusBarAppearance() == expectedLightIconsOnDarkBgFalse
        }
        val actual = readLightStatusBarAppearance()
        assertEquals(
            "$label: expected WindowInsetsControllerCompat.isAppearanceLightStatusBars=$expectedLightIconsOnDarkBgFalse but got $actual",
            expectedLightIconsOnDarkBgFalse,
            actual
        )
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
            "$label: '$tag' clips left safe edge ($leftInWin < ${display.safeLeftDp - 1.5f}): $unclipped",
            leftInWin >= display.safeLeftDp - 1.5f
        )
        assertTrue(
            "$label: '$tag' clips right safe edge ($rightInWin > ${display.decorWidthDp - display.safeRightDp + 1.5f}): $unclipped",
            rightInWin <= display.decorWidthDp - display.safeRightDp + 1.5f
        )
        assertTrue(
            "$label: '$tag' horizontally clipped (clipped=${clipped.width} vs unclipped=${unclipped.width})",
            clipped.width >= unclipped.width - 1.5.dp
        )
        return unclipped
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

    // MARK: - 1. Live PackageManager Manifest & Necessary Permissions Audit + Denied-Permission Zero-Crash

    @Test
    fun manifestPermissionsAndOptionalHardwareFeaturesAudit() {
        val txBefore = measureUidTxBytes()
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val pm = context.packageManager
        val pkg = context.packageName

        val permPkgInfo: PackageInfo = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageInfo(pkg, PackageManager.PackageInfoFlags.of(PackageManager.GET_PERMISSIONS.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.getPackageInfo(pkg, PackageManager.GET_PERMISSIONS)
        }
        val declaredPermissions = permPkgInfo.requestedPermissions?.toList().orEmpty()
        val declaredPermSet = declaredPermissions.toSet()

        for (requiredPerm in REQUIRED_DECLARED_PERMISSIONS) {
            assertTrue(
                "Manifest missing required permission '$requiredPerm'. Declared=$declaredPermissions",
                declaredPermSet.contains(requiredPerm)
            )
        }

        for (forbiddenPerm in FORBIDDEN_DECLARED_PERMISSIONS) {
            assertFalse(
                "Manifest must NOT declare '$forbiddenPerm'. Declared=$declaredPermissions",
                declaredPermSet.contains(forbiddenPerm)
            )
        }

        // Verify BLUETOOTH_SCAN carries neverForLocation flag on API 31+ (Android 12+) so GPS is never forced.
        var bleScanNeverForLocation = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val idx = declaredPermissions.indexOf("android.permission.BLUETOOTH_SCAN")
            assertTrue("BLUETOOTH_SCAN index missing in requestedPermissions", idx >= 0)
            val flags = permPkgInfo.requestedPermissionsFlags?.getOrNull(idx) ?: 0
            bleScanNeverForLocation = (flags and PackageInfo.REQUESTED_PERMISSION_NEVER_FOR_LOCATION) != 0
            assertTrue(
                "BLUETOOTH_SCAN on API ${Build.VERSION.SDK_INT} must carry REQUESTED_PERMISSION_NEVER_FOR_LOCATION (flags=0x${flags.toString(16)})",
                bleScanNeverForLocation
            )
        }

        // Verify optional hardware features never set FLAG_REQUIRED (Play Store tablet/non-NFC eligibility).
        val configPkgInfo: PackageInfo = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageInfo(pkg, PackageManager.PackageInfoFlags.of(PackageManager.GET_CONFIGURATIONS.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.getPackageInfo(pkg, PackageManager.GET_CONFIGURATIONS)
        }
        val featuresByName = configPkgInfo.reqFeatures
            ?.mapNotNull { fi -> fi.name?.let { it to fi } }
            ?.toMap()
            .orEmpty()

        for (feature in OPTIONAL_HARDWARE_FEATURES) {
            val fi = featuresByName[feature]
            assertNotNull(
                "Expected explicit optional <uses-feature android:name=\"$feature\" android:required=\"false\" /> in manifest",
                fi
            )
            val isRequired = (fi!!.flags and FeatureInfo.FLAG_REQUIRED) != 0
            assertFalse(
                "Feature '$feature' must have android:required=\"false\" so tablets/non-NFC devices stay eligible!",
                isRequired
            )
        }

        // Capture live runtime grant status on physical hardware (honest telemetry).
        fun grantLabel(perm: String): String =
            if (ContextCompat.checkSelfPermission(context, perm) == PackageManager.PERMISSION_GRANTED) "granted" else "denied"

        val micStatus = grantLabel(Manifest.permission.RECORD_AUDIO)
        val camStatus = grantLabel(Manifest.permission.CAMERA)
        val notifStatus = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            grantLabel("android.permission.POST_NOTIFICATIONS")
        } else {
            "implicit_pre_api33"
        }
        val bleScanStatus = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            grantLabel("android.permission.BLUETOOTH_SCAN")
        } else {
            "pre_api31"
        }
        val bleConnStatus = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            grantLabel("android.permission.BLUETOOTH_CONNECT")
        } else {
            "pre_api31"
        }

        // Exercise peripheral, biometric, and voice fallback paths cleanly with zero SecurityException/crash.
        val inventoryJson = AndroidPeripheralBridge.probeInventory(context)
        assertFalse(
            "Unmeasured peripheral inventory probe must report airgap_verified=false",
            inventoryJson.optBoolean("airgap_verified", true)
        )
        assertTrue(
            "Peripheral inventory probe must enumerate interfaces without crashing",
            (inventoryJson.optJSONArray("interfaces")?.length() ?: 0) >= 10
        )

        val bleResult = AndroidPeripheralBridge.scanBleOnce(
            context = context,
            serviceUuids = emptyList(),
            timeoutMs = 200L
        )
        assertEquals("ble_gatt", bleResult.optString("interface"))
        assertFalse("Unmeasured BLE scan envelope must carry airgap_verified=false", bleResult.optBoolean("airgap_verified", true))

        val bioAvailability = AndroidBiometricGateManager(context).probeAvailability()
        assertNotNull("Biometric availability probe must return non-null enum", bioAvailability)

        var routedTranscript: String? = null
        val voiceGuide = VoiceGuideManager(context) { transcript ->
            routedTranscript = transcript
        }
        try {
            voiceGuide.openQuickVoiceChipsFallback(
                hint = "Microphone permission not granted · Tap a quick voice morph or type below"
            )
            assertTrue(
                "Quick voice chips fallback must enter Listening state cleanly",
                voiceGuide.state.value is VoiceGuideState.Listening
            )
            assertTrue(
                "Quick voice chips fallback must flag local-only fallback mode",
                voiceGuide.isLocalPcmOnly.value
            )
            val firstChip = VoiceGuideManager.QUICK_VOICE_MORPH_CHIPS.first()
            voiceGuide.selectQuickVoiceChip(firstChip)
            assertEquals(firstChip.instruction, routedTranscript)
            assertTrue(
                "Selecting a quick voice chip must transition to RoutingIntent",
                voiceGuide.state.value is VoiceGuideState.RoutingIntent
            )
        } finally {
            voiceGuide.cancel()
            voiceGuide.shutdown()
        }

        val txDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "ManifestAndPermissionsAudit")
        Log.i(
            LOG_TAG,
            "MANIFEST_AUDIT PASS model=${Build.MODEL} SDK=${Build.VERSION.SDK_INT} " +
                "declared=${declaredPermissions.size} adIdAbsent=true gpsAbsent=true " +
                "bleNeverForLocation=$bleScanNeverForLocation optionalFeaturesVerified=${OPTIONAL_HARDWARE_FEATURES.size} " +
                "runtime[mic=$micStatus,cam=$camStatus,notif=$notifStatus,bleScan=$bleScanStatus,bleConn=$bleConnStatus] " +
                "bio=${bioAvailability.name} TrafficStats UID TX delta=$txDelta B (0 B verified, SDK=${Build.VERSION.SDK_INT})"
        )
    }

    // MARK: - 2. Denied-Permissions Quick Voice Chips & All 4 Local Studios Interactive Audit

    @OptIn(ExperimentalLayoutApi::class)
    @Test
    fun deniedPermissionsQuickVoiceChipsAndLocalStudiosRemainInteractiveOnLiveViewport() {
        val txBefore = measureUidTxBytes()
        enableLiveEdgeToEdgeAndApplyInsets()

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val quickChips = VoiceGuideManager.QUICK_VOICE_MORPH_CHIPS
        assertTrue("Expected at least 3 quick voice morph chips", quickChips.size >= 3)

        var lastRoutedVoiceChip by mutableStateOf<String?>(null)
        var activeStudioRoute by mutableStateOf<UnifiedStudioRoute?>(null)

        val voiceGuide = VoiceGuideManager(context) { transcript ->
            lastRoutedVoiceChip = transcript
        }
        voiceGuide.openQuickVoiceChipsFallback(
            hint = "Permissions denied · Quick voice chips & all 4 local studios remain 100% interactive"
        )

        try {
            composeRule.setContent {
                SelfwareSubstrateTheme(darkTheme = false) {
                    BoxWithConstraints(
                        modifier = Modifier
                            .fillMaxSize()
                            .background(SelfwareColors.Canvas)
                            .safeDrawingPadding()
                            .testTag("perm_fallback_root")
                    ) {
                        val safeWidthDp = maxWidth.value
                        val accent = SelfwareColors.Accent
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .verticalScroll(rememberScrollState())
                                .padding(horizontal = 16.dp, vertical = 14.dp)
                                .testTag("perm_fallback_scroll"),
                            verticalArrangement = Arrangement.spacedBy(12.dp)
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("perm_denied_fallback_banner"),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = "Denied-Permission Local Fallback",
                                    style = MaterialTheme.typography.titleMedium,
                                    fontWeight = FontWeight.Bold,
                                    color = SelfwareColors.TextPrimary,
                                    modifier = Modifier.weight(1f)
                                )
                                HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
                            }

                            Text(
                                text = "Quick Voice Chips (Mic Denied Fallback)",
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextSecondary
                            )

                            FlowRow(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                quickChips.forEachIndexed { idx, chip ->
                                    FilterChip(
                                        selected = lastRoutedVoiceChip == chip.instruction,
                                        onClick = { voiceGuide.selectQuickVoiceChip(chip) },
                                        label = {
                                            Text(
                                                text = chip.label,
                                                fontFamily = FontFamily.Monospace,
                                                fontWeight = FontWeight.SemiBold,
                                                maxLines = 2,
                                                softWrap = true
                                            )
                                        },
                                        modifier = Modifier
                                            .heightIn(min = 48.dp)
                                            .testTag("quick_voice_chip_$idx")
                                    )
                                }
                            }

                            UnifiedStudioSwitcherSection(
                                availableWidthDp = safeWidthDp,
                                accentColor = accent,
                                onSelectStudio = { route -> activeStudioRoute = route }
                            )

                            Text(
                                text = "voice=${lastRoutedVoiceChip ?: "none"} | studio=${activeStudioRoute?.wireId ?: "none"}",
                                fontFamily = FontFamily.Monospace,
                                color = SelfwareColors.TextMuted,
                                modifier = Modifier.testTag("fallback_interaction_receipt")
                            )
                        }
                    }
                }
            }
            composeRule.waitForIdle()

            val display = captureLiveDisplaySnapshot()

            // Verify Light-mode status bar polarity synced by SelfwareSubstrateTheme(darkTheme = false)
            awaitStatusBarLightAppearance(
                expectedLightIconsOnDarkBgFalse = true,
                label = "DeniedPermFallback_LightMode"
            )

            // Verify banner clears status bar + display cutout
            val bannerRect = composeRule.onNodeWithTag("perm_denied_fallback_banner").getUnclippedBoundsInRoot()
            val bannerTopInWin = display.contentOffsetTopDp + bannerRect.top.value
            assertTrue(
                "Fallback banner top ($bannerTopInWin dp) intrudes into status bar/cutout (safeTop=${display.safeTopDp} dp)",
                bannerTopInWin >= display.safeTopDp - 1.5f
            )

            // Verify quick voice chips are >= 48dp, unclipped, and interactive when mic is denied
            quickChips.indices.forEach { idx ->
                assertInteractiveBoundsSafe(
                    tag = "quick_voice_chip_$idx",
                    display = display,
                    label = "QuickVoiceChip_$idx",
                    scrollFirst = true
                )
            }
            composeRule.onNodeWithTag("quick_voice_chip_0").performScrollTo().performClick()
            composeRule.waitForIdle()
            assertEquals(quickChips[0].instruction, lastRoutedVoiceChip)

            // Verify all 4 local studios are >= 48dp, unclipped, zero overlap, and 100% interactive
            val studioCards = UnifiedStudioRoute.entries
            val studioRectsSinglePass = mutableListOf<Pair<String, DpRect>>()
            composeRule.onNodeWithTag(studioCards.first().cardTestTag).performScrollTo()
            composeRule.waitForIdle()
            studioCards.forEach { route ->
                studioRectsSinglePass.add(
                    route.cardTestTag to composeRule.onNodeWithTag(route.cardTestTag).getUnclippedBoundsInRoot()
                )
            }
            assertZeroPairwiseOverlap(studioRectsSinglePass, "UnifiedStudioSwitcher_${display.deviceClass}")

            // Verify responsive Bento column layout on real hardware (2-col on >= 700dp tablets, 1-col on phones)
            val expectedCols = FullPixelSpatialLayout.resolveBentoColumns(
                availableWidthDp = display.safeContentWidthDp,
                fontScale = display.fontScale,
                maxColumns = 2
            )
            val card0 = studioRectsSinglePass[0].second
            val card1 = studioRectsSinglePass[1].second
            if (expectedCols >= 2) {
                assertTrue(
                    "Wide tablet (${display.safeContentWidthDp}dp) expected 2-col Bento side-by-side studio cards, got card0=$card0 card1=$card1",
                    card0.right <= card1.left + 1.0.dp && abs(card0.top.value - card1.top.value) <= 6.0f
                )
            } else {
                assertTrue(
                    "Phone (${display.safeContentWidthDp}dp) expected 1-col stacked studio cards, got card0=$card0 card1=$card1",
                    card0.bottom <= card1.top + 1.0.dp
                )
            }

            studioCards.forEach { route ->
                assertInteractiveBoundsSafe(
                    tag = route.cardTestTag,
                    display = display,
                    label = "StudioCard_${route.wireId}",
                    scrollFirst = true
                )
                composeRule.onNodeWithTag(route.cardTestTag).performClick()
                composeRule.waitForIdle()
                assertEquals(route, activeStudioRoute)
            }

            val txDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "DeniedPermFallbackInteractive")
            Log.i(
                LOG_TAG,
                "FALLBACK_INTERACTIVE PASS model=${Build.MODEL} class=${display.deviceClass} " +
                    "safeWidthDp=${"%.1f".format(display.safeContentWidthDp)} bentoCols=$expectedCols " +
                    "quickChips=${quickChips.size} studiosVerified=${studioCards.size} " +
                    "lightStatusBar=true TrafficStats UID TX delta=$txDelta B (0 B verified, SDK=${Build.VERSION.SDK_INT})"
            )
        } finally {
            voiceGuide.cancel()
            voiceGuide.shutdown()
        }
    }

    // MARK: - 3. Real-Hardware Screen Size, DPI, Cutout, Status Bar Polarity & Breakpoint Audit

    @Test
    fun liveHardwareScreenSizeDpiCutoutStatusBarAndBentoBreakpointAudit() {
        val txBefore = measureUidTxBytes()
        enableLiveEdgeToEdgeAndApplyInsets()

        // Start on bevel_recovery_readiness (Midnight Emerald dark palette -> chip 1 switches to Warm Paper Light AAA!)
        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                LiveUiSculptorStudioScreen(
                    initialState = LiveUiSculptorState.initial(
                        archetypeId = "bevel_recovery_readiness"
                    ),
                    isDualPane = false
                )
            }
        }
        composeRule.waitForIdle()

        val display = captureLiveDisplaySnapshot()
        val expectedBentoCols = FullPixelSpatialLayout.resolveBentoColumns(
            availableWidthDp = display.safeContentWidthDp,
            fontScale = display.fontScale,
            maxColumns = 2
        )
        val expectedDualPane = FullPixelSpatialLayout.shouldUseDualPaneBento(
            availableWidthDp = display.safeContentWidthDp,
            isDualPaneOverride = false,
            fontScale = display.fontScale
        )

        // 1. Verify Dark-mode status bar polarity first (initial MIDNIGHT_EMERALD tokens.isDark == true)
        awaitStatusBarLightAppearance(
            expectedLightIconsOnDarkBgFalse = false,
            label = "LiveSculptor_InitialDarkMode"
        )
        val darkPolarityVerified = !readLightStatusBarAppearance()

        // 2. Verify initial header clears physical status bar + display cutout BEFORE scrolling
        val initialTitleBounds = composeRule.onNodeWithTag("sculptor_archetype_title").getUnclippedBoundsInRoot()
        val initialTitleTopInWin = display.contentOffsetTopDp + initialTitleBounds.top.value
        assertTrue(
            "Archetype title top ($initialTitleTopInWin dp) intrudes into status bar/cutout (safeTop=${display.safeTopDp} dp, cutoutTop=${display.cutoutTopDp} dp)",
            initialTitleTopInWin >= display.safeTopDp - 1.5f
        )

        // 3. Tap 1-click Chip 1 ("Warm Paper · AAA") -> switches to Light mode -> verify SyncSystemBarAppearance flips polarity!
        composeRule.onNodeWithTag("sculptor_jepa_chip_1").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_aaa_badge").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("sculptor_rail_version_tag").performScrollTo().assertTextEquals("v2")

        awaitStatusBarLightAppearance(
            expectedLightIconsOnDarkBgFalse = true,
            label = "LiveSculptor_WarmPaperLightMode"
        )
        val lightPolarityVerified = readLightStatusBarAppearance()

        // 4. Verify native breakpoint layout (2-col Bento Dual-Pane on >= 700dp tablets vs Single-Pane on phones)
        if (expectedDualPane) {
            composeRule.onNodeWithTag("sculptor_dual_pane_root").assertIsDisplayed()
            val rootRect = composeRule.onNodeWithTag("sculptor_dual_pane_root").getUnclippedBoundsInRoot()
            val canvasRect = composeRule.onNodeWithTag("sculptor_dual_pane_canvas").assertIsDisplayed().getUnclippedBoundsInRoot()
            val hingeRect = composeRule.onNodeWithTag("sculptor_dual_pane_hinge_divider").assertIsDisplayed().getUnclippedBoundsInRoot()
            val inspectorRect = composeRule.onNodeWithTag("sculptor_dual_pane_inspector").assertIsDisplayed().getUnclippedBoundsInRoot()

            assertTrue(
                "Dual-pane canvas overlaps hinge divider: canvas=$canvasRect hinge=$hingeRect",
                canvasRect.right <= hingeRect.left + 0.5.dp
            )
            assertTrue(
                "Dual-pane hinge overlaps inspector: hinge=$hingeRect inspector=$inspectorRect",
                hingeRect.right <= inspectorRect.left + 0.5.dp
            )
            val rootTopInWin = display.contentOffsetTopDp + rootRect.top.value
            assertTrue(
                "Dual-pane root top ($rootTopInWin dp) intrudes into safeTop (${display.safeTopDp} dp)",
                rootTopInWin >= display.safeTopDp - 1.5f
            )
            val rootLeftInWin = display.contentOffsetLeftDp + rootRect.left.value
            val rootRightInWin = display.contentOffsetLeftDp + rootRect.right.value
            assertTrue(
                "Dual-pane root clips left safe area ($rootLeftInWin < ${display.safeLeftDp - 1.5f})",
                rootLeftInWin >= display.safeLeftDp - 1.5f
            )
            assertTrue(
                "Dual-pane root clips right safe area ($rootRightInWin > ${display.decorWidthDp - display.safeRightDp + 1.5f})",
                rootRightInWin <= display.decorWidthDp - display.safeRightDp + 1.5f
            )
        } else {
            val singleRect = composeRule.onNodeWithTag("sculptor_single_pane_column")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            val singleTopInWin = display.contentOffsetTopDp + singleRect.top.value
            assertTrue(
                "Single-pane top ($singleTopInWin dp) intrudes into safeTop (${display.safeTopDp} dp)",
                singleTopInWin >= display.safeTopDp - 1.5f
            )
            val singleLeftInWin = display.contentOffsetLeftDp + singleRect.left.value
            val singleRightInWin = display.contentOffsetLeftDp + singleRect.right.value
            assertTrue(
                "Single-pane clips left safe area ($singleLeftInWin < ${display.safeLeftDp - 1.5f})",
                singleLeftInWin >= display.safeLeftDp - 1.5f
            )
            assertTrue(
                "Single-pane clips right safe area ($singleRightInWin > ${display.decorWidthDp - display.safeRightDp + 1.5f})",
                singleRightInWin <= display.decorWidthDp - display.safeRightDp + 1.5f
            )
        }

        // 5. Verify all 4 JEPA chips have >= 48dp targets, 0 clipped bounds, and 0 pairwise overlap in a single scroll pass
        composeRule.onNodeWithTag("sculptor_jepa_chip_1").performScrollTo()
        composeRule.waitForIdle()
        val jepaSinglePassRects = (1..4).map { idx ->
            val tag = "sculptor_jepa_chip_$idx"
            tag to composeRule.onNodeWithTag(tag).getUnclippedBoundsInRoot()
        }
        assertZeroPairwiseOverlap(jepaSinglePassRects, "LiveHardware_JepaRail_${display.deviceClass}")

        for (idx in 1..4) {
            assertInteractiveBoundsSafe(
                tag = "sculptor_jepa_chip_$idx",
                display = display,
                label = "LiveHardware_${display.deviceClass}_JepaChip",
                scrollFirst = true
            )
        }

        // 6. Verify Undo button >= 48dp and unclipped
        assertInteractiveBoundsSafe(
            tag = "sculptor_undo_btn",
            display = display,
            label = "LiveHardware_${display.deviceClass}_Undo",
            scrollFirst = true
        )

        // 7. Verify bottom Full-Pixel Thumb Capsule clears nav bar / bottom cutout, >= 48dp, and toggles cleanly
        val capsuleBounds = assertInteractiveBoundsSafe(
            tag = "sculptor_thumb_capsule_toggle",
            display = display,
            label = "LiveHardware_${display.deviceClass}_ThumbCapsule",
            scrollFirst = false
        )
        val capsuleBottomInWin = display.contentOffsetTopDp + capsuleBounds.bottom.value
        assertTrue(
            "Thumb capsule bottom ($capsuleBottomInWin dp) intrudes into navBar/cutout (max=${display.decorHeightDp - display.safeBottomDp} dp)",
            capsuleBottomInWin <= display.decorHeightDp - display.safeBottomDp + 1.5f
        )

        composeRule.onNodeWithTag("sculptor_thumb_capsule_toggle").performClick()
        composeRule.waitForIdle()
        val fullCanvasBounds = composeRule.onNodeWithTag("sculptor_full_pixel_canvas")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        val fullCanvasTopInWin = display.contentOffsetTopDp + fullCanvasBounds.top.value
        assertTrue(
            "Full-pixel canvas top ($fullCanvasTopInWin dp) intrudes into safeTop (${display.safeTopDp} dp)",
            fullCanvasTopInWin >= display.safeTopDp - 1.5f
        )

        // Toggle back to Light-mode studio view and scroll header into frame for crisp visual capture
        composeRule.onNodeWithTag("sculptor_thumb_capsule_toggle").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("sculptor_archetype_title").performScrollTo().assertIsDisplayed()
        awaitStatusBarLightAppearance(
            expectedLightIconsOnDarkBgFalse = true,
            label = "LiveSculptor_FinalLightMode"
        )

        val txDelta = assertZeroEgress(txBefore, measureUidTxBytes(), "LiveHardwareScreenSizeAudit")
        Log.i(
            LOG_TAG,
            "SCREEN_AUDIT PASS model=${Build.MODEL} manufacturer=${Build.MANUFACTURER} SDK=${Build.VERSION.SDK_INT} " +
                "screenWidthDp=${display.configScreenWidthDp} screenHeightDp=${display.configScreenHeightDp} " +
                "smallestScreenWidthDp=${display.smallestScreenWidthDp} densityDpi=${display.densityDpi} " +
                "density=${"%.2f".format(display.density)} fontScale=${"%.2f".format(display.fontScale)} " +
                "windowPx=${display.windowWidthPx}x${display.windowHeightPx} " +
                "deviceClass=${display.deviceClass} bentoCols=$expectedBentoCols dualPane=$expectedDualPane " +
                "statusBarTopDp=${"%.1f".format(display.statusBarTopDp)} navBarBottomDp=${"%.1f".format(display.navBarBottomDp)} " +
                "cutoutTopDp=${"%.1f".format(display.cutoutTopDp)} cutoutBottomDp=${"%.1f".format(display.cutoutBottomDp)} " +
                "cutoutLeftDp=${"%.1f".format(display.cutoutLeftDp)} cutoutRightDp=${"%.1f".format(display.cutoutRightDp)} " +
                "cutoutRects=${display.cutoutRectCount} safeTopDp=${"%.1f".format(display.safeTopDp)} " +
                "titleTopInWinDp=${"%.1f".format(initialTitleTopInWin)} " +
                "darkStatusBarPolarity=$darkPolarityVerified lightStatusBarPolarity=$lightPolarityVerified " +
                "TrafficStats UID TX delta=$txDelta B (0 B verified, SDK=${Build.VERSION.SDK_INT})"
        )
    }
}
