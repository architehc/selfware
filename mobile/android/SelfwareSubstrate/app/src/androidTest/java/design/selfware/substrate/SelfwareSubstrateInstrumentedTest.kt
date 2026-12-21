package design.selfware.substrate

import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.TrafficStats
import android.os.Process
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
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiParametricGeometry
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PhiVisemeMapper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID
import kotlin.math.PI
import kotlin.math.hypot

/**
 * Unified Compose UI & JNI instrumented tests for `MainActivity` across the Radial Command Ring shell,
 * 28-widget substrate parity fixture, `DeviceConditionBridge`, and zero-egress native Rust JNI vault.
 */
@RunWith(AndroidJUnit4::class)
class SelfwareSubstrateInstrumentedTest {

    @get:Rule
    val composeTestRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun rustJniEndToEndVoiceMorphActionRollbackAndZeroEgress() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load on arm64-v8a: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val testId = UUID.randomUUID().toString().replace("-", "").take(12)
        val tempRoot = File(context.cacheDir, "selfware-substrate-e2e-$testId").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val keystoreManager = StrongBoxKeystoreManager(
            context,
            keyAlias = "design.selfware.substrate.test.sub.$testId",
            wrappedKeyFilename = "selfware_test_sub_$testId.gcm",
            isolatedWipeOnly = true
        )
        val uidTxBefore = TrafficStats.getUidTxBytes(Process.myUid())

        try {
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                // 1. Hardware capability probe via native JNI.
                val probe = client.probeDevice()
                assertTrue("Expected positive recommendedMaxContext", probe.recommendedMaxContext > 0)
                assertTrue("Expected non-blank deviceTier", probe.deviceTier.isNotBlank())

                // 2. Turn 1: Create migraine tracker via voiceCommand (v1).
                val streamedChunks = mutableListOf<String>()
                val createResult = client.voiceCommand(
                    transcript = "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart",
                    activeAppId = null
                ) { chunk ->
                    streamedChunks.add(chunk)
                    true
                }
                assertTrue("Expected create voiceCommand ok=true", createResult.ok)
                val bundle = requireNotNull(createResult.bundle) {
                    "Expected MicroAppBundle from voiceCommand"
                }
                val initialState = requireNotNull(createResult.renderedState ?: bundle.renderedState) {
                    "Expected RenderedAppState from voiceCommand"
                }
                assertEquals(1, bundle.version)
                assertTrue(bundle.appId.isNotBlank())
                assertEquals(bundle.appId, initialState.appId)
                assertTrue("Expected streamed tokens during synthesis", streamedChunks.isNotEmpty())

                // 3. Turn 2: Log a severity-7 migraine entry with trigger "bright screens" and verify encrypted data.enc.
                val dispatchResult = client.dispatchAction(
                    appId = bundle.appId,
                    actionId = "append_entry",
                    inputs = mapOf(
                        "date" to "2026-12-03",
                        "severity" to 7,
                        "trigger" to "bright screens",
                        "medication" to "Magnesium 400mg",
                        "symptom" to "Visual aura"
                    )
                )
                assertTrue("Expected dispatchAction ok=true", dispatchResult.ok)
                assertEquals(1, dispatchResult.renderedState.recordCounts["daily_logs"])
                assertEquals("7", dispatchResult.renderedState.metrics["avg_severity"])

                val dataEnc = File(vaultDir, "apps/${bundle.appId}/data.enc")
                assertTrue("Encrypted data.enc must exist on disk", dataEnc.exists() && dataEnc.length() > 32L)
                val rawCipher = String(dataEnc.readBytes(), Charsets.ISO_8859_1)
                assertFalse(
                    "Encrypted data.enc must NOT contain plaintext trigger",
                    rawCipher.contains("bright screens", ignoreCase = true)
                )

                // 4. Turn 3: Voice morph edit v1 -> v2 (medication checklist + dark violet), then rollback to v1.
                val editResult = client.voiceCommand(
                    transcript = "Add a medication checklist and switch the theme to dark violet",
                    activeAppId = bundle.appId
                )
                assertTrue("Expected edit voiceCommand ok=true", editResult.ok)
                val v2Bundle = requireNotNull(editResult.bundle) { "Expected v2 bundle from edit" }
                assertEquals(2, v2Bundle.version)
                assertEquals("#7C3AED", v2Bundle.effectiveAccentHex)
                assertEquals(1, editResult.renderedState?.recordCounts?.get("daily_logs"))

                val rolledBack = client.rollbackMicroApp(bundle.appId, 1L)
                assertEquals(1, rolledBack.version)
                assertEquals(
                    "Encrypted migraine log must survive atomic rollback to v1",
                    1,
                    rolledBack.renderedState?.recordCounts?.get("daily_logs")
                )

                // 5. Strict zero cloud egress verification via Rust PrivacyLedger + Android OS TrafficStats.
                val ledger = client.privacyLedger()
                assertEquals(0L, ledger.cloudBytesSent)
                assertTrue("Expected Air-Gap hard lock active", ledger.airGapLocked)

                val uidTxBytes = TrafficStats.getUidTxBytes(Process.myUid())
                assertTrue(
                    "Expected supported OS UID TX counter before and after test (before=$uidTxBefore, after=$uidTxBytes)",
                    uidTxBefore != TrafficStats.UNSUPPORTED.toLong() &&
                        uidTxBytes != TrafficStats.UNSUPPORTED.toLong() &&
                        uidTxBefore >= 0L &&
                        uidTxBytes >= 0L
                )
                assertEquals(
                    "Expected zero OS UID TX egress delta during test (before=$uidTxBefore, after=$uidTxBytes)",
                    0L,
                    uidTxBytes - uidTxBefore
                )
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun phiMascotGeometryMoodsAndVisemesValidOnDevice() {
        // Verify mirrored Gaussian ears and golden-spiral quarter-turn decay on Android runtime.
        val (lx, ly) = PhiParametricGeometry.headPoint(0.75, PhiParametricGeometry.EARS_REST)
        val (rx, ry) = PhiParametricGeometry.headPoint(PI - 0.75, PhiParametricGeometry.EARS_REST)
        assertEquals(-lx, rx, 1e-9)
        assertEquals(ly, ry, 1e-9)

        val omega = 5.2 * PhiParametricGeometry.CURL_REST
        val deltaU = PI / (2.0 * omega)
        val s1 = PhiParametricGeometry.tailSample(0.15, PhiParametricGeometry.CURL_REST)
        val s2 = PhiParametricGeometry.tailSample(0.15 + deltaU, PhiParametricGeometry.CURL_REST)
        assertEquals(PhiParametricGeometry.PHI, s1.radius / s2.radius, 1e-9)

        // Verify all 12 canonical moods & all 10 Preston Blair visemes.
        assertEquals(12, PhiMood.entries.size)
        for (mood in PhiMood.entries) {
            assertTrue(mood.spec.statusText.startsWith("Phi · "))
            assertEquals(mood, PhiMood.fromId(mood.spec.id))
        }
        assertEquals(10, PhiViseme.entries.size)
        assertEquals(listOf(PhiViseme.FV, PhiViseme.AI), PhiVisemeMapper.mapWordToVisemes("phi").map { it.viseme })
        assertNotNull(PhiVisemeMapper.mapTextToVisemes("Selfware private migraine tracker").firstOrNull())
    }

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
            "Native JNI library failed to load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )
        val readyWithinTimeout = runCatching {
            composeTestRule.waitUntil(timeoutMillis = 12_000L) {
                composeTestRule.activity.isSubstrateClientReadyForTest()
            }
            true
        }.getOrDefault(false)
        assertTrue(
            "MainActivity native substrate client failed to initialize on cold launch (ready=$readyWithinTimeout)",
            readyWithinTimeout && composeTestRule.activity.isSubstrateClientReadyForTest()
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

    @Test
    fun rendersAndInteractsWithAll27WidgetsInCompose() {
        composeTestRule.runOnUiThread {
            composeTestRule.activity.loadTestSeed(DeviceConditionBridge.TEST_SEED_27_WIDGETS)
        }
        composeTestRule.waitForIdle()

        val expectedTags = listOf(
            "widget_VStack_root",
            "widget_SearchBar_sb1",
            "widget_SuggestionChips_chips1",
            "widget_TabGroup_tab1",
            "widget_Card_c1",
            "widget_Grid_gr1",
            "widget_Text_txt1",
            "widget_Markdown_md1",
            "widget_HStack_h1",
            "widget_Metric_m1",
            "widget_ProgressBar_pb1",
            "widget_LineChart_lc1",
            "widget_BarChart_bc1",
            "widget_Form_fm1",
            "widget_Slider_sl1",
            "widget_NumberInput_ni1",
            "widget_SegmentedControl_sc1",
            "widget_DatePicker_dp1",
            "widget_TextInput_ti1",
            "widget_Toggle_tg1",
            "widget_Button_bt1",
            "widget_Checklist_chk1",
            "widget_KanbanBoard_kb1",
            "widget_FlashcardDeck_fc1",
            "widget_List_ls1",
            "widget_Table_tb1",
            "widget_Timer_tm1",
            "widget_VoicePromptButton_vp1"
        )
        assertEquals(UiNodeKind.entries.size, expectedTags.size)
        for (tag in expectedTags) {
            composeTestRule.onNodeWithTag(tag, useUnmergedTree = true).assertExists()
        }

        // Scroll through representative leaf widgets across top, middle, and bottom.
        for (leafTag in listOf(
            "widget_SearchBar_sb1",
            "widget_SuggestionChips_chips1",
            "widget_Grid_gr1",
            "widget_Metric_m1",
            "widget_Slider_sl1",
            "widget_Checklist_chk1",
            "widget_KanbanBoard_kb1",
            "widget_FlashcardDeck_fc1",
            "widget_VoicePromptButton_vp1"
        )) {
            composeTestRule.onNodeWithTag(leafTag, useUnmergedTree = true)
                .performScrollTo()
                .assertIsDisplayed()
        }

        // 1. SuggestionChips tap
        composeTestRule.onNodeWithTag("chip_chips1_0", useUnmergedTree = true)
            .performScrollTo()
            .performClick()
        composeTestRule.waitForIdle()

        // 2. KanbanBoard lane move & quick-add
        composeTestRule.onNodeWithTag("kanban_move_kb1_t1", useUnmergedTree = true)
            .performScrollTo()
            .performClick()
        composeTestRule.onNodeWithTag("kanban_add_input_kb1", useUnmergedTree = true)
            .performScrollTo()
            .performTextInput("Verify Espresso Kanban")
        composeTestRule.onNodeWithTag("kanban_add_kb1", useUnmergedTree = true)
            .performScrollTo()
            .performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithText("Verify Espresso Kanban")
            .performScrollTo()
            .assertIsDisplayed()

        // 3. FlashcardDeck flip + FSRS-5 grade tap
        composeTestRule.onNodeWithTag("flashcard_card_fc1", useUnmergedTree = true)
            .performScrollTo()
            .performClick()
        composeTestRule.onNodeWithText("3.56x with RotatedQ4_0")
            .performScrollTo()
            .assertIsDisplayed()
        composeTestRule.onNodeWithTag("flashcard_grade_fc1_3", useUnmergedTree = true)
            .performScrollTo()
            .performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithText("What does Air-Gap Hard Lock enforce?")
            .performScrollTo()
            .assertIsDisplayed()
    }

    @Test
    fun deviceConditionBridgeTelemetryAndAirGapZeroEgress() {
        composeTestRule.waitUntil(timeoutMillis = 12_000L) {
            composeTestRule.activity.isSubstrateClientReadyForTest()
        }
        val bridge = composeTestRule.activity.deviceConditionBridge
        val baseline = bridge.refresh()
        assertTrue(baseline.biometricStatusLabel.isNotBlank())
        assertTrue(baseline.locationProvider.isNotBlank())
        assertTrue(baseline.networkTransport.isNotBlank())
        assertTrue(baseline.networkGeneration.isNotBlank())
        assertTrue(baseline.cameraCount >= 0)
        assertTrue(baseline.batteryPercent == -1 || baseline.batteryPercent in 0..100)
        assertTrue(
            "Expected supported non-negative OS UID TX counter at baseline on Android device, got ${baseline.uidTxBytes}",
            baseline.uidTxBytes != TrafficStats.UNSUPPORTED.toLong() && baseline.uidTxBytes >= 0L
        )
        assertTrue("Supported UID TX counter must satisfy isUidTxMeasured", baseline.isUidTxMeasured)
        if (baseline.uidTxBytes == 0L) {
            assertTrue("Measured 0 B UID TX must satisfy airGapZeroEgressOk", baseline.airGapZeroEgressOk)
        }

        var biometricResult: Pair<Boolean, String>? = null
        composeTestRule.runOnUiThread {
            bridge.setConditionOverride(
                thermal = MobileThermalLevel.SERIOUS,
                networkGeneration = "2g",
                gpsCoords = 37.7749 to -122.4194,
                biometricMode = "pass",
                cameraLabel = "qr_receipt_fixture.png"
            )
            bridge.authenticate(composeTestRule.activity, "Espresso vault check") { ok, msg ->
                biometricResult = ok to msg
            }
        }
        composeTestRule.waitForIdle()

        val overridden = bridge.snapshot.value
        assertEquals(MobileThermalLevel.SERIOUS, overridden.thermalLevel)
        assertEquals("2g", overridden.networkGeneration)
        assertEquals("simulated_gnss", overridden.locationProvider)
        assertEquals(37.7749, overridden.latitude ?: 0.0, 1e-4)
        assertEquals(-122.4194, overridden.longitude ?: 0.0, 1e-4)
        assertTrue(overridden.cameraFrameReady)
        assertEquals("qr_receipt_fixture.png", overridden.injectedMediaLabel)
        assertEquals(true to "authenticated", biometricResult)

        // Open Sovereign Privacy & Air-Gap Ledger sheet and verify DeviceConditionsCard + Air-Gap 0 B.
        composeTestRule.onNodeWithTag("open_hardened_privacy_quick_btn")
            .performScrollTo()
            .performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithTag("device_conditions_card", useUnmergedTree = true)
            .performScrollTo()
            .assertIsDisplayed()
        val expectedDeviceConditionsBadge = if (baseline.uidTxBytes >= 0L) {
            "AIR-GAP 0 B OK"
        } else {
            "OS TX UNSUPPORTED"
        }
        composeTestRule.onAllNodesWithText(expectedDeviceConditionsBadge, substring = true)
            .onFirst()
            .assertIsDisplayed()

        val uidTxAfter = TrafficStats.getUidTxBytes(Process.myUid())
        assertTrue(
            "Expected supported OS UID TX counter before and after condition transitions (baseline=${baseline.uidTxBytes}, after=$uidTxAfter)",
            baseline.uidTxBytes != TrafficStats.UNSUPPORTED.toLong() &&
                uidTxAfter != TrafficStats.UNSUPPORTED.toLong() &&
                baseline.uidTxBytes >= 0L &&
                uidTxAfter >= 0L
        )
        assertEquals(
            "Expected zero OS UID TX egress delta after condition transitions (baseline=${baseline.uidTxBytes}, after=$uidTxAfter)",
            0L,
            uidTxAfter - baseline.uidTxBytes
        )

        // Verify cross-platform simulation tokens & invalid GPS rejection on live bridge.
        composeTestRule.runOnUiThread {
            bridge.setConditionOverride(
                networkGeneration = "2g-gprs-lossy",
                gpsCoords = 999.0 to -999.0,
                biometricMode = "matched"
            )
        }
        composeTestRule.waitForIdle()
        val crossSnap = bridge.snapshot.value
        assertEquals("cellular", crossSnap.networkTransport)
        assertEquals("2g", crossSnap.networkGeneration)
        assertEquals("enrolled_ready", crossSnap.biometricStatusLabel)
        assertNull("Out-of-bounds GPS coordinates must be rejected", crossSnap.latitude)
        assertNull("Out-of-bounds GPS coordinates must be rejected", crossSnap.longitude)

        composeTestRule.runOnUiThread {
            bridge.setConditionOverride(networkGeneration = "6g-unknown", gpsCoords = null, biometricMode = "failed")
        }
        composeTestRule.waitForIdle()
        val unknownSnap = bridge.snapshot.value
        assertEquals("unknown", unknownSnap.networkTransport)
        assertEquals(0, unknownSnap.downstreamBandwidthKbps)
        assertEquals("none_enrolled", unknownSnap.biometricStatusLabel)

        composeTestRule.runOnUiThread {
            bridge.setConditionOverride(networkGeneration = "reset", gpsCoords = null, biometricMode = null)
            bridge.clearConditionOverrides()
        }
    }

    @Test
    fun intentOverridesRequireDebuggableFlagOnAndroidRuntime() {
        val baseContext = InstrumentationRegistry.getInstrumentation().targetContext
        val simIntent = Intent().apply {
            putExtra(DeviceConditionBridge.EXTRA_SIM_THERMAL, "serious")
            putExtra(DeviceConditionBridge.EXTRA_SIM_NETWORK, "2g")
            putExtra(DeviceConditionBridge.EXTRA_SIM_GPS, "37.7749,-122.4194")
            putExtra(DeviceConditionBridge.EXTRA_SIM_BIOMETRIC, "pass")
            putExtra(DeviceConditionBridge.EXTRA_SIM_CAMERA, "qr_intent_fixture.png")
        }

        val releaseContext = object : ContextWrapper(baseContext) {
            override fun getApplicationInfo(): ApplicationInfo =
                ApplicationInfo(super.getApplicationInfo()).apply {
                    flags = flags and ApplicationInfo.FLAG_DEBUGGABLE.inv()
                }
        }
        val releaseBridge = DeviceConditionBridge(releaseContext)
        releaseBridge.applyIntentOverrides(simIntent)
        val releaseSnap = releaseBridge.snapshot.value
        assertFalse("Release ApplicationInfo must ignore intent overrides", releaseSnap.overrideActive)
        assertNull(releaseSnap.injectedMediaLabel)
        assertFalse(releaseSnap.locationProvider == "simulated_gnss")

        // Programmatic override must still function even when intent overrides are gated off.
        releaseBridge.setConditionOverride(cameraLabel = "espresso_staged.png")
        assertTrue(releaseBridge.snapshot.value.overrideActive)
        assertEquals("espresso_staged.png", releaseBridge.snapshot.value.injectedMediaLabel)
        releaseBridge.clearConditionOverrides()

        val debugContext = object : ContextWrapper(baseContext) {
            override fun getApplicationInfo(): ApplicationInfo =
                ApplicationInfo(super.getApplicationInfo()).apply {
                    flags = flags or ApplicationInfo.FLAG_DEBUGGABLE
                }
        }
        val debugBridge = DeviceConditionBridge(debugContext)
        debugBridge.applyIntentOverrides(simIntent)
        val debugSnap = debugBridge.snapshot.value
        assertTrue("Debuggable ApplicationInfo must honor intent overrides", debugSnap.overrideActive)
        assertEquals(MobileThermalLevel.SERIOUS, debugSnap.thermalLevel)
        assertEquals("2g", debugSnap.networkGeneration)
        assertEquals("simulated_gnss", debugSnap.locationProvider)
        assertEquals(37.7749, debugSnap.latitude ?: 0.0, 1e-4)
        assertEquals(-122.4194, debugSnap.longitude ?: 0.0, 1e-4)
        assertEquals("enrolled_ready", debugSnap.biometricStatusLabel)
        assertEquals("qr_intent_fixture.png", debugSnap.injectedMediaLabel)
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
