package design.selfware.substrate

import android.content.pm.ApplicationInfo
import android.os.Build
import android.security.keystore.KeyProperties
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.dp
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.AndroidActiveAliasReadOutcome
import design.selfware.substrate.bridge.AndroidBiometricActiveAliasRecord
import design.selfware.substrate.bridge.AndroidBiometricRevocationReason
import design.selfware.substrate.bridge.AndroidEnrollmentTransactionCoordinator
import design.selfware.substrate.bridge.AndroidEnrollmentTransactionStage
import design.selfware.substrate.bridge.AndroidKeystoreBiometricIntentSigner
import design.selfware.substrate.bridge.AndroidQ8KvPostureEvaluator
import design.selfware.substrate.bridge.AndroidQ8KvPostureSnapshot
import design.selfware.substrate.bridge.AndroidRecoveryResetScope
import design.selfware.substrate.bridge.AndroidRevocationLockReadOutcome
import design.selfware.substrate.bridge.AndroidWalReadOutcome
import design.selfware.substrate.bridge.BiometricIntentSigner
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.ExpectedQ8KvOutcome
import design.selfware.substrate.bridge.MapIntentExtrasReader
import design.selfware.substrate.bridge.HardwareApprovalAssertion
import design.selfware.substrate.bridge.HardwareBiometricIntentProofBuilder
import design.selfware.substrate.bridge.HonestKeystoreKeyProvenance
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyDecodeState
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareOffMainThreadOrchestrator
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.SetKvPrecisionResponse
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrictPrivacySnapshotParser
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.StrongBoxKeystoreManager.KeyProvenance
import design.selfware.substrate.bridge.SubstrateKeystoreBackend
import design.selfware.substrate.bridge.VerifiedLanHttpResponse
import design.selfware.substrate.bridge.WorkspaceRollbackRecoveryResult
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.ui.AllPinnedModelCatalog
import design.selfware.substrate.ui.AndroidModelCatalogEntry
import design.selfware.substrate.ui.AndroidRecoveryGuidance
import design.selfware.substrate.ui.ApprovalTransactionOutcome
import design.selfware.substrate.ui.ControlPlaneCoordinator
import design.selfware.substrate.ui.DefaultBootRecipes
import org.json.JSONObject
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.LiquidSubstrateMotion
import design.selfware.substrate.ui.LiveApprovalLifecycleState
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelDownloadState
import design.selfware.substrate.ui.NanoBananaWaitScene
import design.selfware.substrate.ui.PhiCachedGeometry
import design.selfware.substrate.ui.PhiParametricGeometry
import design.selfware.substrate.ui.PreviewApprovalCard
import design.selfware.substrate.ui.RecoveryNextAction
import design.selfware.substrate.ui.RemoteApprovalTransactionCoordinator
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareHaptics
import design.selfware.substrate.ui.SelfwareMetrics
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.SelfwareTypography
import design.selfware.substrate.ui.SovereignLanControlClient
import design.selfware.substrate.ui.SubstrateAppearanceMode
import design.selfware.substrate.ui.SubstrateDispatchFenceController
import design.selfware.substrate.ui.WorkspaceEditorDraftState
import design.selfware.substrate.ui.WorkspaceRecoveryUiController
import design.selfware.substrate.ui.downloadResumableSha256
import design.selfware.substrate.ui.isSovereignLanEndpoint
import design.selfware.substrate.ui.resolveHeroAirGapBadge
import design.selfware.substrate.ui.resolvePrivacyLedgerBadge
import design.selfware.substrate.voice.VoiceGuideManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.URL
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import java.util.Collections
import java.util.concurrent.Callable
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * Comprehensive JUnit verification suite for Android Pass A–C & Security Fixes
 * (`P0 #2`, `P0 #3`, `P0 #4`, `P1 #5`, `P1 #7`, `P1 #8`).
 */
class ControlPlaneP0P1SecurityUnitTest {

    // =========================================================================
    // 1. Pass A: Semantic OLED Dark Tokens, WCAG AA Contrast, Typography & 48dp
    // =========================================================================

    @Test
    fun passA_oledSurfaceLadderIsMonotonicallyElevatedWithNoPureBlackVoid() {
        val oled = SelfwarePalette.OledDark
        assertEquals(Color(0xFF0D1117), oled.canvas)
        assertEquals(Color(0xFF161B22), oled.surface)
        assertEquals(Color(0xFF1C232D), oled.surfaceElevated)
        assertNotNull(SelfwareColors.OledCanvas)
        assertTrue(oled.canvas.luminance() > 0f)
        assertTrue(oled.surface.luminance() > oled.canvas.luminance())
        assertTrue(oled.surfaceElevated.luminance() > oled.surface.luminance())
    }

    @Test
    fun passA_textMutedClears48To1WcagAaAcrossAllOledSurfaces() {
        val surfaces = listOf(
            SelfwareColors.OledCanvas,
            SelfwareColors.Surface,
            SelfwareColors.SurfaceElevated
        )
        for (bg in surfaces) {
            val mutedRatio = SelfwareColors.contrastRatio(SelfwareColors.OledTextMuted, bg)
            assertTrue(
                "Expected #8B98A8 TextMuted >= 4.8:1 on $bg, got $mutedRatio",
                mutedRatio >= 4.8
            )
            val secondaryRatio = SelfwareColors.contrastRatio(SelfwareColors.OledTextSecondary, bg)
            assertTrue(
                "Expected TextSecondary >= 7.0:1 on $bg, got $secondaryRatio",
                secondaryRatio >= 7.0
            )
            val primaryRatio = SelfwareColors.contrastRatio(SelfwareColors.OledTextPrimary, bg)
            assertTrue(
                "Expected TextPrimary >= 12.0:1 on $bg, got $primaryRatio",
                primaryRatio >= 12.0
            )
        }
    }

    @Test
    fun passA_semanticControlPlaneStateTokensClearWcagAaOnAllOledSurfaces() {
        assertEquals(Color(0xFF58A6FF), SelfwareColors.StateRunning)
        assertEquals(Color(0xFFE5A93B), SelfwareColors.StateApproval)
        assertEquals(Color(0xFF3FB950), SelfwareColors.StateVerified)
        assertEquals(Color(0xFFF85149), SelfwareColors.StateGuardrail)

        val states = listOf(
            SelfwareColors.StateRunning,
            SelfwareColors.StateApproval,
            SelfwareColors.StateVerified,
            SelfwareColors.StateGuardrail,
            SelfwareColors.PhiAmber,
            SelfwareColors.PhiGold
        )
        val surfaces = listOf(
            SelfwareColors.OledCanvas,
            SelfwareColors.Surface,
            SelfwareColors.SurfaceElevated
        )
        for (fg in states) {
            for (bg in surfaces) {
                val ratio = SelfwareColors.contrastRatio(fg, bg)
                assertTrue("State token $fg on $bg must clear 4.5:1 AA, got $ratio", ratio >= 4.5)
            }
        }
    }

    @Test
    fun passA_typographyTouchTargetsAndHapticsBoundsMeetDesignConstitution() {
        val expectedFeatures = "\"liga\" 0, \"calt\" 0, \"tnum\" 1"
        assertEquals(48.dp, SelfwareMetrics.MinTouchTarget)
        assertTrue(SelfwareHaptics.MAX_FEEDBACK_LATENCY_MS <= 100)

        assertTrue(SelfwareTypography.Material3Typography.bodyLarge.fontSize.value >= 16f)
        assertTrue(SelfwareTypography.Material3Typography.bodyMedium.fontSize.value >= 16f)

        val monoStyles = listOf(
            SelfwareTypography.MonoCode,
            SelfwareTypography.MonoBadge,
            SelfwareTypography.SectionLabel,
            SelfwareTypography.MonoMetric,
            SelfwareTypography.Material3Typography.labelMedium
        )
        for (style in monoStyles) {
            assertTrue("Mono font size ${style.fontSize.value} < 13sp", style.fontSize.value >= 13f)
            assertEquals(expectedFeatures, style.fontFeatureSettings)
        }
    }

    @Test
    fun passAC_preservesBackwardCompatiblePalettesBootRecipesAndTenModelCatalog() {
        assertEquals(Color(0xFFF8F9FA), SelfwarePalette.Light.canvas)
        assertEquals(Color(0xFF0A0C0F), SelfwarePalette.Dark.canvas)
        assertEquals(4, DefaultBootRecipes.size)
        assertTrue(DefaultBootRecipes.any { it.isLanOffload && it.id == "desktop-lan" })
        assertEquals(10, AllPinnedModelCatalog.size)
    }

    // =========================================================================
    // 2. P0 #2: AirGapTransferPolicyController & Active Transfer Quiescence
    // =========================================================================

    @Test
    fun p0_2_controllerDefaultsHardLockedAndRejectsTransferInitiationFailClosed() {
        val controller = AirGapTransferPolicyController()
        assertTrue(controller.isHardLocked)
        assertFalse(controller.isDownloadWindowUnlocked)
        assertNull(controller.beginTransfer("gguf", "https://example.invalid/model.gguf"))
        assertThrows(SecurityException::class.java) {
            controller.beginTransferOrThrow("gguf", "https://example.invalid/model.gguf")
        }
    }

    @Test
    fun p0_2_engageHardLockDisconnectsConnectionsCancelsJobsInvokesNativeHookAndQuiesces() {
        val nativeCancelledHandle = AtomicInteger(0)
        val controller = AirGapTransferPolicyController(
            initialHardLocked = false,
            initialDownloadWindowUnlocked = true,
            nativeCancelHook = { h ->
                nativeCancelledHandle.set(h.toInt())
                true
            }
        )
        controller.registerNativeHandle(77L)

        val disconnected1 = AtomicBoolean(false)
        val disconnected2 = AtomicBoolean(false)
        val workerStarted = CountDownLatch(1)
        val unblockWorker = CountDownLatch(1)

        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val runningJob: Job = scope.launch {
            delay(60_000L)
        }

        val h1 = controller.beginTransfer(
            purpose = "gguf_1",
            url = "https://huggingface.co/model1.gguf",
            job = runningJob,
            disconnectFn = { disconnected1.set(true) }
        )
        assertNotNull(h1)

        val h2 = controller.beginTransfer(
            purpose = "lan_poll",
            url = "http://192.168.1.42:8080/api/v1/mobile/approvals",
            disconnectFn = {
                disconnected2.set(true)
                unblockWorker.countDown()
            }
        )
        assertNotNull(h2)

        val bgThread = Thread {
            h2!!.executeTransfer {
                workerStarted.countDown()
                unblockWorker.await(3, TimeUnit.SECONDS)
            }
        }.apply { start() }

        assertTrue(workerStarted.await(2, TimeUnit.SECONDS))
        assertEquals(2, controller.activeCount)

        val receipt = controller.engageHardLockAndAwaitQuiescence(timeoutMs = 2_500L)
        bgThread.join(2_000L)

        assertTrue(receipt.locked)
        assertEquals(2, receipt.cancelledCount)
        assertEquals(0, receipt.activeRemaining)
        assertTrue(receipt.quiesced)
        assertTrue(receipt.nativeCoreCancelled)
        assertEquals(77, nativeCancelledHandle.get())
        assertTrue(disconnected1.get())
        assertTrue(disconnected2.get())
        assertTrue(runningJob.isCancelled)
        assertNull(controller.beginTransfer("after_lock", "http://192.168.1.42:8080"))
    }

    @Test
    fun p0_2_downloadResumableSha256AbortsMidStreamWhenHardLockEngagesWithoutPromotingPartFile() = runBlocking {
        val tempDir = Files.createTempDirectory("sw_p0_2_dl").toFile()
        try {
            val controller = AirGapTransferPolicyController(
                initialHardLocked = false,
                initialDownloadWindowUnlocked = true
            )
            val entry = AndroidModelCatalogEntry(
                id = "test-model",
                displayName = "Test Model",
                filename = "test-model.gguf",
                role = "Test",
                quantization = "Q4",
                approxSizeBytes = 1024L * 1024L,
                minRamGiB = 4,
                expectedSha256 = "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
                downloadUrl = "https://huggingface.co/test/test-model.gguf"
            )

            val firstChunkRead = CountDownLatch(1)
            val releaseSecondRead = CountDownLatch(1)
            val connDisconnected = AtomicBoolean(false)

            val slowStream = object : InputStream() {
                private var chunksEmitted = 0
                override fun read(b: ByteArray, off: Int, len: Int): Int {
                    if (chunksEmitted == 0) {
                        chunksEmitted++
                        val n = minOf(len, 1024)
                        for (i in 0 until n) b[off + i] = 0x42
                        firstChunkRead.countDown()
                        return n
                    }
                    releaseSecondRead.await(15, TimeUnit.SECONDS)
                    if (connDisconnected.get()) {
                        throw java.io.IOException("Socket closed by disconnect()")
                    }
                    return -1
                }

                override fun read(): Int = -1
            }

            val fakeConn = FakeHttpURLConnection(
                url = URL(entry.downloadUrl),
                statusCode = 200,
                responseStream = slowStream,
                onDisconnect = {
                    connDisconnected.set(true)
                    releaseSecondRead.countDown()
                }
            )

            val states = Collections.synchronizedList(mutableListOf<ModelDownloadState>())
            val dlScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
            val dlJob = dlScope.launch {
                try {
                    downloadResumableSha256(
                        entry = entry,
                        modelsDir = tempDir,
                        policyController = controller,
                        connectionFactory = { fakeConn },
                        onState = { states.add(it) }
                    )
                } catch (_: CancellationException) {
                    // Expected on hard-lock cancellation
                }
            }

            assertTrue(firstChunkRead.await(10, TimeUnit.SECONDS))
            val receipt = controller.engageHardLockAndAwaitQuiescence(timeoutMs = 2_000L)
            dlJob.join()

            assertTrue(receipt.locked)
            assertTrue(receipt.cancelledCount >= 1)
            assertEquals(0, receipt.activeRemaining)
            assertTrue(receipt.quiesced)
            assertTrue(connDisconnected.get())
            assertFalse("Unverified .part file must NEVER be promoted on hard-lock abort", File(tempDir, entry.filename).exists())
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun p0_2_policyEpochBumpInvalidatesHandleEvenAcrossUnlockLockReunlockCycle() {
        val controller = AirGapTransferPolicyController(
            initialHardLocked = false,
            initialDownloadWindowUnlocked = true
        )
        val handle = controller.beginTransferOrThrow("gguf", "https://huggingface.co/m.gguf")
        controller.engageHardLockAndAwaitQuiescence(timeoutMs = 500L)
        controller.unlockDownloadWindow()

        assertTrue("Old-epoch handle must remain permanently cancelled after re-unlock", handle.isCancelled)
        assertThrows(SecurityException::class.java) {
            handle.ensurePermittedOrThrow()
        }
    }

    // =========================================================================
    // 3. P0 #3: Transactional, Nonce-Bound, Hardware-Attested Remote Approval
    // =========================================================================

    @Test
    fun p0_3_previewSandboxCardNeverMutatesLiveApprovalsOrSynthesizesServerReceipt() {
        val liveCard = makeValidLiveApproval("appr_live_01")
        val coordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = listOf(PreviewApprovalCard),
            initialLiveApprovals = listOf(liveCard),
            policyController = unlockedController()
        )
        var signerInvoked = false
        var remoteInvoked = false

        val outcome = coordinator.executeDecision(
            approval = PreviewApprovalCard,
            decision = "once",
            airGapHardLock = false,
            onSignHardwareApproval = { _, _ ->
                signerInvoked = true
                null
            },
            onSubmitRemoteDecision = { _, _, _, _ ->
                remoteInvoked = true
                null
            }
        )

        assertTrue(outcome is ApprovalTransactionOutcome.PreviewSandboxSimulated)
        assertTrue(coordinator.previewSandboxBanner.orEmpty().contains("[PREVIEW SANDBOX]"))
        assertFalse(signerInvoked)
        assertFalse(remoteInvoked)
        assertNull("Preview sandbox must never set live lastReceipt", coordinator.lastReceipt)
        assertEquals(1, coordinator.livePendingApprovals.size)
    }

    @Test
    fun p0_3_nullHardwareSignatureBlocksFailClosedKeepsCardPendingAndFiresGuardrail() {
        val liveCard = makeValidLiveApproval("appr_live_null_sig")
        val coordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = emptyList(),
            initialLiveApprovals = listOf(liveCard),
            policyController = unlockedController()
        )
        var guardrailFired = false

        val outcome = coordinator.executeDecision(
            approval = liveCard,
            decision = "once",
            airGapHardLock = false,
            onSignHardwareApproval = { _, _ -> null },
            onSubmitRemoteDecision = { _, _, _, _ ->
                VerifiedLanHttpResponse(200, """{"ok":true}""", "0".repeat(64), "a".repeat(64), "192.168.1.10")
            },
            onGuardrailHaptic = { guardrailFired = true }
        )

        assertTrue(outcome is ApprovalTransactionOutcome.BlockedFailClosed)
        assertTrue(guardrailFired)
        assertEquals(1, coordinator.livePendingApprovals.size)
        assertEquals(LiveApprovalLifecycleState.PENDING, coordinator.stateFor(liveCard.approvalId))
        assertNull("Must NEVER set Approved once when signature is null", coordinator.lastReceipt)
        assertTrue(
            coordinator.blockedBanner.orEmpty().startsWith("BLOCKED: Hardware signature or server receipt missing")
        )
    }

    @Test
    fun p0_3_shortOrBlankServerNonceIsRejectedFailClosedBeforeSigning() {
        val diff = "@@ -1 +1 @@\n-old\n+new"
        val badNonceCard = MobilePendingApproval(
            approvalId = "appr_short_nonce",
            toolName = "file_edit",
            riskLabel = "[writes workspace]",
            summary = "Short nonce test",
            diffOrPreview = diff,
            payloadSha256 = SovereignLanChannelValidator.computeApprovalPayloadSha256("file_edit", diff),
            serverNonce = "short_12345",
            isLocalPreview = false
        )
        val coordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = emptyList(),
            initialLiveApprovals = listOf(badNonceCard),
            policyController = unlockedController()
        )
        var signerCalled = false

        val outcome = coordinator.executeDecision(
            approval = badNonceCard,
            decision = "once",
            airGapHardLock = false,
            onSignHardwareApproval = { _, _ ->
                signerCalled = true
                null
            }
        )

        assertTrue(outcome is ApprovalTransactionOutcome.BlockedFailClosed)
        assertFalse(signerCalled)
        assertEquals(1, coordinator.livePendingApprovals.size)
        assertNull(coordinator.lastReceipt)
    }

    @Test
    fun p0_3_mismatchedPayloadSha256AgainstDiffIsRejectedFailClosed() {
        val liveCard = makeValidLiveApproval("appr_tampered_diff").copy(
            diffOrPreview = "@@ -1 +1 @@\n+rm -rf /"
        )
        val coordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = emptyList(),
            initialLiveApprovals = listOf(liveCard),
            policyController = unlockedController()
        )
        val keyPair = generateTestEcKeyPair()

        val outcome = coordinator.executeDecision(
            approval = liveCard,
            decision = "once",
            airGapHardLock = false,
            onSignHardwareApproval = { item, dec ->
                signTestAssertion(keyPair, item, dec, KeyProvenance.HARDWARE_STRONGBOX)
            }
        )

        assertTrue(outcome is ApprovalTransactionOutcome.BlockedFailClosed)
        assertEquals(1, coordinator.livePendingApprovals.size)
        assertNull(coordinator.lastReceipt)
    }

    @Test
    fun p0_3_softwareFallbackAndLegacyMigratedProvenanceAreRejectedFailClosed() {
        val keyPair = generateTestEcKeyPair()
        for (disallowedProvenance in listOf(
            KeyProvenance.SOFTWARE_FALLBACK,
            KeyProvenance.LEGACY_MIGRATED,
            KeyProvenance.LEGACY_UNATTESTED,
            KeyProvenance.UNKNOWN_SECURE_UNVERIFIED
        )) {
            val card = makeValidLiveApproval("appr_${disallowedProvenance.name}")
            val coordinator = RemoteApprovalTransactionCoordinator(
                initialPreviewApprovals = emptyList(),
                initialLiveApprovals = listOf(card),
                policyController = unlockedController()
            )
            val outcome = coordinator.executeDecision(
                approval = card,
                decision = "once",
                airGapHardLock = false,
                onSignHardwareApproval = { item, dec ->
                    signTestAssertion(keyPair, item, dec, disallowedProvenance)
                },
                onSubmitRemoteDecision = { _, _, _, _ ->
                    VerifiedLanHttpResponse(200, """{"ok":true}""", "0".repeat(64), "a".repeat(64), "192.168.1.10")
                }
            )
            assertTrue("Must reject $disallowedProvenance", outcome is ApprovalTransactionOutcome.BlockedFailClosed)
            assertEquals(1, coordinator.livePendingApprovals.size)
            assertNull(coordinator.lastReceipt)
        }
    }

    @Test
    fun p0_3_forgedEcdsaSignatureOrSoftwareSeedStringIsRejectedFailClosed() {
        val card = makeValidLiveApproval("appr_forged_sig")
        val keyPair = generateTestEcKeyPair()
        val coordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = emptyList(),
            initialLiveApprovals = listOf(card),
            policyController = unlockedController()
        )

        val forgedAssertion = HardwareApprovalAssertion(
            signatureBase64 = Base64.getEncoder().encodeToString("software-biometric-seed-12345".toByteArray()),
            publicKeyBase64 = Base64.getEncoder().encodeToString(keyPair.public.encoded),
            nonce = card.serverNonce,
            payloadSha256 = card.payloadSha256,
            provenance = KeyProvenance.HARDWARE_STRONGBOX,
            approvalId = card.approvalId,
            decision = "once"
        )

        val outcome = coordinator.executeDecision(
            approval = card,
            decision = "once",
            airGapHardLock = false,
            onSignHardwareApproval = { _, _ -> forgedAssertion },
            onSubmitRemoteDecision = { _, _, _, _ ->
                VerifiedLanHttpResponse(200, """{"ok":true}""", "0".repeat(64), "a".repeat(64), "192.168.1.10")
            }
        )

        assertTrue(outcome is ApprovalTransactionOutcome.BlockedFailClosed)
        assertEquals(1, coordinator.livePendingApprovals.size)
        assertNull(coordinator.lastReceipt)
    }

    @Test
    fun p0_3_non2xxServerResponseRevertsToPendingAndNeverRemovesLiveCard() {
        val card = makeValidLiveApproval("appr_http_500")
        val keyPair = generateTestEcKeyPair()
        val coordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = emptyList(),
            initialLiveApprovals = listOf(card),
            policyController = unlockedController()
        )

        val outcome = coordinator.executeDecision(
            approval = card,
            decision = "once",
            airGapHardLock = false,
            onSignHardwareApproval = { item, dec ->
                signTestAssertion(keyPair, item, dec, KeyProvenance.HARDWARE_TEE)
            },
            onSubmitRemoteDecision = { _, _, _, _ ->
                VerifiedLanHttpResponse(503, """{"error":"desktop busy"}""", "0".repeat(64), "b".repeat(64), "192.168.1.10")
            }
        )

        assertTrue(outcome is ApprovalTransactionOutcome.BlockedFailClosed)
        assertEquals(1, coordinator.livePendingApprovals.size)
        assertEquals(LiveApprovalLifecycleState.PENDING, coordinator.stateFor(card.approvalId))
        assertNull(coordinator.lastReceipt)
    }

    @Test
    fun p0_3_verifiedHardwareSignatureAndAuthenticated2xxReceiptCommitsAndRemovesLiveCard() {
        val card = makeValidLiveApproval("appr_verified_200")
        val keyPair = generateTestEcKeyPair()
        val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val desktopSpki = desktopEdKp.public.encoded
        val desktopPkHex = MeshWireValidator.encodeHex(desktopSpki.copyOfRange(desktopSpki.size - 32, desktopSpki.size))
        val hubId = "hub_ctrl_p0_3_verified"
        val deviceId = "android-selfware-ctrl01"
        val commitTsMs = 1_765_000_050_000L

        val ackTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
            hubId = hubId,
            approvalId = card.approvalId,
            deviceId = deviceId,
            decision = "once",
            payloadSha256 = card.payloadSha256,
            biometricChallengeNonce = card.effectiveNonce,
            serverCommitTimestampMs = commitTsMs,
            previewSandbox = false
        )
        val ackTxSha = MeshWireValidator.sha256Hex(ackTx.toByteArray(StandardCharsets.UTF_8))
        val ackSigHex = MeshWireValidator.encodeHex(
            Signature.getInstance("Ed25519").run {
                initSign(desktopEdKp.private)
                update(ackTx.toByteArray(StandardCharsets.UTF_8))
                sign()
            }
        )
        val toctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
            hubId = hubId,
            approvalId = card.approvalId,
            deviceId = deviceId,
            decision = "once",
            payloadSha256 = card.payloadSha256,
            biometricChallengeNonce = card.effectiveNonce,
            toctouMode = "workspace_files",
            toctouVerified = true,
            workspaceToctouVerified = true,
            closureToctouVerified = false,
            biometricVerified = true,
            hardwareAttestationVerified = true,
            serverCommitTimestampMs = commitTsMs,
            previewSandbox = false
        )
        val toctouSigHex = MeshWireValidator.encodeHex(
            Signature.getInstance("Ed25519").run {
                initSign(desktopEdKp.private)
                update(toctouTx.toByteArray(StandardCharsets.UTF_8))
                sign()
            }
        )
        val signedAckBody = org.json.JSONObject()
            .put("status", "decided")
            .put("hub_id", hubId)
            .put("approval_id", card.approvalId)
            .put("decided_by_device_id", deviceId)
            .put("decision", "once")
            .put("permission_answer", "once")
            .put("payload_sha256", card.payloadSha256)
            .put("biometric_challenge_nonce", card.effectiveNonce)
            .put("server_commit_timestamp_ms", commitTsMs)
            .put("preview_sandbox", false)
            .put("desktop_public_key_hex", desktopPkHex)
            .put("ack_transcript_sha256", ackTxSha)
            .put("desktop_signature_hex", ackSigHex)
            .put("desktop_toctou_signature_hex", toctouSigHex)
            .put("toctou_mode", "workspace_files")
            .put("toctou_verified", true)
            .put("workspace_toctou_verified", true)
            .put("closure_toctou_verified", false)
            .put("biometric_key_signature_valid", true)
            .put("hardware_attestation_verified", true)
            .put("biometric_verified", true)
            .put("cloud_bytes_sent", 0)
            .put("receipt", "Desktop committed appr_verified_200")
            .toString()

        val coordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = listOf(PreviewApprovalCard),
            initialLiveApprovals = listOf(card),
            policyController = unlockedController()
        )
        var verifiedHaptic = false

        val outcome = coordinator.executeDecision(
            approval = card,
            decision = "once",
            airGapHardLock = false,
            nowUnixMs = commitTsMs,
            expectedDesktopPubkeyHex = desktopPkHex,
            expectedDeviceId = deviceId,
            onSignHardwareApproval = { item, dec ->
                signTestAssertion(keyPair, item, dec, KeyProvenance.HARDWARE_STRONGBOX)
            },
            onSubmitRemoteDecision = { _, _, _, _ ->
                VerifiedLanHttpResponse(
                    statusCode = 200,
                    bodyUtf8 = signedAckBody,
                    bodySha256 = "c".repeat(64),
                    transcriptMacHex = "d".repeat(64),
                    pinnedIpLiteral = "192.168.1.10"
                )
            },
            onVerifiedHaptic = { verifiedHaptic = true }
        )

        assertTrue(outcome is ApprovalTransactionOutcome.CommittedRemoteReceipt)
        assertTrue(verifiedHaptic)
        assertTrue(coordinator.livePendingApprovals.isEmpty())
        assertEquals(1, coordinator.previewApprovals.size)
        assertEquals(LiveApprovalLifecycleState.APPROVED, coordinator.stateFor(card.approvalId))
        assertEquals("Desktop committed appr_verified_200", coordinator.lastReceipt)
        assertNull(coordinator.blockedBanner)
    }

    // =========================================================================
    // 4. P0 #4: SovereignLanChannelValidator (DNS Rebinding, Pinning, No-Redirect, MAC)
    // =========================================================================

    @Test
    fun p0_4_syntacticValidatorBlocksCredentialsTraversalAndDottedIpHostSpoofing() {
        val forbiddenUrls = listOf(
            "ftp://192.168.1.10:8080/api",
            "http://admin:secret@192.168.1.10:8080/api",
            "http://192.168.1.10@evil.com:8080/api",
            "http://10.1.2.3.attacker.com:8080/api",
            "http://10.1.2.3.evil.local:8080/api",
            "http://192.168.1.1.rebind.ts.net:8080/api",
            "http://.local:8080/api",
            "http://workstation..local:8080/api",
            "http://192.168.1.10:8080/api/../../etc/passwd",
            "http://0177.0.0.1:8080/api",
            "http://2130706433:8080/api",
            "https://api.openai.com/v1/chat"
        )
        for (bad in forbiddenUrls) {
            assertThrows("Expected syntactic SecurityException for $bad", SecurityException::class.java) {
                SovereignLanChannelValidator.validateSyntactic(bad)
            }
            assertFalse("isSovereignLanEndpoint must reject $bad", isSovereignLanEndpoint(bad))
        }
    }

    @Test
    fun p0_4_cloudMetadataImdsAddressesAreHardBlockedAcrossIpv4TailscaleCgnatAndIpv6() {
        val imdsEndpoints = listOf(
            "http://169.254.169.254/latest/meta-data/",
            "http://100.100.100.200/latest/meta-data/",
            "http://[fd00:ec2::254]/latest/meta-data/",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://[::ffff:100.100.100.200]/latest/meta-data/",
            "http://0.0.0.0:8080/"
        )
        for (imds in imdsEndpoints) {
            assertThrows("IMDS endpoint must be blocked: $imds", SecurityException::class.java) {
                SovereignLanChannelValidator.resolveAndPinEndpoint(imds)
            }
        }
    }

    @Test
    fun p0_4_dnsRebindingSinglePublicAndDualRecordMixedResolutionAreHardBlockedBeforeSocketOpen() {
        val dualRebindResolver: (String) -> Array<InetAddress> = {
            arrayOf(
                InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 1, 5)),
                InetAddress.getByAddress(byteArrayOf(8, 8, 8, 8))
            )
        }
        val wanIpv6Resolver: (String) -> Array<InetAddress> = {
            arrayOf(InetAddress.getByName("2001:4860:4860::8888"))
        }
        val imdsRebindResolver: (String) -> Array<InetAddress> = {
            arrayOf(InetAddress.getByAddress(byteArrayOf(100, 100, 100, 200.toByte())))
        }
        val emptyResolver: (String) -> Array<InetAddress> = { emptyArray() }

        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.resolveAndPinEndpoint("http://workstation.local:8080/api", dualRebindResolver)
        }
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.resolveAndPinEndpoint("http://node.ts.net:8080/api", wanIpv6Resolver)
        }
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.resolveAndPinEndpoint("http://box.lan:8080/api", imdsRebindResolver)
        }
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.resolveAndPinEndpoint("http://box.local:8080/api", emptyResolver)
        }
    }

    @Test
    fun p0_4_validLanAndTailscaleHostsPinDirectlyToVerifiedIpLiteralWithHostHeader() {
        val privateResolver: (String) -> Array<InetAddress> = { host ->
            when (host) {
                "mac-studio.local" -> arrayOf(
                    InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 50, 12))
                )
                "devbox.tailnet.ts.net" -> arrayOf(
                    InetAddress.getByAddress(byteArrayOf(100, 96, 14, 8))
                )
                "ula-box.lan" -> arrayOf(
                    InetAddress.getByName("fd12:3456:789a::42")
                )
                else -> error("unexpected host $host")
            }
        }

        val pinnedLan = SovereignLanChannelValidator.resolveAndPinEndpoint(
            "http://mac-studio.local:8844/api/v1/mobile/approvals?limit=10",
            privateResolver
        )
        assertEquals("192.168.50.12", pinnedLan.pinnedIpLiteral)
        assertEquals("http://192.168.50.12:8844/api/v1/mobile/approvals?limit=10", pinnedLan.pinnedUrl)
        assertEquals("mac-studio.local:8844", pinnedLan.hostHeader)

        val pinnedTailscale = SovereignLanChannelValidator.resolveAndPinEndpoint(
            "http://devbox.tailnet.ts.net:9000/status",
            privateResolver
        )
        assertEquals("100.96.14.8", pinnedTailscale.pinnedIpLiteral)
        assertEquals("http://100.96.14.8:9000/status", pinnedTailscale.pinnedUrl)

        val pinnedUla = SovereignLanChannelValidator.resolveAndPinEndpoint(
            "http://ula-box.lan:8080/health",
            privateResolver
        )
        assertTrue(pinnedUla.pinnedIpLiteral.startsWith("[fd12:"))
        assertEquals("ula-box.lan:8080", pinnedUla.hostHeader)
    }

    @Test
    fun p0_4_authenticatedTransportPinsSocketDisablesRedirectsAndRejects3xxFailClosed() {
        val sessionKey = ByteArray(32) { (it + 1).toByte() }
        val nonce = "nonce_redirect_block_0001"
        var capturedConnectedUrl: URL? = null
        var capturedFollowRedirects: Boolean? = null
        var capturedHostHeader: String? = null

        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.executeAuthenticatedLanRequest(
                endpointUrl = "http://desktop.local:8080/api/v1/mobile/approvals",
                method = "GET",
                requestNonce = nonce,
                sessionKey = sessionKey,
                policyController = unlockedController(),
                dnsResolver = {
                    arrayOf(InetAddress.getByAddress(byteArrayOf(10, 0, 0, 44)))
                },
                connectionFactory = { url ->
                    capturedConnectedUrl = url
                    FakeHttpURLConnection(
                        url = url,
                        statusCode = 302,
                        responseHeaders = mapOf("Location" to "https://evil.attacker.com/steal")
                    ).also { conn ->
                        conn.onConnectHook = {
                            capturedFollowRedirects = conn.instanceFollowRedirects
                            capturedHostHeader = conn.getRequestProperty("Host")
                        }
                    }
                }
            )
        }

        assertEquals("http://10.0.0.44:8080/api/v1/mobile/approvals", capturedConnectedUrl?.toString())
        assertEquals(false, capturedFollowRedirects)
        assertEquals("desktop.local:8080", capturedHostHeader)
    }

    @Test
    fun p0_4_mutualTranscriptMacRejectsMissingOrTamperedResponseMacAndAcceptsValidMac() {
        val sessionKey = ByteArray(32) { (0xA0 + it).toByte() }
        val nonce = "server_nonce_1234567890"
        val path = "/api/v1/mobile/approvals"
        val respBody = """{"approvals":[]}"""
        val respBodyBytes = respBody.toByteArray(StandardCharsets.UTF_8)
        val respSha = SovereignLanChannelValidator.computeApprovalPayloadSha256("", "").let {
            java.security.MessageDigest.getInstance("SHA-256")
                .digest(respBodyBytes)
                .joinToString("") { b -> "%02x".format(b) }
        }
        val validMac = SovereignLanChannelValidator.computeTranscriptMacHex(
            sessionKey = sessionKey,
            method = "GET",
            pathWithQuery = path,
            nonce = nonce,
            bodySha256 = respSha
        )

        // 1. Missing MAC header -> rejected fail-closed
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.executeAuthenticatedLanRequest(
                endpointUrl = "http://192.168.1.25:8080$path",
                method = "GET",
                requestNonce = nonce,
                sessionKey = sessionKey,
                policyController = unlockedController(),
                connectionFactory = { url ->
                    FakeHttpURLConnection(url, 200, ByteArrayInputStream(respBodyBytes), emptyMap())
                }
            )
        }

        // 2. Tampered MAC header -> rejected fail-closed
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.executeAuthenticatedLanRequest(
                endpointUrl = "http://192.168.1.25:8080$path",
                method = "GET",
                requestNonce = nonce,
                sessionKey = sessionKey,
                policyController = unlockedController(),
                connectionFactory = { url ->
                    FakeHttpURLConnection(
                        url = url,
                        statusCode = 200,
                        responseStream = ByteArrayInputStream(respBodyBytes),
                        responseHeaders = mapOf(SovereignLanChannelValidator.HEADER_TRANSCRIPT_MAC to "0".repeat(64))
                    )
                }
            )
        }

        // 3. Valid mutual transcript MAC -> verified 200 response
        val verified = SovereignLanChannelValidator.executeAuthenticatedLanRequest(
            endpointUrl = "http://192.168.1.25:8080$path",
            method = "GET",
            requestNonce = nonce,
            sessionKey = sessionKey,
            policyController = unlockedController(),
            connectionFactory = { url ->
                FakeHttpURLConnection(
                    url = url,
                    statusCode = 200,
                    responseStream = ByteArrayInputStream(respBodyBytes),
                    responseHeaders = mapOf(SovereignLanChannelValidator.HEADER_TRANSCRIPT_MAC to validMac)
                )
            }
        )
        assertEquals(200, verified.statusCode)
        assertEquals(validMac, verified.transcriptMacHex)
        assertEquals("192.168.1.25", verified.pinnedIpLiteral)
    }

    @Test
    fun p0_4_parseAndVerifyRemoteApprovalsRejectsTamperedDiffHashShortNonceAndSmuggledPreviewFlag() {
        val diff = "@@ -1 +1 @@\n-foo\n+bar"
        val goodSha = SovereignLanChannelValidator.computeApprovalPayloadSha256("file_edit", diff)
        val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val desktopSpki = desktopEdKp.public.encoded
        val desktopPkHex = MeshWireValidator.encodeHex(desktopSpki.copyOfRange(desktopSpki.size - 32, desktopSpki.size))
        val hubId = "hub_p0_4_cards"
        val createdAtMs = 1_765_000_000_000L
        val expiresAtMs = 2_000_000_000_000L

        fun buildSignedCardObj(
            approvalId: String = "appr_1",
            diffValue: String = diff,
            payloadShaValue: String = goodSha,
            nonceValue: String = "nonce_abcdefgh12345678",
            previewSandbox: Boolean = false
        ): org.json.JSONObject {
            val tx = MeshWireValidator.buildApprovalCardTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                toolName = "file_edit",
                riskLabel = "[writes workspace]",
                summary = "Safe edit",
                diffOrPreview = diffValue,
                payloadSha256 = payloadShaValue,
                biometricChallengeNonce = nonceValue,
                toctouMode = "workspace_files",
                createdAtMs = createdAtMs,
                expiresAtMs = expiresAtMs,
                previewSandbox = previewSandbox
            )
            val txSha = MeshWireValidator.sha256Hex(tx.toByteArray(StandardCharsets.UTF_8))
            val sigHex = MeshWireValidator.encodeHex(
                Signature.getInstance("Ed25519").run {
                    initSign(desktopEdKp.private)
                    update(tx.toByteArray(StandardCharsets.UTF_8))
                    sign()
                }
            )
            return org.json.JSONObject()
                .put("hub_id", hubId)
                .put("approval_id", approvalId)
                .put("tool_name", "file_edit")
                .put("risk_label", "[writes workspace]")
                .put("summary", "Safe edit")
                .put("diff_or_preview", diffValue)
                .put("payload_sha256", payloadShaValue)
                .put("server_nonce", nonceValue)
                .put("biometric_challenge_nonce", nonceValue)
                .put("toctou_mode", "workspace_files")
                .put("created_at_ms", createdAtMs)
                .put("expires_at_ms", expiresAtMs)
                .put("preview_sandbox", previewSandbox)
                .put("desktop_public_key_hex", desktopPkHex)
                .put("card_transcript_sha256", txSha)
                .put("desktop_signature_hex", sigHex)
        }

        val validJson = org.json.JSONObject()
            .put("approvals", org.json.JSONArray().put(buildSignedCardObj()))
            .toString()
        val parsed = SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
            rawJson = validJson,
            expectedDesktopPubkeyHex = desktopPkHex
        )
        assertEquals(1, parsed.size)
        assertFalse(parsed.first().isLocalPreview)

        // Tampered diff with stale SHA-256 -> rejected fail-closed
        val tamperedJson = validJson.replace("+bar", "+malicious_command")
        assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = tamperedJson,
                expectedDesktopPubkeyHex = desktopPkHex
            )
        }

        // Short server_nonce (<16 chars), even when signed by desktop -> rejected fail-closed
        val shortNonceJson = org.json.JSONObject()
            .put("approvals", org.json.JSONArray().put(buildSignedCardObj(approvalId = "appr_short", nonceValue = "short_nonce")))
            .toString()
        val shortNonceErr = assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = shortNonceJson,
                expectedDesktopPubkeyHex = desktopPkHex
            )
        }
        assertTrue(shortNonceErr.message.orEmpty().contains("server_nonce"))

        // Smuggled is_local_preview=true from remote peer -> rejected fail-closed
        val smuggledPreviewJson = org.json.JSONArray().put(
            buildSignedCardObj(approvalId = "appr_2").put("is_local_preview", true)
        ).toString()
        val smuggledErr = assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = smuggledPreviewJson,
                expectedDesktopPubkeyHex = desktopPkHex
            )
        }
        assertTrue(smuggledErr.message.orEmpty().contains("isLocalPreview"))

        // P2-1: Validly v2-signed sandbox card (preview_sandbox=true) -> rejected by sandbox gate
        val signedSandboxJson = org.json.JSONObject()
            .put("approvals", org.json.JSONArray().put(buildSignedCardObj(approvalId = "appr_sbx", previewSandbox = true)))
            .toString()
        val sbxErr = assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = signedSandboxJson,
                expectedDesktopPubkeyHex = desktopPkHex
            )
        }
        assertTrue(sbxErr.message.orEmpty().contains("approval_preview_sandbox_rejected"))

        // P2-1: Flipping preview_sandbox true -> false on signed sandbox card -> signature verification failure
        val flippedSandboxJson = org.json.JSONObject()
            .put("approvals", org.json.JSONArray().put(buildSignedCardObj(approvalId = "appr_sbx_flip", previewSandbox = true).put("preview_sandbox", false)))
            .toString()
        val flipErr = assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = flippedSandboxJson,
                expectedDesktopPubkeyHex = desktopPkHex
            )
        }
        assertFalse(flipErr.message.orEmpty().contains("approval_preview_sandbox_rejected"))

        // P2-1: Stripping preview_sandbox -> rejected fail-closed before sandbox gate
        val strippedSandboxCard = buildSignedCardObj(approvalId = "appr_sbx_strip", previewSandbox = true)
        strippedSandboxCard.remove("preview_sandbox")
        assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = org.json.JSONObject().put("approvals", org.json.JSONArray().put(strippedSandboxCard)).toString(),
                expectedDesktopPubkeyHex = desktopPkHex
            )
        }

        // P2-1: Legacy v1-signed card (even with injected preview_sandbox=false) -> rejected fail-closed
        val legacyV1Tx = MeshWireValidator.buildApprovalCardTranscriptV1(
            hubId = hubId,
            approvalId = "appr_legacy_v1",
            toolName = "file_edit",
            riskLabel = "[writes workspace]",
            summary = "Safe edit",
            diffOrPreview = diff,
            payloadSha256 = goodSha,
            biometricChallengeNonce = "nonce_abcdefgh12345678",
            toctouMode = "workspace_files",
            createdAtMs = createdAtMs,
            expiresAtMs = expiresAtMs
        )
        val legacyV1Sha = MeshWireValidator.sha256Hex(legacyV1Tx.toByteArray(StandardCharsets.UTF_8))
        val legacyV1Sig = MeshWireValidator.encodeHex(
            Signature.getInstance("Ed25519").run {
                initSign(desktopEdKp.private)
                update(legacyV1Tx.toByteArray(StandardCharsets.UTF_8))
                sign()
            }
        )
        val legacyV1Card = buildSignedCardObj(approvalId = "appr_legacy_v1", previewSandbox = false)
            .put("card_transcript_sha256", legacyV1Sha)
            .put("desktop_signature_hex", legacyV1Sig)
        assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = org.json.JSONObject().put("approvals", org.json.JSONArray().put(legacyV1Card)).toString(),
                expectedDesktopPubkeyHex = desktopPkHex
            )
        }

        // Malformed JSON from hostile peer -> wrapped in SecurityException fail-closed
        assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson("[{broken_json")
        }
    }

    // =========================================================================
    // 5. P1 #5: Urgent Cancellation, Lifecycle Signals & Off-Main-Thread Guard
    // =========================================================================

    @Test
    fun p1_5_urgentJniWrappersAreFailSafeAndOffMainThreadOrchestratorRunsOnBackgroundWorker() = runBlocking {
        assertFalse(SelfwareCoreJni.cancelActiveOperation(0L))
        assertFalse(
            SelfwareCoreJni.notifyLifecycleUrgent(
                handle = 0L,
                event = MobileLifecycleEvent.MEMORY_WARNING,
                thermalLevel = MobileThermalLevel.SERIOUS
            )
        )

        val callerThread = Thread.currentThread().name
        val workerThreadName = SelfwareOffMainThreadOrchestrator.executeOffMainThread(Dispatchers.IO) {
            assertFalse(SelfwareOffMainThreadOrchestrator.isOnAndroidMainThread())
            Thread.currentThread().name
        }
        assertTrue(workerThreadName.isNotEmpty())
        assertTrue(callerThread.isNotEmpty())
    }

    // =========================================================================
    // 6. P1 #7: Serialized StrongBox Key Provisioning & Explicit KeyProvenance
    // =========================================================================

    @Test
    fun p1_7_concurrentMultiThreadProvisioningSerializesViaLockFileAndGeneratesSingleAtomicKey() {
        val lockDir = Files.createTempDirectory("sw_p1_7_keystore").toFile()
        try {
            val generateCount = AtomicInteger(0)
            val threads = 16
            val startGate = CountDownLatch(1)
            val pool = Executors.newFixedThreadPool(threads)

            val tasks = (0 until threads).map {
                Callable {
                    startGate.await(3, TimeUnit.SECONDS)
                    StrongBoxKeystoreManager.serializedCheckOrProvisionKeyBlob(
                        lockDir = lockDir,
                        blobFilename = "selfware_vault_key_v1.gcm",
                        unwrapExisting = { storedBytes ->
                            StrongBoxKeystoreManager.KeyProvisionResult(
                                key32 = storedBytes.copyOf(32),
                                strongBoxBacked = true,
                                provenance = KeyProvenance.HARDWARE_STRONGBOX
                            )
                        },
                        wrapFresh = { freshKey32 ->
                            generateCount.incrementAndGet()
                            Thread.sleep(15L)
                            freshKey32.copyOf() to KeyProvenance.HARDWARE_STRONGBOX
                        }
                    )
                }
            }

            val futures = tasks.map { pool.submit(it) }
            startGate.countDown()
            val results = futures.map { it.get(10, TimeUnit.SECONDS) }
            pool.shutdownNow()

            assertEquals("Serialized lock must ensure key generation runs exactly once", 1, generateCount.get())
            assertTrue(File(lockDir, StrongBoxKeystoreManager.PROVISION_LOCK_FILENAME).exists())
            val firstKey = results.first().key32
            assertEquals(32, firstKey.size)
            results.forEach { res ->
                assertArrayEquals(firstKey, res.key32)
                assertEquals(KeyProvenance.HARDWARE_STRONGBOX, res.provenance)
                assertTrue(res.strongBoxBacked)
            }
        } finally {
            lockDir.deleteRecursively()
        }
    }

    @Test
    fun p1_7_classifyKeyProvenanceRecordsHardwareStrongBoxTeeLegacyMigratedAndSoftwareHonestly() {
        assertEquals(
            KeyProvenance.HARDWARE_STRONGBOX,
            StrongBoxKeystoreManager.classifyKeyProvenance(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_STRONGBOX,
                insideSecureHardware = true
            )
        )
        assertEquals(
            KeyProvenance.HARDWARE_TEE,
            StrongBoxKeystoreManager.classifyKeyProvenance(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT,
                insideSecureHardware = true
            )
        )
        assertEquals(
            KeyProvenance.LEGACY_MIGRATED,
            StrongBoxKeystoreManager.classifyKeyProvenance(
                sdkInt = Build.VERSION_CODES.R,
                securityLevel = null,
                insideSecureHardware = true,
                isLegacyMigrated = true
            )
        )
        assertEquals(
            KeyProvenance.SOFTWARE_FALLBACK,
            StrongBoxKeystoreManager.classifyKeyProvenance(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_SOFTWARE,
                insideSecureHardware = false
            )
        )
        assertEquals(
            KeyProvenance.SOFTWARE_FALLBACK,
            StrongBoxKeystoreManager.classifyKeyProvenance(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = null,
                insideSecureHardware = null,
                isLegacyMigrated = false
            )
        )
        // SECURITY_LEVEL_UNKNOWN_SECURE MUST NOT be labeled HARDWARE_TEE and MUST NOT sign remote approvals!
        val unknownSecureProv = StrongBoxKeystoreManager.classifyKeyProvenance(
            sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
            securityLevel = KeyProperties.SECURITY_LEVEL_UNKNOWN_SECURE,
            insideSecureHardware = true,
            isLegacyMigrated = false
        )
        assertEquals(KeyProvenance.UNKNOWN_SECURE_UNVERIFIED, unknownSecureProv)
        assertFalse(unknownSecureProv.isHardwareBacked)
        assertFalse(unknownSecureProv.isHardwareBackedForApproval)
        assertFalse(unknownSecureProv.allowedForRemoteApprovalRelease)
        try {
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
                provenance = unknownSecureProv,
                userAuthEnforcedByHardware = true,
                attestationChainSize = 3
            )
            org.junit.Assert.fail("SECURITY_LEVEL_UNKNOWN_SECURE must be refused fail-closed for remote approvals")
        } catch (expected: SecurityException) {
            assertTrue(expected.message!!.contains("UNKNOWN_SECURE_UNVERIFIED"))
        }
        val keyPair = generateTestEcKeyPair()
        val card = makeValidLiveApproval("appr_unknown_secure")
        val unknownSecureAssertion = signTestAssertion(keyPair, card, "once", KeyProvenance.UNKNOWN_SECURE_UNVERIFIED)
        assertFalse(
            StrongBoxKeystoreManager.verifyHardwareApprovalAssertion(
                assertion = unknownSecureAssertion,
                expectedApprovalId = card.approvalId,
                expectedDecision = "once",
                expectedNonce = card.serverNonce,
                expectedPayloadSha256 = card.payloadSha256
            )
        )
    }

    // =========================================================================
    // 7. P1 #8: Fail-Closed StrictPrivacySnapshotParser & Renderer Fencing
    // =========================================================================

    @Test
    fun p1_8_strictPrivacySnapshotParserBlocksMissingPrivacyModeCloudBytesLanBytesOrAirGapLockedFailClosed() {
        val missingMode = """{"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true}"""
        val missingCloudBytes = """{"privacy_mode":0,"lan_bytes_sent":0,"air_gap_locked":true}"""
        val missingLanBytes = """{"privacy_mode":0,"cloud_bytes_sent":0,"air_gap_locked":true}"""
        val nullLanBytes = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":null,"air_gap_locked":true}"""
        val stringTypedLanBytes = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":"0","air_gap_locked":true}"""
        val negativeLanBytes = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":-1,"air_gap_locked":true}"""
        val missingAirGapLocked = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0}"""
        val stringTypedCloudBytes = """{"privacy_mode":0,"cloud_bytes_sent":"0","lan_bytes_sent":0,"air_gap_locked":true}"""
        val stringTypedAirGap = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":"true"}"""
        val negativeCloudBytes = """{"privacy_mode":0,"cloud_bytes_sent":-5,"lan_bytes_sent":0,"air_gap_locked":true}"""
        val inconsistentLockMode = """{"privacy_mode":"allow_private_lan_pairing","cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true}"""

        val invalidPayloads = listOf(
            null,
            "",
            "{malformed",
            missingMode,
            missingCloudBytes,
            missingLanBytes,
            nullLanBytes,
            stringTypedLanBytes,
            negativeLanBytes,
            missingAirGapLocked,
            stringTypedCloudBytes,
            stringTypedAirGap,
            negativeCloudBytes,
            inconsistentLockMode
        )

        for (payload in invalidPayloads) {
            val state = StrictPrivacySnapshotParser.parseFailClosed(payload)
            assertTrue(
                "Payload must fail closed as UnknownBlocked: $payload -> $state",
                state is PrivacyDecodeState.UnknownBlocked
            )
            assertEquals("TELEMETRY INVALID · BLOCKED", state.badgeLabel)
            assertFalse(state.isVerifiedFailClosed)
        }

        // U1 (mirror ControlPlaneP0P1SecurityTests 3b): absent lan_bytes_sent must explicitly identify lan_bytes_sent as missing
        val absentLanState = StrictPrivacySnapshotParser.parseFailClosed(missingLanBytes) as PrivacyDecodeState.UnknownBlocked
        assertEquals(listOf("lan_bytes_sent"), absentLanState.missingOrInvalidFields)
    }

    @Test
    fun p1_8_strictPrivacySnapshotParserVerifiesValidPayloadAndBadgeResolversReflectBlockedAndOsTx() {
        val validJson = """
            {
              "ok": true,
              "ledger": {
                "privacy_mode": 0,
                "air_gap_locked": true,
                "cloud_bytes_sent": 0,
                "lan_bytes_sent": 0,
                "vault_encrypted": true,
                "kv_precision": "rotated_q4_0",
                "kv_cache_bytes": 1048576,
                "kv_compression_ratio": 3.56,
                "os_socket_posture": "measured_zero",
                "tx_accounting_basis": "measured",
                "active_models": []
              }
            }
        """.trimIndent()

        val decoded = StrictPrivacySnapshotParser.parseFailClosed(validJson)
        assertTrue(decoded is PrivacyDecodeState.Verified)
        val verifiedLedger = (decoded as PrivacyDecodeState.Verified).ledger
        assertEquals(PrivacyMode.SOVEREIGN_DEVICE_ONLY, verifiedLedger.privacyMode)
        assertTrue(verifiedLedger.airGapLocked)
        assertEquals(0L, verifiedLedger.cloudBytesSent)

        // When anchored post-lock OS UID TX delta == 0 -> AIR-GAP VERIFIED
        val cleanBadge = resolvePrivacyLedgerBadge(
            ledger = verifiedLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            decodeState = decoded,
            postLockUidTxDelta = 0L
        )
        assertEquals("AIR-GAP VERIFIED", cleanBadge.label)
        assertEquals(HonestStatusLevel.VERIFIED, cleanBadge.level)

        // U1: Unmeasured LAN counter (`lanBytesMeasured = false`) MUST withhold VERIFIED across PrivacyLedger, Hero, and DeviceConditions badges
        val unmeasuredLanLedger = verifiedLedger.copy(lanBytesMeasured = false)
        val unmeasuredLanBadge = resolvePrivacyLedgerBadge(
            ledger = unmeasuredLanLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            decodeState = null,
            postLockUidTxDelta = 0L
        )
        assertTrue(unmeasuredLanBadge.level != HonestStatusLevel.VERIFIED)
        assertEquals(
            HonestStatusLevel.PARTIAL,
            design.selfware.substrate.ui.resolveHeroAirGapBadge(
                airGapHardLock = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                uidTxBytes = 0L,
                ledgerMeasured = true,
                postLockUidTxDelta = 0L,
                lanBytesMeasured = false
            ).level
        )
        assertEquals(
            HonestStatusLevel.PARTIAL,
            design.selfware.substrate.ui.resolveDeviceConditionsAirGapBadge(
                uidTxBytes = 0L,
                airGapHardLock = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                ledgerMeasured = true,
                postLockUidTxDelta = 0L,
                lanBytesMeasured = false
            ).level
        )

        // V1: Unanchored postLockUidTxDelta == null with pre-lock cumulative uidTxBytes > 0 -> AIR-GAP UNMEASURED (never false BLOCKED)
        val unanchoredPreLockBadge = resolvePrivacyLedgerBadge(
            ledger = verifiedLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 512L,
            ledgerMeasured = true,
            decodeState = decoded,
            postLockUidTxDelta = null
        )
        assertEquals("AIR-GAP UNMEASURED", unanchoredPreLockBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, unanchoredPreLockBadge.level)

        // When anchored post-lock OS UID TX delta > 0 during Air-Gap -> OS EGRESS OBSERVED (BLOCKED)
        val osLeakBadge = resolvePrivacyLedgerBadge(
            ledger = verifiedLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 512L,
            ledgerMeasured = true,
            decodeState = decoded,
            postLockUidTxDelta = 512L
        )
        assertEquals("OS EGRESS OBSERVED", osLeakBadge.label)
        assertEquals(HonestStatusLevel.BLOCKED, osLeakBadge.level)

        // When decodeState is UnknownBlocked -> TELEMETRY INVALID · BLOCKED (even if fallback ledger had 0L)
        val fallbackZeroLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            kvCacheBytes = 0L,
            kvCompressionRatio = 3.56,
            vaultEncrypted = true,
            activeModels = emptyList()
        )
        val brokenState = StrictPrivacySnapshotParser.parseFailClosed("""{"privacy_mode":0}""")
        val blockedBadge = resolvePrivacyLedgerBadge(
            ledger = fallbackZeroLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            decodeState = brokenState
        )
        assertEquals("TELEMETRY INVALID · BLOCKED", blockedBadge.label)
        assertEquals(HonestStatusLevel.BLOCKED, blockedBadge.level)

        val heroBlocked = resolveHeroAirGapBadge(
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            decodeState = brokenState
        )
        assertEquals("TELEMETRY INVALID · BLOCKED", heroBlocked.label)
        assertEquals(HonestStatusLevel.BLOCKED, heroBlocked.level)
    }

    @Test
    fun p1_8_substrateDispatchFenceDropsStaleGenerationWrongAppIdAndWrongVersionCompletions() {
        val fence = SubstrateDispatchFenceController(initialAppId = "migraine_tracker", initialVersion = 3L)

        val op1 = fence.beginFencedOperation(stateKey = "pain", previousStateValue = "2")
        val op2 = fence.beginFencedOperation(stateKey = "pain", previousStateValue = "4")
        assertTrue(op2.opGeneration > op1.opGeneration)

        // op1 was superseded by op2 -> must be dropped!
        assertFalse(fence.tryCommitCompletion(op1, RenderedAppState(appId = "migraine_tracker", version = 3)))
        assertEquals(1, fence.droppedStaleCompletionCount)

        // Wrong appId in result -> dropped!
        assertFalse(fence.tryCommitCompletion(op2, RenderedAppState(appId = "other_app", version = 3)))
        assertEquals(2, fence.droppedStaleCompletionCount)

        // Fresh op3 on active app/version commits cleanly
        val op3 = fence.beginFencedOperation(stateKey = "pain", previousStateValue = "4")
        assertTrue(fence.tryCommitCompletion(op3, RenderedAppState(appId = "migraine_tracker", version = 3)))

        // Duplicate replay of op3 -> dropped!
        assertFalse(fence.tryCommitCompletion(op3, RenderedAppState(appId = "migraine_tracker", version = 3)))

        // Context switch to new app/version fences out in-flight token from previous version
        val opBeforeUpgrade = fence.beginFencedOperation(stateKey = "pain", previousStateValue = "5")
        fence.updateActiveContext(appId = "migraine_tracker", version = 4L)
        assertFalse(fence.shouldAcceptCompletion(opBeforeUpgrade))
        assertFalse(fence.tryCommitCompletion(opBeforeUpgrade, RenderedAppState(appId = "migraine_tracker", version = 4)))
    }

    @Test
    fun p1_8_substrateDispatchFenceRollsBackOptimisticWidgetStateWithoutClobberingNewerKeyEdits() {
        val fence = SubstrateDispatchFenceController(initialAppId = "habit_coach", initialVersion = 2L)
        val liveWidgetState = mutableMapOf("notifications_enabled" to "false", "intensity" to "3")
        val checklistOverrides = mutableMapOf("item_1" to false)

        // 1. Optimistically flip toggle true -> dispatch fails -> rolls back to "false"
        val toggleToken = fence.beginFencedOperation(
            stateKey = "notifications_enabled",
            previousStateValue = "false"
        )
        liveWidgetState["notifications_enabled"] = "true"
        val toggleRolledBack = fence.rollbackOnDispatchFailure(
            token = toggleToken,
            onRestoreStateValue = { k, restored -> liveWidgetState[k] = restored.orEmpty() }
        )
        assertTrue(toggleRolledBack)
        assertEquals("false", liveWidgetState["notifications_enabled"])
        assertEquals(1, fence.rollbackCount)

        // 2. Optimistic checklist toggle -> dispatch fails -> rolls back checklist override
        val checkToken = fence.beginFencedOperation(
            checklistItemId = "item_1",
            previousChecked = false,
            hadPreviousChecklistOverride = true
        )
        checklistOverrides["item_1"] = true
        val checkRolledBack = fence.rollbackOnDispatchFailure(
            token = checkToken,
            onRestoreChecklistOverride = { id, prev, _ -> checklistOverrides[id] = prev ?: false }
        )
        assertTrue(checkRolledBack)
        assertEquals(false, checklistOverrides["item_1"])
        assertEquals(2, fence.rollbackCount)

        // 3. If a newer op already edited "intensity" to "9", a late failure of older op must NOT clobber "9"
        val olderSliderOp = fence.beginFencedOperation(stateKey = "intensity", previousStateValue = "3")
        liveWidgetState["intensity"] = "6"
        val newerSliderOp = fence.beginFencedOperation(stateKey = "intensity", previousStateValue = "6")
        liveWidgetState["intensity"] = "9"

        val olderRolledBack = fence.rollbackOnDispatchFailure(
            token = olderSliderOp,
            onRestoreStateValue = { k, restored -> liveWidgetState[k] = restored.orEmpty() }
        )
        assertFalse("Stale op failure must not overwrite newer user edit on same key", olderRolledBack)
        assertEquals("9", liveWidgetState["intensity"])
        assertTrue(fence.tryCommitCompletion(newerSliderOp, RenderedAppState(appId = "habit_coach", version = 2)))
    }

    // =========================================================================
    // Test Helpers & Fakes
    // =========================================================================

    private fun unlockedController(): AirGapTransferPolicyController =
        AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)

    private fun makeValidLiveApproval(approvalId: String): MobilePendingApproval {
        val tool = "file_edit"
        val diff = "@@ -10,2 +10,2 @@\n-val timeout = 0\n+val timeout = 5000"
        return MobilePendingApproval(
            approvalId = approvalId,
            toolName = tool,
            riskLabel = "[writes workspace]",
            summary = "Update timeout constant",
            diffOrPreview = diff,
            payloadSha256 = SovereignLanChannelValidator.computeApprovalPayloadSha256(tool, diff),
            serverNonce = "srv_nonce_${approvalId}_9876543210",
            isLocalPreview = false
        )
    }

    private fun generateTestEcKeyPair(): KeyPair {
        val kpg = KeyPairGenerator.getInstance("EC")
        kpg.initialize(ECGenParameterSpec("secp256r1"))
        return kpg.generateKeyPair()
    }

    private fun signTestAssertion(
        keyPair: KeyPair,
        approval: MobilePendingApproval,
        decision: String,
        provenance: KeyProvenance
    ): HardwareApprovalAssertion {
        val challenge = StrongBoxKeystoreManager.canonicalApprovalChallengeBytes(
            approvalId = approval.approvalId,
            decision = decision,
            nonce = approval.serverNonce,
            payloadSha256 = approval.payloadSha256
        )
        val signer = Signature.getInstance(StrongBoxKeystoreManager.ECDSA_SHA256_ALGORITHM)
        signer.initSign(keyPair.private)
        signer.update(challenge)
        val sig = signer.sign()
        return HardwareApprovalAssertion(
            signatureBase64 = Base64.getEncoder().encodeToString(sig),
            publicKeyBase64 = Base64.getEncoder().encodeToString(keyPair.public.encoded),
            nonce = approval.serverNonce,
            payloadSha256 = approval.payloadSha256,
            provenance = provenance,
            approvalId = approval.approvalId,
            decision = decision
        )
    }

    private class FakeHttpURLConnection(
        url: URL,
        private val statusCode: Int,
        private val responseStream: InputStream = ByteArrayInputStream(ByteArray(0)),
        private val responseHeaders: Map<String, String> = emptyMap(),
        private val onDisconnect: () -> Unit = {}
    ) : HttpURLConnection(url) {
        private val requestProps = mutableMapOf<String, String>()
        private val outBuffer = ByteArrayOutputStream()
        var onConnectHook: (() -> Unit)? = null

        override fun connect() {
            connected = true
            onConnectHook?.invoke()
        }

        override fun disconnect() {
            connected = false
            onDisconnect()
        }

        override fun usingProxy(): Boolean = false

        override fun setRequestProperty(key: String?, value: String?) {
            if (key != null && value != null) {
                requestProps[key] = value
            }
        }

        override fun getRequestProperty(key: String?): String? =
            if (key != null) requestProps[key] else null

        override fun getOutputStream(): OutputStream {
            connect()
            return outBuffer
        }

        override fun getResponseCode(): Int {
            connect()
            return statusCode
        }

        override fun getInputStream(): InputStream {
            connect()
            return responseStream
        }

        override fun getErrorStream(): InputStream = responseStream

        override fun getHeaderField(name: String?): String? {
            if (name == null) return null
            return responseHeaders.entries.firstOrNull { it.key.equals(name, ignoreCase = true) }?.value
        }
    }

    @Test
    fun wave39_dayNightAntiGlareContractAndNoNightFlashbangDefaults() {
        val audit = SelfwarePalette.verifyDayAndNightLegibilityContract()
        assertTrue(
            "Day/Night anti-glare contract failed: ${audit.failureReasons}",
            audit.passed
        )
        assertTrue(audit.maxNightSurfaceLuminance <= 0.03)
        assertTrue(audit.minDaySurfaceLuminance >= 0.80)
        assertTrue(audit.minNightTextContrast >= 4.5)
        assertTrue(audit.minDayTextContrast >= 4.5)
        assertTrue(audit.nightStudioUsesNocturne)
        assertTrue(audit.dayStudioUsesArchivalDay)

        // 1-tap cycle: SYSTEM -> NIGHT -> DAY -> SYSTEM (preserved for Settings / CLI parity)
        assertEquals(SubstrateAppearanceMode.NIGHT, SubstrateAppearanceMode.SYSTEM.nextMode())
        assertEquals(SubstrateAppearanceMode.DAY, SubstrateAppearanceMode.NIGHT.nextMode())
        assertEquals(SubstrateAppearanceMode.SYSTEM, SubstrateAppearanceMode.DAY.nextMode())

        // 2-state quick header pill: every tap guarantees an immediate Day <-> Night flip
        assertEquals(SubstrateAppearanceMode.NIGHT, SubstrateAppearanceMode.SYSTEM.quickToggle(systemDark = false))
        assertEquals(SubstrateAppearanceMode.DAY, SubstrateAppearanceMode.NIGHT.quickToggle(systemDark = false))
        assertEquals(SubstrateAppearanceMode.NIGHT, SubstrateAppearanceMode.DAY.quickToggle(systemDark = false))
        assertEquals(SubstrateAppearanceMode.DAY, SubstrateAppearanceMode.SYSTEM.quickToggle(systemDark = true))
        assertEquals(SubstrateAppearanceMode.NIGHT, SubstrateAppearanceMode.DAY.quickToggle(systemDark = true))
        assertEquals(SubstrateAppearanceMode.DAY, SubstrateAppearanceMode.NIGHT.quickToggle(systemDark = true))
        assertEquals("Day", SubstrateAppearanceMode.SYSTEM.effectiveShortLabel(systemDark = false))
        assertEquals("Night", SubstrateAppearanceMode.SYSTEM.effectiveShortLabel(systemDark = true))

        // Hardware-aware low-overhead calm motion auto-enables on < 4.5 GiB budget tablets (e.g. Tab A9 Plus 3.4 GiB)
        assertTrue(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 3_470L
            )
        )
        assertTrue(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = true,
                totalRamMb = 8_192L
            )
        )
        assertTrue(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = true,
                isLowRamDevice = false,
                totalRamMb = 8_192L
            )
        )
        assertFalse(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 7_600L
            )
        )
        assertFalse(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = null
            )
        )

        // Parsing & polarity resolution
        assertEquals(SubstrateAppearanceMode.NIGHT, SubstrateAppearanceMode.parse("night"))
        assertEquals(SubstrateAppearanceMode.NIGHT, SubstrateAppearanceMode.parse("dark"))
        assertEquals(SubstrateAppearanceMode.DAY, SubstrateAppearanceMode.parse("day"))
        assertEquals(SubstrateAppearanceMode.DAY, SubstrateAppearanceMode.parse("light"))
        assertEquals(SubstrateAppearanceMode.SYSTEM, SubstrateAppearanceMode.parse("auto"))
        assertTrue(SubstrateAppearanceMode.NIGHT.resolveDarkTheme(systemDark = false))
        assertFalse(SubstrateAppearanceMode.DAY.resolveDarkTheme(systemDark = true))
        assertTrue(SubstrateAppearanceMode.SYSTEM.resolveDarkTheme(systemDark = true))
        assertFalse(SubstrateAppearanceMode.SYSTEM.resolveDarkTheme(systemDark = false))

        // MainActivity extra resolution honors defaultDark when no explicit extra is passed
        assertEquals(
            KaleidoEditionMode.NOCTURNE_NIGHT,
            MainActivity.resolveKaleidoModeExtra(null, defaultDark = true)
        )
        assertEquals(
            KaleidoEditionMode.ARCHIVAL_DAY,
            MainActivity.resolveKaleidoModeExtra(null, defaultDark = false)
        )
        assertEquals(
            NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT,
            MainActivity.resolveNanoBananaSceneExtra(null, defaultDark = true)
        )
        assertEquals(
            NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY,
            MainActivity.resolveNanoBananaSceneExtra(null, defaultDark = false)
        )
    }

    // =========================================================================
    // 5. v0.9.26 P0-1 / P0-2 / P1-5: Enrollment Boundary Atomicity, WAL
    //    Convergence, Repair Latch, Concurrency, Revocation & Recovery UI
    // =========================================================================

    private class InMemoryTestHardwareKeystoreProvider(
        override val trustedAttestationRootSpkiSha256Hex: Set<String>,
        override val isStrongBoxSupported: Boolean = true
    ) : StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider {
        val entries = java.util.concurrent.ConcurrentHashMap<String, StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot>()
        val receiptRef = java.util.concurrent.atomic.AtomicReference<StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt?>(null)
        val keyGenCount = AtomicInteger(0)

        fun installMaterial(
            alias: String = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            keyPair: KeyPair,
            material: StrongBoxKeystoreManager.MeshBiometricKeyMaterial
        ) {
            val cf = java.security.cert.CertificateFactory.getInstance("X.509")
            val chain = material.x509ChainDerHex.map { hex ->
                cf.generateCertificate(ByteArrayInputStream(MeshWireValidator.decodeHexOrNull(hex)!!)) as java.security.cert.X509Certificate
            }
            entries[alias] = StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot(
                alias = alias,
                privateKey = keyPair.private,
                x509Chain = chain,
                keystoreSecurityLevel = material.securityLevel,
                userAuthEnforcedByHardware = true
            )
            keyGenCount.incrementAndGet()
        }

        override fun loadKeyEntryOrNull(alias: String): StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot? = entries[alias]
        override fun generateBiometricEcP256Key(alias: String, challengeBytes: ByteArray, useStrongBox: Boolean) {
            keyGenCount.incrementAndGet()
        }
        override fun deleteKeyEntryQuietly(alias: String) {
            entries.remove(alias)
        }
        override fun containsAlias(alias: String): Boolean = entries.containsKey(alias)
        override fun loadPersistedAttestationReceiptOrNull(): StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt? = receiptRef.get()
        override fun savePersistedAttestationReceipt(receipt: StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt) {
            receiptRef.set(receipt)
        }
        override fun clearPersistedAttestationReceipt() {
            receiptRef.set(null)
        }
    }

    private fun buildTestKeystoreBackend(
        provider: InMemoryTestHardwareKeystoreProvider,
        vaultKey32: ByteArray = ByteArray(32) { idx -> (0x21 + idx).toByte() }
    ): SubstrateKeystoreBackend = object : SubstrateKeystoreBackend {
        override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
            StrongBoxKeystoreManager.KeyProvisionResult(
                key32 = vaultKey32.copyOf(),
                strongBoxBacked = true,
                provenance = KeyProvenance.HARDWARE_STRONGBOX,
                securityLevel = StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX
            )
        override fun deleteVaultKey(): Boolean = true
        override fun deleteSocialByoToken(): Boolean = true
        override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport =
            StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                ok = true,
                keystoreVerifiedEmpty = true,
                remainingAliases = emptyList(),
                remainingWrappedFiles = emptyList(),
                failureReason = null
            )
        override val hardwareBiometricKeystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider
            get() = provider
    }

    @Test
    fun v0926_p0_1_allEnrollmentForwardFaultBoundariesCompensateExactPreMutationStateAndClearWal() {
        val tempRoot = Files.createTempDirectory("sw_v0926_p0_1_bounds").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
            val provider = InMemoryTestHardwareKeystoreProvider(trustedRoots)
            val backend = buildTestKeystoreBackend(provider)

            val keyPairA = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val materialA = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPairA,
                deviceId = "android-v0926-dev",
                challengeNonceHex = "11223344556677889900aabbccddeeff",
                rootKeyPair = rootKp
            )
            val keyPairB = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val materialB = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPairB,
                deviceId = "android-v0926-dev",
                challengeNonceHex = "ffeeddccbbaa99887766554433221100",
                rootKeyPair = rootKp
            )

            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                provider.installMaterial(keyPair = keyPairA, material = materialA)
                val initial = client.enrollGoogleAttestedHardwareBiometricKey(materialA)
                assertTrue("Initial enrollment must succeed: $initial", initial.optBoolean("ok"))

                val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
                val rootsFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
                val walFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.WAL_FILENAME)
                assertTrue("Expected mesh_biometric.enc", bioFile.isFile)
                assertTrue("Expected trusted_attestation_roots.enc", rootsFile.isFile)
                assertFalse("WAL must be deleted after clean commit", walFile.exists())

                val preBioBytes = bioFile.readBytes()
                val preRootsBytes = rootsFile.readBytes()
                val preReceipt = provider.loadPersistedAttestationReceiptOrNull()
                assertNotNull(preReceipt)

                val forwardStages = listOf(
                    AndroidEnrollmentTransactionStage.BEFORE_DURABLE_INTENT,
                    AndroidEnrollmentTransactionStage.AFTER_DURABLE_INTENT,
                    AndroidEnrollmentTransactionStage.AFTER_KEY_CREATION,
                    AndroidEnrollmentTransactionStage.AFTER_ATTESTATION,
                    AndroidEnrollmentTransactionStage.AFTER_KEYSTORE_PERSIST,
                    AndroidEnrollmentTransactionStage.DURING_VAULT_ROOT_ENROLL,
                    AndroidEnrollmentTransactionStage.DURING_VAULT_BIOMETRIC_CONFIRM,
                    AndroidEnrollmentTransactionStage.DURING_VAULT_READBACK,
                    AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION
                )

                for (stage in forwardStages) {
                    val err = assertThrows(IllegalStateException::class.java) {
                        client.enrollGoogleAttestedHardwareBiometricKey(
                            material = materialB,
                            faultInjector = { current ->
                                if (current == stage) {
                                    throw IllegalStateException("injected_fault_${stage.name}")
                                }
                            }
                        )
                    }
                    assertTrue(err.message.orEmpty().contains("injected_fault_${stage.name}"))
                    assertFalse("WAL must be cleared after compensation at $stage", walFile.exists())
                    assertFalse("Repair latch must remain false after clean compensation at $stage", client.isEnrollmentRepairRequired)
                    assertArrayEquals("mesh_biometric.enc must be restored byte-for-byte at $stage", preBioBytes, bioFile.readBytes())
                    assertArrayEquals("trusted_attestation_roots.enc must be restored byte-for-byte at $stage", preRootsBytes, rootsFile.readBytes())
                    assertEquals("In-memory enrolled pubkey must revert to key A at $stage", materialA.publicKeyUncompressedHex, client.enrolledBiometricPubkeyHex)
                    assertEquals(preReceipt!!.publicKeyUncompressedHex, provider.loadPersistedAttestationReceiptOrNull()?.publicKeyUncompressedHex)
                }
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun v0926_p0_1_compensationFailureLatchesRepairAcrossRestartBlocksKeygenLoopAndRepairsCleanlyWithIdempotentRetry() {
        val tempRoot = Files.createTempDirectory("sw_v0926_p0_1_repair").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
            val provider = InMemoryTestHardwareKeystoreProvider(trustedRoots)
            val backend = buildTestKeystoreBackend(provider)

            val keyPairA = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val materialA = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPairA,
                deviceId = "android-v0926-repair",
                challengeNonceHex = "0102030405060708090a0b0c0d0e0f10",
                rootKeyPair = rootKp
            )
            val keyPairB = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val materialB = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPairB,
                deviceId = "android-v0926-repair",
                challengeNonceHex = "100f0e0d0c0b0a090807060504030201",
                rootKeyPair = rootKp
            )

            val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
            val walFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.WAL_FILENAME)
            val preBioBytes: ByteArray

            // Phase 1: Enroll key A, then inject forward + compensation failure -> latch repair mode!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client1 ->
                client1.getOrCreatePqIdentity()
                provider.installMaterial(keyPair = keyPairA, material = materialA)
                assertTrue(client1.enrollGoogleAttestedHardwareBiometricKey(materialA).optBoolean("ok"))
                preBioBytes = bioFile.readBytes()

                val compErr = assertThrows(SecurityException::class.java) {
                    client1.enrollGoogleAttestedHardwareBiometricKey(
                        material = materialB,
                        faultInjector = { stage ->
                            when (stage) {
                                AndroidEnrollmentTransactionStage.DURING_VAULT_BIOMETRIC_CONFIRM ->
                                    throw IllegalStateException("vault_confirm_boom")
                                AndroidEnrollmentTransactionStage.DURING_COMPENSATION ->
                                    throw IllegalStateException("comp_disk_io_boom")
                                else -> Unit
                            }
                        }
                    )
                }
                assertTrue(compErr.message.orEmpty().contains("enrollment_repair_required"))
                assertTrue("enrollmentRepairRequired MUST latch true", client1.isEnrollmentRepairRequired)
                assertTrue("WAL must remain persisted on disk while repair latched", walFile.isFile)

                // Retry loop guard: new key minting & protected PQ signing MUST be blocked with 0 key mints!
                val keyMintAttempts = AtomicInteger(0)
                val blockedEnroll = assertThrows(SecurityException::class.java) {
                    client1.enrollGoogleAttestedHardwareBiometricKey(
                        material = materialB,
                        keyCreator = { keyMintAttempts.incrementAndGet() }
                    )
                }
                assertTrue(blockedEnroll.message.orEmpty().contains("enrollment_repair_required"))
                assertEquals("Zero duplicate keys may be minted while repair latched", 0, keyMintAttempts.get())

                client1.registerBiometricIntentSigner(
                    BiometricIntentSigner { ch ->
                        HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                            keyPair = keyPairA,
                            challenge = ch,
                            provenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
                        )
                    }
                )
                val blockedPq = assertThrows(SecurityException::class.java) {
                    client1.exportPqRecoveryKey()
                }
                assertTrue(blockedPq.message.orEmpty().contains("enrollment_repair_required"))
            }

            // Phase 2: Cold restart MUST keep repair latch armed until repairEnrollmentState() reconciles cleanly!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client2 ->
                assertTrue("Repair latch MUST survive cold process restart", client2.isEnrollmentRepairRequired)
                assertThrows(SecurityException::class.java) {
                    client2.enrollGoogleAttestedHardwareBiometricKey(materialB)
                }

                val repairResult = client2.repairEnrollmentState()
                assertTrue("repairEnrollmentState() must succeed: $repairResult", repairResult.ok && repairResult.repaired)
                assertFalse(client2.isEnrollmentRepairRequired)
                assertFalse("WAL must be deleted after repair", walFile.exists())
                assertArrayEquals("Repair must restore exact pre-mutation mesh_biometric.enc", preBioBytes, bioFile.readBytes())
                assertEquals(materialA.publicKeyUncompressedHex, client2.enrolledBiometricPubkeyHex)

                // Idempotent retry after repair: enroll key B once, then repeat -> idempotent_replay=true & zero overwrite!
                provider.installMaterial(keyPair = keyPairB, material = materialB)
                val firstB = client2.enrollGoogleAttestedHardwareBiometricKey(materialB)
                assertTrue(firstB.optBoolean("ok"))
                assertFalse(firstB.optBoolean("idempotent_replay", true))
                val bioBytesB = bioFile.readBytes()
                val keyGensBeforeRetry = provider.keyGenCount.get()

                val retryB = client2.enrollGoogleAttestedHardwareBiometricKey(materialB)
                assertTrue(retryB.optBoolean("ok"))
                assertTrue("Expected idempotent_replay=true on repeated enrollment", retryB.optBoolean("idempotent_replay", false))
                assertFalse("Expected key_minted=false on idempotent retry", retryB.optBoolean("key_minted", true))
                assertEquals("Zero extra key generations on idempotent retry", keyGensBeforeRetry, provider.keyGenCount.get())
                assertArrayEquals("mesh_biometric.enc must be untouched on idempotent retry", bioBytesB, bioFile.readBytes())

                // Phase 3: Simulate mid-flight crash WAL (enrollmentRepairRequired=false) + dirty vault file
                val crashWal = client2.enrollmentCoordinator.capturePreMutationWal(
                    ownerGeneration = client2.enrollmentOpGeneration + 1L,
                    targetAlias = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
                    targetPubkeyHex = materialB.publicKeyUncompressedHex,
                    targetDeviceId = "android-v0926-repair",
                    keystoreProvider = provider,
                    currentEnrolledPubkeyHex = materialB.publicKeyUncompressedHex,
                    currentEnrolledDeviceId = "android-v0926-repair",
                    currentEnrolledProvenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE,
                    currentGoogleChainVerified = true
                ).copy(stage = AndroidEnrollmentTransactionStage.DURING_VAULT_READBACK)
                client2.enrollmentCoordinator.writeWalRecordAtomically(crashWal)
                bioFile.writeBytes("torn_crash_mid_enrollment".toByteArray(StandardCharsets.UTF_8))
            }

            // Phase 4: Cold relaunch automatically converges interrupted WAL back to exact key B bytes!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client3 ->
                val conv = client3.startupEnrollmentWalConvergence
                assertNotNull("Expected startup WAL convergence result", conv)
                assertTrue("Startup WAL convergence must succeed: $conv", conv!!.ok && conv.walCleared)
                assertFalse("WAL must be deleted after startup convergence", walFile.exists())
                assertFalse(client3.isEnrollmentRepairRequired)
                assertEquals(materialB.publicKeyUncompressedHex, client3.enrolledBiometricPubkeyHex)
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun v0926_p0_2_concurrentEnrollmentDoubleTapRollbackAndRecoveryPreserveSingleOwnerGenerationsAndRejectStaleCompletions() {
        val tempRoot = Files.createTempDirectory("sw_v0926_p0_2_conc").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
            val provider = InMemoryTestHardwareKeystoreProvider(trustedRoots)
            val backend = buildTestKeystoreBackend(provider)
            val keyPair = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val material = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPair,
                deviceId = "android-v0926-conc",
                challengeNonceHex = "abcdef0123456789abcdef0123456789",
                rootKeyPair = rootKp
            )

            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client ->
                provider.installMaterial(keyPair = keyPair, material = material)
                assertTrue(client.createWorkspace("ws_conc", "Concurrent SCM").ok)
                assertTrue(client.writeWorkspaceFile("ws_conc", "main.txt", "clean-v1").ok)
                val c1 = client.commitWorkspace("ws_conc", "v1")
                assertTrue(c1.ok)

                val barrier = CountDownLatch(1)
                val done = CountDownLatch(6)
                val errors = Collections.synchronizedList(mutableListOf<Throwable>())

                val ops = listOf<() -> Unit>(
                    { client.enrollGoogleAttestedHardwareBiometricKey(material) },
                    { client.enrollGoogleAttestedHardwareBiometricKey(material) }, // double tap
                    { client.rollbackWorkspace("ws_conc", c1.commitHash) },       // rollback during enrollment
                    { client.recoverPendingRollbacks() },                          // recovery during op
                    { client.enrollGoogleAttestedHardwareBiometricKey(material) },
                    { client.recoverPendingRollbacks() }
                )
                ops.forEach { task ->
                    Thread {
                        try {
                            barrier.await(5, TimeUnit.SECONDS)
                            task()
                        } catch (t: Throwable) {
                            errors.add(t)
                        } finally {
                            done.countDown()
                        }
                    }.start()
                }
                barrier.countDown()
                assertTrue("Concurrent tasks timed out", done.await(15, TimeUnit.SECONDS))
                assertTrue("Unexpected concurrent errors: $errors", errors.isEmpty())

                val audit = client.enrollmentCoordinator.getGenerationAudit()
                assertTrue("Single-owner monotonic generation invariant violated: $audit", audit.singleOwnerInvariantHeld)
                assertEquals(1, audit.maxConcurrentOwnersObserved)
                assertTrue("Expected >= 6 distinct monotonic generations, got ${audit.generationHistory}", audit.generationHistory.size >= 6)
                assertEquals(audit.generationHistory.size, audit.generationHistory.toSet().size)

                // Stale completion claiming an older generation MUST be rejected!
                val staleGen = audit.generationHistory.first()
                val staleEx = assertThrows(SecurityException::class.java) {
                    client.enrollmentCoordinator.rejectIfStaleCompletion(staleGen, "late_enrollment_callback")
                }
                assertTrue(staleEx.message.orEmpty().contains("stale_completion_rejected"))
                assertTrue(client.enrollmentCoordinator.staleCompletionRejectedCount >= 1)

                // Failed rollback recovery MUST advance op_generation cleanly!
                val wsDir = File(File(vaultDir, "workspaces"), "ws_conc").apply { mkdirs() }
                val tornWal = File(wsDir, "_rollback_wal.enc")
                val genBeforeFail = client.lastObservedOpGeneration
                tornWal.writeBytes("corrupted_torn_rollback_wal".toByteArray(StandardCharsets.UTF_8))
                val failRec = client.recoverPendingRollbacks()
                assertFalse("Corrupted rollback WAL recovery must report ok=false", failRec.ok)
                assertTrue("Corrupted rollback WAL must keep recoveryPending=true", failRec.recoveryPending)
                assertTrue(client.isRollbackRecoveryPending)
                assertTrue(
                    "Failed rollback recovery MUST advance op_generation (${failRec.opGeneration} <= $genBeforeFail)",
                    failRec.opGeneration > genBeforeFail
                )
                assertTrue(client.lastObservedOpGeneration > genBeforeFail)
                tornWal.delete()
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun v0926_p0_2_revokedDeletedOrInvalidatedHardwareAliasAndNetworkLossAbortBlockAllProtectedEffects() {
        val tempRoot = Files.createTempDirectory("sw_v0926_p0_2_revoke").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
            val provider = InMemoryTestHardwareKeystoreProvider(trustedRoots)
            val backend = buildTestKeystoreBackend(provider)
            val keyPair1 = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val material1 = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPair1,
                deviceId = "android-v0926-rev",
                challengeNonceHex = "00112233445566778899aabbccddeeff",
                rootKeyPair = rootKp
            )

            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client ->
                client.getOrCreatePqIdentity()
                provider.installMaterial(keyPair = keyPair1, material = material1)
                assertTrue(client.enrollGoogleAttestedHardwareBiometricKey(material1).optBoolean("ok"))
                client.registerBiometricIntentSigner(
                    BiometricIntentSigner { ch ->
                        HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                            keyPair = keyPair1,
                            challenge = ch,
                            provenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
                        )
                    }
                )
                assertTrue("Pre-revocation signing must succeed", client.signPqChallenge("ok-before-revoke").optBoolean("ok"))

                // 1. Deleted Keystore alias -> immediate fail-closed revocation lock with 0 protected tool effects!
                provider.deleteKeyEntryQuietly(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
                val delExportErr = assertThrows(SecurityException::class.java) { client.exportPqRecoveryKey() }
                assertTrue(delExportErr.message.orEmpty().contains("biometric_key_revoked_locked"))
                assertTrue(client.isBiometricKeyRevokedLocked)
                assertEquals(AndroidBiometricRevocationReason.KEYSTORE_ALIAS_DELETED, client.biometricRevocationState.reason)
                assertThrows(SecurityException::class.java) { client.signPqChallenge("blocked-after-delete") }
                assertThrows(SecurityException::class.java) { client.sealPqPortableBackup("secret", "aad") }
                assertThrows(SecurityException::class.java) { client.openPqPortableBackup("{}") }
                assertThrows(SecurityException::class.java) { client.enrollGoogleAttestedHardwareBiometricKey(material1) }
                assertTrue(client.biometricRevocationState.blockedProtectedEffectsCount >= 5)

                // Unconfirmed reset MUST be rejected; explicit confirmed reset unlocks cleanly
                assertThrows(SecurityException::class.java) {
                    client.resetRevokedBiometricEnrollment(confirmedByUser = false)
                }
                assertTrue(client.isBiometricKeyRevokedLocked)
                client.resetRevokedBiometricEnrollment(confirmedByUser = true)
                assertFalse(client.isBiometricKeyRevokedLocked)

                // 2. Simulated KeyPermanentlyInvalidatedException during signing -> latches revocation lock!
                provider.installMaterial(keyPair = keyPair1, material = material1)
                assertTrue(client.enrollGoogleAttestedHardwareBiometricKey(material1).optBoolean("ok"))
                class KeyPermanentlyInvalidatedException(msg: String) : java.security.GeneralSecurityException(msg)
                client.registerBiometricIntentSigner(
                    BiometricIntentSigner {
                        throw KeyPermanentlyInvalidatedException("New fingerprint enrolled; hardware key permanently invalidated")
                    }
                )
                val invErr = assertThrows(SecurityException::class.java) { client.signPqChallenge("trigger-inv") }
                assertTrue(invErr.message.orEmpty().contains("biometric_key_revoked_locked"))
                assertTrue(client.isBiometricKeyRevokedLocked)
                assertEquals(AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED, client.biometricRevocationState.reason)
                client.resetRevokedBiometricEnrollment(confirmedByUser = true)

                // 3. Network-loss attestation abort -> latches locked actionable state with 0 protected tool effects!
                val netRev = client.latchBiometricRevocationLock(
                    reason = AndroidBiometricRevocationReason.ATTESTATION_ABORTED_NETWORK_LOSS,
                    detail = "Attestation handshake aborted mid-flight due to network loss"
                )
                assertTrue(netRev.locked)
                assertEquals(AndroidBiometricRevocationReason.ATTESTATION_ABORTED_NETWORK_LOSS, netRev.reason)
                assertThrows(SecurityException::class.java) { client.exportPqRecoveryKey() }
                assertThrows(SecurityException::class.java) { client.enrollGoogleAttestedHardwareBiometricKey(material1) }
                client.resetRevokedBiometricEnrollment(confirmedByUser = true)
                assertFalse(client.isBiometricKeyRevokedLocked)
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun v0926_p1_5_actionableRecoveryGuidancePreservesDraftsRequiresConfirmationBeforeResetAndExposesAccessibleLabels() {
        val draft = WorkspaceEditorDraftState(
            selectedFilePath = "src/care_plan.md",
            fileContent = "# Draft Care Plan\n- Dose check pending\n- Uncommitted user edits",
            commitMessage = "wip: update care plan notes"
        )
        val controller = WorkspaceRecoveryUiController(initialDraft = draft)

        // 1. Rollback failure surfaces full actionable guidance with all 5 distinct actions & non-color-only indicators
        val guidance = controller.recordRecoveryFailure(
            whatHappened = "Workspace rollback WAL verification failed; protected vault state was not modified.",
            protectedStateChanged = false,
            opGeneration = 7L,
            diagnosticsDetail = "error_code=rollback_recovery_failed\nwal=_rollback_wal.enc\nop_generation=7"
        )
        assertEquals(7L, guidance.opGeneration)
        assertFalse(guidance.protectedStateChanged)
        assertEquals("PROTECTED STATE UNCHANGED", guidance.protectedStateBadgeLabel)
        assertEquals("[UNCHANGED]", guidance.protectedStateTextIndicator)
        assertTrue(guidance.draftsPreserved)
        assertEquals("DRAFTS PRESERVED", guidance.draftsStatusLabel)
        assertEquals(
            listOf(
                RecoveryNextAction.RETRY,
                RecoveryNextAction.RESUME,
                RecoveryNextAction.RESTORE_PREVIOUS,
                RecoveryNextAction.INSPECT_DIAGNOSTICS,
                RecoveryNextAction.RESET_AFTER_CONFIRMATION
            ),
            guidance.availableActions
        )
        assertTrue(guidance.talkBackDescription.contains("Operation generation 7"))
        assertTrue(guidance.talkBackDescription.contains("PROTECTED STATE UNCHANGED"))
        assertTrue(guidance.talkBackDescription.contains("User editor drafts preserved"))

        // 2. Restored state variant exposes explicit non-color-only RESTORED label
        val restoredGuidance = guidance.copy(protectedStateChanged = true)
        assertEquals("PROTECTED STATE RESTORED", restoredGuidance.protectedStateBadgeLabel)
        assertEquals("[RESTORED]", restoredGuidance.protectedStateTextIndicator)

        // 3. Diagnostics toggle & failed retry preserve user editor drafts byte-for-byte
        assertTrue(controller.toggleDiagnostics())
        assertTrue(controller.diagnosticsExpanded)
        controller.runIdempotentRetry {
            Result.success(
                WorkspaceRollbackRecoveryResult(
                    ok = false,
                    recoveredWorkspaces = 0,
                    recoveryPending = true,
                    opGeneration = 8L,
                    errorCode = "rollback_recovery_failed",
                    error = "WAL still pending retry"
                )
            )
        }
        assertEquals(draft, controller.draftState)
        assertEquals(8L, controller.activeGuidance?.opGeneration)

        // 4. Reset requires explicit confirmation dialog — direct confirm without opening dialog is rejected!
        assertTrue(controller.confirmReset { Result.success("should not run") }.isFailure)
        assertEquals(0, controller.destructiveResetCount)
        assertTrue(controller.requestResetConfirmation())
        assertTrue(controller.resetConfirmationDialogOpen)
        controller.dismissResetConfirmation()
        assertFalse(controller.resetConfirmationDialogOpen)
        assertEquals(0, controller.destructiveResetCount)
        assertEquals(draft, controller.draftState)

        // 5. Idempotent retry success clears recovery guidance while preserving every draft field!
        val okRetry = controller.runIdempotentRetry {
            Result.success(
                WorkspaceRollbackRecoveryResult(
                    ok = true,
                    recoveredWorkspaces = 1,
                    recoveryPending = false,
                    opGeneration = 9L
                )
            )
        }
        assertTrue(okRetry.isSuccess)
        assertNull(controller.activeGuidance)
        assertEquals(draft.selectedFilePath, controller.draftState.selectedFilePath)
        assertEquals(draft.fileContent, controller.draftState.fileContent)
        assertEquals(draft.commitMessage, controller.draftState.commitMessage)

        // 6. ControlPlaneCoordinator hosts recovery guidance cleanly alongside scalable sp typography
        val cpCoordinator = ControlPlaneCoordinator()
        cpCoordinator.setRecoveryGuidance(guidance)
        assertEquals(guidance, cpCoordinator.activeRecoveryGuidance)
        cpCoordinator.clearRecoveryGuidance()
        assertNull(cpCoordinator.activeRecoveryGuidance)
        assertTrue(SelfwareTypography.Material3Typography.bodyMedium.fontSize.isSp)
        assertTrue(SelfwareTypography.MonoBadge.fontSize.isSp)
    }

    // =========================================================================
    // 6. P0–P3 Android Hardening: Versioned Staging Aliases, Durable Revocation
    //    Reset Lock, Fail-Closed Unsafe WAL/Metadata, and Scoped Confirmed Reset
    // =========================================================================

    @Test
    fun p0_versionedStagingAliasesRetainActiveKeyAAndSignValidApprovalsAcrossEveryFailedStageUntilBCommits() {
        val tempRoot = Files.createTempDirectory("sw_p0_versioned_staging").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val lockDir = File(tempRoot, "no_backup").apply { mkdirs() }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
            val provider = InMemoryTestHardwareKeystoreProvider(trustedRoots)
            val backend = buildTestKeystoreBackend(provider)
            val deviceId = "android-p0-staging"

            val keyPairA = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val materialA = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPairA,
                deviceId = deviceId,
                challengeNonceHex = "11112222333344445555666677778888",
                rootKeyPair = rootKp
            )
            val keyPairB = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val materialBBase = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPairB,
                deviceId = deviceId,
                challengeNonceHex = "88887777666655554444333322221111",
                rootKeyPair = rootKp
            )

            val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
            val rootsFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
            val walFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.WAL_FILENAME)
            val activeAliasFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.ACTIVE_BIOMETRIC_ALIAS_FILENAME)

            val aliasA = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
            var committedAliasB = ""

            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                client.getOrCreatePqIdentity()
                provider.installMaterial(alias = aliasA, keyPair = keyPairA, material = materialA)
                val enrollA = client.enrollGoogleAttestedHardwareBiometricKey(materialA)
                assertTrue("Initial enrollment of key A must succeed: $enrollA", enrollA.optBoolean("ok"))
                assertEquals(aliasA, client.resolveActiveBiometricAliasOrThrow())
                assertTrue("Active alias pointer file must exist after commit", activeAliasFile.isFile)

                // Attach real AndroidKeystoreBiometricIntentSigner resolving current active alias!
                val hardwareSigner = AndroidKeystoreBiometricIntentSigner(
                    activityProvider = { null },
                    context = null,
                    clientProvider = { client },
                    keyAlias = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
                    deviceId = deviceId,
                    keystoreProviderOverride = provider,
                    lockDirOverride = lockDir,
                    biometricUnlockPrompterOverride = { sig, _, _ -> sig }
                )
                client.registerBiometricIntentSigner(hardwareSigner)

                fun assertActiveKeySignsValidApproval(expectedAlias: String, expectedPubHex: String, expectedPubKey: java.security.PublicKey, label: String) {
                    assertEquals("Active alias pointer mismatch ($label)", expectedAlias, client.resolveActiveBiometricAliasOrThrow())
                    assertTrue("Active alias '$expectedAlias' must exist in Keystore ($label)", provider.containsAlias(expectedAlias))
                    val pqSign = client.signPqChallenge("sign-$label")
                    assertTrue("PQ signing with active key '$expectedAlias' must succeed ($label): $pqSign", pqSign.optBoolean("ok"))
                    assertEquals(expectedPubHex, pqSign.getJSONObject("biometric_receipt").getString("public_key_hex"))

                    // Direct approval assertion signature via resolved active alias entry
                    val activeEntry = provider.loadKeyEntryOrNull(expectedAlias)
                    assertNotNull("Expected active Keystore entry for '$expectedAlias' ($label)", activeEntry)
                    val transcript = "selfware-approval-verify:$label:${System.nanoTime()}"
                    val sigEngine = java.security.Signature.getInstance("SHA256withECDSA").apply {
                        initSign(activeEntry!!.privateKey)
                    }
                    val sigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sigEngine, transcript)
                    val verifier = java.security.Signature.getInstance("SHA256withECDSA").apply {
                        initVerify(expectedPubKey)
                        update(transcript.toByteArray(StandardCharsets.UTF_8))
                    }
                    assertTrue(
                        "Approval ECDSA signature from active alias '$expectedAlias' must verify ($label)",
                        verifier.verify(MeshWireValidator.decodeHexOrNull(sigHex)!!)
                    )
                }

                // Backward-compatibility check: when mesh_biometric_active_alias.json is absent on legacy devices,
                // active alias defaults cleanly to MESH_BIOMETRIC_KEY_ALIAS!
                assertTrue(activeAliasFile.delete())
                assertEquals(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS, client.resolveActiveBiometricAliasOrThrow())
                assertActiveKeySignsValidApproval(aliasA, materialA.publicKeyUncompressedHex, keyPairA.public, "legacy_absent_pointer")

                // Re-commit pointer for clean rotation baseline
                client.enrollmentCoordinator.writeActiveAliasAtomically(
                    AndroidBiometricActiveAliasRecord(
                        schemaVersion = 1,
                        activeAlias = aliasA,
                        publicKeyUncompressedHex = materialA.publicKeyUncompressedHex,
                        opGeneration = client.enrollmentOpGeneration
                    )
                )
                val preBioBytes = bioFile.readBytes()
                val preRootsBytes = rootsFile.readBytes()
                val prePointerBytes = activeAliasFile.readBytes()

                // Sweep ALL 10 forward fault boundaries (including AFTER_ALIAS_SWITCH!) while rotating A -> distinct staging alias B!
                val allForwardStages = listOf(
                    AndroidEnrollmentTransactionStage.BEFORE_DURABLE_INTENT,
                    AndroidEnrollmentTransactionStage.AFTER_DURABLE_INTENT,
                    AndroidEnrollmentTransactionStage.AFTER_KEY_CREATION,
                    AndroidEnrollmentTransactionStage.AFTER_ATTESTATION,
                    AndroidEnrollmentTransactionStage.AFTER_KEYSTORE_PERSIST,
                    AndroidEnrollmentTransactionStage.DURING_VAULT_ROOT_ENROLL,
                    AndroidEnrollmentTransactionStage.DURING_VAULT_BIOMETRIC_CONFIRM,
                    AndroidEnrollmentTransactionStage.DURING_VAULT_READBACK,
                    AndroidEnrollmentTransactionStage.AFTER_ALIAS_SWITCH,
                    AndroidEnrollmentTransactionStage.DURING_FINAL_RECONCILIATION
                )

                for (stage in allForwardStages) {
                    val stagingAliasB = client.allocateVersionedStagingAlias(
                        baseAlias = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
                        ownerGeneration = client.enrollmentOpGeneration + 1L
                    )
                    assertNotEquals("Staging alias B must be strictly distinct from active alias A", aliasA, stagingAliasB)
                    val materialB = materialBBase.copy(alias = stagingAliasB)

                    val err = assertThrows(IllegalStateException::class.java) {
                        client.enrollGoogleAttestedHardwareBiometricKey(
                            material = materialB,
                            keyCreator = {
                                // Generates key B under distinct staging alias B without touching A!
                                provider.installMaterial(alias = stagingAliasB, keyPair = keyPairB, material = materialB)
                            },
                            faultInjector = { current ->
                                if (current == stage) {
                                    throw IllegalStateException("p0_staging_fault_${stage.name}")
                                }
                            }
                        )
                    }
                    assertTrue(err.message.orEmpty().contains("p0_staging_fault_${stage.name}"))
                    assertFalse("WAL must be deleted after compensation at $stage", walFile.exists())
                    assertFalse("Repair latch must stay false after clean compensation at $stage", client.isEnrollmentRepairRequired)
                    assertTrue("Active key A MUST NOT be deleted after failed stage $stage!", provider.containsAlias(aliasA))
                    assertFalse("Orphan staging alias B MUST be deleted after failed stage $stage!", provider.containsAlias(stagingAliasB))
                    assertArrayEquals("mesh_biometric.enc must revert byte-for-byte at $stage", preBioBytes, bioFile.readBytes())
                    assertArrayEquals("trusted_attestation_roots.enc must revert byte-for-byte at $stage", preRootsBytes, rootsFile.readBytes())
                    assertArrayEquals("mesh_biometric_active_alias.json must revert byte-for-byte to A at $stage", prePointerBytes, activeAliasFile.readBytes())
                    assertEquals(materialA.publicKeyUncompressedHex, client.enrolledBiometricPubkeyHex)

                    // Prove key A STILL signs valid approvals and PQ challenges after EVERY failed stage!
                    assertActiveKeySignsValidApproval(aliasA, materialA.publicKeyUncompressedHex, keyPairA.public, "after_failed_${stage.name}")
                }

                // Simulate crash right after AFTER_ALIAS_SWITCH (before commit completes):
                // Both A and staging B exist in Keystore, pointer was flipped to B, vault blob dirtied.
                val crashStagingB = client.allocateVersionedStagingAlias(ownerGeneration = client.enrollmentOpGeneration + 1L)
                provider.installMaterial(alias = crashStagingB, keyPair = keyPairB, material = materialBBase.copy(alias = crashStagingB))
                val crashWal = client.enrollmentCoordinator.capturePreMutationWal(
                    ownerGeneration = client.enrollmentOpGeneration + 1L,
                    targetAlias = crashStagingB,
                    targetPubkeyHex = materialBBase.publicKeyUncompressedHex,
                    targetDeviceId = deviceId,
                    keystoreProvider = provider,
                    currentEnrolledPubkeyHex = materialA.publicKeyUncompressedHex,
                    currentEnrolledDeviceId = deviceId,
                    currentEnrolledProvenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE,
                    currentGoogleChainVerified = true,
                    previousActiveAlias = aliasA,
                    stagingAlias = crashStagingB
                ).copy(stage = AndroidEnrollmentTransactionStage.AFTER_ALIAS_SWITCH, keyCreatedOrMutated = true)
                client.enrollmentCoordinator.writeWalRecordAtomically(crashWal)
                client.enrollmentCoordinator.writeActiveAliasAtomically(
                    AndroidBiometricActiveAliasRecord(
                        schemaVersion = 1,
                        activeAlias = crashStagingB,
                        publicKeyUncompressedHex = materialBBase.publicKeyUncompressedHex,
                        opGeneration = crashWal.enrollmentOpGeneration
                    )
                )
                bioFile.writeBytes("torn_after_alias_switch".toByteArray(StandardCharsets.UTF_8))
                assertTrue(provider.containsAlias(aliasA))
                assertTrue(provider.containsAlias(crashStagingB))
            }

            // Cold reopen -> crash recovery MUST delete ONLY staging B, restore pointer + vault to A, and keep A signing!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { recoveredClient ->
                val conv = recoveredClient.startupEnrollmentWalConvergence
                assertNotNull(conv)
                assertTrue("Crash recovery after AFTER_ALIAS_SWITCH must succeed: $conv", conv!!.ok && conv.walCleared)
                assertEquals(aliasA, recoveredClient.resolveActiveBiometricAliasOrThrow())
                assertTrue("Key A must survive crash recovery after AFTER_ALIAS_SWITCH", provider.containsAlias(aliasA))
                assertEquals("Only key A must remain in Keystore after orphan staging B cleanup", setOf(aliasA), provider.entries.keys.toSet())
                assertEquals(materialA.publicKeyUncompressedHex, recoveredClient.enrolledBiometricPubkeyHex)

                val signer2 = AndroidKeystoreBiometricIntentSigner(
                    activityProvider = { null },
                    context = null,
                    clientProvider = { recoveredClient },
                    deviceId = deviceId,
                    keystoreProviderOverride = provider,
                    lockDirOverride = lockDir,
                    biometricUnlockPrompterOverride = { sig, _, _ -> sig }
                )
                recoveredClient.registerBiometricIntentSigner(signer2)
                assertTrue("Key A must still sign valid PQ challenge after crash recovery", recoveredClient.signPqChallenge("post-crash-a").optBoolean("ok"))

                // Now commit rotation A -> versioned staging alias B cleanly!
                committedAliasB = recoveredClient.allocateVersionedStagingAlias(ownerGeneration = recoveredClient.enrollmentOpGeneration + 1L)
                assertNotEquals(aliasA, committedAliasB)
                val materialBCommit = materialBBase.copy(alias = committedAliasB)
                val commitRes = recoveredClient.enrollGoogleAttestedHardwareBiometricKey(
                    material = materialBCommit,
                    keyCreator = {
                        provider.installMaterial(alias = committedAliasB, keyPair = keyPairB, material = materialBCommit)
                    }
                )
                assertTrue("Rotation commit A -> B must succeed: $commitRes", commitRes.optBoolean("ok"))
                assertEquals(committedAliasB, commitRes.optString("active_alias"))
                assertEquals(committedAliasB, recoveredClient.resolveActiveBiometricAliasOrThrow())
                assertTrue("Committed staging alias B must exist in Keystore", provider.containsAlias(committedAliasB))
                assertFalse("Old alias A MUST be deleted ONLY AFTER B commits + pointer switches", provider.containsAlias(aliasA))
                assertFalse("WAL must be deleted after commit", walFile.exists())

                val signWithB = recoveredClient.signPqChallenge("post-commit-b")
                assertTrue("Signing after commit must succeed using active alias B: $signWithB", signWithB.optBoolean("ok"))
                assertEquals(materialBCommit.publicKeyUncompressedHex, signWithB.getJSONObject("biometric_receipt").getString("public_key_hex"))

                // Verify lookup resolves active alias B explicitly and refuses falling back to a stale alias if B is deleted!
                val (resolvedB, explicitB) = StrongBoxKeystoreManager.resolveActiveBiometricAliasOrThrow(
                    targetClient = recoveredClient,
                    vaultDir = vaultDir,
                    keystoreProvider = provider
                )
                assertEquals(committedAliasB, resolvedB)
                assertTrue(explicitB)
                val inspectedB = StrongBoxKeystoreManager.inspectMatchingHardwareAttestedKeyOrNull(
                    provider = provider,
                    primaryAlias = resolvedB,
                    expectedPubkeyHex = null,
                    allowLegacyFallback = !explicitB
                )
                assertNotNull(inspectedB)
                assertEquals(committedAliasB, inspectedB!!.entry.alias)
                assertEquals(materialBCommit.publicKeyUncompressedHex, inspectedB.publicKeyUncompressedHex)
            }

            // Final cold reopen verifies versioned active alias B is auto-adopted cleanly across restarts!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { restartedB ->
                assertEquals(committedAliasB, restartedB.resolveActiveBiometricAliasOrThrow())
                assertEquals(materialBBase.publicKeyUncompressedHex, restartedB.enrolledBiometricPubkeyHex)
                val signerB = AndroidKeystoreBiometricIntentSigner(
                    activityProvider = { null },
                    context = null,
                    clientProvider = { restartedB },
                    deviceId = deviceId,
                    keystoreProviderOverride = provider,
                    lockDirOverride = lockDir,
                    biometricUnlockPrompterOverride = { sig, _, _ -> sig }
                )
                restartedB.registerBiometricIntentSigner(signerB)
                val signRestartB = restartedB.signPqChallenge("post-restart-b")
                assertTrue(signRestartB.optBoolean("ok"))
                assertEquals(materialBBase.publicKeyUncompressedHex, signRestartB.getJSONObject("biometric_receipt").getString("public_key_hex"))
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun p1_durableRevocationResetLockSurvivesColdReopenAndBlocksProtectedOpsUntilExplicitConfirmedReset() {
        val tempRoot = Files.createTempDirectory("sw_p1_durable_revocation").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
            val provider = InMemoryTestHardwareKeystoreProvider(trustedRoots)
            val backend = buildTestKeystoreBackend(provider)
            val deviceId = "android-p1-durable-rev"

            val keyPair1 = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val material1 = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPair1,
                deviceId = deviceId,
                challengeNonceHex = "00112233445566778899aabbccddeeff",
                rootKeyPair = rootKp
            )
            val keyPair2 = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val material2 = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPair2,
                deviceId = deviceId,
                challengeNonceHex = "ffeeddccbbaa99887766554433221100",
                rootKeyPair = rootKp
            )

            val revLockFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.REVOCATION_LOCK_FILENAME)
            val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
            val activeAliasFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.ACTIVE_BIOMETRIC_ALIAS_FILENAME)
            val alias1 = "${StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS}_v2_a1b2c3d4"

            // Session 1: Enroll key1 under versioned alias1, delete alias1 -> latches durable revocation lock on disk!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client1 ->
                client1.getOrCreatePqIdentity()
                provider.installMaterial(alias = alias1, keyPair = keyPair1, material = material1.copy(alias = alias1))
                assertTrue(client1.enrollGoogleAttestedHardwareBiometricKey(material1.copy(alias = alias1)).optBoolean("ok"))
                assertFalse("Revocation lock file must not exist before revocation", revLockFile.exists())

                provider.deleteKeyEntryQuietly(alias1)
                val revErr = assertThrows(SecurityException::class.java) { client1.exportPqRecoveryKey() }
                assertTrue(revErr.message.orEmpty().contains("biometric_key_revoked_locked"))
                assertTrue(client1.isBiometricKeyRevokedLocked)
                assertTrue("Durable mesh_biometric_revocation_lock.json MUST be persisted on disk", revLockFile.isFile)
            }

            // Session 2 (Force-Close / Cold Reopen): revocation lock MUST persist and block ALL protected ops!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client2 ->
                assertTrue("Revocation lock MUST survive cold process reopen", client2.isBiometricKeyRevokedLocked)
                assertEquals(
                    AndroidBiometricRevocationReason.KEYSTORE_ALIAS_DELETED,
                    client2.biometricRevocationState.reason
                )
                assertEquals(alias1, client2.biometricRevocationState.revokedAlias)
                assertNull("Auto-adoption must be suppressed while revocation lock is active", client2.enrolledBiometricPubkeyHex)

                assertThrows(SecurityException::class.java) { client2.exportPqRecoveryKey() }
                assertThrows(SecurityException::class.java) { client2.signPqChallenge("blocked-after-reopen") }
                assertThrows(SecurityException::class.java) { client2.sealPqPortableBackup("secret", "aad") }
                assertThrows(SecurityException::class.java) { client2.openPqPortableBackup("{}") }
                assertThrows(SecurityException::class.java) { client2.enrollGoogleAttestedHardwareBiometricKey(material2) }

                // Unconfirmed reset MUST fail closed and retain durable lock file!
                assertThrows(SecurityException::class.java) {
                    client2.resetRevokedBiometricEnrollment(confirmedByUser = false)
                }
                assertThrows(SecurityException::class.java) {
                    client2.confirmScopedRecoveryReset(confirmedByUser = false)
                }
                assertTrue(client2.isBiometricKeyRevokedLocked)
                assertTrue(revLockFile.isFile)

                // Re-plant old alias1 to verify confirmed reset retires it + clears vault binding + deletes lock file!
                provider.installMaterial(alias = alias1, keyPair = keyPair1, material = material1.copy(alias = alias1))
                val resetGen = client2.resetRevokedBiometricEnrollment(confirmedByUser = true)
                assertTrue(resetGen > 1L)
                assertFalse(client2.isBiometricKeyRevokedLocked)
                assertFalse("Durable revocation lock file MUST be deleted after confirmed reset", revLockFile.exists())
                assertFalse("Revoked alias1 MUST be retired during confirmed reset", provider.containsAlias(alias1))
                assertFalse("mesh_biometric.enc MUST be cleared during confirmed reset", bioFile.exists())
                assertFalse("Active alias pointer MUST be cleared during confirmed reset", activeAliasFile.exists())
                assertNull(provider.loadPersistedAttestationReceiptOrNull())
            }

            // Session 3: Cold reopen stays unlocked and accepts genuinely fresh re-enrollment of key2!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { client3 ->
                assertFalse(client3.isBiometricKeyRevokedLocked)
                assertFalse(client3.isEnrollmentRepairRequired)
                val alias2 = client3.allocateVersionedStagingAlias(ownerGeneration = client3.enrollmentOpGeneration + 1L)
                assertNotEquals(alias1, alias2)
                provider.installMaterial(alias = alias2, keyPair = keyPair2, material = material2.copy(alias = alias2))
                val reEnroll = client3.enrollGoogleAttestedHardwareBiometricKey(material2.copy(alias = alias2))
                assertTrue("Fresh re-enrollment after confirmed reset must succeed: $reEnroll", reEnroll.optBoolean("ok"))
                assertEquals(alias2, client3.resolveActiveBiometricAliasOrThrow())
                assertEquals(material2.publicKeyUncompressedHex, client3.enrolledBiometricPubkeyHex)
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun p2_unsafeOrCorruptWalActiveAliasAndRevocationLockFailClosedAndNeverTreatAsAbsent() {
        val tempRoot = Files.createTempDirectory("sw_p2_unsafe_fail_closed").toFile()
        try {
            val decoyFile = File(tempRoot, "decoy_secret.txt").apply {
                writeText("DO_NOT_FOLLOW_OR_DELETE", StandardCharsets.UTF_8)
            }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))

            fun newIsolatedVault(name: String): Triple<File, File, SubstrateKeystoreBackend> {
                val root = File(tempRoot, name).apply { mkdirs() }
                val models = File(root, "models").apply { mkdirs() }
                val vault = File(root, "vault").apply { mkdirs() }
                return Triple(models, vault, buildTestKeystoreBackend(InMemoryTestHardwareKeystoreProvider(trustedRoots)))
            }

            // 1. Enrollment WAL: symlink, non-regular directory, and corrupt JSON MUST ALL fail closed!
            val walCases = listOf(
                Triple("wal_symlink", "enrollment_wal_unsafe_path") { target: File ->
                    Files.createSymbolicLink(target.toPath(), decoyFile.toPath()); Unit
                },
                Triple("wal_dir", "enrollment_wal_unsafe_path") { target: File ->
                    assertTrue(target.mkdir()); Unit
                },
                Triple("wal_corrupt", "enrollment_wal_corrupted") { target: File ->
                    target.writeText("{not-valid-json", StandardCharsets.UTF_8)
                },
                Triple("wal_missing_schema", "enrollment_wal_corrupted") { target: File ->
                    target.writeText("{}", StandardCharsets.UTF_8)
                }
            )
            for ((caseName, expectedCode, plant) in walCases) {
                val (modelsDir, vaultDir, backend) = newIsolatedVault(caseName)
                val walFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.WAL_FILENAME)
                plant(walFile)

                SelfwareSubstrateClient.openForHostJniOrJvmTest(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreBackend = backend
                ).use { client ->
                    val outcome = client.enrollmentCoordinator.readWalOutcome()
                    assertTrue("Expected UnsafeOrCorrupt for $caseName, got $outcome", outcome is AndroidWalReadOutcome.UnsafeOrCorrupt)
                    assertEquals(expectedCode, (outcome as AndroidWalReadOutcome.UnsafeOrCorrupt).errorCode)

                    val startupConv = client.startupEnrollmentWalConvergence
                    assertNotNull("Startup convergence must report failure for $caseName", startupConv)
                    assertFalse("Startup convergence MUST fail closed for $caseName", startupConv!!.ok)
                    assertEquals(expectedCode, startupConv.errorCode)
                    assertTrue("enrollmentRepairRequired MUST latch true for $caseName", client.isEnrollmentRepairRequired)

                    // Retry repairEnrollmentState() MUST fail closed and NEVER clear the latch!
                    val repairRes = client.repairEnrollmentState()
                    assertFalse("repairEnrollmentState MUST fail closed for $caseName", repairRes.ok)
                    assertEquals(expectedCode, repairRes.errorCode)
                    assertTrue("Repair latch MUST remain armed for $caseName", client.isEnrollmentRepairRequired)
                    assertTrue("Decoy symlink target must remain untouched", decoyFile.isFile && decoyFile.readText() == "DO_NOT_FOLLOW_OR_DELETE")
                }
            }

            // 2. Rule-5 sweep: Active-alias pointer (`mesh_biometric_active_alias.json`) symlink, directory, corrupt JSON -> fail closed!
            val aliasCases = listOf(
                Triple("alias_symlink", "active_alias_unsafe_path") { target: File ->
                    Files.createSymbolicLink(target.toPath(), decoyFile.toPath()); Unit
                },
                Triple("alias_dir", "active_alias_unsafe_path") { target: File ->
                    assertTrue(target.mkdir()); Unit
                },
                Triple("alias_corrupt", "active_alias_corrupted") { target: File ->
                    target.writeText("{\"schema_version\":1,\"active_alias\":\"\"}", StandardCharsets.UTF_8)
                }
            )
            for ((caseName, expectedCode, plant) in aliasCases) {
                val (modelsDir, vaultDir, backend) = newIsolatedVault(caseName)
                val aliasFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.ACTIVE_BIOMETRIC_ALIAS_FILENAME)
                plant(aliasFile)

                SelfwareSubstrateClient.openForHostJniOrJvmTest(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreBackend = backend
                ).use { client ->
                    val out = client.enrollmentCoordinator.readActiveAliasOutcome()
                    assertTrue("Expected UnsafeOrCorrupt active alias for $caseName, got $out", out is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt)
                    assertEquals(expectedCode, (out as AndroidActiveAliasReadOutcome.UnsafeOrCorrupt).errorCode)
                    assertTrue("Unsafe active alias pointer MUST latch enrollmentRepairRequired ($caseName)", client.isEnrollmentRepairRequired)
                    assertThrows(SecurityException::class.java) { client.resolveActiveBiometricAliasOrThrow() }
                    val rep = client.repairEnrollmentState()
                    assertFalse("repairEnrollmentState MUST refuse to clear latch on unsafe active alias ($caseName)", rep.ok)
                    assertEquals(expectedCode, rep.errorCode)
                    assertTrue(decoyFile.isFile && decoyFile.readText() == "DO_NOT_FOLLOW_OR_DELETE")
                }
            }

            // 3. Rule-5 sweep: Revocation lock (`mesh_biometric_revocation_lock.json`) symlink, directory, corrupt JSON -> fail closed!
            val revCases = listOf(
                Triple("rev_symlink", "revocation_lock_unsafe_path") { target: File ->
                    Files.createSymbolicLink(target.toPath(), decoyFile.toPath()); Unit
                },
                Triple("rev_dir", "revocation_lock_unsafe_path") { target: File ->
                    assertTrue(target.mkdir()); Unit
                },
                Triple("rev_corrupt", "revocation_lock_corrupted") { target: File ->
                    target.writeText("{\"schema_version\":1,\"locked\":true}", StandardCharsets.UTF_8)
                }
            )
            for ((caseName, expectedCode, plant) in revCases) {
                val (modelsDir, vaultDir, backend) = newIsolatedVault(caseName)
                val revFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.REVOCATION_LOCK_FILENAME)
                plant(revFile)

                SelfwareSubstrateClient.openForHostJniOrJvmTest(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreBackend = backend
                ).use { client ->
                    val out = client.enrollmentCoordinator.readRevocationLockOutcome()
                    assertTrue("Expected UnsafeOrCorrupt revocation lock for $caseName, got $out", out is AndroidRevocationLockReadOutcome.UnsafeOrCorrupt)
                    assertEquals(expectedCode, (out as AndroidRevocationLockReadOutcome.UnsafeOrCorrupt).errorCode)
                    assertTrue("Unsafe revocation lock MUST latch isBiometricKeyRevokedLocked ($caseName)", client.isBiometricKeyRevokedLocked)
                    assertTrue("Unsafe revocation lock MUST latch isEnrollmentRepairRequired ($caseName)", client.isEnrollmentRepairRequired)
                    assertThrows(SecurityException::class.java) { client.exportPqRecoveryKey() }
                    val rep = client.repairEnrollmentState()
                    assertFalse("repairEnrollmentState MUST fail closed on unsafe revocation lock ($caseName)", rep.ok)
                    assertEquals(expectedCode, rep.errorCode)
                    assertTrue(decoyFile.isFile && decoyFile.readText() == "DO_NOT_FOLLOW_OR_DELETE")
                }
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun p3_confirmedScopedRecoveryResetIsDistinctFromRetryAcrossAllScopesAndPreservesDraftsAndWorkspaces() {
        val tempRoot = Files.createTempDirectory("sw_p3_scoped_reset").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val decoyFile = File(tempRoot, "decoy_symlink_target.txt").apply {
                writeText("TARGET_MUST_SURVIVE", StandardCharsets.UTF_8)
            }
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val trustedRoots = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
            val provider = InMemoryTestHardwareKeystoreProvider(trustedRoots)
            val backend = buildTestKeystoreBackend(provider)
            val wsId = "ws_p3_scoped_reset"
            val userDraft = WorkspaceEditorDraftState(
                selectedFilePath = "clinical/care_plan.md",
                fileContent = "# Unsaved User Draft\nKeep every byte across Retry and Confirmed Reset!",
                commitMessage = "wip: preserve unsaved notes"
            )
            val uiController = WorkspaceRecoveryUiController(initialDraft = userDraft)

            val keyPair1 = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val material1 = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = keyPair1,
                deviceId = "android-p3-reset",
                challengeNonceHex = "1234567890abcdef1234567890abcdef",
                rootKeyPair = rootKp
            )

            // Seed committed workspace file that MUST survive all scoped resets untouched!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { setupClient ->
                setupClient.getOrCreatePqIdentity()
                assertTrue(setupClient.createWorkspace(wsId, "P3 Scoped Reset Workspace").ok)
                assertTrue(setupClient.writeWorkspaceFile(wsId, "committed.md", "PROTECTED_USER_WORKSPACE_FILE_V1").ok)
                assertTrue(setupClient.commitWorkspace(wsId, "initial committed note").ok)

                // Scope 1: Revoked biometric key -> Retry stays locked; Confirmed Reset retires key & unlocks!
                val alias1 = setupClient.allocateVersionedStagingAlias(ownerGeneration = setupClient.enrollmentOpGeneration + 1L)
                provider.installMaterial(alias = alias1, keyPair = keyPair1, material = material1.copy(alias = alias1))
                assertTrue(setupClient.enrollGoogleAttestedHardwareBiometricKey(material1.copy(alias = alias1)).optBoolean("ok"))
                setupClient.latchBiometricRevocationLock(
                    reason = AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED,
                    detail = "Biometric enrollment changed",
                    revokedAlias = alias1
                )
                assertTrue(setupClient.isBiometricKeyRevokedLocked)
                // Retry does NOT clear revocation lock
                setupClient.repairEnrollmentState()
                assertTrue("Retry must NOT bypass revocation lock", setupClient.isBiometricKeyRevokedLocked)
                // Unconfirmed reset fails closed
                assertThrows(SecurityException::class.java) { setupClient.confirmScopedRecoveryReset(confirmedByUser = false) }
                // Confirmed reset through WorkspaceRecoveryUiController (requires dialog open first)
                assertTrue(uiController.requestResetConfirmation())
                val revResetOutcome = uiController.confirmReset {
                    runCatching {
                        val r = setupClient.confirmScopedRecoveryReset(confirmedByUser = true)
                        assertEquals(AndroidRecoveryResetScope.REVOKED_BIOMETRIC_KEY, r.scope)
                        assertTrue(r.ok && r.confirmedByUser && r.userWorkspaceDataPreserved)
                        r.detail
                    }
                }
                assertTrue("Confirmed reset for revoked scope must succeed: $revResetOutcome", revResetOutcome.isSuccess)
                assertFalse(setupClient.isBiometricKeyRevokedLocked)
                assertFalse("Revoked alias1 must be retired", provider.containsAlias(alias1))
                assertEquals("User drafts must be preserved byte-for-byte", userDraft, uiController.draftState)
                assertEquals("PROTECTED_USER_WORKSPACE_FILE_V1", setupClient.readWorkspaceFile(wsId, "committed.md").contentUtf8)
            }

            // Scope 2: Symlinked enrollment WAL -> Retry FAILS CLOSED; Confirmed Reset unlinks ONLY symlink, clears latch, preserves workspace & drafts!
            val walFile = File(vaultDir, AndroidEnrollmentTransactionCoordinator.WAL_FILENAME)
            Files.createSymbolicLink(walFile.toPath(), decoyFile.toPath())

            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend
            ).use { walClient ->
                assertTrue(walClient.isEnrollmentRepairRequired)
                val retryRes = walClient.repairEnrollmentState()
                assertFalse("Retry MUST fail closed on symlinked WAL", retryRes.ok)
                assertEquals("enrollment_wal_unsafe_path", retryRes.errorCode)
                assertTrue("Retry MUST keep repair latched", walClient.isEnrollmentRepairRequired)

                val genBeforeReset = walClient.enrollmentOpGeneration
                assertTrue(uiController.requestResetConfirmation())
                val walResetOutcome = uiController.confirmReset {
                    runCatching {
                        val r = walClient.confirmScopedRecoveryReset(confirmedByUser = true)
                        assertEquals(AndroidRecoveryResetScope.ENROLLMENT_REPAIR_STATE, r.scope)
                        assertTrue(r.ok && r.confirmedByUser && r.userWorkspaceDataPreserved)
                        assertTrue("Expected symlink unlink receipt: ${r.quarantinedArtifacts}", r.quarantinedArtifacts.any { it.contains("unlinked_symlink") })
                        assertTrue("Confirmed reset must advance op_generation", r.opGeneration > genBeforeReset)
                        r.detail
                    }
                }
                assertTrue("Confirmed reset for unsafe WAL must succeed: $walResetOutcome", walResetOutcome.isSuccess)
                assertFalse("Repair latch must clear after confirmed reset", walClient.isEnrollmentRepairRequired)
                assertFalse("Symlinked WAL must be removed", Files.exists(walFile.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS))
                assertTrue("Symlink target file MUST NEVER be deleted!", decoyFile.isFile && decoyFile.readText() == "TARGET_MUST_SURVIVE")
                assertEquals("User drafts must remain intact", userDraft, uiController.draftState)
                assertEquals("PROTECTED_USER_WORKSPACE_FILE_V1", walClient.readWorkspaceFile(wsId, "committed.md").contentUtf8)

                // Scope 3: Corrupt pending _rollback_wal.enc -> Retry FAILS CLOSED; Confirmed Reset quarantines corrupt WAL, unlocks workspace, preserves drafts & committed files!
                val wsDir = File(File(vaultDir, "workspaces"), wsId).apply { mkdirs() }
                val corruptRollbackWal = File(wsDir, "_rollback_wal.enc")
                corruptRollbackWal.writeBytes("corrupted_unrecoverable_rollback_journal".toByteArray(StandardCharsets.UTF_8))

                val retryRollback = walClient.recoverPendingRollbacks()
                assertFalse("Retry MUST fail closed on corrupted _rollback_wal.enc", retryRollback.ok)
                assertTrue("Retry MUST keep recoveryPending=true", retryRollback.recoveryPending)
                assertTrue(walClient.isRollbackRecoveryPending)

                val genBeforeRollbackReset = walClient.lastObservedOpGeneration
                assertTrue(uiController.requestResetConfirmation())
                val rbResetOutcome = uiController.confirmReset {
                    runCatching {
                        val r = walClient.confirmScopedRecoveryReset(confirmedByUser = true)
                        assertEquals(AndroidRecoveryResetScope.PENDING_ROLLBACK_RECOVERY, r.scope)
                        assertTrue(r.ok && r.confirmedByUser && r.userWorkspaceDataPreserved)
                        assertTrue("Expected quarantined rollback WAL record", r.quarantinedArtifacts.isNotEmpty())
                        assertTrue("Confirmed rollback reset must advance op_generation", r.opGeneration > genBeforeRollbackReset)
                        r.detail
                    }
                }
                assertTrue("Confirmed rollback reset must succeed: $rbResetOutcome", rbResetOutcome.isSuccess)
                assertFalse("isRollbackRecoveryPending must clear after confirmed reset", walClient.isRollbackRecoveryPending)
                assertFalse("Corrupt _rollback_wal.enc must be quarantined out of workspace dir", corruptRollbackWal.exists())
                assertEquals("User drafts must survive rollback reset untouched", userDraft, uiController.draftState)
                assertEquals("Committed workspace file must remain intact", "PROTECTED_USER_WORKSPACE_FILE_V1", walClient.readWorkspaceFile(wsId, "committed.md").contentUtf8)
                // Workspace mutations now work cleanly again!
                assertTrue(walClient.writeWorkspaceFile(wsId, "after_reset.md", "RESUMED_OK").ok)
                assertTrue(walClient.commitWorkspace(wsId, "post confirmed reset commit").ok)
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun newP2_q8KvPostureHarnessRequiresSuccessOnEligibleDevicesAndTypedRefusalOnlyWhenConstrained() {
        val okResp = SetKvPrecisionResponse(ok = true, kvPrecision = KvPrecision.Q8_0, kvPrecisionCli = "q8_0", overrideActive = true, compressionVsF16 = 2.0, compressionVsF32 = 4.0)
        val incompatResp = SetKvPrecisionResponse(
            ok = false,
            kvPrecision = KvPrecision.TURBOQUANT_K3V2,
            kvPrecisionCli = "turboquant_k3v2",
            overrideActive = false,
            compressionVsF16 = 4.0,
            compressionVsF32 = 8.0,
            error = "incompatible_kv_for_posture: KV precision 'Q8_0' is forbidden in constrained RAM/low-power posture"
        )
        val unmeasuredResp = SetKvPrecisionResponse(
            ok = false,
            kvPrecision = KvPrecision.TURBOQUANT_K3V2,
            kvPrecisionCli = "turboquant_k3v2",
            overrideActive = false,
            compressionVsF16 = 4.0,
            compressionVsF32 = 8.0,
            error = "unmeasured_device_posture: cannot install cool kv precision 'Q8_0' while RAM or thermal posture is unmeasured"
        )
        val blankFailResp = SetKvPrecisionResponse(
            ok = false,
            kvPrecision = KvPrecision.TURBOQUANT_K3V2,
            kvPrecisionCli = "turboquant_k3v2",
            overrideActive = false,
            compressionVsF16 = 4.0,
            compressionVsF32 = 8.0,
            error = ""
        )

        val flagship = AndroidQ8KvPostureSnapshot(
            ramMeasured = true,
            thermalMeasured = true,
            totalRamMb = 12_288L,
            availableRamMb = 6_144L,
            effectiveThermalCode = 0,
            lowPowerMode = false,
            memoryPressureActive = false
        )
        assertEquals(ExpectedQ8KvOutcome.MUST_SUCCEED, flagship.expectedQ8Outcome)
        assertTrue(AndroidQ8KvPostureEvaluator.evaluate(flagship, okResp).ok)
        val flagshipWrongRefusal = AndroidQ8KvPostureEvaluator.evaluate(flagship, incompatResp)
        assertFalse("Eligible unconstrained flagship refusing q8_0 MUST fail", flagshipWrongRefusal.ok)
        assertTrue(flagshipWrongRefusal.detail.contains("eligible unconstrained posture"))
        val flagshipBlankFail = AndroidQ8KvPostureEvaluator.evaluate(flagship, blankFailResp)
        assertFalse(flagshipBlankFail.ok)
        assertFalse(flagshipBlankFail.detail.contains("4 modes switched cleanly"))

        val constrainedList = listOf(
            AndroidQ8KvPostureSnapshot(true, true, 4_096L, 3_600L, 0, false, false),
            AndroidQ8KvPostureSnapshot(true, true, 8_192L, 2_500L, 0, false, false),
            AndroidQ8KvPostureSnapshot(true, true, 12_288L, 6_144L, 2, false, false),
            AndroidQ8KvPostureSnapshot(true, true, 12_288L, 6_144L, 0, true, false),
            AndroidQ8KvPostureSnapshot(true, true, 12_288L, 6_144L, 0, false, true)
        )
        for (p in constrainedList) {
            assertEquals(ExpectedQ8KvOutcome.MUST_REFUSE_INCOMPATIBLE_POSTURE, p.expectedQ8Outcome)
            assertTrue("Typed refusal must pass on $p", AndroidQ8KvPostureEvaluator.evaluate(p, incompatResp).ok)
            assertFalse("Unexpected q8_0 success MUST fail on $p", AndroidQ8KvPostureEvaluator.evaluate(p, okResp).ok)
            assertFalse("Untyped blank failure MUST fail on $p", AndroidQ8KvPostureEvaluator.evaluate(p, blankFailResp).ok)
        }

        val unmeasured = AndroidQ8KvPostureSnapshot(false, true, 12_288L, 6_144L, 0, false, false)
        assertEquals(ExpectedQ8KvOutcome.MUST_REFUSE_UNMEASURED_POSTURE, unmeasured.expectedQ8Outcome)
        assertTrue(AndroidQ8KvPostureEvaluator.evaluate(unmeasured, unmeasuredResp).ok)
        assertFalse(AndroidQ8KvPostureEvaluator.evaluate(unmeasured, incompatResp).ok)
        assertFalse(AndroidQ8KvPostureEvaluator.evaluate(unmeasured, okResp).ok)

        val probeSnap = AndroidQ8KvPostureEvaluator.snapshotFromProbeJson(
            JSONObject("""{"profile":{"ram_measured":true,"thermal_measured":false,"total_ram_mb":12288,"available_ram_mb":6144,"low_power_mode":false,"thermal_state":"Nominal"},"urgent_thermal_code":0,"plan":{"notes":"steady"}}""")
        )
        assertEquals(ExpectedQ8KvOutcome.MUST_SUCCEED, probeSnap.expectedQ8Outcome)
    }

    @Test
    fun wave43_adaptiveMotionBudgetTracker_latchesStickyOnSlowGpuAndStaysFalseOnSmooth60Fps() {
        // 1. Smooth 60fps device (8-12ms frames across full 20-frame warmup) stays false.
        val smoothTracker = AdaptiveMotionBudgetTracker()
        val smoothDurations = listOf(
            8.4, 9.1, 10.2, 11.5, 9.8, 8.9, 10.7, 11.9, 9.4, 10.0,
            11.2, 8.7, 9.6, 10.5, 11.8, 9.2, 8.5, 10.1, 11.4, 9.9
        )
        for (ms in smoothDurations) {
            assertFalse("Smooth 60fps frame ($ms ms) must not trigger auto-calm", smoothTracker.recordFrameDurationMs(ms))
        }
        assertFalse(smoothTracker.shouldAutoCalm)
        assertTrue(smoothTracker.isWindowComplete)
        assertEquals(AdaptiveMotionBudgetTracker.WINDOW_FRAMES, smoothTracker.observedFrameCount)
        assertEquals(0, smoothTracker.slowFrameCount)
        assertTrue((smoothTracker.p90DurationMs() ?: 999.0) <= 12.0)

        // 2. Smooth flagship with 2 initial cold-start spikes (> 24ms) + 18 smooth frames stays false.
        val flagshipTracker = AdaptiveMotionBudgetTracker()
        assertFalse(flagshipTracker.recordFrameDurationMs(34.0))
        assertFalse(flagshipTracker.recordFrameDurationMs(26.5))
        repeat(18) {
            assertFalse(flagshipTracker.recordFrameDurationMs(10.5))
        }
        assertFalse("2 cold-start spikes out of 20 frames must not false-positive", flagshipTracker.shouldAutoCalm)
        assertTrue(flagshipTracker.isWindowComplete)
        assertEquals(2, flagshipTracker.slowFrameCount)

        // 3. Slow-GPU M32 / Nova 11 SE profile (28-45ms janky frames) latches sticky true at frame 5.
        val jankyTracker = AdaptiveMotionBudgetTracker()
        val m32Durations = listOf(31.2, 28.5, 42.0, 35.4, 44.8)
        for (idx in 0 until 4) {
            assertFalse("Should not trigger before 5th slow frame", jankyTracker.recordFrameDurationMs(m32Durations[idx]))
        }
        assertTrue("5th slow frame (> 20ms) must immediately latch auto-calm", jankyTracker.recordFrameDurationMs(m32Durations[4]))
        assertTrue(jankyTracker.shouldAutoCalm)
        assertTrue(jankyTracker.isWindowComplete)
        assertEquals(5, jankyTracker.slowFrameCount)
        // Stickiness: 30 subsequent fast 8ms frames must NEVER unlatch or flap back to false.
        repeat(30) {
            assertTrue("Auto-calm latch must remain one-way sticky", jankyTracker.recordFrameDurationMs(8.0))
        }
        assertTrue(jankyTracker.shouldAutoCalm)

        // 4. P90 > 24.0ms trigger with < 5 slow frames (e.g. 17 smooth 11ms frames + 3 bursty 29ms frames).
        val p90Tracker = AdaptiveMotionBudgetTracker()
        repeat(17) { assertFalse(p90Tracker.recordFrameDurationMs(11.0)) }
        assertFalse(p90Tracker.recordFrameDurationMs(29.0))
        assertFalse(p90Tracker.recordFrameDurationMs(31.0))
        assertTrue("20th frame with p90 > 24.0ms must latch auto-calm", p90Tracker.recordFrameDurationMs(33.0))
        assertTrue(p90Tracker.shouldAutoCalm)
        assertEquals(3, p90Tracker.slowFrameCount)
        assertTrue((p90Tracker.p90DurationMs() ?: 0.0) > AdaptiveMotionBudgetTracker.P90_TRIGGER_THRESHOLD_MS)

        // 5. Defensive handling: NaN / Infinity / negative durations ignored; nanoseconds convert cleanly.
        val nanoTracker = AdaptiveMotionBudgetTracker()
        assertFalse(nanoTracker.recordFrameDurationMs(Double.NaN))
        assertFalse(nanoTracker.recordFrameDurationMs(Double.POSITIVE_INFINITY))
        assertFalse(nanoTracker.recordFrameDurationMs(-12.0))
        assertFalse(nanoTracker.recordFrameDurationNanos(-1L))
        assertEquals(0, nanoTracker.observedFrameCount)
        repeat(4) { assertFalse(nanoTracker.recordFrameDurationNanos(32_000_000L)) }
        assertTrue(nanoTracker.recordFrameDurationNanos(38_000_000L))
        assertTrue(nanoTracker.shouldAutoCalm)
    }

    @Test
    fun wave43_phiParametricGeometry_calmLodSamplingIsValidClosedAndLeanerThanFullLod() {
        val fullBody = PhiParametricGeometry.sampleBodyForLod(calmMode = false)
        val calmBody = PhiParametricGeometry.sampleBodyForLod(calmMode = true)
        assertEquals(PhiParametricGeometry.FULL_BODY_STEPS + 1, fullBody.size)
        assertEquals(PhiParametricGeometry.CALM_BODY_STEPS + 1, calmBody.size)
        assertTrue("Calm body polygon must have fewer vertices than full LOD", calmBody.size < fullBody.size)
        assertTrue(calmBody.size >= 3)
        assertTrue(calmBody.all { (x, y) -> x.isFinite() && y.isFinite() })
        assertEquals("Calm body polygon must close cleanly (x)", calmBody.first().first, calmBody.last().first, 1e-9)
        assertEquals("Calm body polygon must close cleanly (y)", calmBody.first().second, calmBody.last().second, 1e-9)

        val fullTail = PhiParametricGeometry.sampleTailRibbonForLod(calmMode = false)
        val calmTail = PhiParametricGeometry.sampleTailRibbonForLod(calmMode = true)
        assertEquals((PhiParametricGeometry.FULL_TAIL_STEPS + 1) * 2, fullTail.size)
        assertEquals((PhiParametricGeometry.CALM_TAIL_STEPS + 1) * 2, calmTail.size)
        assertTrue("Calm tail ribbon must have fewer vertices than full LOD", calmTail.size < fullTail.size)
        assertTrue(calmTail.all { (x, y) -> x.isFinite() && y.isFinite() })

        val fullTailTip = PhiParametricGeometry.sampleTailTipRibbonForLod(calmMode = false)
        val calmTailTip = PhiParametricGeometry.sampleTailTipRibbonForLod(calmMode = true)
        assertEquals((PhiParametricGeometry.FULL_TAIL_TIP_STEPS + 1) * 2, fullTailTip.size)
        assertEquals((PhiParametricGeometry.CALM_TAIL_TIP_STEPS + 1) * 2, calmTailTip.size)
        assertTrue("Calm tail tip ribbon must have fewer vertices than full LOD", calmTailTip.size < fullTailTip.size)
        assertTrue(calmTailTip.all { (x, y) -> x.isFinite() && y.isFinite() })

        for (ears in listOf(
            PhiParametricGeometry.EARS_MIN,
            PhiParametricGeometry.EARS_REST,
            PhiParametricGeometry.EARS_MAX
        )) {
            val fullHead = PhiParametricGeometry.sampleHeadForLod(calmMode = false, ears = ears)
            val calmHead = PhiParametricGeometry.sampleHeadForLod(calmMode = true, ears = ears)
            assertEquals(PhiParametricGeometry.FULL_HEAD_STEPS + 1, fullHead.size)
            assertEquals(PhiParametricGeometry.CALM_HEAD_STEPS + 1, calmHead.size)
            assertTrue("Calm head polygon must have fewer vertices than full LOD", calmHead.size < fullHead.size)
            assertTrue(calmHead.all { (x, y) -> x.isFinite() && y.isFinite() })
            assertEquals("Calm head polygon must close cleanly (x)", calmHead.first().first, calmHead.last().first, 1e-9)
            assertEquals("Calm head polygon must close cleanly (y)", calmHead.first().second, calmHead.last().second, 1e-9)
        }

        // Quantization to 2 decimal places deduplicates sub-centimeter float jitter and guards NaN.
        assertEquals(82, PhiParametricGeometry.quantizeEarsParam(0.8204))
        assertEquals(82, PhiParametricGeometry.quantizeEarsParam(0.8196))
        assertEquals(83, PhiParametricGeometry.quantizeEarsParam(0.826))
        assertEquals(82, PhiParametricGeometry.quantizeEarsParam(Double.NaN))
    }

    @Test
    fun wave43_honestMorphPrefillAndStreamingPhaseLabels() {
        assertNull(
            MainActivity.resolveMorphProgressPhaseLabel(
                isMorphing = false,
                streamedTokenCount = 0,
                morphStreamPreview = ""
            )
        )
        assertEquals(
            "Reading your request locally (prefill)...",
            MainActivity.resolveMorphProgressPhaseLabel(
                isMorphing = true,
                streamedTokenCount = 0,
                morphStreamPreview = ""
            )
        )
        assertEquals(
            "Streaming local layout...",
            MainActivity.resolveMorphProgressPhaseLabel(
                isMorphing = true,
                streamedTokenCount = 1,
                morphStreamPreview = ""
            )
        )
        assertEquals(
            "Streaming local layout...",
            MainActivity.resolveMorphProgressPhaseLabel(
                isMorphing = true,
                streamedTokenCount = 0,
                morphStreamPreview = "{\"ui\":"
            )
        )
    }

    @Test
    fun wave43_entrySlowGpuSocCalmHintTriggersImmediatelyForM32AndNovaWithoutAffectingFlagships() {
        // Galaxy M32 (5.5 GiB Helio G80 MT6769V) and Huawei Nova 11 SE (6 GiB SD 680 SM6225)
        // must immediately enter calm low-overdraw motion on frame 0 (eliminating warmup jank).
        assertTrue(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 5_539L,
                socModel = "MT6769V/CT",
                hardware = "mt6769"
            )
        )
        assertTrue(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 5_900L,
                socModel = "SM6225",
                hardware = "bengal"
            )
        )
        // Flagship 6-12 GiB SoCs (e.g. Snapdragon 8 Gen 2/3/Elite) keep full motion until
        // runtime FrameMetrics says otherwise.
        assertFalse(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 5_800L,
                socModel = "SM8550",
                hardware = "kalama"
            )
        )
        assertFalse(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 11_122L,
                socModel = "SM8750",
                hardware = "sun"
            )
        )
    }

    @Test
    fun wave43_galaxyM32Android11Dimensity720AndBudgetDevicesTriggerFrame0CalmWithoutAffectingFlagships() {
        // Exact BrowserStack physical device log: Samsung Galaxy M32 (SM-M326B), Android 11 (SDK 30),
        // 5,541 MiB RAM, MT6853 Dimensity 720 with empty Build.SOC_MODEL on API 30.
        val m32HardwareHint = MainActivity.buildHardwareHint(
            hardware = "mt6853",
            board = "mt6853",
            model = "SM-M326B",
            device = "m32x"
        )
        assertEquals("mt6853 mt6853 SM-M326B m32x", m32HardwareHint)
        assertTrue(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 5_541L,
                socModel = "",
                hardware = m32HardwareHint
            )
        )
        assertTrue(
            MainActivity.shouldEnableLowOverheadMotion(
                systemReduceMotion = false,
                isLowRamDevice = false,
                totalRamMb = 5_541L,
                socModel = "",
                hardware = "mt6853 SM-M326B"
            )
        )

        // Additional <= 6 GiB entry-GPU SoCs & Android 10/11 models matched via Build.MODEL/HARDWARE.
        val budgetCases = listOf(
            "" to "mt6835",
            "" to "mt6765",
            "" to "mt6768",
            "Dimensity 700" to "",
            "Dimensity 720" to "",
            "" to "SM-A135F",
            "" to "SM-A145F",
            "" to "SM-A235F",
            "" to "moto g power",
            "" to "HUAWEI nova 11 SE"
        )
        for ((soc, hw) in budgetCases) {
            assertTrue(
                "Expected frame-0 calm mode for <= 6 GiB device soc='$soc' hw='$hw'",
                MainActivity.shouldEnableLowOverheadMotion(
                    systemReduceMotion = false,
                    isLowRamDevice = false,
                    totalRamMb = 5_800L,
                    socModel = soc,
                    hardware = hw
                )
            )
        }

        // Strict RAM ceiling guard (> 6,144 MiB): 8-16 GiB flagships NEVER trip budget SoC markers.
        for (flagshipRamMb in listOf(8_192L, 12_288L, 16_384L)) {
            assertFalse(
                "Flagship ${flagshipRamMb} MiB must not enable frame-0 calm mode",
                MainActivity.shouldEnableLowOverheadMotion(
                    systemReduceMotion = false,
                    isLowRamDevice = false,
                    totalRamMb = flagshipRamMb,
                    socModel = "SM8650",
                    hardware = "pineapple SM-S928B"
                )
            )
            assertFalse(
                "RAM ceiling must strictly gate entry markers above 6,144 MiB",
                MainActivity.shouldEnableLowOverheadMotion(
                    systemReduceMotion = false,
                    isLowRamDevice = false,
                    totalRamMb = flagshipRamMb,
                    socModel = "mt6853",
                    hardware = "mt6853 SM-M326B"
                )
            )
        }

        // buildHardwareHint trims and omits blank/null fields cleanly.
        assertEquals(
            "mt6853 SM-M326B",
            MainActivity.buildHardwareHint("  mt6853 ", null, "SM-M326B", "   ")
        )
    }

    @Test
    fun wave43_deferredOnCreateHelpersPhiPrewarmAndCalmLowOverdrawChecks() {
        // 1. Pure-Kotlin PhiCachedGeometry polygon pre-warming caches calm & normal LOD polygons cleanly.
        val calmWarmed = PhiCachedGeometry.prewarmPolygons(calmMode = true)
        assertEquals(4, calmWarmed)
        assertTrue(PhiCachedGeometry.isPolygonsPrewarmed(calmMode = true))
        assertEquals(
            PhiParametricGeometry.CALM_BODY_STEPS + 1,
            PhiCachedGeometry.bodyPoints(calmMode = true).size
        )
        assertEquals(
            PhiParametricGeometry.CALM_HEAD_STEPS + 1,
            PhiCachedGeometry.headPoints(
                calmMode = true,
                earsParam = PhiParametricGeometry.EARS_REST
            ).size
        )

        val fullWarmed = PhiCachedGeometry.prewarmPolygons(calmMode = false)
        assertEquals(4, fullWarmed)
        assertTrue(PhiCachedGeometry.isPolygonsPrewarmed(calmMode = false))
        assertEquals(
            PhiParametricGeometry.FULL_BODY_STEPS + 1,
            PhiCachedGeometry.bodyPoints(calmMode = false).size
        )
        assertEquals(
            PhiParametricGeometry.FULL_HEAD_STEPS + 1,
            PhiCachedGeometry.headPoints(
                calmMode = false,
                earsParam = PhiParametricGeometry.EARS_REST
            ).size
        )

        // 2. Calm-mode low-overdraw shader policy activates under reduceMotion or thermal throttling only.
        assertFalse(LiquidSubstrateMotion.useLowOverdrawShaders(reduceMotion = false, thermalThrottled = false))
        assertTrue(LiquidSubstrateMotion.useLowOverdrawShaders(reduceMotion = true, thermalThrottled = false))
        assertTrue(LiquidSubstrateMotion.useLowOverdrawShaders(reduceMotion = false, thermalThrottled = true))
        assertTrue(LiquidSubstrateMotion.useLowOverdrawShaders(reduceMotion = true, thermalThrottled = true))

        // 3. Deferred VoiceGuideManager startup configuration preserves headless diagnostics & behavior.
        assertTrue(MainActivity.VOICE_GUIDE_DEFER_INIT_MS > 0L)
        val deferredVoice = VoiceGuideManager.createForTesting(
            deferInitializationMs = MainActivity.VOICE_GUIDE_DEFER_INIT_MS
        )
        try {
            assertEquals(MainActivity.VOICE_GUIDE_DEFER_INIT_MS, deferredVoice.deferInitializationMs)
            assertEquals("headless", deferredVoice.capabilityDiagnostics.value.ttsStatus)
        } finally {
            deferredVoice.shutdown()
        }

        // 4. DeviceConditionBridge keeps intent overrides synchronous while avoiding no-op refresh storms.
        val bridge = DeviceConditionBridge.createForTesting(applicationFlags = ApplicationInfo.FLAG_DEBUGGABLE)
        bridge.applyIntentOverridesFromReader(MapIntentExtrasReader(emptyMap()))
        assertFalse(bridge.snapshot.value.overrideActive)

        bridge.applyIntentOverridesFromReader(
            MapIntentExtrasReader(
                mapOf(DeviceConditionBridge.EXTRA_SIM_THERMAL to "serious")
            )
        )
        assertTrue(bridge.snapshot.value.overrideActive)
        assertEquals(MobileThermalLevel.SERIOUS, bridge.snapshot.value.thermalLevel)

        bridge.registerCallbacks()
        bridge.scheduleBackgroundRefresh()
        bridge.unregisterCallbacks()
    }

    @Test
    fun wave51_honestAirGapStatusNoteAndSingleUseLiveApprovalRemovalAndSafeDefaultSourceAudit() = runBlocking {
        // 1. Air-Gap poll status note never fabricates an unmeasured "0 B egress" / "0 B cloud" claim.
        val coordinator = ControlPlaneCoordinator(initialPreviewSandboxMode = false)
        coordinator.pollApprovals(
            airGapHardLock = true,
            isPaired = false,
            pairedEndpoint = null,
            onPollLiveApprovals = null
        )
        val note = coordinator.displayedStatusNote.orEmpty()
        assertFalse("Air-Gap status note must not claim unmeasured 0 B egress: $note", note.contains("0 B"))
        assertTrue("Air-Gap status note should honestly indicate unmeasured egress: $note", note.contains("unmeasured"))

        // 2. A verified live approval card is removed on commit and cannot be re-granted on replay or re-poll.
        val nowMs = System.currentTimeMillis()
        val liveApproval = MobilePendingApproval(
            approvalId = "appr_wave51_single_use",
            toolName = "shell_exec",
            riskLabel = "[executes command]",
            summary = "Run cargo test --lib",
            diffOrPreview = "+ cargo test --lib",
            payloadSha256 = "a".repeat(64),
            createdAtMs = nowMs - 1_000L,
            expiresAtMs = nowMs + 60_000L,
            biometricChallengeNonce = "nonce_wave51_0123456789abcdef",
            isLocalPreview = false
        )
        coordinator.updateLiveSnapshot(approvals = listOf(liveApproval))
        assertEquals(1, coordinator.displayedApprovals.size)

        val verifiedAck = design.selfware.substrate.bridge.MeshDecideAckEnvelope(
            status = "decided",
            approvalId = liveApproval.approvalId,
            decision = "once",
            permissionAnswer = "once",
            payloadSha256 = liveApproval.payloadSha256,
            toctouVerified = true,
            biometricKeySignatureValid = true,
            hardwareAttestationVerified = true,
            biometricVerified = true,
            decidedAtUnixMs = nowMs,
            cloudBytesSent = 0L
        )
        val committed = coordinator.decideApproval(
            approval = liveApproval,
            decision = "once",
            onDecideLiveApproval = { _, _ ->
                design.selfware.substrate.bridge.TransactionalDecisionOutcome(
                    approvalId = liveApproval.approvalId,
                    committed = true,
                    keepPending = false,
                    serverAck = verifiedAck
                )
            },
            nowUnixMs = nowMs
        )
        assertTrue("First verified commit must succeed", committed)
        assertTrue("Verified live card must be removed immediately", coordinator.displayedApprovals.isEmpty())

        // Re-polling or re-submitting the same consumed card must not restore or re-grant it.
        coordinator.updateLiveSnapshot(approvals = listOf(liveApproval))
        assertTrue("Consumed live card must stay removed across snapshot sync", coordinator.displayedApprovals.isEmpty())

        val replayed = coordinator.decideApproval(
            approval = liveApproval,
            decision = "once",
            onDecideLiveApproval = { _, _ ->
                design.selfware.substrate.bridge.TransactionalDecisionOutcome(
                    approvalId = liveApproval.approvalId,
                    committed = true,
                    keepPending = false,
                    serverAck = verifiedAck
                )
            },
            nowUnixMs = nowMs
        )
        assertFalse("Replayed live card must be refused", replayed)
        assertTrue(
            "Replay error should mention already consumed / replay refused",
            coordinator.displayedErrorNote.orEmpty().contains("already consumed", ignoreCase = true)
        )

        // 3. Source audit: ControlPlaneScreen, ForgivingUxKit, and PqSovereignWalletScreen keep Reject/Cancel primary
        //    and Approve secondary outlined; CustomizeAppSheet never claims unmeasured 0 B EGRESS.
        val cpFile = File("src/main/java/design/selfware/substrate/ui/ControlPlaneScreen.kt")
        if (cpFile.exists()) {
            val cpSrc = cpFile.readText()
            assertFalse("ControlPlaneScreen must not claim unmeasured 0 B cloud", cpSrc.contains("0 B cloud"))
            val rejectIdx = cpSrc.indexOf("testTag(\"approval_sheet_reject\")")
            val approveIdx = cpSrc.indexOf("testTag(\"approval_sheet_approve\")")
            assertTrue("Reject must precede Approve in modal sheet", rejectIdx in 1 until approveIdx)
        }
        val customFile = File("src/main/java/design/selfware/substrate/ui/CustomizeAppSheet.kt")
        if (customFile.exists()) {
            val customSrc = customFile.readText()
            assertFalse("CustomizeAppSheet must not claim unmeasured 0 B EGRESS", customSrc.contains("0 B EGRESS"))
        }
    }
}
