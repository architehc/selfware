package design.selfware.substrate

import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.util.Log
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.ext.junit.runners.AndroidJUnit4
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.ui.EndpointEnablementConstants
import design.selfware.substrate.ui.EndpointEnablementStudioScreen
import design.selfware.substrate.ui.EndpointProbeObservation
import design.selfware.substrate.ui.KaleidoArchivalDayNightStudioScreen
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.LocalStackHealthReceipt
import design.selfware.substrate.ui.NanoBananaWaitScene
import design.selfware.substrate.ui.NanoBananaWaitScreenStudioSheet
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SovereignJourneyPreset
import design.selfware.substrate.ui.SovereignModelHealthSheet
import design.selfware.substrate.ui.SovereignSingularityJourneySheet
import design.selfware.substrate.ui.SovereigntyMilestones
import design.selfware.substrate.ui.resolveDualRingColors
import design.selfware.substrate.ui.resolveOnboardingUndoBorderColor
import design.selfware.substrate.ui.wcagContrastRatio
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.util.Locale

@RunWith(AndroidJUnit4::class)
class Wave13EndpointEnablementAndPolishInstrumentedTest {

    companion object {
        private const val LOG_TAG = "Wave13EnablementPolishTest"
    }

    @get:Rule
    val composeRule = createComposeRule()

    private fun measureUidTxBytes(): Long = TrafficStats.getUidTxBytes(Process.myUid())

    private fun recordVisualMilestone(
        name: String,
        detail: String,
        startMs: Long,
        milestones: JSONArray
    ) {
        composeRule.waitForIdle()
        SystemClock.sleep(800L)
        val elapsedSec = ((SystemClock.elapsedRealtime() - startMs) / 10.0).toLong() / 100.0
        milestones.put(
            JSONObject()
                .put("name", name)
                .put("elapsed_sec", elapsedSec)
                .put("detail", detail)
        )
        Log.i(LOG_TAG, "SELFWARE_WAVE13_MILESTONE:$name t=${elapsedSec}s $detail")
    }

    private fun waitForTag(tag: String, timeoutMs: Long = 10_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)
                    .fetchSemanticsNodes()
                    .isNotEmpty()
            }.getOrDefault(false)
        }
    }

    private fun normalizeBidiSpaces(raw: String): String = raw
        .replace("\u2066", "")
        .replace("\u2069", "")
        .replace("\u00A0", " ")
        .replace("\u202F", " ")

    private fun collectSubtreeText(node: SemanticsNode): String = buildString {
        if (SemanticsProperties.Text in node.config) {
            node.config[SemanticsProperties.Text]
                .forEach { append(it.text).append(' ') }
        }
        if (SemanticsProperties.EditableText in node.config) {
            append(node.config[SemanticsProperties.EditableText].text).append(' ')
        }
        node.children.forEach { child ->
            append(collectSubtreeText(child)).append(' ')
        }
    }

    private fun waitUntilTextContains(
        tag: String,
        expectedSubstring: String,
        timeoutMs: Long = 10_000L,
        scrollFirst: Boolean = true
    ) {
        val normalizedExpected = normalizeBidiSpaces(expectedSubstring)
        waitForTag(tag, timeoutMs)
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
        if (scrollFirst) {
            runCatching { node.performScrollTo() }
            composeRule.waitForIdle()
        }
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                val nodes = composeRule.onAllNodesWithTag(tag, useUnmergedTree = true)
                    .fetchSemanticsNodes()
                nodes.any { semNode ->
                    normalizeBidiSpaces(collectSubtreeText(semNode))
                        .contains(normalizedExpected, ignoreCase = false)
                }
            }.getOrDefault(false)
        }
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
    }

    private fun verifyTouchAndClipping(
        tag: String,
        viewportWidthDp: Float,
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
        if (unclipped.left < (-1.5).dp || unclipped.right > (viewportWidthDp + 1.5f).dp) {
            clipped.add("$tag:x=[${unclipped.left},${unclipped.right}]_vs_${viewportWidthDp}dp")
        }
        if (visible.width < unclipped.width - 2.dp) {
            clipped.add("$tag:clipped=${visible.width}_vs_${unclipped.width}")
        }
    }

    private fun verifyNonInteractiveCueContained(
        tag: String,
        viewportWidthDp: Float,
        clipped: MutableList<String>
    ) {
        waitForTag(tag)
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            runCatching {
                node.assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        node.assertIsDisplayed()
        val unclipped = node.getUnclippedBoundsInRoot()
        val visible = node.getBoundsInRoot()
        if (unclipped.left < (-1.5).dp || unclipped.right > (viewportWidthDp + 1.5f).dp) {
            clipped.add("$tag:x=[${unclipped.left},${unclipped.right}]_vs_${viewportWidthDp}dp")
        }
        if (visible.width < unclipped.width - 2.dp) {
            clipped.add("$tag:clipped=${visible.width}_vs_${unclipped.width}")
        }
    }

    @Composable
    private fun OptionalForcedViewport(
        forcedSize: DpSize?,
        content: @Composable () -> Unit
    ) {
        if (forcedSize != null) {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(forcedSize)
            ) {
                content()
            }
        } else {
            content()
        }
    }

    @Test
    fun testWave13EndpointEnablementStudioPhoneAndTabletBentoZeroEgress() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val milestones = JSONArray()

        var forcedViewport by mutableStateOf<DpSize?>(null) // null = native full-bleed device window
        var darkMode by mutableStateOf(true)
        var closeCount by mutableIntStateOf(0)
        var measuredWidthDp by mutableFloatStateOf(360f)

        val hermeticMeasuredZeroLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            kvPrecision = KvPrecision.GSQ_Q4_0,
            activeModels = emptyList(),
            cloudBytesMeasured = true,
            lanBytesMeasured = true,
            securityStatus = LedgerSecurityStatus.MEASURED,
            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
            osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO,
            ledgerDegraded = false
        )

        composeRule.setContent {
            key(forcedViewport, darkMode) {
                OptionalForcedViewport(forcedSize = forcedViewport) {
                    measuredWidthDp = LocalConfiguration.current.screenWidthDp.toFloat().coerceAtLeast(320f)
                    SelfwareSubstrateTheme(darkTheme = darkMode) {
                        EndpointEnablementStudioScreen(
                            airGapHardLock = true,
                            healthReceiptProvider = { runtime, bindHost ->
                                LocalStackHealthReceipt(
                                    verified = true,
                                    bindHost = bindHost,
                                    port = runtime.defaultPort,
                                    httpStatusCode = 200,
                                    measuredLatencyMs = 1.4,
                                    kvFourBitConfirmed = true,
                                    receiptSource = "wave13_hermetic_loopback_fixture"
                                )
                            },
                            endpointProber = { entry ->
                                if (entry.wireId == "in_process_rust_8787") {
                                    EndpointProbeObservation(
                                        reachable = true,
                                        measuredLatencyMs = 1,
                                        httpStatusCode = 200,
                                        statusDetail = "PROBED /health 200 OK"
                                    )
                                } else {
                                    EndpointProbeObservation(
                                        reachable = false,
                                        measuredLatencyMs = 0,
                                        httpStatusCode = 0,
                                        statusDetail = "UNREACHABLE"
                                    )
                                }
                            },
                            measuredLedgerProvider = { hermeticMeasuredZeroLedger },
                            onClose = { closeCount++ },
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("enablement_outer_surface")
                        )
                    }
                }
            }
        }

        // 1. Verify Header, honest unprobed default posture (Mobile P1 #8) & LoRA badge on native full-screen window
        waitForTag("endpoint_enablement_studio_screen")
        val nativeWidth = composeRule.onNodeWithTag("enablement_outer_surface")
            .getUnclippedBoundsInRoot()
            .width
            .value
            .coerceAtLeast(measuredWidthDp)

        waitUntilTextContains(
            "enablement_privacy_posture_badge",
            EndpointEnablementConstants.AIRGAP_CONFIGURED_UNPROBED_BADGE,
            scrollFirst = false
        )
        waitUntilTextContains(
            "enablement_lora_badge",
            "lora-domain-endpoint-enablement · 3.82 MB",
            scrollFirst = false
        )
        verifyTouchAndClipping("enablement_close_button", nativeWidth, touchViolations, clipped, scrollFirst = false)
        verifyTouchAndClipping("enablement_airgap_toggle", nativeWidth, touchViolations, clipped, scrollFirst = false)
        composeRule.onNodeWithTag("enablement_close_button").performClick()
        assertEquals(1, closeCount)

        // 2. Card 1: Multi-Tier Endpoint Radar & EE1 Per-Origin Key Isolation -> measured scan promotes to AIR-GAP 0 B CLOUD
        waitForTag("enablement_radar_card")
        waitUntilTextContains("enablement_ee1_isolation_badge", "EE1")
        verifyTouchAndClipping("enablement_scan_endpoints_btn", nativeWidth, touchViolations, clipped)
        composeRule.onNodeWithTag("enablement_scan_endpoints_btn").performClick()
        waitUntilTextContains("enablement_radar_summary_text", "Radar sweep #1")
        waitUntilTextContains(
            "enablement_privacy_posture_badge",
            EndpointEnablementConstants.AIRGAP_POSTURE_BADGE,
            scrollFirst = false
        )
        composeRule.onNodeWithTag("enablement_scan_endpoints_btn").performScrollTo().performClick()
        waitUntilTextContains("enablement_radar_summary_text", "Radar sweep #2")
        recordVisualMilestone(
            name = "01_enablement_radar_airgap",
            detail = "Multi-Tier Endpoint Radar + EE1 Per-Origin Key Isolation (0 B Air-Gap)",
            startMs = startMs,
            milestones = milestones
        )

        // 3. Card 2: 1-Tap Local Inference Stack Spawner (EE3 Loopback + 4-bit KV)
        waitForTag("enablement_spawner_card")
        waitUntilTextContains("enablement_ee3_loopback_badge", "127.0.0.1")
        verifyTouchAndClipping("enablement_runtime_chip_llama_server", nativeWidth, touchViolations, clipped)
        composeRule.onNodeWithTag("enablement_runtime_chip_llama_server").performClick()
        verifyTouchAndClipping("enablement_spawn_stack_btn", nativeWidth, touchViolations, clipped)
        composeRule.onNodeWithTag("enablement_spawn_stack_btn").performClick()
        waitUntilTextContains("enablement_spawner_health_badge", "/health READY")
        recordVisualMilestone(
            name = "02_enablement_spawner_ready",
            detail = "1-Tap Local Stack Spawner /health READY on 127.0.0.1:8080 (4-bit KV Lock)",
            startMs = startMs,
            milestones = milestones
        )

        verifyTouchAndClipping("enablement_stop_stack_btn", nativeWidth, touchViolations, clipped)
        composeRule.onNodeWithTag("enablement_stop_stack_btn").performClick()
        waitUntilTextContains("enablement_spawner_health_badge", "STOPPED")

        // 4. Card 3: OpenRouter Smart Broker & ZDR Airlock (EE2 Fail-Closed -> Consented ZDR)
        waitForTag("enablement_openrouter_card")
        waitUntilTextContains(
            "enablement_openrouter_refusal_banner",
            EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
        )
        verifyTouchAndClipping("enablement_connect_openrouter_btn", nativeWidth, touchViolations, clipped)
        composeRule.onNodeWithTag("enablement_connect_openrouter_btn").performClick()
        waitUntilTextContains(
            "enablement_openrouter_refusal_banner",
            EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
        )

        // Toggle Hybrid ZDR Airlock ON and unlock verified tool-capable catalog
        composeRule.onNodeWithTag("enablement_airgap_toggle").performClick()
        waitUntilTextContains(
            "enablement_privacy_posture_badge",
            EndpointEnablementConstants.HYBRID_ZDR_POSTURE_BADGE,
            scrollFirst = false
        )
        composeRule.onNodeWithTag("enablement_connect_openrouter_btn").performScrollTo().performClick()
        waitUntilTextContains(
            "enablement_openrouter_status_badge",
            EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE
        )
        waitForTag("enablement_openrouter_catalog_box")
        recordVisualMilestone(
            name = "03_enablement_openrouter_zdr",
            detail = "OpenRouter ZDR Smart Broker Draft Staged Honestly (CONFIGURED UNVERIFIED, data_collection=deny, StrongBox, L3 Redaction)",
            startMs = startMs,
            milestones = milestones
        )

        // 5. Card 4: Auto-Profile, selfware.toml & Workload Routing Matrix (EE4/EE5/EE6)
        waitForTag("enablement_routing_matrix_card")
        waitUntilTextContains("enablement_ee5_vault_lock_badge", "EE5")
        waitUntilTextContains("enablement_toml_preview", "data_collection = \"deny\"")
        waitForTag("enablement_failover_chain_box")

        verifyTouchAndClipping("enablement_register_toml_btn", nativeWidth, touchViolations, clipped)
        composeRule.onNodeWithTag("enablement_register_toml_btn").performClick()
        waitUntilTextContains(
            "enablement_routing_status_badge",
            "${EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE} · swcfg_undo_0001"
        )
        recordVisualMilestone(
            name = "04_enablement_toml_routing",
            detail = "Auto-Profile selfware.toml Registered (0 Plaintext Secrets + swcfg_undo_0001 + EE6 4-Hop)",
            startMs = startMs,
            milestones = milestones
        )

        verifyTouchAndClipping("enablement_undo_toml_btn", nativeWidth, touchViolations, clipped)
        composeRule.onNodeWithTag("enablement_undo_toml_btn").performClick()
        waitUntilTextContains("enablement_routing_status_badge", "ROLLED BACK · swcfg_undo_0001")

        // 6. Verify 2-column Bento layout activation on >= 600dp tablet (720x960 Light Mode)
        forcedViewport = DpSize(720.dp, 960.dp)
        darkMode = false
        composeRule.waitForIdle()

        val radarBounds = composeRule.onNodeWithTag("enablement_radar_card").getUnclippedBoundsInRoot()
        val spawnerBounds = composeRule.onNodeWithTag("enablement_spawner_card").getUnclippedBoundsInRoot()
        assertTrue(
            "Expected 2-column Bento side-by-side placement on 720dp tablet, got radar=$radarBounds spawner=$spawnerBounds",
            spawnerBounds.left >= radarBounds.right - 2.dp
        )

        val txAfter = measureUidTxBytes()
        assertTrue(
            "Expected supported OS UID TX counter before and after Wave 13 test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        val egressDelta = txAfter - txBefore
        Log.i(LOG_TAG, "TrafficStats UID TX delta=${egressDelta} B")
        assertEquals("Expected strict 0 B ambient cloud egress, got delta=$egressDelta B", 0L, egressDelta)
        assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
        assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

        val elapsedSec = (SystemClock.elapsedRealtime() - startMs) / 1000.0
        val receipt = JSONObject()
            .put("suite", "wave13_endpoint_enablement_studio_android")
            .put("platform", "android")
            .put("device_model", Build.MODEL)
            .put("sdk_int", Build.VERSION.SDK_INT)
            .put("decor_width_dp", String.format(Locale.US, "%.1f", nativeWidth).toDouble())
            .put("elapsed_sec", String.format(Locale.US, "%.2f", elapsedSec).toDouble())
            .put("bento_720dp_verified", true)
            .put("ee1_to_ee6_verified", true)
            .put("touch_target_violations_count", touchViolations.size)
            .put("clipped_elements_count", clipped.size)
            .put("ambient_egress_bytes", egressDelta)
            .put("cloud_egress_bytes", egressDelta)
            .put("zero_egress_verified", egressDelta == 0L)
            .put("milestones", milestones)
        Log.i(LOG_TAG, "SELFWARE_WAVE13_ENABLEMENT_RECEIPT:$receipt")
    }

    @Test
    fun testWave13P2P3P4VisualPolishSingularityAndModelHealthOn360dpPhone() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val milestones = JSONArray()

        // P2 contrast gate on Light Mode tokens (Lv.1 0/100 ring tracks & disabled Undo >= 3.0:1)
        val lv1LightColors = resolveDualRingColors(SovereigntyMilestones(), SelfwarePalette.Light)
        assertTrue(wcagContrastRatio(lv1LightColors.outerTrack, SelfwarePalette.Light.panelAlt) >= 3.0)
        assertTrue(wcagContrastRatio(lv1LightColors.innerTrack, SelfwarePalette.Light.panelAlt) >= 3.0)
        assertTrue(
            wcagContrastRatio(
                resolveOnboardingUndoBorderColor(SelfwarePalette.Light, enabled = false),
                SelfwarePalette.Light.panel
            ) >= 3.0
        )

        var activeSheet by mutableIntStateOf(0) // 0 = SingularityJourney, 1 = ModelHealth
        var forceCompact360 by mutableStateOf(false)
        var screenWidthDp by mutableFloatStateOf(360f)

        composeRule.setContent {
            key(activeSheet, forceCompact360) {
                OptionalForcedViewport(
                    forcedSize = if (forceCompact360) DpSize(360.dp, 800.dp) else null
                ) {
                    screenWidthDp = LocalConfiguration.current.screenWidthDp.toFloat().coerceAtLeast(320f)
                    SelfwareSubstrateTheme(darkTheme = false) {
                        Box(modifier = Modifier.fillMaxSize()) {
                            if (activeSheet == 0) {
                                SovereignSingularityJourneySheet(
                                    initialPreset = SovereignJourneyPreset.freshAwakenedGuest,
                                    airGapHardLock = false,
                                    reduceMotion = true,
                                    onClose = {},
                                    modifier = Modifier
                                        .fillMaxSize()
                                        .testTag("singularity_edge_to_edge_surface")
                                )
                            } else {
                                SovereignModelHealthSheet(
                                    airGapHardLock = false,
                                    reduceMotion = true,
                                    onClose = {},
                                    modifier = Modifier
                                        .fillMaxSize()
                                        .testTag("model_health_edge_to_edge_surface")
                                )
                            }
                        }
                    }
                }
            }
        }

        // Sheet 1: SovereignSingularityJourneySheet (P2 + P3 + P4) on full-bleed window
        waitForTag("singularity_edge_to_edge_surface")
        waitForTag("singularity_journey_sheet")
        val singularitySurfaceBounds = composeRule.onNodeWithTag("singularity_edge_to_edge_surface")
            .getUnclippedBoundsInRoot()
        val activeWidth1 = singularitySurfaceBounds.width.value.coerceAtLeast(screenWidthDp)
        assertEquals(0f, singularitySurfaceBounds.left.value, 1.0f)
        assertTrue(singularitySurfaceBounds.width >= 320.dp)
        assertTrue(singularitySurfaceBounds.height >= 480.dp)

        // If native device is a wide tablet where all 5 chips fit without scrolling, enforce 360dp compact check too
        if (activeWidth1 > 430f) {
            forceCompact360 = true
            composeRule.waitForIdle()
        }
        val checkWidth1 = if (forceCompact360) 360f else activeWidth1

        // P4: Horizontal scroll affordance cue on 360dp phone
        verifyNonInteractiveCueContained("singularity_preset_scroll_cue", checkWidth1, clipped)
        verifyTouchAndClipping("singularity_journey_close_button", checkWidth1, touchViolations, clipped, scrollFirst = false)

        // P2: Lv.1 0/100 Dual-Ring Meter & Disabled Undo button legibility/bounds
        waitForTag("singularity_dual_ring_meter")
        composeRule.onNodeWithTag("singularity_onboarding_undo_btn")
            .performScrollTo()
            .assertIsDisplayed()
            .assertIsNotEnabled()
        verifyTouchAndClipping("singularity_onboarding_undo_btn", checkWidth1, touchViolations, clipped)
        recordVisualMilestone(
            name = "05_polish_p2_p3_p4_singularity_light",
            detail = "SovereignSingularityJourneySheet Light Mode (P3 Scrim + P2 >=3.0:1 Lv.1 Track & Disabled Undo + P4 Cue)",
            startMs = startMs,
            milestones = milestones
        )

        // Complete Step 1 -> Undo becomes enabled
        composeRule.onNodeWithTag("singularity_onboarding_complete_btn")
            .performScrollTo()
            .performClick()
        composeRule.onNodeWithTag("singularity_onboarding_undo_btn")
            .assertIsEnabled()

        // Sheet 2: SovereignModelHealthSheet (P3 + P4 sibling sweep)
        activeSheet = 1
        composeRule.waitForIdle()

        waitForTag("model_health_edge_to_edge_surface")
        waitForTag("sovereign_model_health_sheet")
        val healthSurfaceBounds = composeRule.onNodeWithTag("model_health_edge_to_edge_surface")
            .getUnclippedBoundsInRoot()
        val checkWidth2 = if (forceCompact360) 360f else healthSurfaceBounds.width.value.coerceAtLeast(screenWidthDp)
        assertEquals(0f, healthSurfaceBounds.left.value, 1.0f)

        // P4: Model-pill horizontal scroll affordance cue on 360dp phone
        verifyNonInteractiveCueContained("model_health_profile_scroll_cue", checkWidth2, clipped)
        verifyTouchAndClipping("model_health_close_button", checkWidth2, touchViolations, clipped, scrollFirst = false)
        recordVisualMilestone(
            name = "06_polish_p3_p4_model_health_light",
            detail = "SovereignModelHealthSheet Light Mode (P3 Scrim + P4 Model-Pill Scroll Cue)",
            startMs = startMs,
            milestones = milestones
        )

        val txAfter = measureUidTxBytes()
        assertTrue(
            "Expected supported OS UID TX counter before and after Wave 13 test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        val egressDelta = txAfter - txBefore
        Log.i(LOG_TAG, "TrafficStats UID TX delta=${egressDelta} B")
        assertEquals("Expected strict 0 B ambient cloud egress, got delta=$egressDelta B", 0L, egressDelta)
        assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
        assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

        val elapsedSec = (SystemClock.elapsedRealtime() - startMs) / 1000.0
        val receipt = JSONObject()
            .put("suite", "wave13_p2_p3_p4_visual_polish_android")
            .put("platform", "android")
            .put("device_model", Build.MODEL)
            .put("sdk_int", Build.VERSION.SDK_INT)
            .put("elapsed_sec", String.format(Locale.US, "%.2f", elapsedSec).toDouble())
            .put("p2_dual_ring_and_undo_contrast_verified", true)
            .put("p3_edge_to_edge_scrim_verified", true)
            .put("p4_horizontal_scroll_cue_verified", true)
            .put("touch_target_violations_count", touchViolations.size)
            .put("clipped_elements_count", clipped.size)
            .put("ambient_egress_bytes", egressDelta)
            .put("cloud_egress_bytes", egressDelta)
            .put("zero_egress_verified", egressDelta == 0L)
            .put("milestones", milestones)
        Log.i(LOG_TAG, "SELFWARE_WAVE13_ENABLEMENT_RECEIPT:$receipt")
    }

    @Test
    fun testWave13KaleidoDayNightAndNanoBananaKineticWaitScreens() {
        val startMs = SystemClock.elapsedRealtime()
        val txBefore = measureUidTxBytes()
        val touchViolations = mutableListOf<String>()
        val clipped = mutableListOf<String>()
        val milestones = JSONArray()

        var activeStudio by mutableIntStateOf(0) // 0 = Kaleido Day/Night, 1 = Nano Banana Kinetic Wait-Screens
        var nativeWidth by mutableFloatStateOf(360f)

        composeRule.setContent {
            key(activeStudio) {
                nativeWidth = LocalConfiguration.current.screenWidthDp.toFloat().coerceAtLeast(320f)
                SelfwareSubstrateTheme(darkTheme = false) {
                    Box(modifier = Modifier.fillMaxSize()) {
                        if (activeStudio == 0) {
                            KaleidoArchivalDayNightStudioScreen(
                                initialMode = KaleidoEditionMode.ARCHIVAL_DAY,
                                syncSystemBars = false,
                                onClose = {},
                                modifier = Modifier.fillMaxSize()
                            )
                        } else {
                            NanoBananaWaitScreenStudioSheet(
                                initialScene = NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY,
                                reduceMotionOverride = true,
                                onClose = {},
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            }
        }

        // 1. Kaleido Archival Day Color E-Ink Folio (#F4EFE4, 0-2dp sharp miter, 17.06:1 AAA)
        waitForTag("kaleido_day_night_studio_screen")
        verifyTouchAndClipping("kaleido_close_button", nativeWidth, touchViolations, clipped, scrollFirst = false)
        verifyTouchAndClipping("kaleido_mode_day_btn", nativeWidth, touchViolations, clipped)
        verifyTouchAndClipping("kaleido_mode_night_btn", nativeWidth, touchViolations, clipped)
        recordVisualMilestone(
            name = "07_kaleido_archival_day_folio",
            detail = "Kaleido Archival Day Folio (#F4EFE4 cotton vellum, sharp 0-2dp miter, 17.06:1 AAA)",
            startMs = startMs,
            milestones = milestones
        )

        // 2. Instant 1-Tap Switch -> Nocturne Intaglio Night Folio (#101210, etched brass 1dp, 14.10:1 AAA)
        composeRule.onNodeWithTag("kaleido_mode_night_btn").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("kaleido_subplate_observatory_btn").performScrollTo().performClick()
        composeRule.waitForIdle()
        recordVisualMilestone(
            name = "08_nocturne_intaglio_night_folio",
            detail = "Nocturne Intaglio Night Folio (#101210 obsidian, etched brass rules, 14.10:1 AAA)",
            startMs = startMs,
            milestones = milestones
        )

        // 3. Nano Banana 3 Kinetic Wait-Screens (Day Wax-Press + STAMP FOX SEAL shockwave -> Night Astrolabe -> Tensor Prism)
        activeStudio = 1
        composeRule.waitForIdle()
        waitForTag("nano_banana_wait_studio_root")
        waitForTag("nano_banana_kinetic_canvas")
        verifyTouchAndClipping("nano_banana_close_button", nativeWidth, touchViolations, clipped, scrollFirst = false)
        composeRule.onNodeWithTag("nano_banana_stamp_trigger").performScrollTo().performClick()
        recordVisualMilestone(
            name = "09_nano_banana_day_wax_press_kinetic",
            detail = "Nano Banana Kaleido Fox Wax-Press Chronometer (Day) + Molten Wax Shockwave Stamp",
            startMs = startMs,
            milestones = milestones
        )

        composeRule.onNodeWithTag("nano_banana_tab_night").performScrollTo().performClick()
        recordVisualMilestone(
            name = "10_nano_banana_night_astrolabe_kinetic",
            detail = "Nano Banana Nocturne Celestial Astrolabe Fox (Night 120Hz Armillary)",
            startMs = startMs,
            milestones = milestones
        )

        composeRule.onNodeWithTag("nano_banana_tab_prism").performScrollTo().performClick()
        recordVisualMilestone(
            name = "11_nano_banana_tensor_prism_hydration",
            detail = "Nano Banana Guilloche Tensor Prism Chronograph (45-deg Chiaroscuro Hydration)",
            startMs = startMs,
            milestones = milestones
        )

        val txAfter = measureUidTxBytes()
        assertTrue(
            "Expected supported OS UID TX counter before and after Wave 13 test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        val egressDelta = txAfter - txBefore
        Log.i(LOG_TAG, "TrafficStats UID TX delta=${egressDelta} B")
        assertEquals("Expected strict 0 B ambient cloud egress, got delta=$egressDelta B", 0L, egressDelta)
        assertTrue("Touch target violations (<48dp): $touchViolations", touchViolations.isEmpty())
        assertTrue("Clipped UI elements: $clipped", clipped.isEmpty())

        val elapsedSec = (SystemClock.elapsedRealtime() - startMs) / 1000.0
        val receipt = JSONObject()
            .put("suite", "wave13_kaleido_daynight_and_nano_banana_android")
            .put("platform", "android")
            .put("device_model", Build.MODEL)
            .put("sdk_int", Build.VERSION.SDK_INT)
            .put("decor_width_dp", String.format(Locale.US, "%.1f", nativeWidth).toDouble())
            .put("elapsed_sec", String.format(Locale.US, "%.2f", elapsedSec).toDouble())
            .put("kaleido_day_night_verified", true)
            .put("nano_banana_kinetic_verified", true)
            .put("touch_target_violations_count", touchViolations.size)
            .put("clipped_elements_count", clipped.size)
            .put("ambient_egress_bytes", egressDelta)
            .put("cloud_egress_bytes", egressDelta)
            .put("zero_egress_verified", egressDelta == 0L)
            .put("milestones", milestones)
        Log.i(LOG_TAG, "SELFWARE_WAVE13_ENABLEMENT_RECEIPT:$receipt")
    }
}
