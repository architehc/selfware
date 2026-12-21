package design.selfware.substrate

import android.content.Intent
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.AndroidSubstrateApiProbe
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.ChainRollbackState
import design.selfware.substrate.bridge.ChainRollbackTarget
import design.selfware.substrate.bridge.ChainStepOutcome
import design.selfware.substrate.bridge.ChainedVoiceDispatchResult
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.PqDeviceIdentityPublic
import design.selfware.substrate.bridge.PqKeyShredReceipt
import design.selfware.substrate.bridge.PqRecoveryKeyExport
import design.selfware.substrate.bridge.ShamirRecoveryKitModel
import design.selfware.substrate.bridge.ShamirShareMetadataModel
import design.selfware.substrate.bridge.SovereignSafHelper
import design.selfware.substrate.bridge.VaultSecurityPayload
import design.selfware.substrate.bridge.VoiceClarificationPayload
import design.selfware.substrate.bridge.WorkspaceSharePackage
import design.selfware.substrate.bridge.buildAndroidShareIntent
import design.selfware.substrate.ui.AndroidBiometricAvailability
import design.selfware.substrate.ui.BiometricGateAuthenticating
import design.selfware.substrate.ui.BiometricGateResult
import design.selfware.substrate.ui.ChainExecutionTimelineCard
import design.selfware.substrate.ui.ClarificationSheetContent
import design.selfware.substrate.ui.LocalViewportMetrics
import design.selfware.substrate.ui.PqSovereignWalletCallbacks
import design.selfware.substrate.ui.PqSovereignWalletScreen
import design.selfware.substrate.ui.SafeAreaInsets
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.ViewportMetrics
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Live Jetpack Compose Material 3 Visual Positioning & Accessibility Guideline Audit Suite on `TestAVD`:
 * - Audits `ClarificationSheetContent` (standard + critical biometric), `PqSovereignWalletScreen`,
 *   and `ChainExecutionTimelineCard` across compact (`360x800`), flagship (`412x915`), tablet
 *   (`1280x800`), `fontScale = 2.0f`, and `LayoutDirection.Rtl`.
 * - Enforces `>= 48.dp` touch targets, safe-area inset containment, zero sibling overlap, zero
 *   unexpected clipping, and verified RTL mirroring.
 * - Verifies live Android `FileProvider` Share Intent, SAF read-only helper, and `AndroidSubstrateApiProbe`
 *   canonical JSON with strict `0 B` UID TX cloud egress.
 */
@RunWith(AndroidJUnit4::class)
class VisualGuidelineAuditComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    private data class AuditProfile(
        val name: String,
        val widthDp: Dp,
        val heightDp: Dp,
        val fontScale: Float,
        val layoutDirection: LayoutDirection,
        val darkTheme: Boolean,
        val safeTopDp: Dp = 28.dp,
        val safeBottomDp: Dp = 20.dp
    )

    private val auditProfiles: List<AuditProfile> = listOf(
        AuditProfile("compact_360x800", 360.dp, 800.dp, 1.0f, LayoutDirection.Ltr, darkTheme = false),
        AuditProfile("flagship_412x915_dark", 412.dp, 915.dp, 1.0f, LayoutDirection.Ltr, darkTheme = true),
        AuditProfile("tablet_1280x800", 1280.dp, 800.dp, 1.0f, LayoutDirection.Ltr, darkTheme = false),
        AuditProfile("compact_360x800_fontScale_2.0", 360.dp, 800.dp, 2.0f, LayoutDirection.Ltr, darkTheme = false),
        AuditProfile("compact_360x800_RTL", 360.dp, 800.dp, 1.0f, LayoutDirection.Rtl, darkTheme = false)
    )

    private class StubBiometricGate : BiometricGateAuthenticating {
        override fun probeAvailability(): AndroidBiometricAvailability = AndroidBiometricAvailability.READY
        override fun hardwarePostureLabel(): String = "strongbox"
        override suspend fun authenticate(
            nonce: String,
            intentSummary: String,
            title: String,
            subtitle: String
        ): BiometricGateResult = BiometricGateResult.Approved(
            BiometricApprovalProofModel(
                challengeNonce = nonce,
                intentSha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                hsmPosture = "strongbox",
                attestationPayload = "deadbeef",
                verifiedAtUnix = 1765530500L
            )
        )
    }

    private fun sampleIdentity(): PqDeviceIdentityPublic = PqDeviceIdentityPublic(
        version = 2,
        kemAlgorithm = "ML-KEM-768",
        sigAlgorithm = "ML-DSA-65",
        aeadAlgorithm = "AES-256-GCM",
        recoveryFingerprintHex = "a1b2c3d4e5f60718293a4b5c6d7e8f90",
        didSwpq1 = "did:swpq1:a1b2c3d4e5f60718293a4b5c6d7e8f90",
        kemPublicKeySha256 = "11223344556677889900aabbccddeeff",
        dsaPublicKeySha256 = "ffeeddccbbaa00998877665544332211",
        kemPublicKeyBytes = 1184,
        dsaPublicKeyBytes = 1952,
        cloudBytesSent = 0L
    )

    private fun stubWalletCallbacks(id: PqDeviceIdentityPublic): PqSovereignWalletCallbacks =
        PqSovereignWalletCallbacks(
            onLoadIdentity = { id },
            onExportRecoveryKey = {
                PqRecoveryKeyExport(true, "swpq1test", id.recoveryFingerprintHex, id.kemPublicKeySha256, id.dsaPublicKeySha256, 0L)
            },
            onSplitShamirShares = { m, n, _ ->
                ShamirRecoveryKitModel(m, n, id.recoveryFingerprintHex, (1..n).map { "swpqs1share$it" }, 0L)
            },
            onDecodeShamirShare = { ShamirShareMetadataModel(1, 2, 3, 1, "a1b2c3d4") },
            onReconstructShamirShares = { _, _ -> id },
            onApprovePreparedIntent = { _, _ -> "ok" },
            onToggleBurnableSession = { VaultSecurityPayload("security_status", "ok", burnableActive = it) },
            onBurnSessionNow = { VaultSecurityPayload("wipe_ephemeral_session", "ok", burnableActive = false) },
            onShredIdentity = { PqKeyShredReceipt(true, 2, true, true, 0L, "shredded") }
        )

    private fun rectsOverlap(a: DpRect, b: DpRect): Boolean =
        a.left < b.right - 0.5.dp &&
            a.right > b.left + 0.5.dp &&
            a.top < b.bottom - 0.5.dp &&
            a.bottom > b.top + 0.5.dp

    private fun assertZeroPairwiseOverlap(
        rects: List<Pair<String, DpRect>>,
        contextLabel: String
    ) {
        for (i in rects.indices) {
            for (j in (i + 1) until rects.size) {
                val (n1, r1) = rects[i]
                val (n2, r2) = rects[j]
                assertFalse(
                    "$contextLabel: sibling overlap between '$n1' ($r1) and '$n2' ($r2)",
                    rectsOverlap(r1, r2)
                )
            }
        }
    }

    private fun assertMaterial3InteractiveTarget(
        tag: String,
        profile: AuditProfile,
        screenLabel: String,
        checkVerticalSafeArea: Boolean = true,
        scrollFirst: Boolean = false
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
            "$screenLabel [${profile.name}]: target '$tag' width ${unclipped.width} < 48.dp Material 3 min ($unclipped)",
            unclipped.width >= 47.5.dp
        )
        assertTrue(
            "$screenLabel [${profile.name}]: target '$tag' height ${unclipped.height} < 48.dp Material 3 min ($unclipped)",
            unclipped.height >= 47.5.dp
        )
        assertTrue(
            "$screenLabel [${profile.name}]: target '$tag' bleeds past leading edge ($unclipped)",
            unclipped.left >= -0.5.dp
        )
        assertTrue(
            "$screenLabel [${profile.name}]: target '$tag' bleeds past trailing edge ${profile.widthDp} ($unclipped)",
            unclipped.right <= profile.widthDp + 0.5.dp
        )
        assertTrue(
            "$screenLabel [${profile.name}]: target '$tag' unexpectedly horizontally clipped (clipped=${clipped.width} vs unclipped=${unclipped.width})",
            clipped.width >= unclipped.width - 1.5.dp
        )
        if (checkVerticalSafeArea) {
            assertTrue(
                "$screenLabel [${profile.name}]: target '$tag' breaches top safe area ${profile.safeTopDp} ($unclipped)",
                unclipped.top >= profile.safeTopDp - 0.5.dp
            )
            assertTrue(
                "$screenLabel [${profile.name}]: target '$tag' breaches bottom safe area ${profile.heightDp - profile.safeBottomDp} ($unclipped)",
                unclipped.bottom <= profile.heightDp - profile.safeBottomDp + 0.5.dp
            )
        }
        return unclipped
    }

    private fun assertElementContainedWithoutHorizontalClipping(
        tag: String,
        profile: AuditProfile,
        screenLabel: String
    ): DpRect {
        val node = composeRule.onNodeWithTag(tag)
        node.assertIsDisplayed()
        val unclipped = node.getUnclippedBoundsInRoot()
        val clipped = node.getBoundsInRoot()
        assertTrue(
            "$screenLabel [${profile.name}]: node '$tag' bleeds past leading edge ($unclipped)",
            unclipped.left >= -0.5.dp
        )
        assertTrue(
            "$screenLabel [${profile.name}]: node '$tag' bleeds past trailing edge ${profile.widthDp} ($unclipped)",
            unclipped.right <= profile.widthDp + 0.5.dp
        )
        assertTrue(
            "$screenLabel [${profile.name}]: node '$tag' horizontally clipped (clipped=${clipped.width} vs unclipped=${unclipped.width})",
            clipped.width >= unclipped.width - 1.5.dp
        )
        return unclipped
    }

    // MARK: - 1. ClarificationSheet (Standard + Critical Biometric) Material 3 Audit

    @Test
    fun auditClarificationSheetStandardAndBiometricAcrossAllViewportsFontScaleAndRtl() {
        var profileIdx by mutableIntStateOf(0)
        var modeIdx by mutableIntStateOf(0) // 0 = standard, 1 = critical biometric

        val standardPayload = VoiceClarificationPayload(
            domain = "currency",
            question = "Which default currency should your offline expense tracker use?",
            options = listOf("USD ($)", "EUR (€)", "GBP (£)", "JPY (¥)"),
            riskLevel = "low",
            requiresBiometric = false,
            dismissible = true,
            confirmationNonce = "swconf_m3_0123456789",
            pendingTool = "create_micro_app",
            pendingTarget = "expense_tracker"
        )
        val criticalPayload = VoiceClarificationPayload(
            domain = "destructive_confirm",
            question = "Permanently shred the encrypted local vault and post-quantum keys?",
            options = listOf("Shred Local Vault", "Export Recovery Kit"),
            riskLevel = "critical",
            requiresBiometric = true,
            dismissible = false,
            confirmationNonce = "swbio_m3_9f8e7d6c5b4a",
            pendingTool = "shred_pq_identity",
            pendingTarget = "did:swpq1:a1b2...8f90"
        )

        composeRule.setContent {
            val profile = auditProfiles[profileIdx]
            val activePayload = if (modeIdx == 0) standardPayload else criticalPayload
            key(profileIdx, modeIdx) {
                DeviceConfigurationOverride(
                    DeviceConfigurationOverride.ForcedSize(DpSize(profile.widthDp, profile.heightDp))
                ) {
                    val baseDensity = LocalDensity.current
                    val overriddenDensity = Density(baseDensity.density, fontScale = profile.fontScale)
                    val safeArea = SafeAreaInsets(
                        top = profile.safeTopDp.value,
                        bottom = profile.safeBottomDp.value
                    )
                    val vp = ViewportMetrics(profile.widthDp.value, profile.heightDp.value, safeArea)
                    CompositionLocalProvider(
                        LocalDensity provides overriddenDensity,
                        LocalLayoutDirection provides profile.layoutDirection,
                        LocalViewportMetrics provides vp
                    ) {
                        SelfwareSubstrateTheme(darkTheme = profile.darkTheme) {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .background(SelfwareColors.Canvas)
                                    .padding(top = profile.safeTopDp, bottom = profile.safeBottomDp)
                            ) {
                                ClarificationSheetContent(
                                    payload = activePayload,
                                    biometricGate = StubBiometricGate(),
                                    onSelectOption = { _, _ -> },
                                    onCancel = {},
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(SelfwareColors.Panel)
                                )
                            }
                        }
                    }
                }
            }
        }

        var ltrDismissLeft = 0.dp
        var rtlDismissLeft = 0.dp

        for (idx in auditProfiles.indices) {
            val profile = auditProfiles[idx]

            // Standard 1-tap option pills mode
            composeRule.runOnUiThread {
                profileIdx = idx
                modeIdx = 0
            }
            composeRule.waitForIdle()

            val badgeRect = assertElementContainedWithoutHorizontalClipping("v44_clarify_risk_badge", profile, "ClarificationSheet(std)")
            val dismissRect = assertMaterial3InteractiveTarget(
                "v44_clarify_dismiss",
                profile,
                "ClarificationSheet(std)",
                checkVerticalSafeArea = true
            )
            assertZeroPairwiseOverlap(
                listOf("risk_badge" to badgeRect, "dismiss" to dismissRect),
                "ClarificationSheet(std) header [${profile.name}]"
            )
            if (profile.name == "compact_360x800") ltrDismissLeft = dismissRect.left
            if (profile.name == "compact_360x800_RTL") rtlDismissLeft = dismissRect.left

            // Scroll bottom pill into view first so all 4 pills are measured at the exact same scroll offset
            if (profile.fontScale > 1.0f) {
                composeRule.onNodeWithTag("v44_clarify_pill_3").performScrollTo()
                composeRule.waitForIdle()
            }
            val pillRects = (0 until 4).map { i ->
                val tag = "v44_clarify_pill_$i"
                tag to assertMaterial3InteractiveTarget(
                    tag,
                    profile,
                    "ClarificationSheet(std)",
                    checkVerticalSafeArea = profile.fontScale <= 1.0f,
                    scrollFirst = false
                )
            }
            assertZeroPairwiseOverlap(pillRects, "ClarificationSheet(std) pills [${profile.name}]")

            // Critical biometric confirmation mode
            composeRule.runOnUiThread { modeIdx = 1 }
            composeRule.waitForIdle()

            assertElementContainedWithoutHorizontalClipping("v44_clarify_risk_badge", profile, "ClarificationSheet(bio)")
            assertElementContainedWithoutHorizontalClipping("v44_clarify_context_card", profile, "ClarificationSheet(bio)")

            // Scroll bottom CTA into view first so Cancel & Confirm are measured at the exact same scroll offset
            composeRule.onNodeWithTag("v44_biometric_cancel").performScrollTo()
            composeRule.waitForIdle()
            val cancelRect = assertMaterial3InteractiveTarget(
                "v44_biometric_cancel",
                profile,
                "ClarificationSheet(bio)",
                checkVerticalSafeArea = profile.fontScale <= 1.0f,
                scrollFirst = false
            )
            val confirmRect = assertMaterial3InteractiveTarget(
                "v44_biometric_confirm",
                profile,
                "ClarificationSheet(bio)",
                checkVerticalSafeArea = profile.fontScale <= 1.0f,
                scrollFirst = false
            )
            assertZeroPairwiseOverlap(
                listOf("cancel" to cancelRect, "confirm" to confirmRect),
                "ClarificationSheet(bio) CTA row [${profile.name}]"
            )
        }

        // Verify RTL genuinely mirrors header dismiss icon from trailing (right) to leading (left)
        assertTrue(
            "Expected dismiss button to mirror in RTL (LTR left=$ltrDismissLeft, RTL left=$rtlDismissLeft)",
            ltrDismissLeft > 240.dp && rtlDismissLeft < 120.dp
        )
    }

    // MARK: - 2. PqSovereignWalletScreen Material 3 Audit

    @Test
    fun auditPqSovereignWalletScreenAcrossAllViewportsFontScaleAndRtl() {
        var profileIdx by mutableIntStateOf(0)
        val identity = sampleIdentity()

        composeRule.setContent {
            val profile = auditProfiles[profileIdx]
            key(profileIdx) {
                DeviceConfigurationOverride(
                    DeviceConfigurationOverride.ForcedSize(DpSize(profile.widthDp, profile.heightDp))
                ) {
                    val baseDensity = LocalDensity.current
                    val overriddenDensity = Density(baseDensity.density, fontScale = profile.fontScale)
                    val safeArea = SafeAreaInsets(
                        top = profile.safeTopDp.value,
                        bottom = profile.safeBottomDp.value
                    )
                    val vp = ViewportMetrics(profile.widthDp.value, profile.heightDp.value, safeArea)
                    CompositionLocalProvider(
                        LocalDensity provides overriddenDensity,
                        LocalLayoutDirection provides profile.layoutDirection,
                        LocalViewportMetrics provides vp
                    ) {
                        SelfwareSubstrateTheme(darkTheme = profile.darkTheme) {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .background(SelfwareColors.Canvas)
                                    .padding(top = profile.safeTopDp, bottom = profile.safeBottomDp)
                            ) {
                                PqSovereignWalletScreen(
                                    callbacks = stubWalletCallbacks(identity),
                                    biometricGate = StubBiometricGate(),
                                    hardwareSecurityLevelName = "STRONGBOX",
                                    initialIdentity = identity,
                                    initialVaultSecurity = VaultSecurityPayload(
                                        op = "security_status",
                                        status = "security_status_ok",
                                        burnableActive = false,
                                        pqIdentity = identity,
                                        cloudEgressBytes = 0L
                                    ),
                                    onClose = {}
                                )
                            }
                        }
                    }
                }
            }
        }

        for (idx in auditProfiles.indices) {
            val profile = auditProfiles[idx]
            composeRule.runOnUiThread { profileIdx = idx }
            composeRule.waitForIdle()

            // Header bar: egress badge + close button must not overlap and stay inside safe bounds
            val egressBadgeRect = assertElementContainedWithoutHorizontalClipping("pq_wallet_egress_badge", profile, "PqSovereignWallet")
            val closeRect = assertMaterial3InteractiveTarget("pq_wallet_close_button", profile, "PqSovereignWallet", checkVerticalSafeArea = true)
            assertZeroPairwiseOverlap(
                listOf("egress_badge" to egressBadgeRect, "close" to closeRect),
                "PqSovereignWallet header [${profile.name}]"
            )
            if (profile.layoutDirection == LayoutDirection.Rtl) {
                composeRule.onNodeWithTag("pq_wallet_egress_badge")
                    .assertTextEquals("\u20660 B CLOUD\u2069")
                composeRule.onNodeWithTag("pq_wallet_alg_badge")
                    .assertTextEquals("\u2066ML-DSA-65 + ML-KEM-768\u2069")
                composeRule.onNodeWithTag("pq_wallet_did_text")
                    .assertTextEquals("\u2066${identity.resolvedDid}\u2069")
            }

            // Identity + Recovery controls
            assertMaterial3InteractiveTarget("pq_wallet_copy_did_button", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = true)
            assertMaterial3InteractiveTarget("pq_wallet_reveal_swpq1_button", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = true)

            // Shamir tabs (scroll once, then measure both at identical scroll offset)
            composeRule.onNodeWithTag("pq_shamir_tab_reconstruct").performScrollTo()
            composeRule.waitForIdle()
            val splitTab = assertMaterial3InteractiveTarget("pq_shamir_tab_split", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            val reconTab = assertMaterial3InteractiveTarget("pq_shamir_tab_reconstruct", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            assertZeroPairwiseOverlap(
                listOf("tab_split" to splitTab, "tab_reconstruct" to reconTab),
                "PqSovereignWallet Shamir tabs [${profile.name}]"
            )

            // Shamir presets & M/N steppers (scroll group into view, measure siblings at identical scroll offset)
            composeRule.onNodeWithTag("pq_shamir_preset_3of5").performScrollTo()
            composeRule.waitForIdle()
            val preset23 = assertMaterial3InteractiveTarget("pq_shamir_preset_2of3", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            val preset35 = assertMaterial3InteractiveTarget("pq_shamir_preset_3of5", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            assertZeroPairwiseOverlap(
                listOf("preset_2of3" to preset23, "preset_3of5" to preset35),
                "PqSovereignWallet presets [${profile.name}]"
            )

            composeRule.onNodeWithTag("pq_shamir_n_inc").performScrollTo()
            composeRule.waitForIdle()
            val mDec = assertMaterial3InteractiveTarget("pq_shamir_m_dec", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            val mInc = assertMaterial3InteractiveTarget("pq_shamir_m_inc", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            val nDec = assertMaterial3InteractiveTarget("pq_shamir_n_dec", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            val nInc = assertMaterial3InteractiveTarget("pq_shamir_n_inc", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = false)
            assertZeroPairwiseOverlap(
                listOf("m_dec" to mDec, "m_inc" to mInc, "n_dec" to nDec, "n_inc" to nInc),
                "PqSovereignWallet M/N steppers [${profile.name}]"
            )

            assertMaterial3InteractiveTarget("pq_shamir_split_button", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = true)
            assertMaterial3InteractiveTarget("pq_wallet_burnable_switch", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = true)
            assertMaterial3InteractiveTarget("pq_wallet_shred_button", profile, "PqSovereignWallet", checkVerticalSafeArea = false, scrollFirst = true)
        }
    }

    // MARK: - 3. ChainExecutionTimelineCard Material 3 Audit

    @Test
    fun auditChainExecutionTimelineCardAcrossAllViewportsFontScaleAndRtl() {
        var profileIdx by mutableIntStateOf(0)

        val chain = ChainedVoiceDispatchResult(
            ok = true,
            tools = listOf("create_micro_app", "edit_micro_app_direct"),
            steps = listOf(
                ChainStepOutcome(
                    stepIndex = 0,
                    ok = true,
                    tool = "create_micro_app",
                    status = "ok",
                    fastPath = true,
                    appId = "travel_offline_kit",
                    elapsedMs = 1.4
                ),
                ChainStepOutcome(
                    stepIndex = 1,
                    ok = true,
                    tool = "edit_micro_app_direct",
                    status = "ok",
                    fastPath = true,
                    appId = "travel_offline_kit",
                    substitutedPlaceholders = listOf("\$LAST_APP_ID"),
                    appliedChanges = listOf("palette=night_recovery"),
                    newVersion = 2,
                    elapsedMs = 0.9
                )
            ),
            pausedForClarification = false,
            lastAppId = "travel_offline_kit",
            lastWsId = "ws_travel_kit",
            rollbackSnapshotId = "chain_snap_m3_001",
            canRollback = true,
            rollbackTargets = listOf(
                ChainRollbackTarget(
                    kind = "workspace_head_minus_1",
                    workspaceId = "ws_travel_kit",
                    targetRef = "HEAD~1"
                )
            ),
            spokenReply = "Created travel_offline_kit and applied night_recovery.",
            inferenceMode = InferenceMode.OFFLINE_DETERMINISTIC,
            cloudEgressBytes = 0L,
            rollbackState = ChainRollbackState.Available
        )

        composeRule.setContent {
            val profile = auditProfiles[profileIdx]
            key(profileIdx) {
                DeviceConfigurationOverride(
                    DeviceConfigurationOverride.ForcedSize(DpSize(profile.widthDp, profile.heightDp))
                ) {
                    val baseDensity = LocalDensity.current
                    val overriddenDensity = Density(baseDensity.density, fontScale = profile.fontScale)
                    val safeArea = SafeAreaInsets(
                        top = profile.safeTopDp.value,
                        bottom = profile.safeBottomDp.value
                    )
                    val vp = ViewportMetrics(profile.widthDp.value, profile.heightDp.value, safeArea)
                    CompositionLocalProvider(
                        LocalDensity provides overriddenDensity,
                        LocalLayoutDirection provides profile.layoutDirection,
                        LocalViewportMetrics provides vp
                    ) {
                        SelfwareSubstrateTheme(darkTheme = profile.darkTheme) {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .background(SelfwareColors.Canvas)
                                    .padding(
                                        start = 14.dp,
                                        end = 14.dp,
                                        top = profile.safeTopDp,
                                        bottom = profile.safeBottomDp
                                    )
                            ) {
                                ChainExecutionTimelineCard(
                                    chain = chain,
                                    onAtomicRollback = {},
                                    onDismiss = {}
                                )
                            }
                        }
                    }
                }
            }
        }

        var ltrDismissLeft = 0.dp
        var rtlDismissLeft = 0.dp

        for (idx in auditProfiles.indices) {
            val profile = auditProfiles[idx]
            composeRule.runOnUiThread { profileIdx = idx }
            composeRule.waitForIdle()

            val statusBadge = assertElementContainedWithoutHorizontalClipping("chain_status_badge", profile, "ChainTimelineCard")
            val egressBadge = assertElementContainedWithoutHorizontalClipping("chain_egress_badge", profile, "ChainTimelineCard")
            val expandBtn = assertMaterial3InteractiveTarget("chain_expand_toggle", profile, "ChainTimelineCard", checkVerticalSafeArea = true)
            val dismissBtn = assertMaterial3InteractiveTarget("chain_dismiss_button", profile, "ChainTimelineCard", checkVerticalSafeArea = true)

            assertZeroPairwiseOverlap(
                listOf(
                    "status_badge" to statusBadge,
                    "egress_badge" to egressBadge,
                    "expand_btn" to expandBtn,
                    "dismiss_btn" to dismissBtn
                ),
                "ChainTimelineCard header [${profile.name}]"
            )

            if (profile.name == "compact_360x800") ltrDismissLeft = dismissBtn.left
            if (profile.name == "compact_360x800_RTL") rtlDismissLeft = dismissBtn.left

            val step0 = assertElementContainedWithoutHorizontalClipping("chain_step_row_0", profile, "ChainTimelineCard")
            val step1 = assertElementContainedWithoutHorizontalClipping("chain_step_row_1", profile, "ChainTimelineCard")
            assertZeroPairwiseOverlap(
                listOf("step_0" to step0, "step_1" to step1),
                "ChainTimelineCard steps [${profile.name}]"
            )
            assertElementContainedWithoutHorizontalClipping("chain_step_placeholder_1_0", profile, "ChainTimelineCard")

            if (profile.fontScale >= 2.0f) {
                for (stepIdx in 0..1) {
                    val badgeBounds = composeRule.onNodeWithTag("chain_step_badge_$stepIdx")
                        .getUnclippedBoundsInRoot()
                    assertTrue(
                        "ChainTimelineCard [${profile.name}]: step badge #$stepIdx must scale >= 46.dp at 2.0x (got ${badgeBounds.width}x${badgeBounds.height})",
                        badgeBounds.width >= 46.dp && badgeBounds.height >= 46.dp
                    )
                }
            }
            if (profile.layoutDirection == LayoutDirection.Rtl) {
                composeRule.onNodeWithTag("chain_egress_badge")
                    .assertTextEquals("\u20660 B CLOUD\u2069")
                composeRule.onNodeWithTag("chain_step_latency_0")
                    .assertTextEquals("\u20661 ms\u2069")
                composeRule.onNodeWithTag("chain_step_latency_1")
                    .assertTextEquals("\u2066<1 ms\u2069")
                composeRule.onNodeWithTag("chain_step_placeholder_1_0")
                    .assertTextEquals("\u2066\$LAST_APP_ID → travel_offline_kit\u2069")
            }

            val rollbackBtn = assertMaterial3InteractiveTarget(
                "chain_atomic_rollback_button",
                profile,
                "ChainTimelineCard",
                checkVerticalSafeArea = profile.fontScale <= 1.0f,
                scrollFirst = profile.fontScale > 1.0f
            )
            if (profile.fontScale <= 1.0f) {
                assertZeroPairwiseOverlap(
                    listOf("step_1" to step1, "rollback_btn" to rollbackBtn),
                    "ChainTimelineCard footer [${profile.name}]"
                )
            }
        }

        assertTrue(
            "Expected chain dismiss button to mirror in RTL (LTR left=$ltrDismissLeft, RTL left=$rtlDismissLeft)",
            ltrDismissLeft > 240.dp && rtlDismissLeft < 120.dp
        )
    }

    // MARK: - 4. Live Android FileProvider Share Intent, SAF Helper & Substrate API Probe on TestAVD

    @Test
    fun liveFileProviderShareIntentSafHelperAndSubstrateApiProbeRunWithZeroCloudEgress() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val exportsDir = File(context.filesDir, "exports").apply { mkdirs() }
        val testBundle = File(exportsDir, "avd_live_workspace.swzip")
        try {
            // Write real minimal ZIP magic header inside files/exports/
            testBundle.writeBytes(byteArrayOf(0x50, 0x4B, 0x03, 0x04) + ByteArray(1024) { 0x55 })

            val pkg = WorkspaceSharePackage.createValidated(
                rawPath = testBundle.absolutePath,
                workspaceId = "avd_live_workspace",
                fileCount = 4,
                byteSize = testBundle.length(),
                mlDsa65SignaturePrefix = "deadbeefcafebabe1234",
                dlpClean = true,
                dlpFindingsCount = 0,
                cloudEgressBytes = 0L,
                exportsRootDir = exportsDir,
                verifyOnDiskZipHeader = true
            )

            // Live FileProvider.getUriForFile + Intent.ACTION_SEND + FLAG_GRANT_READ_URI_PERMISSION
            val shareIntent = buildAndroidShareIntent(
                context = context,
                sharePackage = pkg,
                exportsRootDir = exportsDir,
                verifyOnDiskZipHeader = true,
                wrapInChooser = false
            )
            assertEquals(Intent.ACTION_SEND, shareIntent.action)
            assertEquals("application/zip", shareIntent.type)
            assertTrue((shareIntent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0)
            assertEquals(0, shareIntent.flags and Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
            val clipUri = shareIntent.clipData?.getItemAt(0)?.uri
            assertNotNull("Expected FileProvider content:// URI in ClipData", clipUri)
            assertEquals("content", clipUri?.scheme)
            assertEquals("${context.packageName}.fileprovider", clipUri?.authority)

            // Live SAF read-only intents
            val docIntent = SovereignSafHelper.buildReadOnlyOpenDocumentIntent()
            assertEquals(Intent.ACTION_OPEN_DOCUMENT, docIntent.action)
            assertTrue((docIntent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0)
            assertEquals(0, docIntent.flags and Intent.FLAG_GRANT_WRITE_URI_PERMISSION)

            val treeIntent = SovereignSafHelper.buildReadOnlyOpenDocumentTreeIntent()
            assertEquals(Intent.ACTION_OPEN_DOCUMENT_TREE, treeIntent.action)
            assertTrue((treeIntent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0)
            assertEquals(0, treeIntent.flags and Intent.FLAG_GRANT_WRITE_URI_PERMISSION)

            // Live AndroidSubstrateApiProbe canonical JSON on TestAVD
            val probeJsonStr = AndroidSubstrateApiProbe.probeLiveCanonicalJson(context)
            val probeObj = JSONObject(probeJsonStr)
            assertEquals(1, probeObj.getInt("schema_version"))
            assertFalse(probeObj.getBoolean("airgap_verified"))
            assertEquals(0L, probeObj.getLong("cloud_egress_bytes"))

            val osObj = probeObj.getJSONObject("os")
            assertEquals(Build.VERSION.SDK_INT, osObj.getInt("sdk_int"))
            assertTrue(osObj.getBoolean("meets_api29_floor"))

            val speechObj = probeObj.getJSONObject("offline_speech")
            assertTrue(speechObj.getBoolean("cloud_fallback_blocked"))
            assertTrue(speechObj.getString("status").isNotEmpty())

            val visionObj = probeObj.getJSONObject("local_vision_fast_ocr")
            assertTrue(visionObj.getBoolean("available"))
            assertEquals("fast_ocr_layout", visionObj.getString("tier"))

            val fpObj = probeObj.getJSONObject("file_provider_share_sheet")
            assertTrue(
                "Manifest FileProvider should be registered on TestAVD: $probeJsonStr",
                fpObj.getBoolean("file_provider_registered")
            )
            assertEquals("${context.packageName}.fileprovider", fpObj.getString("authority"))
            assertTrue(fpObj.getBoolean("exports_sandbox_enforced"))
            assertTrue(fpObj.getBoolean("saf_readonly_supported"))
        } finally {
            testBundle.delete()
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after share/probe audit (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected strict 0 B UID TX egress during share/probe audit", 0L, txAfter - txBefore)
    }
}
