package design.selfware.substrate

import android.Manifest
import android.app.job.JobScheduler
import android.content.pm.ApplicationInfo
import android.security.keystore.KeyProperties
import design.selfware.substrate.bridge.AirGapHeaderStatusKind
import design.selfware.substrate.bridge.AirGapLockWindowTrafficTracker
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.AndroidJobSchedulerWorkDriver
import design.selfware.substrate.bridge.DeviceCompatibilityMetrics
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.InputOrigin
import design.selfware.substrate.bridge.LegibleCoachStripState
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.NativeInitFailureCause
import design.selfware.substrate.bridge.NativeOperationController
import design.selfware.substrate.bridge.NativeOperationKind
import design.selfware.substrate.bridge.NativeOperationPhase
import design.selfware.substrate.bridge.ReservedNativeOperation
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.SocialAirlockBridge
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.SpokenReplyPolicy
import design.selfware.substrate.bridge.VerifiedPanicWipeBiometricAuth
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.AndroidBiometricGateManager
import design.selfware.substrate.ui.AsyncRollbackOutcome
import design.selfware.substrate.ui.AutomationDataflowStudioState
import design.selfware.substrate.ui.CustomizeAppRollbackStateMachine
import design.selfware.substrate.ui.DefaultAndroidModelCohort
import design.selfware.substrate.ui.EndpointEnablementEvaluator
import design.selfware.substrate.ui.EndpointEnablementStudioState
import design.selfware.substrate.ui.FirstBreathOnboardingState
import design.selfware.substrate.ui.FirstBreathOnboardingStep
import design.selfware.substrate.ui.FirstBreathStepOutcome
import design.selfware.substrate.ui.FirstBreathVerifiedReceipts
import design.selfware.substrate.ui.LocalStackHealthStatus
import design.selfware.substrate.ui.ModelDownloadPreflightSpec
import design.selfware.substrate.ui.PartDownloadMetaStore
import design.selfware.substrate.ui.WidgetOptimisticStateReconciler
import design.selfware.substrate.ui.sanitizePairedDesktopEndpointOrNull
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.net.InetAddress
import java.nio.file.Files
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

class Pass2TrackCBlindspotsAndAddendumUnitTest {

    // -------------------------------------------------------------------------
    // 1. P0 #1: Unified NativeOperationController & Terminal Cancel Quiescence
    // -------------------------------------------------------------------------

    @Test
    fun p0_1_nativeOperationControllerExposesOpIdImmediatelyAndHoldsCancellingUntilWorkerReceipt() {
        val controller = NativeOperationController()
        assertEquals(NativeOperationPhase.IDLE, controller.currentState.phase)
        assertEquals(0L, controller.currentState.activeOpId)

        val local = controller.beginOperation(
            kind = NativeOperationKind.VOICE_COMMAND,
            promptSummary = "Become an offline habit tracker"
        )
        assertTrue("Immediate opId must be >= 1", local.opId >= 1L)
        assertEquals(NativeOperationPhase.RUNNING, controller.currentState.phase)
        assertEquals(local.opId, controller.currentState.activeOpId)

        val (upgradedOpId, wasPreCancelled) = controller.upgradeToNativeReservation(
            localOpId = local.opId,
            nativeReserved = ReservedNativeOperation(
                opId = 42L,
                opGeneration = 7L,
                kind = NativeOperationKind.VOICE_COMMAND
            )
        )
        assertFalse(wasPreCancelled)
        assertEquals(42L, upgradedOpId)
        assertEquals(42L, controller.currentState.activeOpId)
        assertEquals(7L, controller.currentState.coreOpGeneration)

        val voiceStopped = AtomicBoolean(false)
        var announcedText: String? = null
        val cancelledNativeOp = AtomicLong(-1L)
        val ioCancelLatch = CountDownLatch(1)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)

        val requestedId = controller.requestCancel(
            scope = scope,
            ioDispatcher = Dispatchers.IO,
            stopVoiceImmediately = { voiceStopped.set(true) },
            onTalkBackAnnounce = { msg -> announcedText = msg }
        ) { opId ->
            cancelledNativeOp.set(opId)
            ioCancelLatch.countDown()
            0
        }

        assertEquals(42L, requestedId)
        assertTrue(voiceStopped.get())
        assertEquals("Cancelling… (op #42)", announcedText)
        assertTrue("Native cancel must run on IO", ioCancelLatch.await(3, TimeUnit.SECONDS))
        assertEquals(42L, cancelledNativeOp.get())

        // Must stay in CANCELLING until worker confirms terminal receipt (no premature dismissal!)
        assertTrue(controller.currentState.isCancelling)
        assertEquals(NativeOperationPhase.CANCELLING, controller.currentState.phase)
        assertTrue(controller.isCancellationRequested(42L))

        // Post-cancel completeNormally MUST be rejected (`false`) so cancelled workers cannot mutate state!
        assertFalse(controller.completeNormally(opId = 42L, updatedCoreOpGeneration = 8L))
        assertTrue(controller.currentState.isCancelling)

        // Worker delivers terminal cancellation receipt confirming vault unmodified
        val receipt = controller.completeCancelledFromWorker(
            opId = 42L,
            postCancelOpGeneration = 8L,
            vaultUnmodified = true
        )
        assertTrue(receipt.vaultUnmodified)
        assertTrue(receipt.cancelledCleanly)
        assertEquals(42L, receipt.opId)
        assertEquals(8L, receipt.postCancelOpGeneration)
        assertEquals(NativeOperationPhase.IDLE, controller.currentState.phase)
        assertEquals(0L, controller.currentState.activeOpId)
        assertEquals(receipt, controller.currentState.lastTerminalCancelReceipt)
    }

    // -------------------------------------------------------------------------
    // 2. P0 #2: Separate Client Operation IDs (`1, 2, 3`) from Core `opGeneration`
    // -------------------------------------------------------------------------

    @Test
    fun p0_2_sequentialWidgetTapsSucceedAtCoreOpGen1WhilePreCancelEnvelopeIsRejectedAfterCancel() {
        val tmpDir = Files.createTempDirectory("sw_pass2_opgen").toFile()
        try {
            val dispatchedPayloads = mutableListOf<JSONObject>()
            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tmpDir, "models"),
                vaultDir = File(tmpDir, "vault"),
                syntheticTestHandle = 991122L,
                nativePairLanNodeSpy = { _, _ -> null }
            )
            client.nativeCancelOperationOverride = { _, _ -> 0 }
            client.nativeDispatchActionOverride = { _, appId, actionPayloadJson ->
                val payload = JSONObject(actionPayloadJson)
                val reqOpGen = payload.optLong("op_generation", -1L)
                val liveCoreGen = client.currentRuntimeOpGeneration
                if (reqOpGen != liveCoreGen) {
                    JSONObject()
                        .put("ok", false)
                        .put("app_id", appId)
                        .put("error", "stale_op_generation: $reqOpGen != $liveCoreGen")
                        .toString()
                } else {
                    dispatchedPayloads += payload
                    JSONObject()
                        .put("ok", true)
                        .put("app_id", appId)
                        .put("op_generation", liveCoreGen)
                        .put("client_op_id", payload.optLong("client_op_id", 0L))
                        .put(
                            "rendered_state",
                            JSONObject()
                                .put("app_id", appId)
                                .put("version", 1)
                                .put("accent_hex", "#38BDF8")
                        )
                        .toString()
                }
            }

            assertEquals(1L, client.currentRuntimeOpGeneration)

            val reconciler = WidgetOptimisticStateReconciler(
                initialAppId = "focus_app",
                initialVersion = 1,
                initialOpGeneration = client.currentRuntimeOpGeneration
            )

            // (a) Three sequential widget taps (`clientOpId = 1, 2, 3`) succeed cleanly while `coreOpGeneration == 1`!
            for (expectedClientOpId in 1L..3L) {
                val key = "step_$expectedClientOpId"
                val prepared = reconciler.stageToggleChange(
                    stateKey = key,
                    previousChecked = false,
                    nextChecked = true,
                    actionId = "toggle_step_$expectedClientOpId"
                )
                assertEquals(1L, prepared.fence.opGeneration)
                assertEquals(expectedClientOpId, prepared.fence.clientOpId)
                assertEquals(true, reconciler.toggleOverride(key))

                val result = client.dispatchFencedWidgetAction(
                    fence = prepared.fence,
                    actionId = "toggle_step_$expectedClientOpId",
                    widgetKind = "Toggle",
                    inputs = mapOf(key to true)
                )
                assertTrue("Sequential tap #$expectedClientOpId must succeed", result.ok)
                assertEquals(1L, client.currentRuntimeOpGeneration)

                val committed = reconciler.reconcileCompletion(
                    dispatchToken = prepared.dispatchToken,
                    dispatchSucceeded = result.ok,
                    completedOpGeneration = client.currentRuntimeOpGeneration,
                    completedAppId = "focus_app",
                    completedVersion = 1
                )
                assertTrue("Sequential tap #$expectedClientOpId must commit cleanly", committed)
                assertEquals(true, reconciler.toggleOverride(key))
            }
            assertEquals(listOf(1L, 2L, 3L), dispatchedPayloads.map { it.getLong("client_op_id") })
            assertEquals(listOf(1L, 1L, 1L), dispatchedPayloads.map { it.getLong("op_generation") })

            // (b) Prepare a widget envelope BEFORE `cancelOperation` (bundle.version == 1 unchanged),
            // then invoke `cancelOperation` (advancing coreOpGeneration 1 -> 2), and prove it is REJECTED!
            val preCancelPrepared = reconciler.stageToggleChange(
                stateKey = "stale_after_cancel",
                previousChecked = false,
                nextChecked = true,
                actionId = "stale_tap"
            )
            assertEquals(1L, preCancelPrepared.fence.opGeneration)
            assertEquals(4L, preCancelPrepared.fence.clientOpId)
            assertEquals(true, reconciler.toggleOverride("stale_after_cancel"))

            assertEquals(0, client.cancelOperation(0L))
            assertEquals(2L, client.currentRuntimeOpGeneration)

            val payloadCountBeforeStale = dispatchedPayloads.size
            assertThrows(IllegalStateException::class.java) {
                client.dispatchFencedWidgetAction(
                    fence = preCancelPrepared.fence,
                    actionId = "stale_tap",
                    widgetKind = "Toggle",
                    inputs = mapOf("stale_after_cancel" to true)
                )
            }
            assertEquals("Stale pre-cancel widget action must never mutate state", payloadCountBeforeStale, dispatchedPayloads.size)

            val committedAfterCancel = reconciler.reconcileCompletion(
                dispatchToken = preCancelPrepared.dispatchToken,
                dispatchSucceeded = false,
                completedOpGeneration = client.currentRuntimeOpGeneration,
                completedAppId = "focus_app",
                completedVersion = 1
            )
            assertFalse(committedAfterCancel)
            assertNull(reconciler.toggleOverride("stale_after_cancel"))
        } finally {
            tmpDir.deleteRecursively()
        }
    }

    // -------------------------------------------------------------------------
    // 3. P0 #3: Async Rollback State Machine, Endpoint Enablement Honesty & Unmeasured Defaults
    // -------------------------------------------------------------------------

    @Test
    fun p0_3_customizeAppRollbackWaitsForAsyncCompletionAndBlocksDuplicateClicks() {
        val machine = CustomizeAppRollbackStateMachine(targetPrevVersion = 2)
        assertFalse(machine.isRollingBack)
        assertNull(machine.statusMessage)

        // First click enters rolling-back state WITHOUT claiming "Rolled back cleanly..." prematurely!
        assertTrue(machine.beginRollback())
        assertTrue(machine.isRollingBack)
        assertEquals("Rolling back to v2…", machine.statusMessage)
        assertFalse(machine.statusMessage!!.contains("Rolled back cleanly"))

        // Duplicate click while in flight is ignored
        assertFalse(machine.beginRollback())
        assertEquals(1, machine.rollbackInvocationCount)

        // Completion callback confirms async success -> now renders verified restored version
        machine.completeRollback(AsyncRollbackOutcome(ok = true, restoredVersion = 2))
        assertFalse(machine.isRollingBack)
        assertFalse(machine.statusIsError)
        assertEquals("Rolled back cleanly to v2 (100% records preserved)", machine.statusMessage)

        // Failure path surfaces actual error with statusIsError == true
        assertTrue(machine.beginRollback())
        machine.completeRollback(AsyncRollbackOutcome(ok = false, errorMessage = "Snapshot v2 checksum mismatch"))
        assertFalse(machine.isRollingBack)
        assertTrue(machine.statusIsError)
        assertEquals("Snapshot v2 checksum mismatch", machine.statusMessage)
    }

    @Test
    fun p0_3_endpointEnablementDefaultsToNonSandboxUnmeasuredAndPersistsRealTomlOnIo() = runBlocking {
        val prodState = EndpointEnablementStudioState()
        assertFalse("Production default must NOT be preview sandbox", prodState.isPreviewSandbox)
        assertEquals(LocalStackHealthStatus.PLAN_READY, prodState.stackHealthStatus)
        assertEquals("PLAN READY · UNMEASURED", prodState.routingStatusBadgeLabel)

        // Without a real loopback /health HTTP 200 probe + persisted config, spawnLocalStack NEVER fabricates HEALTH_READY
        val unprobedSpawn = EndpointEnablementEvaluator.spawnLocalStack(
            current = prodState,
            loopbackHealthProbe = { _, _ -> false }
        )
        assertNotNull(unprobedSpawn)
        assertFalse(unprobedSpawn.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY)

        // Persisted TOML write + rollback snapshot verification on Dispatchers.IO
        val tmpConfigDir = Files.createTempDirectory("sw_pass2_toml").toFile()
        try {
            val persisted = EndpointEnablementEvaluator.registerTomlProfilePersistedIo(
                current = prodState,
                baseFilesDir = tmpConfigDir
            )
            assertTrue(persisted.configUndoStack.isNotEmpty())
            assertNotNull(persisted.persistedTomlConfigPath)
            val tomlFile = File(persisted.persistedTomlConfigPath!!)
            assertTrue(tomlFile.isFile && tomlFile.readText().contains("endpoint"))

            // With BOTH persisted config receipt AND verified loopback /health HTTP 200, embedded Rust transitions HEALTH_READY
            val verifiedReady = EndpointEnablementEvaluator.spawnLocalStack(
                current = persisted,
                loopbackHealthProbe = { _, _ -> true }
            )
            assertEquals(LocalStackHealthStatus.HEALTH_READY, verifiedReady.stackHealthStatus)

            // Simulated demo behavior is strictly isolated in explicit previewSandbox()
            val sandbox = EndpointEnablementStudioState.previewSandbox()
            assertTrue(sandbox.isPreviewSandbox)
        } finally {
            tmpConfigDir.deleteRecursively()
        }

        // Unmeasured thermal defaults
        val unmeasuredMetrics = DeviceCompatibilityMetrics(
            platform = "android",
            totalRamMb = 0L,
            availableRamMb = 0L,
            freeStorageMb = 0L
        )
        assertEquals("Unmeasured", unmeasuredMetrics.thermalState)
        assertEquals("Unmeasured", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("unknown"))
        assertEquals("Unmeasured", AndroidPeripheralBridge.normalizeAndroidThermalToRustState(""))
        assertEquals("nominal", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("none"))
    }

    // -------------------------------------------------------------------------
    // 4. P0 #4 + Concurrent #7: Lock-Window TrafficStats Delta, uidTxBytes > 0 Non-Green & Scoped Consent
    // -------------------------------------------------------------------------

    @Test
    fun p0_4_and_concurrent7_lockWindowTrafficDeltaWithholdsGreenOnPositiveUidTxOrUnmeasured() {
        var simulatedOsUidTx = -1L
        val tracker = AirGapLockWindowTrafficTracker(initialHardLock = true) { simulatedOsUidTx }

        // 1. OS TrafficStats unsupported (< 0) -> UNMEASURED, never green
        val unmeasuredEval = tracker.evaluate(
            airGapHardLock = true,
            ledgerMeasured = true,
            ledgerLanBytesSent = 0L,
            ledgerCloudBytesSent = 0L,
            activeTransfers = 0
        )
        assertEquals(AirGapHeaderStatusKind.UNMEASURED, unmeasuredEval.statusKind)
        assertFalse(unmeasuredEval.isGreenZeroEgressVerified)
        assertTrue(unmeasuredEval.headerBadgeText.contains("UNMEASURED"))

        // 2. Concurrent #7: `uidTxBytes > 0` (e.g. 8192 B from prior process activity) MUST NOT show green `AIR-GAP 0 B OK`!
        simulatedOsUidTx = 8192L
        tracker.enterLockWindow()
        val priorTxEval = tracker.evaluate(
            airGapHardLock = true,
            ledgerMeasured = true,
            ledgerLanBytesSent = 0L,
            ledgerCloudBytesSent = 0L,
            activeTransfers = 0
        )
        assertEquals(AirGapHeaderStatusKind.LOCKED_WITH_PRIOR_PROCESS_TX, priorTxEval.statusKind)
        assertFalse("uidTxBytes > 0 must NEVER render green AIR-GAP 0 B OK", priorTxEval.isGreenZeroEgressVerified)
        assertFalse(priorTxEval.headerBadgeText.contains("AIR-GAP 0 B OK"))

        // 3. Positive delta inside the active lock window -> VIOLATION_OR_DRAINING
        simulatedOsUidTx = 8192L + 512L
        val violationEval = tracker.evaluate(
            airGapHardLock = true,
            ledgerMeasured = true,
            ledgerLanBytesSent = 0L,
            ledgerCloudBytesSent = 0L,
            activeTransfers = 0
        )
        assertEquals(AirGapHeaderStatusKind.VIOLATION_OR_DRAINING, violationEval.statusKind)
        assertEquals(512L, violationEval.windowDeltaTx)
        assertFalse(violationEval.isGreenZeroEgressVerified)
        assertTrue(violationEval.headerBadgeText.contains("VIOLATION / DRAINING"))

        // 4. Clean 0 B baseline + 0 B live + 0 B LAN + 0 B Cloud + ledgerMeasured + 0 active transfers -> green VERIFIED_ZERO
        simulatedOsUidTx = 0L
        tracker.enterLockWindow()
        val zeroEval = tracker.evaluate(
            airGapHardLock = true,
            ledgerMeasured = true,
            ledgerLanBytesSent = 0L,
            ledgerCloudBytesSent = 0L,
            activeTransfers = 0
        )
        assertEquals(AirGapHeaderStatusKind.VERIFIED_ZERO, zeroEval.statusKind)
        assertTrue(zeroEval.isGreenZeroEgressVerified)
        assertTrue(zeroEval.headerBadgeText.startsWith("AIR-GAP 0 B OK"))
    }

    @Test
    fun p0_4_enablingLanPairingDoesNotUnlockPublicWanModelDownloads() {
        val policy = AirGapTransferPolicyController(initialHardLocked = true)
        val net = AirGapNetworkController(initiallyHardLocked = true)

        // Enable Private LAN Pairing ONLY (without public model download consent)
        policy.setScopedTransferConsent(
            hardLock = false,
            allowPrivateLan = true,
            allowPublicDownloads = false
        )
        net.setScopedNetworkConsent(
            hardLocked = false,
            allowPublicDownloads = false
        )

        assertTrue(policy.canAuthorize("lan_mesh_pair", "https://192.168.1.42:8443/api/mesh/pair"))
        assertFalse(
            "Private LAN pairing MUST NOT auto-unlock public WAN model downloads",
            policy.canAuthorize("model_download", "https://huggingface.co/model.gguf")
        )
        assertFalse(
            "Private LAN pairing MUST NOT auto-unlock Social Airlock WAN pulls",
            policy.canAuthorize("social_airlock_pull", "https://example.com/feed.xml")
        )
        assertFalse(net.isVerifiedDownloadWindowUnlocked)

        // Explicit public download consent unlocks model downloads cleanly
        policy.setScopedTransferConsent(
            hardLock = false,
            allowPrivateLan = true,
            allowPublicDownloads = true
        )
        net.setScopedNetworkConsent(
            hardLocked = false,
            allowPublicDownloads = true
        )
        assertTrue(policy.canAuthorize("model_download", "https://huggingface.co/model.gguf"))
        assertTrue(net.isVerifiedDownloadWindowUnlocked)
    }

    // -------------------------------------------------------------------------
    // 5. P1: Resumable `.part` + `.part.meta.json`, Preflight Card, Coach Strip (`<= 4`) & Silent Typed A11y
    // -------------------------------------------------------------------------

    @Test
    fun p1_partDownloadMetaStorePersistsPauseAcrossRecreationAndPreflightChecksStorageAndBak() {
        val modelsDir = Files.createTempDirectory("sw_pass2_models").toFile()
        try {
            val entry = DefaultAndroidModelCohort.first()
            val partFile = PartDownloadMetaStore.partFileFor(modelsDir, entry)
            val partialBytes = ByteArray(4096) { 0x47 }
            partFile.writeBytes(partialBytes)
            PartDownloadMetaStore.writeMetadata(
                modelsDir = modelsDir,
                entry = entry,
                downloadedBytes = partialBytes.size.toLong(),
                paused = true
            )

            // Simulate process/Activity recreation inspecting modelsDir
            val recovered = PartDownloadMetaStore.inspectResumablePausedState(modelsDir, entry)
            assertNotNull("Paused download must recover across recreation", recovered)
            assertEquals(partialBytes.size.toLong(), recovered!!.downloadedBytes)

            // Existing verified `.bak` model is detected by preflight spec
            val bakFile = File(modelsDir, "${entry.filename}.bak").apply { writeBytes(ByteArray(128) { 1 }) }
            val insufficientSpec = ModelDownloadPreflightSpec.build(
                title = entry.displayName,
                entries = listOf(entry),
                modelsDir = modelsDir,
                freeStorageMb = 1L,
                networkTransportLabel = "Wi-Fi (Unmetered)"
            )
            assertFalse("1 MiB free storage must fail preflight headroom gate", insufficientSpec.hasEnoughStorage)
            assertTrue(insufficientSpec.preservedBackupFiles.any { it.startsWith(bakFile.name) })

            // Cancel cleans `.part` and `.part.meta.json` while preserving `.bak`
            PartDownloadMetaStore.cancelAndDeletePart(modelsDir, entry)
            assertFalse(partFile.exists())
            assertFalse(PartDownloadMetaStore.metaFileFor(modelsDir, entry).exists())
            assertTrue("Verified .bak model must remain untouched on download cancel", bakFile.isFile)
        } finally {
            modelsDir.deleteRecursively()
        }
    }

    @Test
    fun p1_legibleCoachStripCapsAtFourPillsAndTypedInputIsSilentByDefault() {
        val coachJson = JSONObject().apply {
            val arr = JSONArray()
            for (i in 1..6) {
                arr.put(
                    JSONObject()
                        .put("action_id", "act_$i")
                        .put("label", "Step $i")
                        .put("prompt", "Run step $i")
                        .put("cost", "0 tok · Local")
                        .put("privacy_impact", "0 B Cloud")
                )
            }
            put("next_actions", arr)
            put(
                "pending_proposals",
                JSONArray().put(
                    JSONObject()
                        .put("proposal_id", "prop_1")
                        .put("title", "Create Habit Vault")
                        .put("summary", "Persist local checklist")
                        .put("status", "authorization_pending")
                )
            )
        }
        val state = LegibleCoachStripState.fromCoachStateJson(coachJson, dismissedIds = setOf("act_2"))
        assertEquals(LegibleCoachStripState.MAX_VISIBLE_PILLS, state.visiblePills.size)
        assertEquals(listOf("act_1", "act_3", "act_4", "act_5"), state.visiblePills.map { it.id })
        assertEquals(1, state.pendingProposals.size)
        assertEquals("prop_1", state.pendingProposals.first().proposalId)

        // Silent Typed A11y policy
        assertFalse(
            "Typed input must be silent by default",
            SpokenReplyPolicy.shouldSpeakReply(
                origin = InputOrigin.TYPED_OR_TOUCH,
                explicitSpokenRepliesForTypedInput = false,
                ttsMuted = false
            )
        )
        assertTrue(
            "Voice PTT speaks replies when TTS is unmuted",
            SpokenReplyPolicy.shouldSpeakReply(
                origin = InputOrigin.VOICE_PTT,
                explicitSpokenRepliesForTypedInput = false,
                ttsMuted = false
            )
        )
        assertTrue(
            "Explicit user toggle enables spoken replies for typed input",
            SpokenReplyPolicy.shouldSpeakReply(
                origin = InputOrigin.TYPED_OR_TOUCH,
                explicitSpokenRepliesForTypedInput = true,
                ttsMuted = false
            )
        )
        assertFalse(
            "Muted TTS never speaks",
            SpokenReplyPolicy.shouldSpeakReply(
                origin = InputOrigin.VOICE_PTT,
                explicitSpokenRepliesForTypedInput = true,
                ttsMuted = true
            )
        )
    }

    // -------------------------------------------------------------------------
    // 6. Urgent Addendum (`AN-1`, `AN-2`, `AN-4`, `AN-6`, `AN-7`, `AN-9`, Concurrent #14 & #15)
    // -------------------------------------------------------------------------

    @Test
    fun addendum_an1_zeroLanMeshValidatorsAcceptCleartextHttp() {
        val cleartext = "http://192.168.1.50:8443"
        assertThrows(SecurityException::class.java) {
            SovereignLanChannelValidator.validateSyntactic(cleartext)
        }
        assertNull(sanitizePairedDesktopEndpointOrNull(cleartext))
        val pinHex = "a".repeat(64)
        assertThrows(Exception::class.java) {
            DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = "http://192.168.1.50:8443/pair?token=tok123456&pk=$pinHex",
                deviceId = "android-selfware-test"
            )
        }
    }

    @Test
    fun addendum_an2_jobSchedulerClampsFlexChecksResultSuccessAndReportsProductionStatus() {
        val (repeatMs, flexMs) = AndroidJobSchedulerWorkDriver.computeClampedPeriodicTimingMs(
            repeatIntervalMinutes = 15L,
            flexIntervalMinutes = 45L
        )
        assertEquals(15L * 60_000L, repeatMs)
        assertTrue("flexMs ($flexMs) must be clamped <= repeatMs ($repeatMs)", flexMs <= repeatMs)

        AndroidJobSchedulerWorkDriver.verifyScheduleResultOrThrow("sw_sadg_heartbeat", JobScheduler.RESULT_SUCCESS)
        assertThrows(IllegalStateException::class.java) {
            AndroidJobSchedulerWorkDriver.verifyScheduleResultOrThrow("sw_sadg_heartbeat", JobScheduler.RESULT_FAILURE)
        }

        val liveAuto = AutomationDataflowStudioState.productionLiveState(
            osJobSchedulerBound = true,
            osEnqueuedWorkCount = 2,
            encryptedVaultPersisted = true
        )
        assertFalse(liveAuto.isPreviewSandbox)
        assertTrue(liveAuto.osJobSchedulerBound)
        assertTrue(liveAuto.encryptedVaultPersisted)
    }

    @Test
    fun addendum_an4_an6_an7_an9_concurrent14_and_concurrent15_hardeningGates() {
        val tmpDir = Files.createTempDirectory("sw_pass2_addendum").toFile()
        try {
            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tmpDir, "models"),
                vaultDir = File(tmpDir, "vault"),
                syntheticTestHandle = 445566L,
                nativePairLanNodeSpy = { _, _ -> null }
            ).apply {
                requireHardwareBiometricForPanicWipe = true
            }

            // AN-4: Panic-wipe & hardware key shred refuse execution without hardware-verified biometric proof
            assertThrows(SecurityException::class.java) {
                client.wipeAllHealthRecords(biometricAuth = null)
            }
            assertThrows(SecurityException::class.java) {
                client.shredPqIdentity(
                    alsoDeleteHardwareKeys = true,
                    biometricAuth = VerifiedPanicWipeBiometricAuth(
                        challengeSha256Hex = "a".repeat(64),
                        signatureHex = "b".repeat(128),
                        keyPosture = "software"
                    )
                )
            }

            // AN-6: SocialAirlockBridge blocks pull under Hard Lock, cleartext HTTP, or non-global IP
            val lockedPolicy = AirGapTransferPolicyController(initialHardLocked = true)
            assertThrows(SecurityException::class.java) {
                SocialAirlockBridge.enforcePolicyAndTargetOrThrow(
                    url = "https://feed.example.test/rss.xml",
                    policyController = lockedPolicy
                )
            }

            val unlockedDownloadPolicy = AirGapTransferPolicyController(initialHardLocked = false).apply {
                setScopedTransferConsent(hardLock = false, allowPrivateLan = false, allowPublicDownloads = true)
            }
            val unlockedNet = AirGapNetworkController(initiallyHardLocked = false)
            assertThrows(SecurityException::class.java) {
                SocialAirlockBridge.enforcePolicyAndTargetOrThrow(
                    url = "http://feed.example.test/rss.xml",
                    policyController = unlockedDownloadPolicy,
                    networkController = unlockedNet,
                    dnsResolver = { arrayOf(InetAddress.getByAddress(byteArrayOf(93, 184.toByte(), 216.toByte(), 34))) }
                )
            }
            assertThrows(SecurityException::class.java) {
                SocialAirlockBridge.enforcePolicyAndTargetOrThrow(
                    url = "https://feed.example.test/rss.xml",
                    policyController = unlockedDownloadPolicy,
                    networkController = unlockedNet,
                    dnsResolver = { arrayOf(InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 1, 9))) }
                )
            }
        } finally {
            tmpDir.deleteRecursively()
        }

        // AN-7: notifyLifecycleUrgent does not fabricate `|| true`
        assertFalse(
            SelfwareCoreJni.notifyLifecycleUrgent(
                handle = 0L,
                event = MobileLifecycleEvent.MEMORY_WARNING,
                thermalLevel = MobileThermalLevel.CRITICAL
            )
        )

        // AN-9: External route-opening intent extras ignored unless FLAG_DEBUGGABLE
        assertFalse(MainActivity.shouldHonorExternalRouteIntentExtras(0))
        assertTrue(MainActivity.shouldHonorExternalRouteIntentExtras(ApplicationInfo.FLAG_DEBUGGABLE))

        // Concurrent #14: Keystore posture never claims "strongbox" / "strongbox_declared" when probe fails or API < 31
        assertEquals(
            "unmeasured",
            AndroidBiometricGateManager.classifyMeasuredKeySecurityLevel(
                sdkInt = 34,
                probeSucceeded = false,
                measuredSecurityLevel = KeyProperties.SECURITY_LEVEL_STRONGBOX
            )
        )
        assertEquals(
            "unmeasured",
            AndroidBiometricGateManager.classifyMeasuredKeySecurityLevel(
                sdkInt = 29,
                probeSucceeded = true,
                measuredSecurityLevel = null,
                isInsideSecureHardwareLegacy = true
            )
        )
        assertEquals(
            "strongbox",
            AndroidBiometricGateManager.classifyMeasuredKeySecurityLevel(
                sdkInt = 34,
                probeSucceeded = true,
                measuredSecurityLevel = KeyProperties.SECURITY_LEVEL_STRONGBOX
            )
        )

        // Concurrent #15: Legacy BLE permissions checked on SDK <= 30; BLUETOOTH_SCAN + BLUETOOTH_CONNECT on SDK >= 31
        @Suppress("DEPRECATION")
        val legacyPermissions = setOf(
            Manifest.permission.BLUETOOTH,
            Manifest.permission.BLUETOOTH_ADMIN,
            Manifest.permission.ACCESS_FINE_LOCATION
        )
        assertEquals(
            "granted",
            AndroidPeripheralBridge.evaluateBlePermissionStatus(sdkInt = 30) { it in legacyPermissions }
        )
        assertEquals(
            "denied",
            AndroidPeripheralBridge.evaluateBlePermissionStatus(sdkInt = 30) { it == Manifest.permission.ACCESS_FINE_LOCATION }
        )
        assertEquals(
            "granted",
            AndroidPeripheralBridge.evaluateBlePermissionStatus(sdkInt = 33) {
                it == Manifest.permission.BLUETOOTH_SCAN || it == Manifest.permission.BLUETOOTH_CONNECT
            }
        )
    }

    // -------------------------------------------------------------------------
    // 7. Precision Refinement: First-Breath Receipt Gate & Typed `FFI-4` Init Errors
    // -------------------------------------------------------------------------

    @Test
    fun precisionRefinement_firstBreathProductionRequiresVerifiedReceiptsAndFfi4SurfacesTypedInitCauses() {
        val initial = FirstBreathOnboardingState.initial
        val emptyReceipts = FirstBreathVerifiedReceipts()

        // Production (`isPreviewSandbox = false`) refuses unverified click-through!
        val (blockedStep1, err1) = initial.completingCurrentStepVerified(
            receipts = emptyReceipts,
            isPreviewSandbox = false
        )
        assertNotNull(err1)
        assertEquals(FirstBreathStepOutcome.PENDING, blockedStep1.outcomeFor(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE))

        // Real receipts unlock production milestones step-by-step
        val fullReceipts = FirstBreathVerifiedReceipts(
            privacyLedgerZeroEgressVerified = true,
            modelOrOfflineDeterministicReady = true,
            persistedEncryptedVaultAppId = "daily_habits_v1",
            verifiedRollbackReceiptVersion = 1,
            pqIdentitySealedVerified = true
        )
        val (after1, guard1) = initial.completingCurrentStepVerified(fullReceipts, isPreviewSandbox = false)
        assertNull(guard1)
        val (after2, guard2) = after1.completingCurrentStepVerified(fullReceipts, isPreviewSandbox = false)
        assertNull(guard2)
        val (after3, guard3) = after2.completingCurrentStepVerified(fullReceipts, isPreviewSandbox = false)
        assertNull(guard3)
        assertTrue(after3.isFlowFinished)
        assertEquals(3, after3.completedCount)

        // FFI-4: Typed `sw_mobile_init` error causes via `__last_init_error__` + graceful fallback
        val expectedCauses = listOf(
            "weak_or_example_key" to NativeInitFailureCause.WEAK_OR_EXAMPLE_KEY,
            "key_auth_failed" to NativeInitFailureCause.KEY_AUTH_FAILED,
            "downgrade_blocked" to NativeInitFailureCause.DOWNGRADE_BLOCKED,
            "migration_failed" to NativeInitFailureCause.MIGRATION_FAILED,
            "corrupt_vault" to NativeInitFailureCause.CORRUPT_VAULT
        )
        try {
            for ((wireCode, expectedKind) in expectedCauses) {
                SelfwareCoreJni.nativeLastInitErrorProbeOverride = {
                    JSONObject()
                        .put("ok", false)
                        .put("error_code", wireCode)
                        .put("detail", "Vault rejected due to $wireCode")
                        .toString()
                }
                val ex = SelfwareCoreJni.queryLastNativeInitFailure()
                assertEquals(expectedKind, ex.causeKind)
                assertEquals(wireCode, ex.errorCode)
                assertTrue(ex.message!!.contains(wireCode))
            }

            // Graceful fallback when probe returns null or generic null-handle error
            SelfwareCoreJni.nativeLastInitErrorProbeOverride = { null }
            val fallbackEx = SelfwareCoreJni.queryLastNativeInitFailure()
            assertEquals(NativeInitFailureCause.UNKNOWN, fallbackEx.causeKind)
        } finally {
            SelfwareCoreJni.nativeLastInitErrorProbeOverride = null
        }
    }

    @Test
    fun bigReviewAddendum_ecdsaBiometricVerifyNullStorageFailClosedCorruptBakRefusalAndHeartbeatUnsavedBanner() {
        // 1. §2.6: Real P-256 SHA256withECDSA signature verification + tamper rejection
        val kpg = java.security.KeyPairGenerator.getInstance("EC").apply {
            initialize(java.security.spec.ECGenParameterSpec("secp256r1"))
        }
        val kp = kpg.generateKeyPair()
        val challengeHex = "a".repeat(64)
        val signer = java.security.Signature.getInstance("SHA256withECDSA").apply {
            initSign(kp.private)
            update(challengeHex.toByteArray(Charsets.UTF_8))
        }
        val sigHex = signer.sign().joinToString("") { b -> "%02x".format(b) }
        assertTrue(
            AndroidBiometricGateManager.verifyEcdsaSignatureWithPublicKey(
                publicKey = kp.public,
                challengeSha256Hex = challengeHex,
                signatureHex = sigHex
            )
        )
        assertFalse(
            AndroidBiometricGateManager.verifyEcdsaSignatureWithPublicKey(
                publicKey = kp.public,
                challengeSha256Hex = "b".repeat(64),
                signatureHex = sigHex
            )
        )
        assertFalse(
            AndroidBiometricGateManager.verifyEcdsaSignatureWithPublicKey(
                publicKey = kp.public,
                challengeSha256Hex = challengeHex,
                signatureHex = "zz_invalid_hex"
            )
        )

        // 2. §4.3b/c: ModelDownloadPreflightSpec fails closed on null freeStorageMb & corrupt .bak is rejected
        val tmpModels = Files.createTempDirectory("sw_review_models").toFile()
        try {
            val entry = design.selfware.substrate.ui.AllPinnedModelCatalog.first()
            val unknownStorageSpec = ModelDownloadPreflightSpec.build(
                title = entry.displayName,
                entries = listOf(entry),
                modelsDir = tmpModels,
                freeStorageMb = null,
                networkTransportLabel = "Wi-Fi (Unmetered)"
            )
            assertFalse("Unmeasured (null) free storage must fail closed", unknownStorageSpec.hasEnoughStorage)

            val corruptDest = File(tmpModels, "corrupt.gguf").apply { writeText("truncated") }
            val corruptBak = File(tmpModels, "corrupt.gguf.bak").apply { writeText("not_gguf_and_wrong_sha") }
            val restored = design.selfware.substrate.ui.recoverInterruptedModelInstallIfNeeded(
                dest = corruptDest.toPath(),
                expectedMinBytes = 4L,
                expectedSha256 = "f".repeat(64)
            )
            assertFalse("Corrupt non-GGUF .bak mismatching expectedSha256 must not be restored", restored)
            assertFalse(corruptBak.exists())
        } finally {
            tmpModels.deleteRecursively()
        }

        // 3. B-P2-18: Unpersisted in-memory AutomationDataflowStudioState does not claim HEARTBEAT.md synced on disk
        val inMemStudio = AutomationDataflowStudioState.sampleDeterministicState()
            .selectBlueprint(design.selfware.substrate.ui.AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING)
            .adjustTriggerCooldown("t_cron_0730", 60)
        assertTrue(inMemStudio.statusBanner.contains("Staged in memory (unsaved)"))
        assertFalse(inMemStudio.statusBanner.contains("HEARTBEAT.md synced"))
    }
}
