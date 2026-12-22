package design.selfware.substrate

import android.net.TrafficStats
import android.os.Process
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.CalibrationProfile
import design.selfware.substrate.bridge.HealthCalibrationCatalog
import design.selfware.substrate.bridge.HealthInferenceMode
import design.selfware.substrate.bridge.HealthInteractRequest
import design.selfware.substrate.bridge.HealthPersistenceMode
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.ui.AndroidBiometricAvailability
import design.selfware.substrate.ui.BiometricGateAuthenticating
import design.selfware.substrate.ui.BiometricGateResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

/**
 * End-to-end Android instrumented tests for M4:
 * - Native `sw_mobile_health_*` JNI lifecycle (capability, ephemeral burn, encrypted timeline,
 *   selective delete, boring deterministic overview repeatability, PQ snapshot export/restore,
 *   and cryptographic panic-wipe + StrongBox `deleteVaultKey()`)
 * - Fail-closed RAM capability & multimodal encoder guardrails on `emulator-5554` (<= 6 GB RAM)
 * - Compose UI first-interaction flow from `MainActivity` -> `HealthDiagnosticsScreen`
 * - `0 B` OS UID TX egress & clean sandbox vault hygiene (`cacheDir`-only temp test roots)
 */
@RunWith(AndroidJUnit4::class)
class HealthDiagnosticsInstrumentedTest {

    @get:Rule
    val composeTestRule = createAndroidComposeRule<MainActivity>()

    private var baselineUidTxBytes: Long = 0L

    private fun assertZeroSessionUidTxDelta() {
        val uidTx = TrafficStats.getUidTxBytes(Process.myUid())
        assertTrue(
            "Expected supported OS UID TX counter before and after session (baseline=$baselineUidTxBytes, uidTx=$uidTx)",
            baselineUidTxBytes != TrafficStats.UNSUPPORTED.toLong() &&
                uidTx != TrafficStats.UNSUPPORTED.toLong() &&
                baselineUidTxBytes >= 0L &&
                uidTx >= baselineUidTxBytes
        )
        assertEquals(
            "Expected zero session UID TX bytes delta (uidTx=$uidTx, baseline=$baselineUidTxBytes)",
            0L,
            uidTx - baselineUidTxBytes
        )
    }

    @Before
    fun installTestBiometricGateDoubleForHeadlessEmulator() {
        val gateDouble = object : BiometricGateAuthenticating {
            override fun probeAvailability(): AndroidBiometricAvailability =
                AndroidBiometricAvailability.READY

            override fun hardwarePostureLabel(): String = "tee"

            override suspend fun authenticate(
                nonce: String,
                intentSummary: String,
                title: String,
                subtitle: String
            ): BiometricGateResult = BiometricGateResult.Approved(
                BiometricApprovalProofModel(
                    challengeNonce = nonce,
                    intentSha256 = "a".repeat(64),
                    hsmPosture = "tee",
                    attestationPayload = "b".repeat(128),
                    verifiedAtUnix = System.currentTimeMillis() / 1000L
                )
            )
        }
        // Ensure MainActivity's async client init has settled; if a prior test rotated StrongBox
        // against an isolated temp vault and left MainActivity's noBackupFilesDir/vault mismatched,
        // reset noBackupFilesDir/vault and recreate the activity cleanly before the UI test starts.
        val settledInitially = runCatching {
            composeTestRule.waitUntil(timeoutMillis = 4_000L) {
                var ready = false
                composeTestRule.activityRule.scenario.onActivity { activity ->
                    ready = activity.isSubstrateClientReadyForTest()
                }
                ready
            }
            true
        }.getOrDefault(false)
        if (!settledInitially) {
            val ctx = InstrumentationRegistry.getInstrumentation().targetContext
            runCatching { File(ctx.noBackupFilesDir, "vault").deleteRecursively() }
            runCatching { StrongBoxKeystoreManager(ctx).deleteAllHardwareKeysDetailed() }
            composeTestRule.activityRule.scenario.recreate()
            composeTestRule.waitUntil(timeoutMillis = 8_000L) {
                var ready = false
                composeTestRule.activityRule.scenario.onActivity { activity ->
                    ready = activity.isSubstrateClientReadyForTest()
                }
                ready
            }
        }
        // §2.6: Production whole-vault cryptographic wipe requires Class 3 BiometricGateAuthenticating;
        // headless CI emulators inject an explicit deterministic Class 3 hardware proof double.
        composeTestRule.activityRule.scenario.onActivity { activity ->
            activity.biometricGateOverrideForTest = gateDouble
        }
        baselineUidTxBytes = TrafficStats.getUidTxBytes(Process.myUid())
        assertTrue(
            "Expected supported non-negative OS UID TX baseline counter on Android device, got $baselineUidTxBytes",
            baselineUidTxBytes != TrafficStats.UNSUPPORTED.toLong() && baselineUidTxBytes >= 0L
        )
    }

    @Test
    fun jniHealthLifecycleFailClosedLowRamBurnDeterminismPqAndStrongBoxWipe() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val keyId = UUID.randomUUID().toString().replace("-", "").take(12)
        val tempRoot = File(context.cacheDir, "medgemma-e2e-$keyId").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val customWrapName = "selfware_test_health_e2e_$keyId.gcm"
        val keystoreManager = StrongBoxKeystoreManager(
            context,
            keyAlias = "design.selfware.substrate.test.health.e2e.$keyId",
            wrappedKeyFilename = customWrapName,
            isolatedWipeOnly = true
        )
        val pqRecoveryKey = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
        val wrongRecoveryKey = "f0e1d2c3b4a5968778695a4b3c2d1e0ff0e1d2c3b4a5968778695a4b3c2d1e0f"

        try {
            val wrappedKeyFile = File(context.noBackupFilesDir, customWrapName)
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                assertTrue("Wrapped key file must exist after init", wrappedKeyFile.exists())

                // 1. Hardware RAM & Wave-27 thermal provenance gate:
                //    - Freshly constructed unprobed client (`!thermal_measured`) fails closed
                //      (`medgemmaE4bSupported == false`, `UnsupportedThermalCritical` / `UnsupportedInsufficientRam`).
                //    - Once a measured nominal thermal probe is delivered, <= 6 GB total RAM or < 3.5 GiB
                //      available RAM fails closed with `UnsupportedInsufficientRam`, while > 6 GB with
                //      sufficient measured headroom allows `SingleResidentSwap` / `FullResident`.
                val activityManager = context.getSystemService(android.content.Context.ACTIVITY_SERVICE) as android.app.ActivityManager
                val memInfo = android.app.ActivityManager.MemoryInfo()
                activityManager.getMemoryInfo(memInfo)
                val deviceTotalRamMb = memInfo.totalMem / (1024L * 1024L)
                val deviceAvailRamMb = memInfo.availMem / (1024L * 1024L)
                val unprobedCap = client.healthCapability()
                assertTrue(unprobedCap.ok)
                assertFalse(
                    "Unmeasured thermal must gate MedGemma 2 E4B weights",
                    unprobedCap.medgemmaE4bSupported
                )
                assertTrue(
                    "Unmeasured thermal must fail closed, got '${unprobedCap.residencyPolicy}'",
                    unprobedCap.residencyPolicy in setOf("UnsupportedThermalCritical", "UnsupportedInsufficientRam")
                )

                client.onLifecycleEvent(MobileLifecycleEvent.THERMAL_CHANGE, MobileThermalLevel.NOMINAL)
                val cap = client.healthCapability()
                assertTrue(cap.ok)
                if (deviceTotalRamMb <= 6_144L || deviceAvailRamMb < 3_584L) {
                    assertFalse("<= 6 GB / < 3.5 GiB avail device ($deviceTotalRamMb / $deviceAvailRamMb MiB) must gate MedGemma 2 E4B weights", cap.medgemmaE4bSupported)
                    assertEquals("UnsupportedInsufficientRam", cap.residencyPolicy)
                } else {
                    assertTrue("> 6 GB device ($deviceTotalRamMb MiB) with measured nominal thermal must support MedGemma 2 E4B residency", cap.medgemmaE4bSupported)
                    assertTrue(
                        "Unexpected residencyPolicy '${cap.residencyPolicy}' on ${deviceTotalRamMb} MiB device",
                        cap.residencyPolicy in setOf("SingleResidentSwap", "FullResident")
                    )
                }
                assertEquals(HealthInferenceMode.DETERMINISTIC_FALLBACK, cap.inferenceMode)
                assertEquals(0L, cap.egressCloudBytes)

                // 2. Multimodal attachments fail closed cleanly without crashing when encoders/RAM unavailable.
                val mmImageRes = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                        prompt = "Check attached skin photo",
                        hasImage = true,
                        imageSoftTokensCount = 280
                    )
                )
                assertFalse("Image attachment must fail closed on <= 6 GB / missing encoder", mmImageRes.ok)
                assertFalse(mmImageRes.error.isNullOrBlank())
                assertEquals(0L, mmImageRes.egressCloudBytes)

                val mmAudioRes = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                        prompt = "Check cough recording",
                        audioSampleRateHz = 16_000,
                        audioDurationMs = 4_000
                    )
                )
                assertFalse("Audio attachment must fail closed on <= 6 GB / missing encoder", mmAudioRes.ok)
                assertFalse(mmAudioRes.error.isNullOrBlank())
                assertEquals(0L, mmAudioRes.egressCloudBytes)

                // 3. Ephemeral Burn: prompt/response zeroized & zero vault records persisted.
                val secretEphemeralPrompt = "EPHEMERAL_SECRET_TOKEN_9471 mild headache"
                val ephRes = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                        calibration = CalibrationProfile(
                            ageGroup = "30-44",
                            physiologicalContext = "female",
                            primaryGoals = listOf("new_symptom_check"),
                            urgency = "calm_routine"
                        ),
                        prompt = secretEphemeralPrompt
                    )
                )
                assertTrue("Ephemeral interaction failed: ${ephRes.error}", ephRes.ok)
                assertTrue(ephRes.burned)
                assertTrue(ephRes.kvZeroized)
                assertNull(ephRes.recordId)
                assertEquals(0L, ephRes.egressCloudBytes)

                val explicitBurn = client.burnEphemeralHealth()
                assertTrue(explicitBurn.ok && explicitBurn.burned && explicitBurn.kvZeroized)
                assertEquals(0L, explicitBurn.vaultEntriesRemaining)

                val vaultFilesAfterBurn = vaultDir.walkTopDown().filter { it.isFile }.toList()
                for (vf in vaultFilesAfterBurn) {
                    val raw = String(vf.readBytes(), Charsets.ISO_8859_1)
                    assertFalse(
                        "Ephemeral prompt leaked into ${vf.name}",
                        raw.contains("EPHEMERAL_SECRET_TOKEN_9471")
                    )
                }

                // 4. Encrypted Local Timeline + Selective Delete + Boring Deterministic Overview + PQ Export/Restore.
                val rec1 = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE,
                        calibration = CalibrationProfile(ageGroup = "45-59", urgency = "calm_routine"),
                        prompt = "Timeline entry alpha: mild evening tension headache"
                    )
                )
                assertTrue(rec1.ok)
                val rec1Id = requireNotNull(rec1.recordId)

                val rec2 = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE,
                        calibration = CalibrationProfile(
                            ageGroup = "45-59",
                            urgency = HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE
                        ),
                        prompt = "Timeline entry beta: acute chest tightness"
                    )
                )
                assertTrue(rec2.ok)
                assertTrue(rec2.urgentEscalation.triggered)
                val rec2Id = requireNotNull(rec2.recordId)

                val listedBefore = client.listHealthRecords()
                assertTrue(listedBefore.ok)
                assertEquals(2, listedBefore.records.size)

                // PQ Export before selective delete
                val exported = client.exportHealthSnapshot(pqRecoveryKey)
                assertTrue("PQ export failed: ${exported.error}", exported.ok)
                assertFalse(exported.cloudEscrow)
                assertEquals(2, exported.recordCount)
                assertTrue(exported.providerDescriptor.startsWith(HealthCalibrationCatalog.PQ_PROVIDER_PREFIX))
                assertTrue(exported.snapshot.startsWith("SWPQ1:"))

                // Selective delete rec1
                val deleted = client.deleteHealthRecord(rec1Id)
                assertTrue(deleted.ok && deleted.deleted)
                assertEquals(1, deleted.remainingCount)

                // Deterministic boring overview repeatability
                val ov1 = client.regenerateHealthOverview()
                val ov2 = client.regenerateHealthOverview()
                assertTrue(ov1.ok && ov2.ok)
                assertEquals(ov1.overviewText, ov2.overviewText)
                assertEquals(ov1.canonicalInputSha256, ov2.canonicalInputSha256)
                assertEquals(listOf(rec2Id), ov1.recordIdsIncluded)
                assertFalse(ov1.recordIdsIncluded.contains(rec1Id))

                // 5. Cryptographic Panic-Wipe + StrongBox deleteVaultKey() (M8 + MC3 fail-closed default check first)
                assertTrue(
                    "Default unauthenticated wipeAllHealthRecords() must fail closed with SecurityException",
                    runCatching { client.wipeAllHealthRecords() }.exceptionOrNull() is SecurityException
                )
                val wipe = client.wipeAllHealthRecords(
                    requireBiometricVerification = true,
                    biometricVerified = true
                )
                assertTrue("Wipe failed: ${wipe.error}", wipe.ok)
                assertTrue(wipe.keyZeroized)
                assertTrue(wipe.kvZeroized)
                assertTrue(wipe.requiresPlatformKeyDelete)
                assertTrue("StrongBox deleteVaultKey() must succeed", wipe.platformKeyDeleted)
                assertTrue("Client must flag vaultWipedPendingReinit after wipe", client.vaultWipedPendingReinit)
                assertFalse("Wrapped key file must be wiped", wrappedKeyFile.exists())
                assertEquals(0L, wipe.egressCloudBytes)

                val postWipeCap = client.healthCapability()
                assertTrue(postWipeCap.ok)
                val postWipeList = client.listHealthRecords()
                assertTrue(postWipeList.ok)
                assertTrue(postWipeList.records.isEmpty())
                val postWipeEphemeral = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                        prompt = "Post-wipe ephemeral check"
                    )
                )
                assertTrue("Post-wipe ephemeral interaction must succeed", postWipeEphemeral.ok)
                assertTrue(client.burnEphemeralHealth().ok)
                assertFalse(
                    "Read-only and ephemeral_burn calls must remain key-less after wipe",
                    wrappedKeyFile.exists()
                )
                assertTrue(
                    "vaultWipedPendingReinit must remain true after read-only/ephemeral calls",
                    client.vaultWipedPendingReinit
                )

                // Failed lazy restore (wrong PQ key) MUST roll back newly provisioned StrongBox key & keep flag true
                val wrongRestore = client.restoreHealthSnapshot(exported.snapshot, wrongRecoveryKey)
                assertFalse(wrongRestore.ok)
                assertEquals(0L, wrongRestore.egressCloudBytes)
                assertFalse(
                    "Failed PQ restore must roll back StrongBox key file",
                    wrappedKeyFile.exists()
                )
                assertTrue(
                    "vaultWipedPendingReinit must stay true after failed PQ restore rollback",
                    client.vaultWipedPendingReinit
                )

                // Failed lazy restore (tampered snapshot) MUST also roll back
                val tamperedRestore = client.restoreHealthSnapshot("SWPQ1:tampered:payload", pqRecoveryKey)
                assertFalse(tamperedRestore.ok)
                assertFalse("Tampered restore must roll back StrongBox key file", wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                // Failed lazy encrypted_local_timeline write (unsupported multimodal attachment) MUST also roll back
                val failedEncrypted = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE,
                        prompt = "Unsupported image post-wipe",
                        hasImage = true,
                        imageSoftTokensCount = 280
                    )
                )
                assertFalse(failedEncrypted.ok)
                assertFalse("Failed encrypted write must roll back StrongBox key file", wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                // Valid PQ key lazily re-provisions StrongBox key + SwMobileHandle and restores cleanly
                val restored = client.restoreHealthSnapshot(exported.snapshot, pqRecoveryKey)
                assertTrue("PQ restore failed: ${restored.error}", restored.ok)
                assertEquals(2, restored.restoredCount)
                assertFalse(client.vaultWipedPendingReinit)
                assertTrue("Lazy restore must persist StrongBox key", wrappedKeyFile.exists())
            }

            // 6. Close & construct brand-new SelfwareSubstrateClient(keystoreManager):
            //    proves restored data.enc is encrypted with persisted selfware_vault_key_v1.gcm (zero AES-GCM mismatch).
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { reopenedClient ->
                val reopenedList = reopenedClient.listHealthRecords()
                assertTrue("Reopened listHealthRecords failed: ${reopenedList.error}", reopenedList.ok)
                assertEquals(2, reopenedList.records.size)

                val reopenedOverview = reopenedClient.regenerateHealthOverview()
                assertTrue("Reopened regenerateHealthOverview failed: ${reopenedOverview.error}", reopenedOverview.ok)
                assertEquals(2, reopenedOverview.recordIdsIncluded.size)

                val finalWipe = reopenedClient.wipeAllHealthRecords(
                    requireBiometricVerification = true,
                    biometricVerified = true
                )
                assertTrue(finalWipe.ok && finalWipe.platformKeyDeleted)
                assertZeroSessionUidTxDelta()
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun firstInteractionComposeUiFlowBurnTimelineOverviewAndPanicWipe() {
        // 1. Tap the Private Health & Self-Diagnostics entry card from HeroVoiceMorphCanvas.
        composeTestRule
            .onNodeWithTag("health_diagnostics_entry_card")
            .performScrollTo()
            .assertIsDisplayed()
            .performClick()

        waitForTag("health_diagnostics_screen", scrollTo = false)
        val liveUidTx = TrafficStats.getUidTxBytes(Process.myUid())
        assertTrue(
            "Expected supported non-negative OS UID TX counter on Android device, got $liveUidTx",
            liveUidTx != TrafficStats.UNSUPPORTED.toLong() && liveUidTx >= 0L
        )
        composeTestRule.onNodeWithText("MEASURED 0 B CLOUD").assertIsDisplayed()
        waitForTag("health_capability_badge")

        // 2. Select Ephemeral Burn + Urgent Warning Signs -> verify immediate offline red-flag card.
        composeTestRule.onNodeWithTag("health_mode_ephemeral").performScrollTo().performClick()
        composeTestRule.onNodeWithTag("health_urgency_urgent_warning_signs").performScrollTo().performClick()
        waitForTag("health_urgent_escalation_card")

        // 3. Submit interaction and burn session in 1 action.
        composeTestRule.onNodeWithTag("health_prompt_input").performScrollTo().performTextInput("Sudden severe chest tightness")
        composeTestRule.onNodeWithTag("health_submit_button").performScrollTo().performClick()
        waitForTag("health_result_card")

        composeTestRule.onNodeWithTag("health_burn_button").performScrollTo().performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithTag("health_result_card").fetchSemanticsNodes().isEmpty()
        }

        // 4. Switch to Encrypted Local Timeline, skip interview, submit entry, regenerate overview.
        composeTestRule.onNodeWithTag("health_mode_timeline").performScrollTo().performClick()
        composeTestRule.onNodeWithTag("health_skip_interview").performScrollTo().performClick()
        composeTestRule.onNodeWithTag("health_prompt_input").performScrollTo().performTextInput("Recurring migraine log entry")
        composeTestRule.onNodeWithTag("health_submit_button").performScrollTo().performClick()
        waitForTag("health_result_card")

        composeTestRule.onNodeWithTag("health_regenerate_overview_button").performScrollTo().performClick()
        waitForTag("health_overview_card")

        // 5. Trigger 1-action Cryptographic Panic-Wipe and confirm dialog.
        composeTestRule.onNodeWithTag("health_wipe_all_button").performScrollTo().performClick()
        waitForTag("health_wipe_confirm_button", scrollTo = false)
        composeTestRule.onNodeWithTag("health_wipe_confirm_button").performClick()
        waitForTag("health_wipe_receipt")

        // 6. Close back to Hero canvas and verify 0 B UID TX egress.
        composeTestRule.onNodeWithTag("health_close_button").performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithText("Speak to become any app.").fetchSemanticsNodes().isNotEmpty()
        }

        assertZeroSessionUidTxDelta()
    }

    @Test
    fun composeUiSelectiveDeletePostWipeScrubAndPqRestorePersistsAcrossDismiss() {
        val pqKey = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff"

        composeTestRule
            .onNodeWithTag("health_diagnostics_entry_card")
            .performScrollTo()
            .assertIsDisplayed()
            .performClick()

        waitForTag("health_diagnostics_screen", scrollTo = false)
        composeTestRule.onNodeWithTag("health_mode_timeline").performScrollTo().performClick()
        composeTestRule.onNodeWithTag("health_skip_interview").performScrollTo().performClick()

        // Create two encrypted records
        composeTestRule.onNodeWithTag("health_prompt_input").performScrollTo().performTextReplacement("UI Timeline Alpha Entry")
        composeTestRule.onNodeWithTag("health_submit_button").performScrollTo().performClick()
        waitForTag("health_result_card")

        composeTestRule.onNodeWithTag("health_prompt_input").performScrollTo().performTextReplacement("UI Timeline Beta Entry")
        composeTestRule.onNodeWithTag("health_submit_button").performScrollTo().performClick()
        composeTestRule.waitUntil(timeoutMillis = 8_000L) {
            composeTestRule.onAllNodesWithText("UI Timeline Beta Entry", substring = true).fetchSemanticsNodes().isNotEmpty()
        }

        // Selectively delete Alpha entry via delete button tag
        val deleteNodes = composeTestRule.onAllNodes(
            SemanticsMatcher("health delete record button") { node ->
                node.config.getOrNull(SemanticsProperties.TestTag)
                    ?.startsWith("health_delete_record_") == true
            }
        ).fetchSemanticsNodes()
        assertTrue("Expected at least 2 timeline delete buttons", deleteNodes.size >= 2)
        val deleteTag = deleteNodes.first().config[SemanticsProperties.TestTag]
        composeTestRule.onNodeWithTag(deleteTag).performScrollTo().performClick()
        composeTestRule.waitUntil(timeoutMillis = 8_000L) {
            composeTestRule.onAllNodesWithText("UI Timeline Alpha Entry", substring = true).fetchSemanticsNodes().isEmpty()
        }
        assertTrue(
            composeTestRule.onAllNodesWithText("UI Timeline Beta Entry", substring = true).fetchSemanticsNodes().isNotEmpty()
        )

        // Export PQ snapshot
        composeTestRule.onNodeWithTag("health_pq_key_input").performScrollTo().performTextReplacement(pqKey)
        composeTestRule.onNodeWithTag("health_pq_export_button").performScrollTo().performClick()
        composeTestRule.waitUntil(timeoutMillis = 8_000L) {
            val txt = composeTestRule.onNodeWithTag("health_pq_snapshot_input")
                .fetchSemanticsNode().config[SemanticsProperties.EditableText].text
            txt.startsWith("SWPQ1:")
        }
        val exportedSnapshot = composeTestRule.onNodeWithTag("health_pq_snapshot_input")
            .fetchSemanticsNode().config[SemanticsProperties.EditableText].text

        // Panic-Wipe All -> verify PQ UI state scrubbed
        composeTestRule.onNodeWithTag("health_wipe_all_button").performScrollTo().performClick()
        waitForTag("health_wipe_confirm_button", scrollTo = false)
        composeTestRule.onNodeWithTag("health_wipe_confirm_button").performClick()
        waitForTag("health_wipe_receipt")
        waitForTag("health_provision_fresh_key_button")

        val keyAfterWipe = composeTestRule.onNodeWithTag("health_pq_key_input")
            .fetchSemanticsNode().config[SemanticsProperties.EditableText].text
        val snapAfterWipe = composeTestRule.onNodeWithTag("health_pq_snapshot_input")
            .fetchSemanticsNode().config[SemanticsProperties.EditableText].text
        assertEquals("PQ key field must be scrubbed on wipe", "", keyAfterWipe)
        assertEquals("PQ snapshot field must be scrubbed on wipe", "", snapAfterWipe)

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val wrappedKeyFile = File(context.noBackupFilesDir, "selfware_vault_key_v1.gcm")
        assertFalse("StrongBox key must remain deleted after wipe", wrappedKeyFile.exists())

        // Wrong PQ key attempt in UI must fail and roll back (key file stays deleted)
        val wrongPqKey = "f0e1d2c3b4a5968778695a4b3c2d1e0ff0e1d2c3b4a5968778695a4b3c2d1e0f"
        composeTestRule.onNodeWithTag("health_pq_key_input").performScrollTo().performTextReplacement(wrongPqKey)
        composeTestRule.onNodeWithTag("health_pq_snapshot_input").performScrollTo().performTextReplacement(exportedSnapshot)
        composeTestRule.onNodeWithTag("health_pq_restore_button").performScrollTo().performClick()
        waitForTag("health_error_banner")
        assertFalse("Failed UI restore must roll back StrongBox key file", wrappedKeyFile.exists())
        waitForTag("health_provision_fresh_key_button")

        // Correct PQ key lazily re-provisions StrongBox key, persists data.enc, and survives dismiss & reopen.
        composeTestRule.onNodeWithTag("health_pq_key_input").performScrollTo().performTextReplacement(pqKey)
        composeTestRule.onNodeWithTag("health_pq_restore_button").performScrollTo().performClick()

        composeTestRule.waitUntil(timeoutMillis = 8_000L) {
            composeTestRule.onAllNodesWithText("UI Timeline Beta Entry", substring = true).fetchSemanticsNodes().isNotEmpty()
        }
        assertTrue("StrongBox key must exist after successful restore", wrappedKeyFile.exists())

        // Dismiss back to Hero and re-open to verify persisted StrongBox key decrypts restored timeline cleanly
        composeTestRule.onNodeWithTag("health_close_button").performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithTag("health_diagnostics_entry_card").fetchSemanticsNodes().isNotEmpty()
        }
        composeTestRule.onNodeWithTag("health_diagnostics_entry_card").performScrollTo().performClick()
        waitForTag("health_diagnostics_screen", scrollTo = false)
        composeTestRule.waitUntil(timeoutMillis = 8_000L) {
            composeTestRule.onAllNodesWithText("UI Timeline Beta Entry", substring = true).fetchSemanticsNodes().isNotEmpty()
        }

        // Clean final wipe + close
        composeTestRule.onNodeWithTag("health_wipe_all_button").performScrollTo().performClick()
        waitForTag("health_wipe_confirm_button", scrollTo = false)
        composeTestRule.onNodeWithTag("health_wipe_confirm_button").performClick()
        waitForTag("health_wipe_receipt")
        composeTestRule.onNodeWithTag("health_close_button").performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithText("Speak to become any app.").fetchSemanticsNodes().isNotEmpty()
        }

        assertZeroSessionUidTxDelta()
    }

    @Test
    fun postWipeDismissVoiceCommandBuildAndRollbackSweep() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val keyId = UUID.randomUUID().toString().replace("-", "").take(12)
        val tempRoot = File(context.cacheDir, "medgemma-wipe-sweep-$keyId").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val customWrapName = "selfware_test_health_sweep_$keyId.gcm"
        val keystoreManager = StrongBoxKeystoreManager(
            context,
            keyAlias = "design.selfware.substrate.test.health.sweep.$keyId",
            wrappedKeyFilename = customWrapName,
            isolatedWipeOnly = true
        )
        val wrappedKeyFile = File(context.noBackupFilesDir, customWrapName)

        try {
            var pomodoroAppId: String
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                // Mark models load attempted so reinitializeAfterWipeLocked() exercises nativeLoadModels reload.
                val initialLoad = client.loadModels(modelsDir)
                assertTrue(initialLoad.ok)

                // 1. Wipe vault and StrongBox key, simulating Panic-Wipe All + HealthDiagnosticsScreen.onDismiss.
                val wipe = client.wipeAllHealthRecords(
                    requireBiometricVerification = true,
                    biometricVerified = true
                )
                assertTrue("Wipe failed: ${wipe.error}", wipe.ok)
                assertTrue(wipe.platformKeyDeleted)
                assertTrue(client.vaultWipedPendingReinit)
                assertFalse("StrongBox key must be absent after wipe", wrappedKeyFile.exists())

                // 2. Ephemeral burn and read-only calls MUST remain key-less post-wipe.
                val postWipeEphemeral = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                        prompt = "Post-wipe ephemeral check before Hero voiceCommand"
                    )
                )
                assertTrue(postWipeEphemeral.ok)
                assertTrue(client.healthCapability().ok)
                assertTrue(client.listHealthRecords().ok)
                assertTrue(client.listMicroApps().isEmpty())
                assertEquals(0L, client.privacyLedger().cloudBytesSent)
                assertTrue(client.probeDevice().recommendedMaxContext > 0)
                assertFalse("Key must stay absent after ephemeral_burn & read-only calls", wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                // 3. Failed vault-mutating calls post-wipe MUST roll back StrongBox key & keep flag true.
                assertTrue(runCatching { client.voiceCommand("   ") }.isFailure)
                assertFalse("Failed voiceCommand must roll back StrongBox key", wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                assertTrue(runCatching { client.buildOrEditMicroApp("", "   ") { true } }.isFailure)
                assertFalse("Failed buildOrEditMicroApp must roll back StrongBox key", wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                assertTrue(runCatching { client.dispatchAction("missing_app", "append_entry") }.isFailure)
                assertFalse("Failed dispatchAction must roll back StrongBox key", wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                assertTrue(runCatching { client.rollbackMicroApp("missing_app") }.isFailure)
                assertFalse("Failed rollbackMicroApp must roll back StrongBox key", wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                // 4. Valid Hero voiceCommand post-wipe lazily provisions StrongBox key, reloads models, and persists app.
                val pomodoroRes = client.voiceCommand("Become a Pomodoro focus timer")
                assertTrue("Post-wipe voiceCommand failed: ${pomodoroRes.error}", pomodoroRes.ok)
                val pomodoroBundle = requireNotNull(pomodoroRes.bundle) {
                    "Expected MicroAppBundle from post-wipe voiceCommand"
                }
                pomodoroAppId = pomodoroBundle.appId
                assertTrue(pomodoroAppId.isNotBlank())
                assertTrue("StrongBox key must be provisioned after valid voiceCommand", wrappedKeyFile.exists())
                assertFalse("vaultWipedPendingReinit must clear after valid voiceCommand", client.vaultWipedPendingReinit)
                assertTrue(client.healthCapability().ok)

                // 5. Second wipe + buildOrEditMicroApp lazy re-provisioning sweep.
                val wipe2 = client.wipeAllHealthRecords(
                    requireBiometricVerification = true,
                    biometricVerified = true
                )
                assertTrue(wipe2.ok && wipe2.platformKeyDeleted)
                assertFalse(wrappedKeyFile.exists())
                assertTrue(client.vaultWipedPendingReinit)

                val built = client.buildOrEditMicroApp(
                    appId = "",
                    voiceInstruction = "Become a private migraine tracker with pain slider 1 to 10"
                ) { true }
                assertTrue(built.appId.isNotBlank())
                assertTrue("StrongBox key must be provisioned after buildOrEditMicroApp", wrappedKeyFile.exists())
                assertFalse(client.vaultWipedPendingReinit)

                val edited = client.buildOrEditMicroApp(
                    appId = built.appId,
                    voiceInstruction = "Add a medication checklist and switch the theme to dark violet"
                ) { true }
                assertEquals(2, edited.version)

                val actionRes = client.dispatchAction(
                    appId = built.appId,
                    actionId = "append_entry",
                    inputs = mapOf("severity" to 5, "trigger" to "post-wipe sweep")
                )
                assertTrue("dispatchAction failed after lazy reinit: ${actionRes.error}", actionRes.ok)

                val rolledBack = client.rollbackMicroApp(built.appId, 1L)
                assertEquals(1, rolledBack.version)
                pomodoroAppId = built.appId
            }

            // 6. Fresh SelfwareSubstrateClient(keystoreManager) cleanly lists & reads the persisted micro-app.
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { reopened ->
                val listed = reopened.listMicroApps()
                assertTrue(
                    "Reopened client must list persisted micro-app $pomodoroAppId",
                    listed.any { it.appId == pomodoroAppId }
                )
                val fetched = reopened.getMicroApp(pomodoroAppId)
                assertEquals(pomodoroAppId, fetched.appId)
                assertEquals(1, fetched.version)

                val finalWipe = reopened.wipeAllHealthRecords(
                    requireBiometricVerification = true,
                    biometricVerified = true
                )
                assertTrue(finalWipe.ok && finalWipe.platformKeyDeleted)
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            tempRoot.deleteRecursively()
        }

        assertZeroSessionUidTxDelta()
    }

    @Test
    fun composeUiPostWipeDismissAllowsHeroVoiceMorphAndCleanWipe() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val wrappedKeyFile = File(context.noBackupFilesDir, "selfware_vault_key_v1.gcm")

        // 1. Open Health Diagnostics, run Panic-Wipe All, and dismiss back to Hero Canvas.
        composeTestRule
            .onNodeWithTag("health_diagnostics_entry_card")
            .performScrollTo()
            .assertIsDisplayed()
            .performClick()

        waitForTag("health_diagnostics_screen", scrollTo = false)
        composeTestRule.onNodeWithTag("health_wipe_all_button").performScrollTo().performClick()
        waitForTag("health_wipe_confirm_button", scrollTo = false)
        composeTestRule.onNodeWithTag("health_wipe_confirm_button").performClick()
        waitForTag("health_wipe_receipt")
        assertFalse("StrongBox key must be wiped after Confirm Wipe All", wrappedKeyFile.exists())

        composeTestRule.onNodeWithTag("health_close_button").performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithText("Speak to become any app.").fetchSemanticsNodes().isNotEmpty()
        }
        assertFalse("Dismissing Health Diagnostics must keep StrongBox key deleted", wrappedKeyFile.exists())

        // 2. Tap Hero chip directly after Panic-Wipe + dismiss -> must lazily provision & morph cleanly.
        composeTestRule.onNodeWithText("\"Become a Pomodoro focus timer\"").performScrollTo().performClick()
        composeTestRule.waitUntil(timeoutMillis = 12_000L) {
            wrappedKeyFile.exists() &&
                composeTestRule.onAllNodesWithText("Focus & Pomodoro Coach", substring = true)
                    .fetchSemanticsNodes().isNotEmpty()
        }
        assertTrue("Hero voice morph after post-wipe dismiss must provision StrongBox key", wrappedKeyFile.exists())

        // 3. Return to Hero Canvas via Floating Phi Orb -> Switch App -> New Morph Canvas, then wipe cleanly.
        waitForTag("floating_phi_orb", scrollTo = false)
        composeTestRule.onNodeWithTag("floating_phi_orb").performClick()
        waitForTag("radial_action_switch_app", scrollTo = false)
        composeTestRule.onNodeWithTag("radial_action_switch_app").performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithText("New Morph Canvas").fetchSemanticsNodes().isNotEmpty()
        }
        runCatching { composeTestRule.onNodeWithText("New Morph Canvas").performScrollTo() }
        composeTestRule.onNodeWithText("New Morph Canvas").performClick()
        composeTestRule.waitUntil(timeoutMillis = 8_000L) {
            composeTestRule.onAllNodesWithText("Speak to become any app.").fetchSemanticsNodes().isNotEmpty() ||
                composeTestRule.onAllNodesWithTag("health_diagnostics_entry_card").fetchSemanticsNodes().isNotEmpty()
        }
        composeTestRule.onNodeWithTag("health_diagnostics_entry_card").performScrollTo().performClick()
        waitForTag("health_diagnostics_screen", scrollTo = false)
        composeTestRule.onNodeWithTag("health_wipe_all_button").performScrollTo().performClick()
        waitForTag("health_wipe_confirm_button", scrollTo = false)
        composeTestRule.onNodeWithTag("health_wipe_confirm_button").performClick()
        waitForTag("health_wipe_receipt")
        composeTestRule.onNodeWithTag("health_close_button").performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithText("Speak to become any app.").fetchSemanticsNodes().isNotEmpty()
        }

        assertZeroSessionUidTxDelta()
    }

    @Test
    fun jniEmojiUtf8RoundTripAndFailClosedMultimodalUrgentAndEphemeralDismissBurn() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val keyId = UUID.randomUUID().toString().replace("-", "").take(12)
        val tempRoot = File(context.cacheDir, "medgemma-t5-jni-$keyId").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val keystoreManager = StrongBoxKeystoreManager(
            context,
            keyAlias = "design.selfware.substrate.test.health.t5.$keyId",
            wrappedKeyFilename = "selfware_test_health_t5_$keyId.gcm",
            isolatedWipeOnly = true
        )

        try {
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                // 4-byte supplementary emoji UTF-8 round-trip across health + non-health JNI bridges.
                val emojiPrompt = "Mild headache 💊🩺 today"
                val ephEmoji = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                        prompt = emojiPrompt,
                        enableThinking = false
                    )
                )
                assertTrue("4-byte emoji prompt failed healthInteract: ${ephEmoji.error}", ephEmoji.ok)
                assertTrue(ephEmoji.responseText.contains("💊🩺"))
                assertEquals(0L, ephEmoji.egressCloudBytes)

                val routeRes = client.routeVoiceIntent("Build a hydration tracker 💊")
                assertTrue("4-byte emoji routeVoiceIntent failed", routeRes.intent.isNotBlank())

                // Fail-closed multimodal with red-flag symptoms preserves urgent_escalation.
                val mmUrgent = client.healthInteract(
                    HealthInteractRequest(
                        persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                        prompt = "Crushing chest pain with ECG photo 🩺",
                        hasImage = true,
                        imageSoftTokensCount = 280
                    )
                )
                assertFalse(mmUrgent.ok)
                assertTrue("urgent_escalation must stay triggered on fail-closed multimodal error", mmUrgent.urgentEscalation.triggered)
                assertFalse(mmUrgent.urgentEscalation.guidance.isEmpty())
                assertEquals(0L, mmUrgent.egressCloudBytes)
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            tempRoot.deleteRecursively()
        }

        // Compose UI: dismissing HealthDiagnosticsScreen in ephemeral_burn mode + enableThinking toggle
        composeTestRule
            .onNodeWithTag("health_diagnostics_entry_card")
            .performScrollTo()
            .assertIsDisplayed()
            .performClick()

        waitForTag("health_diagnostics_screen", scrollTo = false)
        composeTestRule.onNodeWithTag("health_mode_ephemeral").performScrollTo().performClick()
        composeTestRule.onNodeWithTag("health_enable_thinking_toggle").performScrollTo().performClick()
        composeTestRule.onNodeWithTag("health_prompt_input").performScrollTo().performTextReplacement("Ephemeral dismiss check 💊")
        composeTestRule.onNodeWithTag("health_submit_button").performScrollTo().performClick()
        waitForTag("health_result_card")

        // Dismiss via close button (DisposableEffect onDispose must burn ephemeral session cleanly).
        composeTestRule.onNodeWithTag("health_close_button").performClick()
        composeTestRule.waitUntil(timeoutMillis = 6_000L) {
            composeTestRule.onAllNodesWithText("Speak to become any app.").fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun waitForTag(tag: String, scrollTo: Boolean = true, timeoutMillis: Long = 8_000L) {
        composeTestRule.waitUntil(timeoutMillis = timeoutMillis) {
            runCatching {
                val node = composeTestRule.onNodeWithTag(tag)
                if (scrollTo) node.performScrollTo()
                node.assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        val node = composeTestRule.onNodeWithTag(tag)
        if (scrollTo) node.performScrollTo()
        node.assertIsDisplayed()
    }
}
