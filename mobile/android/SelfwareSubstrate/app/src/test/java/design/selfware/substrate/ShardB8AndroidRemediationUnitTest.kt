package design.selfware.substrate

import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareApprovalAssertion
import design.selfware.substrate.bridge.HardwareBiometricSignedAssertion
import design.selfware.substrate.bridge.HealthWipeResult
import design.selfware.substrate.bridge.MeshApprovalDecisionBundle
import design.selfware.substrate.bridge.MeshBiometricHardwareProvider
import design.selfware.substrate.bridge.MeshCoreBridge
import design.selfware.substrate.bridge.MeshPairHandshakeBundle
import design.selfware.substrate.bridge.MeshRemoteApprovalCard
import design.selfware.substrate.bridge.MeshSignedPollHeaders
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PairedMeshSession
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SocialByoTokenKeystoreStore
import design.selfware.substrate.bridge.SovereignBackgroundDeviceSnapshot
import design.selfware.substrate.bridge.SovereignBackgroundPolicyEngine
import design.selfware.substrate.bridge.SovereignBackgroundScheduler
import design.selfware.substrate.bridge.SovereignPeriodicWorkRequestSpec
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.SovereignWorkManagerDriver
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.reconcileWholeVaultCryptographicWipe
import design.selfware.substrate.bridge.sweepAndCountResidualVaultAndCacheArtifacts
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.AndroidBiometricGateManager
import design.selfware.substrate.ui.AndroidModelCatalogEntry
import design.selfware.substrate.ui.ApprovalTransactionOutcome
import design.selfware.substrate.ui.ControlPlaneCoordinator
import design.selfware.substrate.ui.MODEL_STORAGE_RESERVE_BYTES
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelDownloadState
import design.selfware.substrate.ui.PreviewApprovalCard
import design.selfware.substrate.ui.PreviewPdvrCards
import design.selfware.substrate.ui.RemoteApprovalTransactionCoordinator
import design.selfware.substrate.ui.SovereignLanControlClient
import design.selfware.substrate.ui.UserTransferStopAction
import design.selfware.substrate.ui.downloadResumableSha256
import design.selfware.substrate.ui.evaluateModelDownloadPreflight
import design.selfware.substrate.ui.recoverInterruptedModelInstallIfNeeded
import design.selfware.substrate.voice.VoiceGuideManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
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
import java.io.ByteArrayInputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.Signature
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/**
 * Comprehensive JUnit coverage for Shard-B8 Android Native Substrate Remediations:
 * - §2.6 Zero fabricated production approvals/PDVR defaults & hard preview-fixture boundary rejection
 * - §2.6 Fail-closed whole-vault cryptographic wipe, full keystore alias coverage, and residual checks
 * - §4.1 Native canonical desktop v1 Ed25519 signature verification (JCA + API 29-32 RFC 8032 pure verifier)
 * - §4.3 Download preflight (`availMem` + `StatFs` reserve), Pause/Cancel controls, atomic GGUF staging,
 *        measured zero-egress badge gating, OS JobService wake receipt gating, API 29-30 PCM STT honesty,
 *        and zero-location BLE manifest/network-security-config contracts.
 */
class ShardB8AndroidRemediationUnitTest {

    private fun generateEd25519KeyPair(): Pair<KeyPair, ByteArray> {
        val kp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val spki = kp.public.encoded
        val raw32 = spki.copyOfRange(spki.size - 32, spki.size)
        return kp to raw32
    }

    private fun ed25519SignUtf8Hex(kp: KeyPair, transcript: String): String {
        val sig = Signature.getInstance("Ed25519").apply {
            initSign(kp.private)
            update(transcript.toByteArray(StandardCharsets.UTF_8))
        }.sign()
        return MeshWireValidator.encodeHex(sig)
    }

    private fun sha256HexBytes(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    // =========================================================================
    // 1. §2.6 — Zero Fabricated Production Approvals & Hard Preview Fixture Rejection
    // =========================================================================

    @Test
    fun s2_6_productionControlPlaneDefaultsToEmptyApprovalsAndPdvrAndRejectsPreviewFixturesEverywhere(): Unit = runBlocking {
        // 1. Preview fixtures explicitly carry isPreviewFixture = true
        assertTrue(PreviewApprovalCard.isPreviewFixture)
        assertTrue(PreviewApprovalCard.isFixtureOrPreview)
        assertTrue(PreviewPdvrCards.all { it.isPreviewFixture })

        // 2. Production ControlPlaneCoordinator starts empty (0 fabricated approvals, 0 fabricated PDVR cards)
        val coordinator = ControlPlaneCoordinator(initialPreviewSandboxMode = false)
        assertTrue(coordinator.displayedApprovals.isEmpty())
        assertTrue(coordinator.displayedPdvrCards.isEmpty())
        assertFalse(coordinator.displayedBudget.isContextMeasured)
        assertFalse(coordinator.displayedBudget.isComputeMeasured)

        // Attempt to smuggle preview fixtures into live snapshot -> stripped fail-closed
        coordinator.updateLiveSnapshot(
            approvals = listOf(PreviewApprovalCard),
            pdvrCards = PreviewPdvrCards
        )
        assertTrue(coordinator.displayedApprovals.isEmpty())
        assertTrue(coordinator.displayedPdvrCards.isEmpty())

        // 3. ControlPlaneCoordinator.decideApproval hard-rejects fixture cards in live mode
        var callbackInvoked = false
        val coordinatorDecisionOk = coordinator.decideApproval(
            approval = PreviewApprovalCard,
            decision = "once",
            onDecideLiveApproval = { _, _ ->
                callbackInvoked = true
                error("Live /decide callback must NEVER be invoked for preview fixtures")
            }
        )
        assertFalse(coordinatorDecisionOk)
        assertFalse(callbackInvoked)
        assertTrue(coordinator.displayedErrorNote.orEmpty().contains("fixture", ignoreCase = true))

        // 4. RemoteApprovalTransactionCoordinator hard-rejects fixture cards when rejectPreviewFixtureAtLiveBoundary = true
        val txCoordinator = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = emptyList(),
            initialLiveApprovals = emptyList(),
            policyController = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)
        )
        var networkCalled = false
        val txOutcome = txCoordinator.executeDecision(
            approval = PreviewApprovalCard,
            decision = "once",
            airGapHardLock = false,
            rejectPreviewFixtureAtLiveBoundary = true,
            onSubmitRemoteDecision = { _, _, _, _ ->
                networkCalled = true
                error("Remote transport must NEVER be invoked for preview fixtures")
            }
        )
        assertTrue(txOutcome is ApprovalTransactionOutcome.BlockedFailClosed)
        assertFalse(networkCalled)

        // 5. SovereignLanControlClient hard-rejects fixture cards before opening any socket
        val lanClient = SovereignLanControlClient(
            policyController = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)
        )
        val dummyAssertion = HardwareApprovalAssertion(
            signatureBase64 = "b".repeat(64),
            publicKeyBase64 = "c".repeat(64),
            nonce = "preview_demo_nonce_0001",
            payloadSha256 = "a".repeat(64),
            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
        )
        assertThrows(SecurityException::class.java) {
            lanClient.submitSignedApprovalDecision(
                pairedEndpoint = "http://192.168.1.10:8080",
                sessionKey = ByteArray(32) { 1 },
                approval = PreviewApprovalCard,
                decision = "once",
                assertion = dummyAssertion
            )
        }

        // 6. DeviceMeshHubClient.submitTransactionalDecision hard-rejects fixture cards before biometric/JNI/HTTP
        val biometricCalled = AtomicBoolean(false)
        val fakeMeshBridge = object : MeshCoreBridge {
            override fun cancelOperation(operationId: Long): Int = 0
            override fun pairLanNode(
                pairingUri: String,
                deviceId: String,
                deviceName: String,
                platform: String,
                timestampMs: Long,
                biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
            ): MeshPairHandshakeBundle = error("unused")
            override fun signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: Long): MeshSignedPollHeaders = error("unused")
            override fun decideRemoteApproval(
                approvalId: String,
                payloadSha256: String,
                decision: String,
                biometricModality: String,
                deviceId: String,
                endpoint: String?,
                timestampMs: Long,
                biometricChallengeNonce: String?,
                keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
                p256PublicKeyX963Hex: String?,
                p256PublicKeyDerHex: String?,
                p256SignatureDerHex: String?,
                attestationChainDerBase64: List<String>,
                ed25519BiometricPubkeyHex: String?,
                ed25519AssertionSigHex: String?
            ): MeshApprovalDecisionBundle = error("JNI decideRemoteApproval must NEVER be called for preview fixture")
            override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? = null
        }
        val meshClient = DeviceMeshHubClient(
            coreBridge = fakeMeshBridge,
            networkController = AirGapNetworkController(initiallyHardLocked = false),
            biometricProvider = object : MeshBiometricHardwareProvider {
                override suspend fun enrollOrLoadHardwareBiometricKey(
                    deviceId: String,
                    attestationChallenge: ByteArray
                ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial = error("unused")
                override suspend fun signApprovalAssertion(
                    transcriptUtf8: String,
                    approvalId: String,
                    toolName: String,
                    decision: String
                ): HardwareBiometricSignedAssertion? {
                    biometricCalled.set(true)
                    return null
                }
            }
        )
        val fixtureRemoteCard = PreviewApprovalCard.toRemoteCard()
        assertTrue(fixtureRemoteCard.isPreviewFixture)
        assertFalse(fixtureRemoteCard.hasValidWireFields)
        val meshOutcome = meshClient.submitTransactionalDecision(fixtureRemoteCard, "once")
        assertFalse(meshOutcome.committed)
        assertTrue(meshOutcome.keepPending)
        assertEquals("preview_fixture_rejected", meshOutcome.errorCode)
        assertFalse(biometricCalled.get())

        // 7. MobilePendingApproval.fromRemoteCard refuses preview fixture cards
        assertThrows(IllegalArgumentException::class.java) {
            MobilePendingApproval.fromRemoteCard(fixtureRemoteCard)
        }
        Unit
    }

    // =========================================================================
    // 2. §2.6 — Fail-Closed Cryptographic Wipe, Keystore Alias Coverage & Residuals
    // =========================================================================

    @Test
    fun s2_6_keystoreAliasCoverageAndFailClosedCryptographicWipeReconciliation() {
        // Verify BIOMETRIC_KEY_ALIAS and all substrate aliases match StrongBoxKeystoreManager constants
        assertEquals(
            AndroidBiometricGateManager.BIOMETRIC_KEY_ALIAS,
            StrongBoxKeystoreManager.BIOMETRIC_GATE_KEY_ALIAS
        )
        val expectedManagedAliases = setOf(
            StrongBoxKeystoreManager.DEFAULT_VAULT_WRAP_KEY_ALIAS,
            StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            StrongBoxKeystoreManager.APPROVAL_SIGN_KEY_ALIAS,
            StrongBoxKeystoreManager.PQ_KEM_KEY_ALIAS,
            StrongBoxKeystoreManager.PQ_DSA_KEY_ALIAS,
            StrongBoxKeystoreManager.PQ_ATTESTATION_KEY_ALIAS,
            SocialByoTokenKeystoreStore.SOCIAL_BYO_KEY_ALIAS,
            StrongBoxKeystoreManager.BIOMETRIC_GATE_KEY_ALIAS
        )
        assertTrue(expectedManagedAliases.all { it.startsWith(StrongBoxKeystoreManager.SELFWARE_ALIAS_PREFIX) })

        val cleanNative = HealthWipeResult(
            ok = true,
            filesWiped = 5,
            keyZeroized = true,
            kvZeroized = true,
            requiresPlatformKeyDelete = true,
            offlinePqKeyNotice = "Offline PQ snapshots require user recovery key.",
            egressCloudBytes = 0L
        )
        val cleanKeystore = StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
            ok = true,
            keystoreVerifiedEmpty = true,
            remainingAliases = emptyList(),
            remainingWrappedFiles = emptyList(),
            failureReason = null
        )

        // Case A: All subsystems verified -> ok = true, isCompleteVerifiedErasure = true
        val verified = reconcileWholeVaultCryptographicWipe(
            nativeResult = cleanNative,
            keystoreReport = cleanKeystore,
            residualVaultOrCacheArtifacts = 0,
            biometricVerified = true,
            requireBiometricVerification = true
        )
        assertTrue(verified.ok)
        assertTrue(verified.keystoreVerifiedEmpty)
        assertEquals(0, verified.residualArtifacts)
        assertTrue(verified.isCompleteVerifiedErasure)
        assertEquals("Cryptographic Wipe Complete", verified.failureBannerTitle)

        // Case B: Hardware Keystore alias survives deletion -> MUST fail closed (ok = false)
        val failedKeystore = StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
            ok = false,
            keystoreVerifiedEmpty = false,
            remainingAliases = listOf(AndroidBiometricGateManager.BIOMETRIC_KEY_ALIAS),
            remainingWrappedFiles = emptyList(),
            failureReason = "Hardware Keystore Deletion Failed"
        )
        val ksFailedWipe = reconcileWholeVaultCryptographicWipe(
            nativeResult = cleanNative,
            keystoreReport = failedKeystore,
            residualVaultOrCacheArtifacts = 0,
            biometricVerified = true,
            requireBiometricVerification = true
        )
        assertFalse(ksFailedWipe.ok)
        assertFalse(ksFailedWipe.keystoreVerifiedEmpty)
        assertFalse(ksFailedWipe.isCompleteVerifiedErasure)
        assertTrue(ksFailedWipe.failureBannerTitle.contains("Wipe Incomplete: Hardware Keystore Deletion Failed"))

        // Case C: Residual vault/wrapped files survive -> MUST fail closed (ok = false)
        val residualWipe = reconcileWholeVaultCryptographicWipe(
            nativeResult = cleanNative,
            keystoreReport = cleanKeystore.copy(
                ok = false,
                remainingWrappedFiles = listOf("selfware_vault_key_v1.gcm")
            ),
            residualVaultOrCacheArtifacts = 2,
            biometricVerified = true,
            requireBiometricVerification = true
        )
        assertFalse(residualWipe.ok)
        assertEquals(3, residualWipe.residualArtifacts)
        assertFalse(residualWipe.isCompleteVerifiedErasure)
        assertTrue(residualWipe.failureBannerTitle.startsWith("Wipe Incomplete:"))

        // Case D: Missing Class 3 biometric verification when required -> MUST fail closed (ok = false)
        val unauthedWipe = reconcileWholeVaultCryptographicWipe(
            nativeResult = cleanNative,
            keystoreReport = cleanKeystore,
            residualVaultOrCacheArtifacts = 0,
            biometricVerified = false,
            requireBiometricVerification = true
        )
        assertFalse(unauthedWipe.ok)
        assertFalse(unauthedWipe.isCompleteVerifiedErasure)
        assertTrue(unauthedWipe.failureBannerTitle.contains("Biometric"))

        // Case E: sweepAndCountResidualVaultAndCacheArtifacts wipes data files & ignores .vault.lock
        val tempAppRoot = Files.createTempDirectory("sw_b8_wipe").toFile()
        try {
            val noBackup = File(tempAppRoot, "no_backup").apply { mkdirs() }
            val vaultDir = File(noBackup, "vault").apply { mkdirs() }
            val cacheDir = File(tempAppRoot, "cache").apply { mkdirs() }
            File(vaultDir, ".vault.lock").writeText("")
            File(vaultDir, "stray_record.enc").writeBytes(ByteArray(64) { 0x5A })
            File(File(vaultDir, "apps/demo").apply { mkdirs() }, "data.enc").writeBytes(ByteArray(32) { 0x33 })
            File(cacheDir, "selfware_tts_verify_123.wav").writeBytes(ByteArray(128) { 0x11 })

            val remaining = sweepAndCountResidualVaultAndCacheArtifacts(vaultDir, listOf(cacheDir))
            assertEquals(0, remaining)
            assertTrue(File(vaultDir, ".vault.lock").exists())
            assertFalse(File(vaultDir, "stray_record.enc").exists())
            assertFalse(File(vaultDir, "apps").exists())
            assertFalse(File(cacheDir, "selfware_tts_verify_123.wav").exists())
        } finally {
            tempAppRoot.deleteRecursively()
        }
    }

    // =========================================================================
    // 3. §4.1 — Native Canonical Desktop v1 Ed25519 Signature Verification
    // =========================================================================

    @Test
    fun s4_1_canonicalDesktopV1Ed25519SignaturesVerifyAndRejectEveryTamperedField() {
        val (desktopKp, desktopRawPk) = generateEd25519KeyPair()
        val (_, wrongRawPk) = generateEd25519KeyPair()
        val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
        val wrongPkHex = MeshWireValidator.encodeHex(wrongRawPk)

        val hubId = "hub_prod_desktop_01"
        val deviceId = "android-selfware-pixel9"
        val approvalId = "appr_v1_sig_01"
        val toolName = "shell_exec"
        val riskLabel = "[executes command]"
        val summary = "Run cargo test --lib"
        val preview = "$ cargo test --lib"
        val payloadSha = SovereignLanChannelValidator.computeApprovalPayloadSha256(toolName, preview)
        val nonce = "A1B2C3D4E5F60718293A4B5C6D7E8F90"
        val toctouMode = "workspace_files"
        val createdAtMs = 1_765_000_000_000L
        val expiresAtMs = 1_765_000_300_000L
        val reqTsMs = 1_765_000_010_000L
        val commitTsMs = 1_765_000_020_000L

        // 1. Verify exact canonical v2 Approval Card transcript format & pure RFC 8032 parity (API 29-32)
        val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
            hubId = hubId,
            approvalId = approvalId,
            toolName = toolName,
            riskLabel = riskLabel,
            summary = summary,
            diffOrPreview = preview,
            payloadSha256 = payloadSha,
            biometricChallengeNonce = nonce,
            toctouMode = toctouMode,
            createdAtMs = createdAtMs,
            expiresAtMs = expiresAtMs,
            previewSandbox = false
        )
        val summarySha = MeshWireValidator.sha256Hex(summary.toByteArray(StandardCharsets.UTF_8))
        val previewSha = MeshWireValidator.sha256Hex(preview.toByteArray(StandardCharsets.UTF_8))
        assertEquals(
            "selfware-mesh-approval-card:v2:$hubId:$approvalId:$toolName:$riskLabel:$summarySha:$previewSha:${payloadSha.lowercase()}:${nonce.lowercase()}:$toctouMode:$createdAtMs:$expiresAtMs:false",
            cardTx
        )
        val cardTxSha = MeshWireValidator.sha256Hex(cardTx.toByteArray(StandardCharsets.UTF_8))
        val cardSigHex = ed25519SignUtf8Hex(desktopKp, cardTx)
        val cardSigBytes = MeshWireValidator.decodeHexOrNull(cardSigHex, 64)!!

        assertTrue(MeshWireValidator.verifyEd25519Signature(desktopRawPk, cardTx.toByteArray(StandardCharsets.UTF_8), cardSigBytes))
        assertTrue(MeshWireValidator.verifyEd25519PureRfc8032(desktopRawPk, cardTx.toByteArray(StandardCharsets.UTF_8), cardSigBytes))
        assertFalse(MeshWireValidator.verifyEd25519PureRfc8032(wrongRawPk, cardTx.toByteArray(StandardCharsets.UTF_8), cardSigBytes))
        // Reject all-zero small-order public key (torsion point [8]A == O)
        assertFalse(MeshWireValidator.verifyEd25519PureRfc8032(ByteArray(32).apply { this[0] = 1 }, cardTx.toByteArray(StandardCharsets.UTF_8), ByteArray(64)))

        // 2. Verify Poll Envelope v1 transcript & signature
        val cardsDigest = MeshWireValidator.computeApprovalCardsDigestSha256(listOf(cardTxSha))
        val listTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
            hubId = hubId,
            deviceId = deviceId,
            requestTimestampMs = reqTsMs,
            cardsDigestSha256 = cardsDigest
        )
        assertEquals(
            "selfware-mesh-approvals-list:v1:$hubId:$deviceId:$reqTsMs:$cardsDigest",
            listTx
        )
        val listTxSha = MeshWireValidator.sha256Hex(listTx.toByteArray(StandardCharsets.UTF_8))
        val listSigHex = ed25519SignUtf8Hex(desktopKp, listTx)

        fun buildPollJson(
            mutateCard: (JSONObject) -> Unit = {},
            mutateEnvelope: (JSONObject) -> Unit = {}
        ): String {
            val cardObj = JSONObject()
                .put("hub_id", hubId)
                .put("approval_id", approvalId)
                .put("tool_name", toolName)
                .put("risk_label", riskLabel)
                .put("summary", summary)
                .put("diff_or_preview", preview)
                .put("payload_sha256", payloadSha)
                .put("biometric_challenge_nonce", nonce)
                .put("toctou_mode", toctouMode)
                .put("created_at_ms", createdAtMs)
                .put("expires_at_ms", expiresAtMs)
                .put("preview_sandbox", false)
                .put("desktop_public_key_hex", desktopPkHex)
                .put("card_transcript_sha256", cardTxSha)
                .put("desktop_signature_hex", cardSigHex)
            mutateCard(cardObj)
            val env = JSONObject()
                .put("hub_id", hubId)
                .put("desktop_public_key_hex", desktopPkHex)
                .put("approvals_transcript_sha256", listTxSha)
                .put("desktop_signature_hex", listSigHex)
                .put("approvals", JSONArray().put(cardObj))
                .put("count", 1)
                .put("cloud_bytes_sent", 0)
            mutateEnvelope(env)
            return env.toString()
        }

        val verifiedEnvelope = SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
            json = buildPollJson(),
            expectedDesktopPubkeyHex = desktopPkHex,
            expectedDeviceId = deviceId,
            expectedRequestTimestampMs = reqTsMs,
            requireDesktopSignatures = true
        )
        assertEquals(1, verifiedEnvelope.approvals.size)
        assertFalse(verifiedEnvelope.approvals.single().isPreviewFixture)

        // Wrong enrolled desktop key -> rejected
        assertThrows(SecurityException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = buildPollJson(),
                expectedDesktopPubkeyHex = wrongPkHex,
                expectedDeviceId = deviceId,
                expectedRequestTimestampMs = reqTsMs
            )
        }
        // Every card field tamper -> rejected fail-closed
        val cardTamperMutations: List<(JSONObject) -> Unit> = listOf(
            { it.put("hub_id", "hub_tampered") },
            { it.put("approval_id", "appr_tampered") },
            { it.put("tool_name", "file_delete") },
            { it.put("risk_label", "[benign]") },
            { it.put("summary", "Tampered summary") },
            { it.put("diff_or_preview", "rm -rf /") },
            { it.put("toctou_mode", "strict") },
            { it.put("toctou_mode", "git_tree_sha256") },
            { it.put("toctou_mode", "relaxed") },
            { it.put("created_at_ms", createdAtMs + 1L) },
            { it.put("expires_at_ms", expiresAtMs + 60_000L) },
            { it.remove("preview_sandbox") },
            { it.put("preview_sandbox", "false") },
            { it.put("preview_sandbox", true) },
            { it.remove("desktop_signature_hex") },
            { it.put("is_preview_fixture", true) }
        )
        for (mutate in cardTamperMutations) {
            assertThrows(SecurityException::class.java) {
                SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                    json = buildPollJson(mutateCard = mutate),
                    expectedDesktopPubkeyHex = desktopPkHex,
                    expectedDeviceId = deviceId,
                    expectedRequestTimestampMs = reqTsMs
                )
            }
        }
        // P2-1: Validly v2-signed sandbox card (preview_sandbox=true) -> rejected by sandbox gate,
        // while flipping preview_sandbox true->false or stripping it -> rejected BEFORE sandbox gate!
        val sandboxCardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
            hubId = hubId,
            approvalId = approvalId,
            toolName = toolName,
            riskLabel = riskLabel,
            summary = summary,
            diffOrPreview = preview,
            payloadSha256 = payloadSha,
            biometricChallengeNonce = nonce,
            toctouMode = toctouMode,
            createdAtMs = createdAtMs,
            expiresAtMs = expiresAtMs,
            previewSandbox = true
        )
        val sandboxCardTxSha = MeshWireValidator.sha256Hex(sandboxCardTx.toByteArray(StandardCharsets.UTF_8))
        val sandboxCardSigHex = ed25519SignUtf8Hex(desktopKp, sandboxCardTx)
        val sandboxListTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
            hubId = hubId,
            deviceId = deviceId,
            requestTimestampMs = reqTsMs,
            cardsDigestSha256 = MeshWireValidator.computeApprovalCardsDigestSha256(listOf(sandboxCardTxSha))
        )
        val sandboxListTxSha = MeshWireValidator.sha256Hex(sandboxListTx.toByteArray(StandardCharsets.UTF_8))
        val sandboxListSigHex = ed25519SignUtf8Hex(desktopKp, sandboxListTx)
        val signedSandboxCardErr = assertThrows(SecurityException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = buildPollJson(
                    mutateCard = {
                        it.put("preview_sandbox", true)
                        it.put("card_transcript_sha256", sandboxCardTxSha)
                        it.put("desktop_signature_hex", sandboxCardSigHex)
                    },
                    mutateEnvelope = {
                        it.put("approvals_transcript_sha256", sandboxListTxSha)
                        it.put("desktop_signature_hex", sandboxListSigHex)
                    }
                ),
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedRequestTimestampMs = reqTsMs
            )
        }
        assertTrue(signedSandboxCardErr.message.orEmpty().contains("approval_preview_sandbox_rejected"))
        val flippedSandboxCardErr = assertThrows(SecurityException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = buildPollJson(
                    mutateCard = {
                        it.put("preview_sandbox", false)
                        it.put("card_transcript_sha256", sandboxCardTxSha)
                        it.put("desktop_signature_hex", sandboxCardSigHex)
                    },
                    mutateEnvelope = {
                        it.put("approvals_transcript_sha256", sandboxListTxSha)
                        it.put("desktop_signature_hex", sandboxListSigHex)
                    }
                ),
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedRequestTimestampMs = reqTsMs
            )
        }
        assertFalse(flippedSandboxCardErr.message.orEmpty().contains("approval_preview_sandbox_rejected"))
        assertThrows(SecurityException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = buildPollJson(
                    mutateCard = {
                        it.remove("preview_sandbox")
                        it.put("card_transcript_sha256", sandboxCardTxSha)
                        it.put("desktop_signature_hex", sandboxCardSigHex)
                    },
                    mutateEnvelope = {
                        it.put("approvals_transcript_sha256", sandboxListTxSha)
                        it.put("desktop_signature_hex", sandboxListSigHex)
                    }
                ),
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedRequestTimestampMs = reqTsMs
            )
        }
        // P2-1: Legacy v1-signed card MUST be rejected (both without preview_sandbox and with injected preview_sandbox=false)
        val legacyV1CardTx = MeshWireValidator.buildApprovalCardTranscriptV1(
            hubId = hubId,
            approvalId = approvalId,
            toolName = toolName,
            riskLabel = riskLabel,
            summary = summary,
            diffOrPreview = preview,
            payloadSha256 = payloadSha,
            biometricChallengeNonce = nonce,
            toctouMode = toctouMode,
            createdAtMs = createdAtMs,
            expiresAtMs = expiresAtMs
        )
        val legacyV1CardTxSha = MeshWireValidator.sha256Hex(legacyV1CardTx.toByteArray(StandardCharsets.UTF_8))
        val legacyV1CardSigHex = ed25519SignUtf8Hex(desktopKp, legacyV1CardTx)
        val legacyV1ListTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
            hubId = hubId,
            deviceId = deviceId,
            requestTimestampMs = reqTsMs,
            cardsDigestSha256 = MeshWireValidator.computeApprovalCardsDigestSha256(listOf(legacyV1CardTxSha))
        )
        val legacyV1ListTxSha = MeshWireValidator.sha256Hex(legacyV1ListTx.toByteArray(StandardCharsets.UTF_8))
        val legacyV1ListSigHex = ed25519SignUtf8Hex(desktopKp, legacyV1ListTx)
        for (injectFalse in listOf(false, true)) {
            assertThrows(SecurityException::class.java) {
                SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                    json = buildPollJson(
                        mutateCard = {
                            if (injectFalse) it.put("preview_sandbox", false) else it.remove("preview_sandbox")
                            it.put("card_transcript_sha256", legacyV1CardTxSha)
                            it.put("desktop_signature_hex", legacyV1CardSigHex)
                        },
                        mutateEnvelope = {
                            it.put("approvals_transcript_sha256", legacyV1ListTxSha)
                            it.put("desktop_signature_hex", legacyV1ListSigHex)
                        }
                    ),
                    expectedDesktopPubkeyHex = desktopPkHex,
                    expectedDeviceId = deviceId,
                    expectedRequestTimestampMs = reqTsMs
                )
            }
        }
        // Even a Desktop-signed card with non-canonical toctou_mode="strict" MUST fail closed!
        val signedStrictTx = MeshWireValidator.buildApprovalCardTranscriptV2(
            hubId = hubId,
            approvalId = approvalId,
            toolName = toolName,
            riskLabel = riskLabel,
            summary = summary,
            diffOrPreview = preview,
            payloadSha256 = payloadSha,
            biometricChallengeNonce = nonce,
            toctouMode = "strict",
            createdAtMs = createdAtMs,
            expiresAtMs = expiresAtMs,
            previewSandbox = false
        )
        val signedStrictTxSha = MeshWireValidator.sha256Hex(signedStrictTx.toByteArray(StandardCharsets.UTF_8))
        val signedStrictSigHex = ed25519SignUtf8Hex(desktopKp, signedStrictTx)
        val signedStrictListTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
            hubId = hubId,
            deviceId = deviceId,
            requestTimestampMs = reqTsMs,
            cardsDigestSha256 = MeshWireValidator.computeApprovalCardsDigestSha256(listOf(signedStrictTxSha))
        )
        val signedStrictListSigHex = ed25519SignUtf8Hex(desktopKp, signedStrictListTx)
        assertThrows(SecurityException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = buildPollJson(
                    mutateCard = {
                        it.put("toctou_mode", "strict")
                        it.put("card_transcript_sha256", signedStrictTxSha)
                        it.put("desktop_signature_hex", signedStrictSigHex)
                    },
                    mutateEnvelope = {
                        it.put("approvals_transcript_sha256", MeshWireValidator.sha256Hex(signedStrictListTx.toByteArray(StandardCharsets.UTF_8)))
                        it.put("desktop_signature_hex", signedStrictListSigHex)
                    }
                ),
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedRequestTimestampMs = reqTsMs
            )
        }
        // Envelope timestamp / device_id replay mismatch -> rejected fail-closed
        assertThrows(SecurityException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = buildPollJson(),
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = "wrong-device-id",
                expectedRequestTimestampMs = reqTsMs
            )
        }
        assertThrows(SecurityException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = buildPollJson(),
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedRequestTimestampMs = reqTsMs + 1_000L
            )
        }

        // 3. Verify Decide Ack v2 transcript & decision normalization ("approve_once" -> "once", "reject" -> "deny")
        assertEquals("once", MeshWireValidator.normalizeCanonicalApprovalDecision("approve_once"))
        assertEquals("once", MeshWireValidator.normalizeCanonicalApprovalDecision("ONCE"))
        assertEquals("deny", MeshWireValidator.normalizeCanonicalApprovalDecision("reject"))
        assertEquals("deny", MeshWireValidator.normalizeCanonicalApprovalDecision("DENY"))

        for ((requestedDecision, wireDecision) in listOf("approve_once" to "once", "reject" to "deny")) {
            val ackTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = requestedDecision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                serverCommitTimestampMs = commitTsMs,
                previewSandbox = false
            )
            assertEquals(
                "selfware-mesh-approval-decide-ack:v2:$hubId:$approvalId:$deviceId:$wireDecision:${payloadSha.lowercase()}:${nonce.lowercase()}:$commitTsMs:false",
                ackTx
            )
            val ackTxSha = MeshWireValidator.sha256Hex(ackTx.toByteArray(StandardCharsets.UTF_8))
            val ackSigHex = ed25519SignUtf8Hex(desktopKp, ackTx)
            val toctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = wireDecision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                toctouMode = "workspace_files",
                toctouVerified = true,
                workspaceToctouVerified = true,
                closureToctouVerified = false,
                biometricVerified = true,
                hardwareAttestationVerified = true,
                serverCommitTimestampMs = commitTsMs,
                previewSandbox = false
            )
            val toctouSigHex = ed25519SignUtf8Hex(desktopKp, toctouTx)

            fun buildAckJson(mutate: (JSONObject) -> Unit = {}): String {
                val obj = JSONObject()
                    .put("status", "decided")
                    .put("hub_id", hubId)
                    .put("approval_id", approvalId)
                    .put("decided_by_device_id", deviceId)
                    .put("decision", requestedDecision)
                    .put("payload_sha256", payloadSha)
                    .put("biometric_challenge_nonce", nonce)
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
                mutate(obj)
                return obj.toString()
            }

            val parsedAck = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = buildAckJson(),
                expectedApprovalId = approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = requestedDecision,
                approvalCreatedAtUnixMs = createdAtMs,
                approvalExpiresAtUnixMs = expiresAtMs,
                nowUnixMs = commitTsMs,
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedChallengeNonce = nonce,
                requireDesktopSignature = true
            )
            assertEquals(wireDecision, parsedAck.decision)
            assertTrue(parsedAck.toctouVerified)

            // Tampering commit timestamp, nonce, deviceId, preview_sandbox, or stripping signature -> rejected fail-closed
            for (badMutate in listOf<(JSONObject) -> Unit>(
                { it.put("server_commit_timestamp_ms", commitTsMs + 1L) },
                { it.put("decided_by_device_id", "other-device") },
                { it.put("biometric_challenge_nonce", "0".repeat(32)) },
                { it.remove("preview_sandbox") },
                { it.put("preview_sandbox", "false") },
                { it.put("preview_sandbox", true) },
                { it.remove("desktop_signature_hex") },
                { it.remove("desktop_toctou_signature_hex") },
                { it.put("toctou_mode", "strict") }
            )) {
                assertThrows(SecurityException::class.java) {
                    SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                        json = buildAckJson(badMutate),
                        expectedApprovalId = approvalId,
                        expectedPayloadSha256 = payloadSha,
                        requestedDecision = requestedDecision,
                        approvalCreatedAtUnixMs = createdAtMs,
                        approvalExpiresAtUnixMs = expiresAtMs,
                        nowUnixMs = commitTsMs,
                        expectedDesktopPubkeyHex = desktopPkHex,
                        expectedDeviceId = deviceId,
                        expectedChallengeNonce = nonce,
                        requireDesktopSignature = true
                    )
                }
            }

            // P2-1: Validly v2-signed sandbox /decide ack (preview_sandbox=true) -> rejected by sandbox gate,
            // while flipping preview_sandbox true->false or stripping it -> rejected on signature failure!
            val sbAckTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = requestedDecision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                serverCommitTimestampMs = commitTsMs,
                previewSandbox = true
            )
            val sbAckTxSha = MeshWireValidator.sha256Hex(sbAckTx.toByteArray(StandardCharsets.UTF_8))
            val sbAckSigHex = ed25519SignUtf8Hex(desktopKp, sbAckTx)
            val sbToctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = wireDecision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                toctouMode = "workspace_files",
                toctouVerified = true,
                workspaceToctouVerified = true,
                closureToctouVerified = false,
                biometricVerified = true,
                hardwareAttestationVerified = true,
                serverCommitTimestampMs = commitTsMs,
                previewSandbox = true
            )
            val sbToctouSigHex = ed25519SignUtf8Hex(desktopKp, sbToctouTx)
            val signedSandboxAckErr = assertThrows(SecurityException::class.java) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = buildAckJson {
                        it.put("preview_sandbox", true)
                        it.put("ack_transcript_sha256", sbAckTxSha)
                        it.put("desktop_signature_hex", sbAckSigHex)
                        it.put("desktop_toctou_signature_hex", sbToctouSigHex)
                    },
                    expectedApprovalId = approvalId,
                    expectedPayloadSha256 = payloadSha,
                    requestedDecision = requestedDecision,
                    approvalCreatedAtUnixMs = createdAtMs,
                    approvalExpiresAtUnixMs = expiresAtMs,
                    nowUnixMs = commitTsMs,
                    expectedDesktopPubkeyHex = desktopPkHex,
                    expectedDeviceId = deviceId,
                    expectedChallengeNonce = nonce,
                    requireDesktopSignature = true
                )
            }
            assertTrue(signedSandboxAckErr.message.orEmpty().contains("approval_preview_sandbox_rejected"))
            val flippedSandboxAckErr = assertThrows(SecurityException::class.java) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = buildAckJson {
                        it.put("preview_sandbox", false)
                        it.put("ack_transcript_sha256", sbAckTxSha)
                        it.put("desktop_signature_hex", sbAckSigHex)
                        it.put("desktop_toctou_signature_hex", sbToctouSigHex)
                    },
                    expectedApprovalId = approvalId,
                    expectedPayloadSha256 = payloadSha,
                    requestedDecision = requestedDecision,
                    approvalCreatedAtUnixMs = createdAtMs,
                    approvalExpiresAtUnixMs = expiresAtMs,
                    nowUnixMs = commitTsMs,
                    expectedDesktopPubkeyHex = desktopPkHex,
                    expectedDeviceId = deviceId,
                    expectedChallengeNonce = nonce,
                    requireDesktopSignature = true
                )
            }
            assertFalse(flippedSandboxAckErr.message.orEmpty().contains("approval_preview_sandbox_rejected"))

            // P2-1: Legacy v1-signed /decide ack MUST be rejected (both without preview_sandbox and with injected preview_sandbox=false)
            val legacyV1AckTx = MeshWireValidator.buildApprovalDecideAckTranscriptV1(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = requestedDecision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                serverCommitTimestampMs = commitTsMs
            )
            val legacyV1AckTxSha = MeshWireValidator.sha256Hex(legacyV1AckTx.toByteArray(StandardCharsets.UTF_8))
            val legacyV1AckSigHex = ed25519SignUtf8Hex(desktopKp, legacyV1AckTx)
            val legacyV1ToctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscript(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = wireDecision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                toctouMode = "workspace_files",
                toctouVerified = true,
                workspaceToctouVerified = true,
                closureToctouVerified = false,
                biometricVerified = true,
                hardwareAttestationVerified = true,
                serverCommitTimestampMs = commitTsMs
            )
            val legacyV1ToctouSigHex = ed25519SignUtf8Hex(desktopKp, legacyV1ToctouTx)
            for (injectFalse in listOf(false, true)) {
                assertThrows(SecurityException::class.java) {
                    SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                        json = buildAckJson {
                            if (injectFalse) it.put("preview_sandbox", false) else it.remove("preview_sandbox")
                            it.put("ack_transcript_sha256", legacyV1AckTxSha)
                            it.put("desktop_signature_hex", legacyV1AckSigHex)
                            it.put("desktop_toctou_signature_hex", legacyV1ToctouSigHex)
                        },
                        expectedApprovalId = approvalId,
                        expectedPayloadSha256 = payloadSha,
                        requestedDecision = requestedDecision,
                        approvalCreatedAtUnixMs = createdAtMs,
                        approvalExpiresAtUnixMs = expiresAtMs,
                        nowUnixMs = commitTsMs,
                        expectedDesktopPubkeyHex = desktopPkHex,
                        expectedDeviceId = deviceId,
                        expectedChallengeNonce = nonce,
                        requireDesktopSignature = true
                    )
                }
            }
        }
    }

    // =========================================================================
    // 4. §4.3 — Download Preflight, Pause/Cancel Controls & Atomic Staging
    // =========================================================================

    @Test
    fun s4_3_downloadPreflightChecksAvailMemAndStatFsReserveAndPauseCancelControlsAreDistinct(): Unit = runBlocking {
        val tempDir = Files.createTempDirectory("sw_b8_dl").toFile()
        try {
            val payloadBytes = ByteArray(4096) { (it % 251).toByte() }
            val payloadSha = sha256HexBytes(payloadBytes)
            val entry = AndroidModelCatalogEntry(
                id = "b8-test-gguf",
                displayName = "Test GGUF",
                filename = "b8-test.gguf",
                role = "Test",
                quantization = "Q4_K_M",
                approxSizeBytes = payloadBytes.size.toLong(),
                minRamGiB = 4,
                expectedSha256 = payloadSha,
                downloadUrl = "https://huggingface.co/unsloth/test/resolve/main/b8-test.gguf",
                expectedSizeBytes = payloadBytes.size.toLong()
            )

            // 1. Preflight uses measured availMem (NOT totalMem) and enforces model + reserve storage
            val highTotalLowAvail = evaluateModelDownloadPreflight(
                entries = listOf(entry),
                modelsDir = tempDir,
                measuredAvailRamBytes = 128L * 1024L * 1024L, // 128 MiB avail (< 256 MiB floor)
                measuredTotalRamBytes = 12L * 1024L * 1024L * 1024L, // 12 GiB total
                measuredFreeStorageBytes = payloadBytes.size.toLong() + 1024L, // below 512 MiB reserve
                reserveStorageBytes = MODEL_STORAGE_RESERVE_BYTES
            )
            assertFalse("availRamSufficient must check availMem, not totalMem", highTotalLowAvail.availRamSufficient)
            assertFalse("storageSufficient must require model + reserve", highTotalLowAvail.storageSufficient)
            assertFalse("canConfirmDownload must be false when free storage < model + reserve", highTotalLowAvail.canConfirmDownload)

            val healthyPreflight = evaluateModelDownloadPreflight(
                entries = listOf(entry),
                modelsDir = tempDir,
                measuredAvailRamBytes = 3L * 1024L * 1024L * 1024L,
                measuredTotalRamBytes = 8L * 1024L * 1024L * 1024L,
                measuredFreeStorageBytes = 4L * 1024L * 1024L * 1024L,
                reserveStorageBytes = MODEL_STORAGE_RESERVE_BYTES
            )
            assertTrue(healthyPreflight.availRamSufficient)
            assertTrue(healthyPreflight.storageSufficient)
            assertTrue(healthyPreflight.canConfirmDownload)

            // 2. Pause vs User-Cancel vs Network-Error states in downloadResumableSha256
            val policy = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)
            val stopActionRef = AtomicReference<UserTransferStopAction?>(null)

            fun runControlledAbort(action: UserTransferStopAction): List<ModelDownloadState> = runBlocking {
                stopActionRef.set(null)
                val firstChunkLatch = CountDownLatch(1)
                val blockLatch = CountDownLatch(1)
                val stream = object : InputStream() {
                    private var emitted = false
                    override fun read(b: ByteArray, off: Int, len: Int): Int {
                        if (!emitted) {
                            emitted = true
                            val n = minOf(len, 1024)
                            System.arraycopy(payloadBytes, 0, b, off, n)
                            firstChunkLatch.countDown()
                            return n
                        }
                        blockLatch.await(3, TimeUnit.SECONDS)
                        throw IOException("Disconnected")
                    }
                    override fun read(): Int = -1
                }
                val conn = object : HttpURLConnection(URL(entry.downloadUrl)) {
                    override fun disconnect() { blockLatch.countDown() }
                    override fun usingProxy(): Boolean = false
                    override fun connect() {}
                    override fun getResponseCode(): Int = 200
                    override fun getContentLengthLong(): Long = payloadBytes.size.toLong()
                    override fun getInputStream(): InputStream = stream
                }
                val collected = Collections.synchronizedList(mutableListOf<ModelDownloadState>())
                val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
                val job = scope.launch {
                    try {
                        downloadResumableSha256(
                            entry = entry,
                            modelsDir = tempDir,
                            policyController = policy,
                            connectionFactory = { conn },
                            userStopActionProvider = { stopActionRef.get() },
                            onState = { collected.add(it) }
                        )
                    } catch (_: CancellationException) {
                        // expected
                    }
                }
                assertTrue(firstChunkLatch.await(2, TimeUnit.SECONDS))
                stopActionRef.set(action)
                job.cancel(CancellationException("User action $action"))
                blockLatch.countDown()
                job.join()
                collected.toList()
            }

            val pausedStates = runControlledAbort(UserTransferStopAction.PAUSE)
            assertTrue("Expected Paused state, got $pausedStates", pausedStates.last() is ModelDownloadState.Paused)
            assertTrue("Paused download must retain .part file for HTTP Range resume", File(tempDir, "${entry.filename}.part").exists())

            val cancelledStates = runControlledAbort(UserTransferStopAction.CANCEL)
            assertTrue("Expected CancelledByUser state, got $cancelledStates", cancelledStates.last() is ModelDownloadState.CancelledByUser)
            assertFalse("User-cancelled download must delete .part file", File(tempDir, "${entry.filename}.part").exists())

            // 3. Corrupted `.bak` is NEVER promoted when expectedSha256 is pinned
            val destFile = File(tempDir, "verified.gguf")
            val bakFile = File(tempDir, "verified.gguf.bak")
            bakFile.writeText("corrupted-unverified-backup-bytes")
            assertFalse(
                recoverInterruptedModelInstallIfNeeded(
                    dest = destFile,
                    expectedMinBytes = 16L,
                    expectedSha256 = payloadSha
                )
            )
            assertFalse("Corrupted .bak must never be promoted onto missing destination", destFile.exists())
            bakFile.delete()

            // 4. MainActivity.stageAssetStreamAtomicallyWithSha256 NEVER deletes existing verified model on failure
            val existingContent = "existing-verified-router-gguf-v1".toByteArray(StandardCharsets.UTF_8)
            val existingSha = sha256HexBytes(existingContent)
            val stagedDst = File(tempDir, "functiongemma-270m-it-UD-Q6_K_XL.gguf").apply {
                writeBytes(existingContent)
            }
            // Bad SHA-256 replacement -> throws SecurityException and leaves existing destination 100% intact!
            assertThrows(SecurityException::class.java) {
                MainActivity.stageAssetStreamAtomicallyWithSha256(
                    input = ByteArrayInputStream("tampered-replacement-bytes".toByteArray(StandardCharsets.UTF_8)),
                    dst = stagedDst,
                    expectedSha256Hex = "0".repeat(64)
                )
            }
            assertEquals(existingSha, MainActivity.computeRegularFileSha256Hex(stagedDst))
            assertTrue(tempDir.listFiles().orEmpty().none { it.name.endsWith(".tmp") })

            // Valid SHA-256 replacement -> atomically replaces destination
            val promotedSha = MainActivity.stageAssetStreamAtomicallyWithSha256(
                input = ByteArrayInputStream(payloadBytes),
                dst = stagedDst,
                expectedSha256Hex = payloadSha
            )
            assertEquals(payloadSha, promotedSha)
            assertEquals(payloadSha, MainActivity.computeRegularFileSha256Hex(stagedDst))
        } finally {
            tempDir.deleteRecursively()
        }
    }

    // =========================================================================
    // 5. §4.3 & Mobile P2/P3 — Honesty Gates, JobService Receipt, Voice & Manifest
    // =========================================================================

    @Test
    fun s4_3_probeDeviceOkGateMeasuredZeroEgressJobServiceOriginVoiceFallbackAndManifestContracts() {
        // 1. parseDeviceProbeReport parses ok=false + error so probeDevice() fails closed
        val failedProbe = SelfwareJsonParser.parseDeviceProbeReport(
            """{"ok":false,"error":"native device probe failed","platform":"android","arch":"aarch64","ram_bytes":0,"total_ram_bytes":0,"available_ram_bytes":0,"gpu_available":false,"gpu_backend":"cpu"}"""
        )
        assertFalse(failedProbe.ok)
        assertEquals("native device probe failed", failedProbe.error)

        // 2. Measured zero-egress badge gate requires airGapHardLock + core measurement + cloudBytesMeasured + 0 B
        val unmeasuredLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            activeModels = emptyList(),
            cloudBytesMeasured = false,
            lanBytesMeasured = false
        )
        assertFalse(
            MainActivity.isMeasuredZeroCloudEgress(
                airGapHardLock = true,
                ledgerMeasuredFromCore = false,
                ledger = unmeasuredLedger
            )
        )
        assertTrue(
            MainActivity.isMeasuredZeroCloudEgress(
                airGapHardLock = true,
                ledgerMeasuredFromCore = true,
                ledger = unmeasuredLedger.copy(
                    cloudBytesMeasured = true,
                    lanBytesMeasured = true,
                    securityStatus = design.selfware.substrate.bridge.LedgerSecurityStatus.MEASURED,
                    txAccountingBasis = design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
                    osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO
                )
            )
        )

        // 3. SovereignBackgroundScheduler only emits OS wake receipt ID when originatedFromOsJobService = true
        val fakeOsBackedDriver = object : SovereignWorkManagerDriver {
            private val specs = linkedMapOf<String, SovereignPeriodicWorkRequestSpec>()
            override val isOsBackedDriver: Boolean = true
            override fun enqueueUniquePeriodicWork(spec: SovereignPeriodicWorkRequestSpec) {
                specs[spec.uniqueWorkName] = spec
            }
            override fun cancelUniqueWork(uniqueWorkName: String) {
                specs.remove(uniqueWorkName)
            }
            override fun cancelAllWork() {
                specs.clear()
            }
            override fun enqueuedSpecs(): List<SovereignPeriodicWorkRequestSpec> = specs.values.toList()
            override fun cancelledWorkHistory(): List<String> = emptyList()
        }
        val scheduler = SovereignBackgroundScheduler(driver = fakeOsBackedDriver)
        val morning = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()
        val snap = SovereignBackgroundDeviceSnapshot.nominalFlagship()
        scheduler.reconcileAndEnqueue(listOf(morning), snap)

        // Manual foreground wake MUST NOT synthesize lastOsWakeExecutionReceiptId!
        scheduler.executeBackgroundWake(
            job = morning,
            snapshot = snap,
            nowUnixMs = 1_765_000_000_000L,
            originatedFromOsJobService = false
        ) { _, _ -> 10 }
        assertNull(scheduler.currentOsRegistrationReceipt.lastOsWakeExecutionReceiptId)
        assertFalse(scheduler.currentOsRegistrationReceipt.hasExecutedOsWake)

        // Real JobService-originated wake records lastOsWakeExecutionReceiptId
        val osWakeEntry = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = snap,
            nowUnixMs = 1_765_000_060_000L,
            originatedFromOsJobService = true
        ) { _, _ -> 15 }
        assertEquals(osWakeEntry.runId, scheduler.currentOsRegistrationReceipt.lastOsWakeExecutionReceiptId)
        assertTrue(scheduler.currentOsRegistrationReceipt.hasExecutedOsWake)

        // 4. API 29-30 PCM fallback reports exact honest status without local Whisper model
        assertEquals(
            "Audio captured (offline STT unavailable on API < 31 without local Whisper model)",
            VoiceGuideManager.resolveLocalPcmFallbackStatus(sdkInt = 29, hasLocalWhisperModel = false, capturedSamplesCount = 16_000)
        )
        assertEquals(
            "Audio captured (offline STT unavailable on API < 31 without local Whisper model)",
            VoiceGuideManager.resolveLocalPcmFallbackStatus(sdkInt = 30, hasLocalWhisperModel = false, capturedSamplesCount = 8_000)
        )

        // 5. ExecutionMode.SAFE mutating instruction classifier & BLE runtime permission policy
        assertTrue(MainActivity.isMutatingInstructionInSafeMode("Become a migraine tracker"))
        assertTrue(MainActivity.isMutatingInstructionInSafeMode("Delete all tasks"))
        assertFalse(MainActivity.isMutatingInstructionInSafeMode("Show summary of current app"))
        assertTrue(AndroidPeripheralBridge.requiredBleRuntimePermissions(sdkInt = 30).isEmpty())
        assertEquals(
            listOf("android.permission.BLUETOOTH_SCAN", "android.permission.BLUETOOTH_CONNECT"),
            AndroidPeripheralBridge.requiredBleRuntimePermissions(sdkInt = 31)
        )

        // 6. Verify AndroidManifest.xml zero-location BLE contract & network_security_config.xml ::1 parity
        val moduleRoot = sequenceOf(
            File("src/main"),
            File("app/src/main"),
            File("mobile/android/SelfwareSubstrate/app/src/main")
        ).firstOrNull { File(it, "AndroidManifest.xml").isFile }
        assertNotNull("Expected to locate app/src/main/AndroidManifest.xml", moduleRoot)
        val manifestXml = File(moduleRoot!!, "AndroidManifest.xml").readText(StandardCharsets.UTF_8)
        assertFalse("Manifest must NOT declare ACCESS_FINE_LOCATION", manifestXml.contains("android.permission.ACCESS_FINE_LOCATION"))
        assertFalse("Manifest must NOT declare ACCESS_COARSE_LOCATION", manifestXml.contains("android.permission.ACCESS_COARSE_LOCATION"))
        assertTrue("Manifest must declare BLUETOOTH_SCAN", manifestXml.contains("android.permission.BLUETOOTH_SCAN"))
        assertTrue("BLUETOOTH_SCAN must set neverForLocation", manifestXml.contains("neverForLocation"))
        assertTrue("Manifest must declare BLUETOOTH_CONNECT", manifestXml.contains("android.permission.BLUETOOTH_CONNECT"))

        val netSecXml = File(moduleRoot, "res/xml/network_security_config.xml").readText(StandardCharsets.UTF_8)
        assertEquals(setOf("127.0.0.1", "localhost", "::1"), DeviceMeshHubClient.PERMITTED_CLEARTEXT_LOOPBACK_HOSTS)
        assertFalse("network_security_config.xml must NOT permit cleartext 10.0.2.2", netSecXml.contains(">10.0.2.2</domain>"))
        for (loopbackHost in DeviceMeshHubClient.PERMITTED_CLEARTEXT_LOOPBACK_HOSTS) {
            assertTrue(
                "network_security_config.xml must align loopback host '$loopbackHost' with DeviceMeshHubClient",
                netSecXml.contains(">$loopbackHost</domain>")
            )
        }
    }
}
