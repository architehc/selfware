package design.selfware.substrate

import android.os.Build
import android.security.keystore.KeyProperties
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.dp
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.HardwareApprovalAssertion
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyDecodeState
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareOffMainThreadOrchestrator
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrictPrivacySnapshotParser
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.StrongBoxKeystoreManager.KeyProvenance
import design.selfware.substrate.bridge.VerifiedLanHttpResponse
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.MeshDecideAckEnvelope
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PreflightSecurityVerdict
import design.selfware.substrate.bridge.SeekerTxPreflightReport
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.ui.AllPinnedModelCatalog
import design.selfware.substrate.ui.AndroidModelCatalogEntry
import design.selfware.substrate.ui.ApprovalTransactionOutcome
import design.selfware.substrate.ui.ControlPlaneCoordinator
import design.selfware.substrate.ui.DefaultBootRecipes
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LiveApprovalLifecycleState
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelDownloadState
import design.selfware.substrate.ui.PreviewApprovalCard
import design.selfware.substrate.ui.RemoteApprovalTransactionCoordinator
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareHaptics
import design.selfware.substrate.ui.SelfwareMetrics
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.SelfwareTypography
import design.selfware.substrate.ui.SovereignLanControlClient
import design.selfware.substrate.ui.SubstrateDispatchFenceController
import design.selfware.substrate.ui.Swpqp1MultiQrEngine
import design.selfware.substrate.ui.WidgetOptimisticStateReconciler
import design.selfware.substrate.ui.buildCanonicalFsrs5ReviewInputs
import design.selfware.substrate.ui.downloadResumableSha256
import design.selfware.substrate.ui.estimateHttpRequestTxBytes
import design.selfware.substrate.ui.formatTimeHhMm
import design.selfware.substrate.ui.isSovereignLanEndpoint
import design.selfware.substrate.ui.parseTimeHhMm
import design.selfware.substrate.ui.resolveHeroAirGapBadge
import design.selfware.substrate.ui.resolvePrivacyLedgerBadge
import design.selfware.substrate.ui.shiftTimeHhMmMinutes
import design.selfware.substrate.ui.verifyAndInstallDownloadedPartFile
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

            assertTrue(firstChunkRead.await(2, TimeUnit.SECONDS))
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

    @Test
    fun p0_2_singleActiveTransferConcurrentCompletionNeverThrowsNoSuchElementException() {
        val pool = Executors.newFixedThreadPool(2)
        try {
            repeat(200) {
                val controller = AirGapTransferPolicyController(
                    initialHardLocked = false,
                    initialDownloadWindowUnlocked = true
                )
                val started = CountDownLatch(1)
                val handle = controller.beginTransferOrThrow("gguf", "https://huggingface.co/m.gguf")
                val worker = pool.submit(Callable {
                    handle.executeTransfer {
                        started.countDown()
                        Thread.yield()
                    }
                })
                assertTrue(started.await(2, TimeUnit.SECONDS))
                val receipt = controller.engageHardLockAndAwaitQuiescence(timeoutMs = 1_500L)
                worker.get(2, TimeUnit.SECONDS)
                assertTrue(receipt.locked)
                assertEquals(0, receipt.activeRemaining)
                assertTrue(receipt.quiesced)
            }
        } finally {
            pool.shutdownNow()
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
        for (disallowedProvenance in listOf(KeyProvenance.SOFTWARE_FALLBACK, KeyProvenance.LEGACY_MIGRATED)) {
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
            onSignHardwareApproval = { item, dec ->
                signTestAssertion(keyPair, item, dec, KeyProvenance.HARDWARE_STRONGBOX)
            },
            onSubmitRemoteDecision = { _, _, _, _ ->
                VerifiedLanHttpResponse(
                    statusCode = 200,
                    bodyUtf8 = """{"status":"decided","approval_id":"${card.approvalId}","decision":"once","permission_answer":"once","payload_sha256":"${card.payloadSha256}","toctou_mode":"workspace_files","toctou_verified":true,"workspace_toctou_verified":true,"closure_toctou_verified":false,"biometric_key_signature_valid":true,"hardware_attestation_verified":true,"biometric_verified":true,"decided_by_device_id":"android-strongbox-01","decided_at_unix_ms":${System.currentTimeMillis()},"cloud_bytes_sent":0,"receipt":"Desktop committed appr_verified_200"}""",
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
            "http://192.168.1.10:8080/api",
            "https://admin:secret@192.168.1.10:8080/api",
            "https://192.168.1.10@evil.com:8080/api",
            "https://10.1.2.3.attacker.com:8080/api",
            "https://10.1.2.3.evil.local:8080/api",
            "https://192.168.1.1.rebind.ts.net:8080/api",
            "https://.local:8080/api",
            "https://workstation..local:8080/api",
            "https://192.168.1.10:8080/api/../../etc/passwd",
            "https://0177.0.0.1:8080/api",
            "https://2130706433:8080/api",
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
            "https://169.254.169.254/latest/meta-data/",
            "https://100.100.100.200/latest/meta-data/",
            "https://[fd00:ec2::254]/latest/meta-data/",
            "https://[::ffff:169.254.169.254]/latest/meta-data/",
            "https://[::ffff:100.100.100.200]/latest/meta-data/",
            "https://0.0.0.0:8080/"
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
            SovereignLanChannelValidator.resolveAndPinEndpoint("https://workstation.local:8080/api", dualRebindResolver)
        }
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.resolveAndPinEndpoint("https://node.ts.net:8080/api", wanIpv6Resolver)
        }
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.resolveAndPinEndpoint("https://box.lan:8080/api", imdsRebindResolver)
        }
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.resolveAndPinEndpoint("https://box.local:8080/api", emptyResolver)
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
            "https://mac-studio.local:8844/api/v1/mobile/approvals?limit=10",
            privateResolver
        )
        assertEquals("192.168.50.12", pinnedLan.pinnedIpLiteral)
        assertEquals("https://mac-studio.local:8844/api/v1/mobile/approvals?limit=10", pinnedLan.pinnedUrl)
        assertEquals("mac-studio.local:8844", pinnedLan.hostHeader)

        val pinnedTailscale = SovereignLanChannelValidator.resolveAndPinEndpoint(
            "https://devbox.tailnet.ts.net:9000/status",
            privateResolver
        )
        assertEquals("100.96.14.8", pinnedTailscale.pinnedIpLiteral)
        assertEquals("https://devbox.tailnet.ts.net:9000/status", pinnedTailscale.pinnedUrl)

        val pinnedUla = SovereignLanChannelValidator.resolveAndPinEndpoint(
            "https://ula-box.lan:8080/health",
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
                endpointUrl = "https://desktop.local:8080/api/v1/mobile/approvals",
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

        assertEquals("https://desktop.local:8080/api/v1/mobile/approvals", capturedConnectedUrl?.toString())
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
                endpointUrl = "https://192.168.1.25:8080$path",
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
                endpointUrl = "https://192.168.1.25:8080$path",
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
            endpointUrl = "https://192.168.1.25:8080$path",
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

        val validJson = """
            {"approvals":[{
              "approval_id":"appr_1",
              "tool_name":"file_edit",
              "risk_label":"[writes workspace]",
              "summary":"Safe edit",
              "diff_or_preview":"@@ -1 +1 @@\n-foo\n+bar",
              "payload_sha256":"$goodSha",
              "server_nonce":"nonce_abcdefgh12345678"
            }]}
        """.trimIndent()
        val parsed = SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(validJson)
        assertEquals(1, parsed.size)
        assertFalse(parsed.first().isLocalPreview)

        // Tampered diff with stale SHA-256 -> rejected fail-closed
        val tamperedJson = validJson.replace("+bar", "+malicious_command")
        assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(tamperedJson)
        }

        // Smuggled is_local_preview=true from remote peer -> rejected fail-closed
        val smuggledPreviewJson = org.json.JSONArray().put(
            org.json.JSONObject()
                .put("approval_id", "appr_2")
                .put("tool_name", "file_edit")
                .put("diff_or_preview", diff)
                .put("payload_sha256", goodSha)
                .put("server_nonce", "nonce_abcdefgh12345678")
                .put("is_local_preview", true)
        ).toString()
        val smuggledErr = assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(smuggledPreviewJson)
        }
        assertTrue(smuggledErr.message.orEmpty().contains("isLocalPreview"))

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
    }

    // =========================================================================
    // 7. P1 #8: Fail-Closed StrictPrivacySnapshotParser & Renderer Fencing
    // =========================================================================

    @Test
    fun p1_8_strictPrivacySnapshotParserBlocksMissingPrivacyModeCloudBytesOrAirGapLockedFailClosed() {
        val missingMode = """{"cloud_bytes_sent":0,"lan_bytes_sent":0,"lan_bytes_received":0,"air_gap_locked":true}"""
        val missingCloudBytes = """{"privacy_mode":0,"lan_bytes_sent":0,"lan_bytes_received":0,"air_gap_locked":true}"""
        val missingAirGapLocked = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"lan_bytes_received":0}"""
        val missingLanBytesSent = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_received":0,"air_gap_locked":true}"""
        val missingLanBytesReceived = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true}"""
        val negativeLanBytesSent = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":-1,"lan_bytes_received":0,"air_gap_locked":true}"""
        val negativeLanBytesReceived = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"lan_bytes_received":-2,"air_gap_locked":true}"""
        val stringTypedCloudBytes = """{"privacy_mode":0,"cloud_bytes_sent":"0","lan_bytes_sent":0,"lan_bytes_received":0,"air_gap_locked":true}"""
        val stringTypedAirGap = """{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"lan_bytes_received":0,"air_gap_locked":"true"}"""
        val negativeCloudBytes = """{"privacy_mode":0,"cloud_bytes_sent":-5,"lan_bytes_sent":0,"lan_bytes_received":0,"air_gap_locked":true}"""
        val inconsistentLockMode = """{"privacy_mode":"allow_private_lan_pairing","cloud_bytes_sent":0,"lan_bytes_sent":0,"lan_bytes_received":0,"air_gap_locked":true}"""

        val invalidPayloads = listOf(
            null,
            "",
            "{malformed",
            missingMode,
            missingCloudBytes,
            missingAirGapLocked,
            missingLanBytesSent,
            missingLanBytesReceived,
            negativeLanBytesSent,
            negativeLanBytesReceived,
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
                "lan_bytes_received": 0,
                "vault_encrypted": true,
                "kv_precision": "rotated_q4_0",
                "kv_cache_bytes": 1048576,
                "kv_compression_ratio": 3.56,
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

        // When OS UID TX bytes == 0 -> AIR-GAP VERIFIED
        val cleanBadge = resolvePrivacyLedgerBadge(
            ledger = verifiedLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            decodeState = decoded
        )
        assertEquals("AIR-GAP VERIFIED", cleanBadge.label)
        assertEquals(HonestStatusLevel.VERIFIED, cleanBadge.level)

        // When OS UID TX bytes > 0 during Air-Gap -> OS EGRESS OBSERVED (BLOCKED)
        val osLeakBadge = resolvePrivacyLedgerBadge(
            ledger = verifiedLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 512L,
            ledgerMeasured = true,
            decodeState = decoded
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
    // 8. P0 #1 & P0 #2: Real SelfwareSubstrateClient.pairLanNode Nested Envelope
    //    & Hardware Biometric AuthorizationList Enforcement
    // =========================================================================

    @Test
    fun p0_1_realSelfwareSubstrateClientPairLanNodeEmitsNestedHardwareAttestationAndPreservesSignedRequestBody() {
        val tempRoot = Files.createTempDirectory("sw_p0_1_pair_contract").toFile()
        try {
            val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val deviceId = "android-pixel9-pro-contract"
            val challengeNonceHex = "ab".repeat(32)
            val enrolled = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                leafKeyPair = leafKp,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
            )

            val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val desktopRawPk = desktopEdKp.public.encoded.takeLast(32).toByteArray()
            val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
            val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)
            val deviceEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val deviceRawPk = deviceEdKp.public.encoded.takeLast(32).toByteArray()
            val devicePkHex = MeshWireValidator.encodeHex(deviceRawPk)
            val deviceFpHex = MeshWireValidator.sha256Hex(deviceRawPk)

            var capturedHandle = 0L
            var capturedFfiInputJson: String? = null

            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempRoot, "models").apply { mkdirs() },
                vaultDir = File(tempRoot, "vault").apply { mkdirs() },
                syntheticTestHandle = 778899L,
                nativePairLanNodeSpy = { handle, pairRequestJson ->
                    capturedHandle = handle
                    capturedFfiInputJson = pairRequestJson

                    // Simulate Rust `sw_mobile_pair_lan_node` (`FfiMeshPairInput`) parsing ONLY nested `hardware_attestation`
                    val ffiIn = org.json.JSONObject(pairRequestJson)
                    val hwIn = ffiIn.getJSONObject("hardware_attestation")
                    val tsMs = ffiIn.optLong("timestamp_ms", 1_735_000_000_000L)
                    val bindMsg = "selfware-bio-bind:v1:${ffiIn.getString("device_id")}:${hwIn.getString("biometric_pubkey_hex")}:$tsMs"
                    val bindSigHex = MeshWireValidator.encodeHex(
                        Signature.getInstance("Ed25519").apply {
                            initSign(deviceEdKp.private)
                            update(bindMsg.toByteArray(StandardCharsets.UTF_8))
                        }.sign()
                    )
                    val pairReqBody = org.json.JSONObject().apply {
                        put("device_id", ffiIn.getString("device_id"))
                        put("device_name", ffiIn.getString("device_name"))
                        put("platform", ffiIn.getString("platform"))
                        put("device_public_key_hex", devicePkHex)
                        put("totp_code", "424242")
                        put("timestamp_ms", tsMs)
                        put("signature_hex", "ee".repeat(64))
                        put("biometric_pubkey_hex", hwIn.getString("biometric_pubkey_hex"))
                        put("biometric_key_bind_sig_hex", bindSigHex)
                        put("biometric_hardware_attestation", hwIn)
                    }
                    org.json.JSONObject().apply {
                        put("ok", true)
                        put("endpoint", "https://192.168.1.50:8788")
                        put("pair_url", "https://192.168.1.50:8788/api/mesh/pair")
                        put("desktop_public_key_hex", desktopPkHex)
                        put("desktop_fingerprint_hex", desktopFpHex)
                        put("device_id", ffiIn.getString("device_id"))
                        put("device_public_key_hex", devicePkHex)
                        put("device_fingerprint_hex", deviceFpHex)
                        put("totp_code", "424242")
                        put("timestamp_ms", tsMs)
                        put("request_body", pairReqBody)
                        put("cloud_bytes_sent", 0)
                    }.toString()
                }
            )

            val pairingUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.50%3A8788&pk=$desktopPkHex&sec=${"22".repeat(32)}&fp=${desktopFpHex.take(32)}"
            val bundle = client.pairLanNode(
                pairingUri = pairingUri,
                deviceId = deviceId,
                biometricKeyMaterial = enrolled,
                deviceName = "Pixel 9 Pro",
                timestampMs = 1_735_000_000_000L
            )

            assertEquals(778899L, capturedHandle)
            assertNotNull("Real SelfwareSubstrateClient.pairLanNode serializer must invoke native spy", capturedFfiInputJson)

            val ffiInput = org.json.JSONObject(capturedFfiInputJson!!)
            assertEquals(pairingUri, ffiInput.getString("pairing_uri"))
            assertEquals(deviceId, ffiInput.getString("device_id"))
            assertEquals("android", ffiInput.getString("platform"))
            assertFalse("Must NOT send flattened top-level biometric_p256_pubkey_hex", ffiInput.has("biometric_p256_pubkey_hex"))
            assertTrue("Must contain nested hardware_attestation JSONObject", ffiInput.has("hardware_attestation"))
            assertFalse("Must NOT send legacy unnested top-level x509_chain_der_hex", ffiInput.has("x509_chain_der_hex"))
            assertFalse("Must NOT send legacy unnested top-level key_provenance", ffiInput.has("key_provenance"))
            assertFalse("Must NOT send legacy unnested top-level attestation_format", ffiInput.has("attestation_format"))

            val hwAttest = ffiInput.getJSONObject("hardware_attestation")
            assertEquals("p256_ecdsa_sha256", hwAttest.getString("algorithm"))
            assertEquals(enrolled.publicKeySec1UncompressedHex, hwAttest.getString("biometric_pubkey_hex"))
            assertEquals("strongbox", hwAttest.getString("key_provenance"))
            assertTrue(hwAttest.getBoolean("hardware_backed"))
            assertEquals(StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1, hwAttest.getString("attestation_format"))
            assertEquals(challengeNonceHex, hwAttest.getString("challenge_nonce_hex"))
            assertEquals(2, hwAttest.getJSONArray("x509_chain_der_hex").length())
            assertFalse("Must NOT send legacy attestation_root_pubkey_hex", hwAttest.has("attestation_root_pubkey_hex"))
            assertFalse("Must NOT send legacy attestation_cert_signature_hex", hwAttest.has("attestation_cert_signature_hex"))

            // Verify request_body returned by Rust is preserved untouched with biometric_key_bind_sig_hex + biometric_hardware_attestation!
            val reqBody = org.json.JSONObject(bundle.requestBodyJson)
            assertEquals(128, reqBody.getString("biometric_key_bind_sig_hex").length)
            assertEquals(enrolled.publicKeySec1UncompressedHex, reqBody.getString("biometric_pubkey_hex"))
            val nestedOut = reqBody.getJSONObject("biometric_hardware_attestation")
            assertEquals("p256_ecdsa_sha256", nestedOut.getString("algorithm"))
            assertEquals("strongbox", nestedOut.getString("key_provenance"))
            assertEquals(2, nestedOut.getJSONArray("x509_chain_der_hex").length())
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun p0_2_strongBoxAttestationAuthorizationListEnforcesHardwareBiometricAuthRejectsNoAuthSoftwareOnlyPinAndLongTimeout() {
        val nowMs = 1_735_000_000_000L
        val nowDate = java.util.Date(nowMs)
        val notBefore = java.util.Date(nowMs - 60_000L)
        val notAfter = java.util.Date(nowMs + 3_600_000L)
        val deviceId = "android-p0-2-authlist"
        val challengeNonceHex = "cd".repeat(32)
        val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val rootKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val leafUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(
            leafKp.public as java.security.interfaces.ECPublicKey
        )
        val challenge = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )

        // 0. Valid hardwareEnforced [1]={SIGN, VERIFY}, [2]=EC(3), [5]={SHA_2_256(4)}, [504]=2 (HW_AUTH_BIOMETRIC), [505]=0s, [702]=GENERATED(0) -> accepted (`P0 #1d`)
        val validChain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challenge,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter,
            hardwareEnforcedElements = listOf(
                TestAndroidKeyAttestationChainBuilder.PURPOSE_SIGN_VERIFY_DER,
                TestAndroidKeyAttestationChainBuilder.ALGORITHM_EC_DER,
                TestAndroidKeyAttestationChainBuilder.DIGEST_SHA256_DER,
                TestAndroidKeyAttestationChainBuilder.USER_AUTH_BIOMETRIC_DER,
                TestAndroidKeyAttestationChainBuilder.AUTH_TIMEOUT_0S_DER,
                TestAndroidKeyAttestationChainBuilder.ORIGIN_GENERATED_DER
            )
        )
        val verified = StrongBoxKeystoreManager.validateHexDerCertificateChain(
            x509ChainDerHex = validChain,
            expectedEnrolledP256UncompressedHex = leafUncompressedHex,
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex,
            requireEnrollmentSignature = false,
            validationTime = nowDate
        )
        assertEquals(StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX, verified.attestationSecurityLevel)

        // 0b. AUTH_TIMEOUT = 15s (> 0s) in hardwareEnforced -> rejected under per-operation P0 #1d rule!
        val nonZeroTimeoutChain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challenge,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter,
            hardwareEnforcedElements = listOf(
                TestAndroidKeyAttestationChainBuilder.PURPOSE_SIGN_VERIFY_DER,
                TestAndroidKeyAttestationChainBuilder.ALGORITHM_EC_DER,
                TestAndroidKeyAttestationChainBuilder.DIGEST_SHA256_DER,
                TestAndroidKeyAttestationChainBuilder.USER_AUTH_BIOMETRIC_DER,
                TestAndroidKeyAttestationChainBuilder.AUTH_TIMEOUT_15S_DER,
                TestAndroidKeyAttestationChainBuilder.ORIGIN_GENERATED_DER
            )
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = nonZeroTimeoutChain,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                requireEnrollmentSignature = false,
                validationTime = nowDate
            )
        }

        // 1. NO_AUTH_REQUIRED ([503]) in hardwareEnforced -> rejected!
        val noAuthHwChain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challenge,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter,
            hardwareEnforcedElements = listOf(
                TestAndroidKeyAttestationChainBuilder.NO_AUTH_REQUIRED_DER,
                TestAndroidKeyAttestationChainBuilder.USER_AUTH_BIOMETRIC_DER
            )
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = noAuthHwChain,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                requireEnrollmentSignature = false,
                validationTime = nowDate
            )
        }

        // 2. NO_AUTH_REQUIRED ([503]) in softwareEnforced -> rejected!
        val noAuthSwChain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challenge,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter,
            softwareEnforcedElements = listOf(TestAndroidKeyAttestationChainBuilder.NO_AUTH_REQUIRED_DER),
            hardwareEnforcedElements = listOf(TestAndroidKeyAttestationChainBuilder.USER_AUTH_BIOMETRIC_DER)
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = noAuthSwChain,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                requireEnrollmentSignature = false,
                validationTime = nowDate
            )
        }

        // 3. softwareEnforced-only USER_AUTH_TYPE = 2 (missing from hardwareEnforced) -> rejected!
        val softwareOnlyAuthChain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challenge,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter,
            softwareEnforcedElements = listOf(TestAndroidKeyAttestationChainBuilder.USER_AUTH_BIOMETRIC_DER),
            hardwareEnforcedElements = emptyList()
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = softwareOnlyAuthChain,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                requireEnrollmentSignature = false,
                validationTime = nowDate
            )
        }

        // 4. PIN-only USER_AUTH_TYPE = 1 (HW_AUTH_PASSWORD) in hardwareEnforced -> rejected!
        val pinOnlyAuthChain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challenge,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter,
            hardwareEnforcedElements = listOf(TestAndroidKeyAttestationChainBuilder.USER_AUTH_PIN_ONLY_DER)
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = pinOnlyAuthChain,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                requireEnrollmentSignature = false,
                validationTime = nowDate
            )
        }

        // 5. AUTH_TIMEOUT = 300s (> 30s) -> rejected!
        val longTimeoutChain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challenge,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter,
            hardwareEnforcedElements = listOf(
                TestAndroidKeyAttestationChainBuilder.USER_AUTH_BIOMETRIC_DER,
                TestAndroidKeyAttestationChainBuilder.AUTH_TIMEOUT_300S_DER
            )
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = longTimeoutChain,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                requireEnrollmentSignature = false,
                validationTime = nowDate
            )
        }

        // 6. KeyInfo compliance policy checks
        assertTrue(
            StrongBoxKeystoreManager.isHardwareBiometricKeyInfoCompliant(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                isUserAuthenticationRequired = true,
                isUserAuthenticationRequirementEnforcedBySecureHardware = true,
                isInvalidatedByBiometricEnrollment = true,
                userAuthenticationValidityDurationSeconds = 0,
                userAuthenticationType = KeyProperties.AUTH_BIOMETRIC_STRONG
            )
        )
        assertFalse(
            StrongBoxKeystoreManager.isHardwareBiometricKeyInfoCompliant(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                isUserAuthenticationRequired = true,
                isUserAuthenticationRequirementEnforcedBySecureHardware = true,
                isInvalidatedByBiometricEnrollment = true,
                userAuthenticationValidityDurationSeconds = 300,
                userAuthenticationType = KeyProperties.AUTH_BIOMETRIC_STRONG
            )
        )
        assertFalse(
            StrongBoxKeystoreManager.isHardwareBiometricKeyInfoCompliant(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                isUserAuthenticationRequired = true,
                isUserAuthenticationRequirementEnforcedBySecureHardware = true,
                isInvalidatedByBiometricEnrollment = false,
                userAuthenticationValidityDurationSeconds = 0,
                userAuthenticationType = KeyProperties.AUTH_BIOMETRIC_STRONG
            )
        )
        assertFalse(
            StrongBoxKeystoreManager.isHardwareBiometricKeyInfoCompliant(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                isUserAuthenticationRequired = true,
                isUserAuthenticationRequirementEnforcedBySecureHardware = true,
                isInvalidatedByBiometricEnrollment = true,
                userAuthenticationValidityDurationSeconds = 0,
                userAuthenticationType = KeyProperties.AUTH_DEVICE_CREDENTIAL
            )
        )
    }

    // =========================================================================
    // 9. P0 #3 & P1 #8-Parity: Signed Desktop Poll/Decide Responses & TOCTOU Per Decision
    // =========================================================================

    @Test
    fun p0_3_and_p1_8_parity_signedDesktopPollAndDecideAcksEnforceEd25519TimestampSkewAndOnceVsDenyToctou() {
        val nowMs = 1_736_000_000_000L
        val expiresAtMs = nowMs + 180_000L
        val deviceId = "android-mesh-sig-test"
        val approvalId = "appr_signed_ack_01"
        val toolName = "file_edit"
        val diff = "@@ -1 +1 @@\n-old\n+new"
        val payloadSha = SovereignLanChannelValidator.computeApprovalPayloadSha256(toolName, diff)
        val challengeNonce = "ef".repeat(32)

        val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val desktopRawPk = desktopEdKp.public.encoded.takeLast(32).toByteArray()
        val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)

        val rogueEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()

        fun signEd25519(kp: KeyPair, transcript: String): String =
            MeshWireValidator.encodeHex(
                Signature.getInstance("Ed25519").apply {
                    initSign(kp.private)
                    update(transcript.toByteArray(StandardCharsets.UTF_8))
                }.sign()
            )

        // 1. Signed GET /api/mesh/approvals poll-ack verification
        val digestLine = "$approvalId:${payloadSha.lowercase()}:${challengeNonce.lowercase()}:$expiresAtMs"
        val digestHex = MeshWireValidator.sha256Hex(digestLine.toByteArray(StandardCharsets.UTF_8))
        val pollTranscript = MeshWireValidator.buildPollAckTranscript(
            deviceId = deviceId,
            requestTsMs = nowMs,
            polledAtUnixMs = nowMs + 50L,
            count = 1,
            approvalsDigestSha256Lower = digestHex
        )
        val validPollJson = org.json.JSONObject().apply {
            put(
                "approvals",
                org.json.JSONArray().put(
                    org.json.JSONObject().apply {
                        put("approval_id", approvalId)
                        put("tool_name", toolName)
                        put("risk_label", "[filesystem]")
                        put("summary", "Signed poll verification")
                        put("diff_or_preview", diff)
                        put("payload_sha256", payloadSha)
                        put("biometric_challenge_nonce", challengeNonce)
                        put("created_at_ms", nowMs - 1_000L)
                        put("expires_at_ms", expiresAtMs)
                    }
                )
            )
            put("count", 1)
            put("polled_at_unix_ms", nowMs + 50L)
            put("approvals_digest_sha256", digestHex)
            put("desktop_public_key_hex", desktopPkHex)
            put("desktop_fingerprint_hex", desktopFpHex)
            put("desktop_signature_hex", signEd25519(desktopEdKp, pollTranscript))
            put("cloud_bytes_sent", 0)
        }.toString()

        val verifiedPollEnv = SelfwareJsonParser.parseAndVerifyMeshPollApprovalsEnvelope(
            json = validPollJson,
            expectedDesktopPublicKeyHex = desktopPkHex,
            expectedDeviceId = deviceId,
            requestTimestampMs = nowMs,
            nowUnixMs = nowMs + 100L
        )
        assertEquals(1, verifiedPollEnv.approvals.size)
        assertEquals(approvalId, verifiedPollEnv.approvals.first().approvalId)

        // Forged desktop signature on poll response -> rejected!
        val forgedPollJson = org.json.JSONObject(validPollJson).apply {
            put("desktop_signature_hex", signEd25519(rogueEdKp, pollTranscript))
        }.toString()
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseAndVerifyMeshPollApprovalsEnvelope(
                json = forgedPollJson,
                expectedDesktopPublicKeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                requestTimestampMs = nowMs,
                nowUnixMs = nowMs + 100L
            )
        }
        assertThrows(SecurityException::class.java) {
            SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                rawJson = forgedPollJson,
                expectedDesktopPublicKeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                requestTimestampMs = nowMs,
                nowUnixMs = nowMs + 100L
            )
        }

        // Missing desktop signature on poll response -> rejected!
        val unsignedPollJson = org.json.JSONObject(validPollJson).apply {
            remove("desktop_signature_hex")
        }.toString()
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseAndVerifyMeshPollApprovalsEnvelope(
                json = unsignedPollJson,
                expectedDesktopPublicKeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                requestTimestampMs = nowMs,
                nowUnixMs = nowMs + 100L
            )
        }

        // 2. Signed POST /api/mesh/approvals/:id/decide: "once" with toctou_verified == false MUST fail closed!
        val onceToctouFalseTranscript = MeshWireValidator.buildDecideAckTranscript(
            approvalId = approvalId,
            deviceId = deviceId,
            decision = "once",
            permissionAnswer = "once",
            payloadSha256 = payloadSha,
            toctouMode = "workspace_files",
            toctouVerified = false,
            workspaceToctouVerified = false,
            closureToctouVerified = false,
            idempotentReplay = false,
            hardwareAttestationVerified = true,
            decidedAtUnixMs = nowMs
        )
        val onceToctouFalseJson = org.json.JSONObject().apply {
            put("status", "decided")
            put("approval_id", approvalId)
            put("decision", "once")
            put("permission_answer", "once")
            put("payload_sha256", payloadSha)
            put("toctou_mode", "workspace_files")
            put("toctou_verified", false)
            put("workspace_toctou_verified", false)
            put("closure_toctou_verified", false)
            put("idempotent_replay", false)
            put("biometric_key_signature_valid", true)
            put("hardware_attestation_verified", true)
            put("biometric_verified", true)
            put("decided_by_device_id", deviceId)
            put("decided_at_unix_ms", nowMs)
            put("desktop_public_key_hex", desktopPkHex)
            put("desktop_fingerprint_hex", desktopFpHex)
            put("desktop_signature_hex", signEd25519(desktopEdKp, onceToctouFalseTranscript))
            put("cloud_bytes_sent", 0)
        }.toString()

        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = onceToctouFalseJson,
                expectedApprovalId = approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "once",
                approvalExpiresAtUnixMs = expiresAtMs,
                nowUnixMs = nowMs,
                expectedDesktopPublicKeyHex = desktopPkHex,
                expectedDeviceId = deviceId
            )
        }

        // 3. "deny" with toctou_verified == false AND valid Ed25519 desktop signature + valid decided_at_unix_ms commits cleanly!
        val denyDriftedTranscript = MeshWireValidator.buildDecideAckTranscript(
            approvalId = approvalId,
            deviceId = deviceId,
            decision = "deny",
            permissionAnswer = "deny",
            payloadSha256 = payloadSha,
            toctouMode = "none",
            toctouVerified = false,
            workspaceToctouVerified = false,
            closureToctouVerified = false,
            idempotentReplay = false,
            hardwareAttestationVerified = true,
            decidedAtUnixMs = nowMs
        )
        val denyDriftedJson = org.json.JSONObject().apply {
            put("status", "decided")
            put("approval_id", approvalId)
            put("decision", "deny")
            put("permission_answer", "deny")
            put("payload_sha256", payloadSha)
            put("toctou_mode", "none")
            put("toctou_verified", false)
            put("workspace_toctou_verified", false)
            put("closure_toctou_verified", false)
            put("idempotent_replay", false)
            put("biometric_key_signature_valid", true)
            put("hardware_attestation_verified", true)
            put("biometric_verified", true)
            put("decided_by_device_id", deviceId)
            put("decided_at_unix_ms", nowMs)
            put("desktop_public_key_hex", desktopPkHex)
            put("desktop_fingerprint_hex", desktopFpHex)
            put("desktop_signature_hex", signEd25519(desktopEdKp, denyDriftedTranscript))
            put("cloud_bytes_sent", 0)
        }.toString()

        val verifiedDenyAck = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
            json = denyDriftedJson,
            expectedApprovalId = approvalId,
            expectedPayloadSha256 = payloadSha,
            requestedDecision = "deny",
            approvalExpiresAtUnixMs = expiresAtMs,
            nowUnixMs = nowMs,
            expectedDesktopPublicKeyHex = desktopPkHex,
            expectedDeviceId = deviceId
        )
        assertEquals("deny", verifiedDenyAck.decision)
        assertFalse(verifiedDenyAck.toctouVerified)

        // Unsigned "deny" with toctou_verified == false MUST still fail closed!
        val unsignedDenyToctouFalse = MeshDecideAckEnvelope(
            status = "decided",
            approvalId = approvalId,
            decision = "deny",
            permissionAnswer = "deny",
            payloadSha256 = payloadSha,
            toctouVerified = false,
            biometricKeySignatureValid = true,
            hardwareAttestationVerified = true,
            biometricVerified = true,
            cloudBytesSent = 0L,
            decidedAtUnixMs = nowMs
        )
        assertThrows(IllegalStateException::class.java) {
            unsignedDenyToctouFalse.verifyForCommit(
                expectedApprovalId = approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "deny",
                approvalExpiresAtUnixMs = expiresAtMs,
                nowUnixMs = nowMs
            )
        }

        // Future clock skew > 120_000 ms (decided_at_unix_ms > nowUnixMs + 120_000) or decided_at_unix_ms >= expiresAtMs -> rejected!
        // Delayed HTTP arrival (nowUnixMs > decided_at_unix_ms, even after expiresAtMs) succeeds when decided_at_unix_ms < expiresAtMs (`P0 #2b`)!
        verifiedDenyAck.verifyForCommit(
            expectedApprovalId = approvalId,
            expectedPayloadSha256 = payloadSha,
            requestedDecision = "deny",
            approvalExpiresAtUnixMs = expiresAtMs,
            nowUnixMs = expiresAtMs + 65_000L,
            expectedDesktopPublicKeyHex = desktopPkHex,
            expectedDeviceId = deviceId
        )
        assertThrows(IllegalStateException::class.java) {
            verifiedDenyAck.verifyForCommit(
                expectedApprovalId = approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "deny",
                approvalExpiresAtUnixMs = expiresAtMs,
                nowUnixMs = nowMs - 125_000L,
                expectedDesktopPublicKeyHex = desktopPkHex,
                expectedDeviceId = deviceId
            )
        }
        assertThrows(IllegalStateException::class.java) {
            verifiedDenyAck.verifyForCommit(
                expectedApprovalId = approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "deny",
                approvalExpiresAtUnixMs = nowMs,
                nowUnixMs = nowMs,
                expectedDesktopPublicKeyHex = desktopPkHex,
                expectedDeviceId = deviceId
            )
        }
    }

    // =========================================================================
    // 10. P1 #5 & P1 #7: Model Download TX Accounting, .bak Preservation/Rollback,
    //     Non-Blocking onDestroy, Verdict Consistency & Strict Raw LAN Ledger
    // =========================================================================

    @Test
    fun p1_5_modelDownloadSocketAccountingEstimatesHttpRequestTxHeadersInSingleOutcomeCall() = runBlocking {
        val tempDir = Files.createTempDirectory("sw_p1_5_tx_accounting").toFile()
        try {
            val payloadBytes = "GGUF-PINNED-MODEL-WEIGHTS-TX-ACCOUNTING-TEST".toByteArray(StandardCharsets.UTF_8)
            val shaHex = MeshWireValidator.sha256Hex(payloadBytes)
            val entry = AndroidModelCatalogEntry(
                id = "tx-test-model",
                displayName = "TX Test Model",
                filename = "tx-test-model.gguf",
                role = "Router",
                quantization = "Q4_K_M",
                approxSizeBytes = payloadBytes.size.toLong(),
                minRamGiB = 4,
                expectedSha256 = shaHex,
                expectedSizeBytes = payloadBytes.size.toLong(),
                downloadUrl = "https://huggingface.co/selfware/test/resolve/main/tx-test-model.gguf"
            )
            val outcomes = Collections.synchronizedList(mutableListOf<NetworkSocketOutcome>())

            var terminalState: ModelDownloadState = ModelDownloadState.NotInstalled
            downloadResumableSha256(
                entry = entry,
                modelsDir = tempDir,
                policyController = unlockedController(),
                dnsResolver = { _: String -> arrayOf(InetAddress.getByAddress(byteArrayOf(34, 120, 10, 5))) },
                connectionFactory = { url: URL ->
                    FakeHttpURLConnection(
                        url = url,
                        statusCode = 200,
                        responseStream = ByteArrayInputStream(payloadBytes),
                        responseHeaders = mapOf("Content-Length" to payloadBytes.size.toString())
                    )
                },
                onRecordNetworkOutcome = { outcome: NetworkSocketOutcome -> outcomes += outcome },
                onState = { st -> terminalState = st }
            )

            assertTrue("Expected Installed state, got $terminalState", terminalState is ModelDownloadState.Installed)
            assertEquals("Single download hop must record exactly one socket outcome", 1, outcomes.size)
            val recorded = outcomes.single()
            val expectedTx = estimateHttpRequestTxBytes(
                method = "GET",
                url = URL(entry.downloadUrl),
                headers = mapOf("User-Agent" to "SelfwareSubstrateAndroid/1.0")
            )
            assertTrue("Estimated HTTP GET request TX bytes must be > 0", recorded.txBytes > 0L)
            assertEquals(expectedTx, recorded.txBytes)
            assertEquals(0L, recorded.measuredBodyTxBytes)
            assertEquals("estimated_headers_measured_body", recorded.txAccountingBasis)
            assertEquals(payloadBytes.size.toLong(), recorded.rxBytes)
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun p1_7_verifyAndInstallDownloadedPartFileRestoresPriorBakModelWhenPostRelocationSha256Mismatches() {
        val tempDir = Files.createTempDirectory("sw_p1_7_bak_restore").toFile()
        try {
            val priorModelBytes = "PRIOR_VALID_VERIFIED_GGUF_WEIGHTS_V1".toByteArray(StandardCharsets.UTF_8)
            val priorModelSha = MeshWireValidator.sha256Hex(priorModelBytes)
            val newValidBytes = "NEW_DOWNLOADED_VERIFIED_GGUF_WEIGHTS_V2".toByteArray(StandardCharsets.UTF_8)
            val newModelSha = MeshWireValidator.sha256Hex(newValidBytes)

            val entry = AndroidModelCatalogEntry(
                id = "bak-restore-test",
                displayName = "Bak Restore Test",
                filename = "bak-restore.gguf",
                role = "Builder",
                quantization = "Q4_K_M",
                approxSizeBytes = newValidBytes.size.toLong(),
                minRamGiB = 4,
                expectedSha256 = newModelSha,
                expectedSizeBytes = newValidBytes.size.toLong(),
                downloadUrl = "https://huggingface.co/selfware/test/resolve/main/bak-restore.gguf"
            )

            val finalFile = File(tempDir, entry.filename)
            val partFile = File(tempDir, "${entry.filename}.part")
            val bakFile = File(tempDir, "${entry.filename}.bak")

            // Case A: Direct atomicMover corrupts a byte during relocation -> post-relocation SHA-256 fails -> .bak restored!
            finalFile.writeBytes(priorModelBytes)
            partFile.writeBytes(newValidBytes)

            val failedDirect = verifyAndInstallDownloadedPartFile(
                entry = entry,
                partFile = partFile,
                finalFile = finalFile,
                atomicMover = { src, dst ->
                    val corrupted = Files.readAllBytes(src)
                    corrupted[0] = (corrupted[0].toInt() xor 0xFF).toByte()
                    Files.write(dst, corrupted)
                    Files.deleteIfExists(src)
                }
            )
            assertTrue("Must return Failed when post-relocation SHA-256 mismatches", failedDirect is ModelDownloadState.Failed)
            assertTrue("Prior finalFile must be restored on disk", finalFile.exists())
            assertArrayEquals("Prior valid model bytes must be restored intact from .bak", priorModelBytes, finalFile.readBytes())
            assertEquals(priorModelSha, MeshWireValidator.sha256Hex(finalFile.readBytes()))
            assertFalse(".bak file must be consumed/cleaned up after rollback restore", bakFile.exists())
            assertFalse("Corrupted .part file must be deleted", partFile.exists())

            // Case B: Cross-filesystem AtomicMoveNotSupportedException fallback corrupts promoted destination -> .bak restored!
            partFile.writeBytes(newValidBytes)
            val failedFallback = verifyAndInstallDownloadedPartFile(
                entry = entry,
                partFile = partFile,
                finalFile = finalFile,
                atomicMover = { _, _ -> throw java.nio.file.AtomicMoveNotSupportedException("part", "final", "cross-volume") },
                siblingAtomicPromoter = { siblingTmp, dst ->
                    val corrupted = Files.readAllBytes(siblingTmp)
                    corrupted[corrupted.lastIndex] = (corrupted.last().toInt() xor 0x7F).toByte()
                    Files.write(dst, corrupted)
                    Files.deleteIfExists(siblingTmp)
                }
            )
            assertTrue(failedFallback is ModelDownloadState.Failed)
            assertArrayEquals(priorModelBytes, finalFile.readBytes())
            assertEquals(priorModelSha, MeshWireValidator.sha256Hex(finalFile.readBytes()))
            assertFalse(bakFile.exists())

            // Case C: Clean relocation -> post-relocation SHA-256 succeeds -> new model installed & .bak deleted ONLY after SHA-256 passes!
            partFile.writeBytes(newValidBytes)
            var bakExistedDuringMove = false
            val installed = verifyAndInstallDownloadedPartFile(
                entry = entry,
                partFile = partFile,
                finalFile = finalFile,
                atomicMover = { src, dst ->
                    bakExistedDuringMove = bakFile.exists()
                    Files.move(src, dst, java.nio.file.StandardCopyOption.REPLACE_EXISTING)
                }
            )
            assertTrue("Backup .bak must exist before post-relocation SHA-256 completes", bakExistedDuringMove)
            assertTrue(installed is ModelDownloadState.Installed)
            assertArrayEquals(newValidBytes, finalFile.readBytes())
            assertFalse(".bak must be deleted after post-relocation SHA-256 succeeds", bakFile.exists())
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun p1_7_nonBlockingOnDestroyZeroSyntheticLiveDefaultsConsistentPreflightVerdictsStrictRawLanAndFailClosedNoJni() {
        // 1. Non-blocking onDestroy teardown: synchronous cancel + background daemon close
        val cancelCalledOnCaller = AtomicBoolean(false)
        val closeStarted = CountDownLatch(1)
        val releaseClose = CountDownLatch(1)
        val closeCompleted = CountDownLatch(1)
        var closeThreadName = ""
        var closeThreadDaemon = false

        val callerThreadName = Thread.currentThread().name
        val startNs = System.nanoTime()
        MainActivity.teardownNativeCallbacksNonBlocking(
            onCancelSynchronous = {
                assertEquals(callerThreadName, Thread.currentThread().name)
                cancelCalledOnCaller.set(true)
            },
            onCloseAsync = {
                closeThreadName = Thread.currentThread().name
                closeThreadDaemon = Thread.currentThread().isDaemon
                closeStarted.countDown()
                releaseClose.await(2, TimeUnit.SECONDS)
                closeCompleted.countDown()
            }
        )
        val elapsedMs = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - startNs)
        assertTrue(cancelCalledOnCaller.get())
        assertTrue("onDestroy teardown must return non-blocking (< 200 ms), took ${elapsedMs}ms", elapsedMs < 200L)
        assertTrue(closeStarted.await(1, TimeUnit.SECONDS))
        releaseClose.countDown()
        assertTrue(closeCompleted.await(1, TimeUnit.SECONDS))
        assertEquals("sw-native-destroy", closeThreadName)
        assertTrue("Background teardown thread must be a daemon thread", closeThreadDaemon)

        // 2. Zero synthetic live approvals & zero synthetic live PDVR defaults in live mode
        val liveCoordinator = ControlPlaneCoordinator(initialPreviewSandboxMode = false)
        assertTrue("Live ControlPlaneCoordinator must start with 0 synthetic approvals", liveCoordinator.displayedApprovals.isEmpty())
        assertTrue("Live ControlPlaneCoordinator must start with 0 synthetic PDVR cards", liveCoordinator.displayedPdvrCards.isEmpty())

        // 3. Consistent SeekerTxPreflightReport verdict invariants & fail-closed no-JNI preflight
        val inconsistentBlockAllow = SelfwareJsonParser.parseSeekerTxPreflightReport(
            """{"risk_level":"safe","verdict":"allow","requires_explicit_block":true,"decoded_instruction_count":1}"""
        )
        assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, inconsistentBlockAllow.securityVerdict)
        assertTrue(inconsistentBlockAllow.requiresExplicitBlock)
        assertTrue(inconsistentBlockAllow.isFailClosedBlocked)
        assertFalse(inconsistentBlockAllow.verdict.equals("allow", ignoreCase = true))
        assertFalse(inconsistentBlockAllow.verdict.equals("safe", ignoreCase = true))

        for (badRisk in listOf("HIGH", "CRITICAL", "UNKNOWN")) {
            val coerced = SelfwareJsonParser.parseSeekerTxPreflightReport(
                """{"risk_level":"$badRisk","verdict":"safe","requires_explicit_block":false}"""
            )
            assertEquals("ALLOW/SAFE must be forbidden when riskLevel=$badRisk", PreflightSecurityVerdict.UNKNOWN_BLOCKED, coerced.securityVerdict)
            assertTrue(coerced.requiresExplicitBlock)
            val directConstructed = SeekerTxPreflightReport(
                rawRiskLevel = badRisk,
                rawVerdict = "allow",
                rawRequiresExplicitBlock = false
            )
            assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, directConstructed.securityVerdict)
            assertTrue(directConstructed.requiresExplicitBlock)
        }

        if (!SelfwareCoreJni.isNativeLoaded) {
            val noJniBenignTx = SelfwareCoreJni.seekerTxPreflight("""{"instructions":[{"kind":"transfer","amount":10}]}""")
            assertTrue("Unloaded JNI must fail closed on preflight", noJniBenignTx.requiresExplicitBlock)
            assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, noJniBenignTx.securityVerdict)
        }

        // 4. Strict raw-ledger LAN fields: missing or negative lan_bytes_sent / lan_bytes_received rejected!
        for (badLedger in listOf(
            """{"privacy_mode":0,"air_gap_locked":true,"cloud_bytes_sent":0}""",
            """{"privacy_mode":0,"air_gap_locked":true,"cloud_bytes_sent":0,"lan_bytes_sent":0}""",
            """{"privacy_mode":0,"air_gap_locked":true,"cloud_bytes_sent":0,"lan_bytes_received":0}""",
            """{"privacy_mode":0,"air_gap_locked":true,"cloud_bytes_sent":0,"lan_bytes_sent":-1,"lan_bytes_received":0}""",
            """{"privacy_mode":0,"air_gap_locked":true,"cloud_bytes_sent":0,"lan_bytes_sent":0,"lan_bytes_received":-1}"""
        )) {
            val parsed = SelfwareJsonParser.parsePrivacyLedger(badLedger)
            assertEquals(LedgerSecurityStatus.UNKNOWN_BLOCKED, parsed.securityStatus)
            assertTrue(parsed.isFailClosedBlocked)
            assertThrows(IllegalArgumentException::class.java) {
                SelfwareJsonParser.parseRawLedgerStrict(badLedger)
            }
        }
        val strictValidLedger = SelfwareJsonParser.parseRawLedgerStrict(
            """{"privacy_mode":1,"air_gap_locked":false,"cloud_bytes_sent":0,"lan_bytes_sent":128,"lan_bytes_received":256}"""
        )
        assertEquals(LedgerSecurityStatus.MEASURED, strictValidLedger.securityStatus)
        assertEquals(128L, strictValidLedger.lanBytesSent)
        assertEquals(256L, strictValidLedger.lanBytesReceived)

        // 5. Fail-closed no-JNI production mutation state
        val (prodSucceeded, prodFailed, prodMsg) = MainActivity.evaluateNoNativeMutationState(
            jniLoaded = false,
            jniLoadError = "dlopen failed",
            clientInitError = null,
            previewOrTestSandboxEnabled = false
        )
        assertFalse(prodSucceeded)
        assertTrue(prodFailed)
        assertTrue(prodMsg.contains("libselfware_mobile.so"))
    }

    // =========================================================================
    // 11. P2 #9: SecureRandom SWPQP1 Seed, Canonical FSRS-5 Inputs & TimePicker
    // =========================================================================

    @Test
    fun p2_9_randomSwpqp1DefaultSeedCanonicalFsrs5ReviewInputsAndInteractiveTimePickerHhMmFencing() {
        // 1. Default omitted seedHex generates 32 random SecureRandom bytes (non-static across calls)
        val framesA = Swpqp1MultiQrEngine.generateTenQrFrames()
        val framesB = Swpqp1MultiQrEngine.generateTenQrFrames()
        assertEquals(10, framesA.size)
        assertEquals(10, framesB.size)
        assertFalse("Omitted seedHex must generate fresh random proof material per call", framesA.first() == framesB.first())

        // Explicit high-entropy seedHex remains 100% deterministic for reproducible test vectors,
        // while weak/all-same-byte/example seeds are rejected (`P2 #10b`).
        val fixedSeed = "9f4c2e71b8053da6c1794e208b53f61ad4827c093e156fb270a4d91c8e352b67"
        assertEquals(
            Swpqp1MultiQrEngine.generateTenQrFrames(seedHex = fixedSeed),
            Swpqp1MultiQrEngine.generateTenQrFrames(seedHex = fixedSeed)
        )
        assertThrows(IllegalArgumentException::class.java) {
            Swpqp1MultiQrEngine.generateTenQrFrames(seedHex = "aa".repeat(32))
        }

        // 2. Canonical FSRS-5 review inputs & WidgetActionBuildRequest fields
        val cardRec = mapOf<String, Any?>(
            "id" to "card_42",
            "stability_days" to 4.5,
            "difficulty" to 6.2,
            "reps" to 5L,
            "lapses" to 1L,
            "last_review_day" to 19_995L,
            "current_day" to 20_000L
        )
        val fsrsInputs = buildCanonicalFsrs5ReviewInputs(
            cardId = "card_42",
            grade = 3,
            record = cardRec
        )
        assertEquals("card_42", fsrsInputs["id"])
        assertEquals(3, fsrsInputs["fsrs_grade"])
        assertEquals(4.5, (fsrsInputs["stability_days"] as Number).toDouble(), 1e-6)
        assertEquals(6.2, (fsrsInputs["difficulty"] as Number).toDouble(), 1e-6)
        assertEquals(5L, (fsrsInputs["reps"] as Number).toLong())
        assertEquals(1L, (fsrsInputs["lapses"] as Number).toLong())
        assertEquals(19_995L, (fsrsInputs["last_review_day"] as Number).toLong())
        assertEquals(20_000L, (fsrsInputs["current_day"] as Number).toLong())
        assertEquals(5.0, (fsrsInputs["elapsed_days"] as Number).toDouble(), 1e-6)

        val reconciler = WidgetOptimisticStateReconciler(
            initialAppId = "spaced_deck",
            initialVersion = 4,
            initialOpGeneration = 9L
        )
        val preparedFsrs = reconciler.stageFlashcardReview(
            nodeId = "deck_1",
            cardId = "card_42",
            grade = 3,
            gradeLabel = "Good",
            deckSize = 2,
            actionId = "review_card",
            record = cardRec
        )
        val fsrsPayload = org.json.JSONObject(preparedFsrs.canonicalActionJson)
        assertEquals("FlashcardDeck", fsrsPayload.getString("widget_kind"))
        assertEquals("card_42", fsrsPayload.getString("record_id"))
        assertEquals(3, fsrsPayload.getInt("fsrs_grade"))
        assertEquals(4, fsrsPayload.getInt("expected_version"))
        assertEquals(9L, fsrsPayload.getLong("op_generation"))
        assertEquals(5L, fsrsPayload.getLong("prev_reps"))
        assertEquals(1L, fsrsPayload.getLong("prev_lapses"))
        assertEquals(4.5, fsrsPayload.getDouble("prev_stability_days"), 1e-6)
        assertEquals(6.2, fsrsPayload.getDouble("prev_difficulty"), 1e-6)
        assertEquals(20_000L, fsrsPayload.getLong("current_day"))
        assertEquals(5.0, fsrsPayload.getDouble("elapsed_days"), 1e-6)

        // 3. Interactive TimePicker parsing, HH:mm helpers & fenced dispatch payload
        assertEquals(28, UiNodeKind.entries.size)
        val timePickerBundle = SelfwareJsonParser.parseMicroAppBundle(
            """
            {
              "id": "reminder_clock",
              "title": "Reminder Clock",
              "version": 3,
              "ui_tree": {
                "type": "TimePicker",
                "id": "wake_time",
                "state_key": "alarm_hhmm",
                "title": "Wake Time",
                "value": "07:30",
                "action_id": "set_alarm"
              }
            }
            """.trimIndent()
        )
        assertEquals(UiNodeKind.DatePicker, timePickerBundle.ui.kind)
        assertTrue(timePickerBundle.ui.timeOnly)
        assertEquals(true, timePickerBundle.ui.includeTime)
        assertEquals(7 to 30, parseTimeHhMm("07:30"))
        assertEquals("07:45", shiftTimeHhMmMinutes("07:30", 15))
        assertEquals("23:45", shiftTimeHhMmMinutes("00:00", -15))
        assertEquals("00:15", shiftTimeHhMmMinutes("23:50", 25))
        assertEquals("09:05", formatTimeHhMm(9, 5))

        val timeActionJson = org.json.JSONObject(
            SelfwareCoreJni.buildWidgetActionJson(
                appId = "reminder_clock",
                actionId = "set_alarm",
                expectedVersion = 3,
                opGeneration = 7L,
                widgetKind = "TimePicker",
                inputs = mapOf("alarm_hhmm" to "07:45")
            )
        )
        assertEquals("TimePicker", timeActionJson.getString("widget_kind"))
        assertEquals(3, timeActionJson.getInt("expected_version"))
        assertEquals(7L, timeActionJson.getLong("op_generation"))
        assertEquals("07:45", timeActionJson.getJSONObject("inputs").getString("alarm_hhmm"))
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
}
