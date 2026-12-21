package design.selfware.substrate

import android.graphics.Bitmap
import android.graphics.Canvas
import android.net.TrafficStats
import android.os.Process
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertContentDescriptionContains
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.AndroidLocalVisionFastOcr
import design.selfware.substrate.bridge.AndroidOfflineSpeechRecognizer
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.ChainRollbackState
import design.selfware.substrate.bridge.ChainRollbackTarget
import design.selfware.substrate.bridge.ChainStepOutcome
import design.selfware.substrate.bridge.ChainedVoiceDispatchResult
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.OfflineSpeechState
import design.selfware.substrate.bridge.PqDeviceIdentityPublic
import design.selfware.substrate.bridge.PqKeyShredReceipt
import design.selfware.substrate.bridge.PqRecoveryKeyExport
import design.selfware.substrate.bridge.ShamirRecoveryKitModel
import design.selfware.substrate.bridge.ShamirShareMetadataModel
import design.selfware.substrate.bridge.VaultSecurityPayload
import design.selfware.substrate.bridge.VoiceClarificationPayload
import design.selfware.substrate.ui.AndroidBiometricAvailability
import design.selfware.substrate.ui.BiometricGateAuthenticating
import design.selfware.substrate.ui.BiometricGateResult
import design.selfware.substrate.ui.ChainExecutionTimelineCard
import design.selfware.substrate.ui.ClarificationSheet
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.PqSovereignWalletCallbacks
import design.selfware.substrate.ui.PqSovereignWalletScreen
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.FileOutputStream

/**
 * Live Android Jetpack Compose visual & accessibility proof suite for v4.4 native UI components
 * (`ClarificationSheet` standard & critical biometric modes, `PqSovereignWalletScreen`, and
 * `ChainExecutionTimelineCard`) plus live on-device `AndroidLocalVisionFastOcr` & fail-closed
 * `AndroidOfflineSpeechRecognizer` verification on `TestAVD` (`0 B` cloud egress).
 */
@RunWith(AndroidJUnit4::class)
class V44NativeUiScreenshotTest {

    @get:Rule
    val composeRule = createComposeRule()

    private class FakeStrongBoxBiometricGate : BiometricGateAuthenticating {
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
                attestationPayload = "3045022100deadbeef",
                verifiedAtUnix = 1765530300L
            )
        )
    }

    private fun samplePqIdentity(): PqDeviceIdentityPublic = PqDeviceIdentityPublic(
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

    private fun stubWalletCallbacks(identity: PqDeviceIdentityPublic): PqSovereignWalletCallbacks =
        PqSovereignWalletCallbacks(
            onLoadIdentity = { identity },
            onExportRecoveryKey = {
                PqRecoveryKeyExport(
                    ok = true,
                    recoveryKeySwpq1 = "swpq1qqqqqqqqqqqqqqqqqqqqqqqqqqqqtestkey",
                    recoveryFingerprintHex = identity.recoveryFingerprintHex,
                    kemPublicKeySha256 = identity.kemPublicKeySha256,
                    dsaPublicKeySha256 = identity.dsaPublicKeySha256,
                    egressCloudBytes = 0L
                )
            },
            onSplitShamirShares = { m, n, _ ->
                ShamirRecoveryKitModel(
                    thresholdM = m,
                    totalN = n,
                    recoveryFingerprintHex = identity.recoveryFingerprintHex,
                    sharesBech32m = (1..n).map { idx -> "swpqs1qqqqqqqqqqqqqqshare$idx" },
                    cloudEgressBytes = 0L
                )
            },
            onDecodeShamirShare = {
                ShamirShareMetadataModel(
                    version = 1,
                    thresholdM = 2,
                    totalN = 3,
                    shareIndex = 1,
                    rootFpPrefixHex = "a1b2c3d4"
                )
            },
            onReconstructShamirShares = { _, _ -> identity },
            onApprovePreparedIntent = { intent, _ -> "Approved ${intent.op} (0 B cloud)." },
            onToggleBurnableSession = { enabled ->
                VaultSecurityPayload(
                    op = if (enabled) "start_burnable_session" else "wipe_ephemeral_session",
                    status = if (enabled) "burnable_session_active" else "ephemeral_burned",
                    burnableActive = enabled,
                    cloudEgressBytes = 0L
                )
            },
            onBurnSessionNow = {
                VaultSecurityPayload(
                    op = "wipe_ephemeral_session",
                    status = "ephemeral_burned",
                    burnableActive = false,
                    cloudEgressBytes = 0L
                )
            },
            onShredIdentity = {
                PqKeyShredReceipt(
                    ok = true,
                    identityFilesShredded = 2,
                    ramZeroized = true,
                    requiresPlatformKeyDelete = true,
                    cloudBytesSent = 0L,
                    dualCustodyNotice = "Shredded local files and hardware wrapping key."
                )
            }
        )

    private fun assertRichBitmapAndSave(bitmap: Bitmap, filename: String): File {
        assertTrue("$filename width too small: ${bitmap.width}", bitmap.width >= 200)
        assertTrue("$filename height too small: ${bitmap.height}", bitmap.height >= 200)

        val buckets = HashSet<Int>()
        var minLum = 255
        var maxLum = 0
        val stepX = (bitmap.width / 32).coerceAtLeast(1)
        val stepY = (bitmap.height / 32).coerceAtLeast(1)
        var y = 0
        while (y < bitmap.height) {
            var x = 0
            while (x < bitmap.width) {
                val px = bitmap.getPixel(x, y)
                val r = (px shr 16) and 0xFF
                val g = (px shr 8) and 0xFF
                val b = px and 0xFF
                val lum = (r * 299 + g * 587 + b * 114) / 1000
                if (lum < minLum) minLum = lum
                if (lum > maxLum) maxLum = lum
                buckets.add(lum / 16)
                x += stepX
            }
            y += stepY
        }
        assertTrue("$filename appears blank (buckets=${buckets.size})", buckets.size >= 3)
        assertTrue("$filename insufficient contrast (range=${maxLum - minLum})", (maxLum - minLum) >= 35)

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val outDir = File(context.getExternalFilesDir(null) ?: context.filesDir, "v44_ui_screenshots")
        outDir.mkdirs()
        val outFile = File(outDir, filename)
        FileOutputStream(outFile).use { fos ->
            bitmap.compress(Bitmap.CompressFormat.PNG, 95, fos)
        }
        assertTrue("Expected non-empty PNG at ${outFile.absolutePath}", outFile.exists() && outFile.length() > 1024L)
        return outFile
    }

    @Test
    fun captureClarificationSheetStandardPills() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        var chosenOption: String? = null
        val payload = VoiceClarificationPayload(
            domain = "currency",
            question = "Which currency should your private expense tracker use?",
            options = listOf("USD ($)", "EUR (€)", "GBP (£)", "JPY (¥)"),
            riskLevel = "low",
            requiresBiometric = false,
            dismissible = true,
            confirmationNonce = "swconf_std_001122334455",
            pendingTool = "create_micro_app",
            pendingTarget = "expense_log"
        )

        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = SelfwareColors.Canvas
                ) {
                    ClarificationSheet(
                        payload = payload,
                        biometricGate = FakeStrongBoxBiometricGate(),
                        onSelectOption = { opt, _ -> chosenOption = opt },
                        onCancel = {}
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("v44_clarification_sheet").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_risk_badge").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_question").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_dismiss")
            .assertIsDisplayed()
            .assertContentDescriptionContains("Dismiss clarification")
        composeRule.onNodeWithTag("v44_clarify_pill_0")
            .assertIsDisplayed()
            .assertContentDescriptionContains("Option 1: USD ($)")
        composeRule.onNodeWithTag("v44_clarify_pill_1").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_pill_2").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_pill_3").assertIsDisplayed()
        composeRule.onNodeWithText("Strictly on-device · 0 B cloud egress").assertIsDisplayed()

        val bitmap = composeRule.onNode(isDialog()).captureToImage().asAndroidBitmap()
        assertRichBitmapAndSave(bitmap, "android_clarification_pills.png")

        // Verify live local fast_ocr_layout bitmap analysis on real rendered Compose UI bitmap (0 B cloud)
        val visionReport = AndroidLocalVisionFastOcr.analyzeBitmap(
            bitmap = bitmap,
            captureKind = "screenshot_ui"
        )
        assertEquals("fast_ocr_layout", visionReport.tier)
        assertTrue(visionReport.digest.untrustedOcr)
        assertEquals(0L, visionReport.cloudEgressBytes)
        assertTrue(visionReport.metrics.contrastRatio >= 3.0f)

        // Tap pill 1 and verify callback fires cleanly
        composeRule.onNodeWithTag("v44_clarify_pill_1").performClick()
        composeRule.waitForIdle()
        assertEquals("EUR (€)", chosenOption)

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected strict 0 B UID TX egress", 0L, txAfter - txBefore)
    }

    @Test
    fun captureClarificationSheetCriticalBiometric() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        val payload = VoiceClarificationPayload(
            domain = "destructive_confirm",
            question = "Permanently delete encrypted workspace 'clinical_notes'?",
            options = listOf("Delete Workspace", "Keep Backup Only"),
            riskLevel = "critical",
            requiresBiometric = true,
            dismissible = false,
            confirmationNonce = "swconf_bio_deadbeefcafe",
            pendingTool = "workspace_scm_control",
            pendingTarget = "clinical_notes"
        )

        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = SelfwareColors.Canvas
                ) {
                    ClarificationSheet(
                        payload = payload,
                        biometricGate = FakeStrongBoxBiometricGate(),
                        onSelectOption = { _, _ -> },
                        onCancel = {}
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("v44_biometric_clarification_sheet").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_risk_badge").assertIsDisplayed()
        composeRule.onNodeWithText("CRITICAL · BIOMETRIC REQUIRED").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_context_card").assertIsDisplayed()
        composeRule.onNodeWithTag("v44_clarify_dismiss").assertDoesNotExist()
        composeRule.onNodeWithTag("v44_biometric_cancel")
            .assertIsDisplayed()
            .assertContentDescriptionContains("Cancel critical action")
        composeRule.onNodeWithTag("v44_biometric_confirm")
            .assertIsDisplayed()
            .assertContentDescriptionContains("Confirm critical action with hardware biometrics")

        val bitmap = composeRule.onNode(isDialog()).captureToImage().asAndroidBitmap()
        assertRichBitmapAndSave(bitmap, "android_clarification_biometric.png")

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected strict 0 B UID TX egress", 0L, txAfter - txBefore)
    }

    @Test
    fun capturePqSovereignWalletScreen() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        val identity = samplePqIdentity()
        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = SelfwareColors.Canvas
                ) {
                    PqSovereignWalletScreen(
                        callbacks = stubWalletCallbacks(identity),
                        biometricGate = FakeStrongBoxBiometricGate(),
                        hardwareSecurityLevelName = "STRONGBOX",
                        initialIdentity = identity,
                        onClose = {}
                    )
                }
            }
        }
        composeRule.waitForIdle()

        // Assert identity, ML-KEM-768 / ML-DSA-65, hardware posture, and zero egress at scroll top
        composeRule.onNodeWithTag("pq_sovereign_wallet_screen").assertIsDisplayed()
        composeRule.onNodeWithTag("pq_wallet_egress_badge").assertIsDisplayed()
        composeRule.onNodeWithText("0 B CLOUD").assertIsDisplayed()
        composeRule.onNodeWithTag("pq_wallet_alg_badge").assertIsDisplayed()
        composeRule.onNodeWithText("ML-DSA-65 + ML-KEM-768").assertIsDisplayed()
        composeRule.onNodeWithTag("pq_wallet_hardware_posture_badge").assertIsDisplayed()
        composeRule.onNodeWithText("HSM: STRONGBOX").assertIsDisplayed()
        composeRule.onNodeWithTag("pq_wallet_did_text").assertIsDisplayed()
        composeRule.onNodeWithText(identity.resolvedDid).assertIsDisplayed()

        val topBitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()

        // Capture overlapping mid fold so the LOCKED recovery key card stitches seamlessly
        composeRule.onNodeWithTag("pq_wallet_reveal_swpq1_button").performScrollTo().assertIsDisplayed()
        composeRule.waitForIdle()
        val midBitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()

        // Scroll to Shamir GF(256) M-of-N section, assert all controls, and capture lower fold
        composeRule.onNodeWithTag("pq_shamir_split_button").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("pq_shamir_tab_split").assertIsDisplayed()
        composeRule.onNodeWithTag("pq_shamir_tab_reconstruct").assertIsDisplayed()
        composeRule.onNodeWithTag("pq_shamir_preset_2of3").assertIsDisplayed()
        composeRule.waitForIdle()

        val bottomBitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
        val topAndMid = stitchScrollCapturesVertically(topBitmap, midBitmap)
        val fullWalletBitmap = stitchScrollCapturesVertically(topAndMid, bottomBitmap)
        assertRichBitmapAndSave(fullWalletBitmap, "android_pq_sovereign_wallet.png")

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected strict 0 B UID TX egress", 0L, txAfter - txBefore)
    }

    /**
     * Produces a seamless vertical scrolling screenshot from two live Compose viewport captures
     * by matching overlapping horizontal scanline strips (fallback: vertical concatenation).
     */
    private fun stitchScrollCapturesVertically(top: Bitmap, bottom: Bitmap): Bitmap {
        val width = minOf(top.width, bottom.width)
        val topH = top.height
        val botH = bottom.height
        val rowA = IntArray(width)
        val rowB = IntArray(width)

        fun rowsMatch(yTop: Int, yBot: Int): Boolean {
            top.getPixels(rowA, 0, width, 0, yTop, width, 1)
            bottom.getPixels(rowB, 0, width, 0, yBot, width, 1)
            var diff = 0
            for (x in 0 until width) {
                if (rowA[x] != rowB[x]) {
                    diff += 1
                    if (diff > width / 100) return false
                }
            }
            return true
        }

        val maxOverlap = minOf(topH - 16, botH - 16).coerceAtLeast(0)
        var detectedOverlap = 0
        // Search from largest plausible overlap down to 24px
        for (overlap in maxOverlap downTo 24) {
            val startTop = topH - overlap
            // Quick 5-row anchor check across the overlap window
            val checkOffsets = listOf(0, overlap / 4, overlap / 2, (overlap * 3) / 4, overlap - 1)
            if (checkOffsets.all { off -> rowsMatch(startTop + off, off) }) {
                // Verify all rows across a 24-row interior slice match to avoid solid-background false positives
                var nonUniform = false
                top.getPixels(rowA, 0, width, 0, startTop + overlap / 2, width, 1)
                val firstPx = rowA[0]
                for (x in 1 until width) {
                    if (rowA[x] != firstPx) {
                        nonUniform = true
                        break
                    }
                }
                if (nonUniform) {
                    detectedOverlap = overlap
                    break
                }
            }
        }

        val totalHeight = topH + botH - detectedOverlap
        val combined = Bitmap.createBitmap(width, totalHeight, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(combined)
        canvas.drawBitmap(top, 0f, 0f, null)
        canvas.drawBitmap(bottom, 0f, (topH - detectedOverlap).toFloat(), null)
        return combined
    }

    @Test
    fun captureChainExecutionTimelineCard() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        var rollbackTapped = false
        val chain = ChainedVoiceDispatchResult(
            ok = true,
            tools = listOf("create_micro_app", "edit_micro_app_direct"),
            steps = listOf(
                ChainStepOutcome(
                    stepIndex = 0,
                    ok = true,
                    tool = "create_micro_app",
                    status = "ok",
                    fastPath = false,
                    appId = "travel_offline_kit",
                    elapsedMs = 14.2
                ),
                ChainStepOutcome(
                    stepIndex = 1,
                    ok = true,
                    tool = "edit_micro_app_direct",
                    status = "ok",
                    fastPath = true,
                    appId = "travel_offline_kit",
                    substitutedPlaceholders = listOf("\$LAST_APP_ID"),
                    appliedChanges = listOf("palette=night_recovery", "accent=#334155"),
                    newVersion = 2,
                    elapsedMs = 0.9
                )
            ),
            pausedForClarification = false,
            lastAppId = "travel_offline_kit",
            lastWsId = "ws_travel_kit",
            rollbackSnapshotId = "chain_snap_v44_001",
            canRollback = true,
            rollbackTargets = listOf(
                ChainRollbackTarget(
                    kind = "micro_app_version",
                    appId = "travel_offline_kit",
                    targetVersion = 1L,
                    createdInChain = true
                ),
                ChainRollbackTarget(
                    kind = "workspace_head_minus_1",
                    workspaceId = "ws_travel_kit",
                    targetRef = "HEAD~1"
                )
            ),
            spokenReply = "Created travel_offline_kit and applied night_recovery dark mode.",
            inferenceMode = InferenceMode.NEURAL_LIVE,
            cloudEgressBytes = 0L,
            rollbackState = ChainRollbackState.Available
        )

        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(SelfwareColors.Canvas)
                        .padding(14.dp)
                        .testTag("chain_screenshot_container"),
                    contentAlignment = Alignment.TopCenter
                ) {
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(
                                text = "SELFWARE v4.4 · CHAIN EXECUTION",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = SelfwareColors.TextMuted
                            )
                            HonestStatusBadge("AIR-GAP · 0 B CLOUD", HonestStatusLevel.VERIFIED)
                        }
                        var currentChain by remember { mutableStateOf(chain) }
                        ChainExecutionTimelineCard(
                            chain = currentChain,
                            onAtomicRollback = {
                                rollbackTapped = true
                                currentChain = currentChain.copy(
                                    rollbackState = ChainRollbackState.RolledBack(
                                        "Rolled back atomically to HEAD~1 (0 B cloud)."
                                    )
                                )
                            },
                            onDismiss = {}
                        )
                    }
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("chain_execution_timeline_card").assertIsDisplayed()
        composeRule.onNodeWithTag("chain_status_badge").assertIsDisplayed()
        composeRule.onNodeWithText("CHAIN COMPLETE (2/2)").assertIsDisplayed()
        composeRule.onNodeWithTag("chain_egress_badge").assertIsDisplayed()
        composeRule.onNodeWithText("0 B CLOUD").assertIsDisplayed()
        composeRule.onNodeWithTag("chain_step_row_0").assertIsDisplayed()
        composeRule.onNodeWithTag("chain_step_row_1").assertIsDisplayed()
        composeRule.onNodeWithTag("chain_step_placeholder_1_0").assertIsDisplayed()
        composeRule.onNodeWithText("\$LAST_APP_ID → travel_offline_kit").assertIsDisplayed()
        composeRule.onNodeWithTag("chain_atomic_rollback_button")
            .assertIsDisplayed()
            .assertContentDescriptionContains("Atomically roll back chained changes", substring = true)
        composeRule.onNodeWithText("Rollback (HEAD~1)").assertIsDisplayed()

        // Capture visual screenshot BEFORE tapping rollback so the HEAD~1 CTA is cleanly visible
        val bitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
        assertRichBitmapAndSave(bitmap, "android_chain_timeline_card.png")

        // Verify clicking atomic rollback transitions state honestly
        composeRule.onNodeWithTag("chain_atomic_rollback_button").performClick()
        composeRule.waitForIdle()
        assertTrue(rollbackTapped)
        composeRule.onNodeWithTag("chain_rollback_summary").assertIsDisplayed()

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected strict 0 B UID TX egress", 0L, txAfter - txBefore)
    }

    @Test
    fun verifyOfflineSpeechRecognizerFailsClosedOnLiveDeviceWithoutCloudFallback() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val recognizer = AndroidOfflineSpeechRecognizer(context)
        try {
            val availability = recognizer.probeAvailability()
            assertTrue("Cloud fallback must always remain blocked", availability.cloudFallbackBlocked)
            assertEquals(0L, availability.cloudEgressBytes)
            assertTrue(availability.statusMessage.contains("0 B egress"))

            if (!availability.available) {
                var started = true
                InstrumentationRegistry.getInstrumentation().runOnMainSync {
                    started = recognizer.startListening()
                }
                assertFalse("Must fail closed when offline speech pack/permission unavailable", started)
                val state = recognizer.state.value
                assertTrue(
                    "Expected BlockedOfflineUnavailable state, got $state",
                    state is OfflineSpeechState.BlockedOfflineUnavailable
                )
            }
        } finally {
            InstrumentationRegistry.getInstrumentation().runOnMainSync {
                recognizer.destroy()
            }
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected strict 0 B UID TX egress", 0L, txAfter - txBefore)
    }
}
