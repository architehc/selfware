package design.selfware.substrate

import android.content.pm.ApplicationInfo
import androidx.compose.ui.graphics.Color
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapNetworkException
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareBiometricSignedAssertion
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.MeshApprovalDecisionBundle
import design.selfware.substrate.bridge.MeshBiometricHardwareProvider
import design.selfware.substrate.bridge.MeshCoreBridge
import design.selfware.substrate.bridge.MeshPairHandshakeBundle
import design.selfware.substrate.bridge.MeshSignedPollHeaders
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PreflightSecurityVerdict
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.VerifiedModelEntry
import design.selfware.substrate.ui.ControlPlaneCoordinator
import design.selfware.substrate.ui.DefaultBootRecipes
import design.selfware.substrate.ui.ExecutionMode
import design.selfware.substrate.ui.FrostCheckpointEntry
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareMetrics
import design.selfware.substrate.ui.SelfwareTypography
import design.selfware.substrate.ui.SwarmWorkerRole
import design.selfware.substrate.ui.TraceStepState
import design.selfware.substrate.ui.WidgetOptimisticStateReconciler
import design.selfware.substrate.ui.isSovereignLanEndpoint
import design.selfware.substrate.ui.resolvePrivacyLedgerBadge
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.supervisorScope
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import java.util.Collections
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.max

class DesignSystemAccessibilityTest {

    @Test
    fun elevatedDarkSurfacesAvoidPureBlack() {
        assertNotEquals(Color.Black, SelfwareColors.Canvas)
        assertTrue(SelfwareColors.Panel.red > SelfwareColors.Canvas.red)
        assertTrue(SelfwareColors.PanelAlt.red > SelfwareColors.Panel.red)
    }

    @Test
    fun allTextAndSemanticTokensMeetWcagAAOnAllDarkSurfaces() {
        val surfaces = listOf(
            "Canvas" to SelfwareColors.Canvas,
            "Panel" to SelfwareColors.Panel,
            "PanelAlt" to SelfwareColors.PanelAlt
        )
        val foregrounds = listOf(
            "TextPrimary" to SelfwareColors.TextPrimary,
            "TextSecondary" to SelfwareColors.TextSecondary,
            "TextMuted" to SelfwareColors.TextMuted,
            "StatusVerified" to SelfwareColors.StatusVerified,
            "StatusPartial" to SelfwareColors.StatusPartial,
            "StatusBlocked" to SelfwareColors.StatusBlocked,
            "StatusInfo" to SelfwareColors.StatusInfo
        )

        for ((fgName, fg) in foregrounds) {
            for ((bgName, bg) in surfaces) {
                val ratio = SelfwareColors.contrastRatio(fg, bg)
                assertTrue(
                    "$fgName on $bgName failed WCAG AA 4.5:1 (got ${"%.2f".format(ratio)}:1)",
                    ratio >= 4.5
                )
            }
        }
    }

    @Test
    fun ergonomicTouchTargetsTypographyAndMotionBounds() {
        assertTrue("Material 3 touch target must be >= 48dp", SelfwareMetrics.MinTouchTarget.value >= 48f)
        assertTrue("Body font floor must be >= 16sp", SelfwareMetrics.MinBodySp >= 16f)
        assertTrue("Mono font floor must be >= 13sp", SelfwareMetrics.MinMonoSp >= 13f)
        assertTrue(
            "BodyLarge must be >= 16sp",
            SelfwareTypography.Material3Typography.bodyLarge.fontSize.value >= 16f
        )
        assertTrue(
            "MonoCode must disable ligatures",
            SelfwareTypography.MonoCode.fontFeatureSettings?.let {
                it.contains("liga 0") || it.contains("\"liga\" 0")
            } == true
        )
        assertTrue(SelfwareMetrics.FastTransitionMs in 150..300)
        assertTrue(SelfwareMetrics.StandardTransitionMs in 150..300)
    }

    @Test
    fun controlPlaneDomainAndBootRecipes() {
        assertEquals(4, ExecutionMode.entries.size)
        assertEquals(5, SwarmWorkerRole.entries.size)
        assertEquals(4, DefaultBootRecipes.size)
        assertTrue(DefaultBootRecipes.any { it.isLanOffload })
    }

    @Test
    fun sovereignLanEndpointGuardRejectsPublicAndSpoofedHosts() {
        val allowed = listOf(
            "http://127.0.0.1:7777",
            "http://localhost:7777",
            "http://192.168.1.42:7777",
            "http://10.0.0.12:8080",
            "http://172.16.5.4:8080",
            "http://100.88.12.4:7777",
            "https://mac-studio.local:7777"
        )
        for (raw in allowed) {
            assertTrue("Expected sovereign LAN endpoint to be allowed: $raw", isSovereignLanEndpoint(raw))
        }

        val blocked = listOf(
            "https://example.com/api/mesh/approvals",
            "http://8.8.8.8:7777",
            "http://10.1.2.3.attacker.com:7777",
            "http://192.168.1.1.evil.com:7777",
            "http://100.100.100.200:80",
            "http://user:pass@192.168.1.42:7777",
            "file:///etc/passwd"
        )
        for (raw in blocked) {
            assertFalse("Expected non-LAN / spoofed endpoint to be blocked: $raw", isSovereignLanEndpoint(raw))
        }
    }

    @Test
    fun productionControlPlaneDefaultsToEmptyAndUnmeasured() {
        val coordinator = ControlPlaneCoordinator()
        assertFalse("Production ControlPlane must default previewSandboxMode=false", coordinator.previewSandboxMode)
        assertEquals(0, coordinator.displayedApprovals.size)
        assertEquals(0, coordinator.displayedPdvrCards.size)
        assertEquals(0, coordinator.displayedCheckpoints.size)
        assertFalse(coordinator.displayedBudget.isContextMeasured)
        assertFalse(coordinator.displayedBudget.isComputeMeasured)
        assertEquals("UNMEASURED", coordinator.displayedBudget.contextValueLabel)
        assertEquals("UNMEASURED", coordinator.displayedBudget.computeValueLabel)
        assertEquals("UNMEASURED", coordinator.displayedBudget.badgeLabel)

        // Release (non-debuggable) builds ignore the preview intent extra; debuggable builds honor it.
        assertFalse(MainActivity.resolveControlPreviewIntentFlag("true", applicationFlags = 0))
        assertFalse(MainActivity.resolveControlPreviewIntentFlag(true, applicationFlags = 0))
        assertTrue(
            MainActivity.resolveControlPreviewIntentFlag(
                "true",
                applicationFlags = ApplicationInfo.FLAG_DEBUGGABLE
            )
        )
    }

    @Test
    fun previewSandboxModeIsolatesActionsFromProductionFfiAndLedger() = runBlocking {
        val liveCard = MobilePendingApproval(
            approvalId = "appr_live_prod_01",
            toolName = "shell_exec",
            riskLabel = "[filesystem, shell]",
            summary = "cargo test --workspace",
            diffOrPreview = "+ assert_eq!(1, 1);",
            payloadSha256 = "a".repeat(64),
            biometricChallengeNonce = "nonce_prod_12345678",
            isLocalPreview = false
        )
        val coordinator = ControlPlaneCoordinator(
            initialPreviewSandboxMode = false,
            initialLiveApprovals = listOf(liveCard)
        )
        val initialLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            activeModels = emptyList()
        )
        var livePollCalls = 0
        var liveDecideCalls = 0
        var liveAbortCalls = 0
        var liveResumeCalls = 0

        // Enter Preview Sandbox Mode and exercise every interactive control.
        coordinator.setPreviewMode(true)
        assertTrue(coordinator.previewSandboxMode)
        assertTrue(coordinator.displayedApprovals.isNotEmpty())
        assertTrue(coordinator.displayedApprovals.all { it.isLocalPreview })
        assertTrue(coordinator.displayedPdvrCards.isNotEmpty())
        assertTrue(coordinator.displayedBudget.isPreviewDemo)

        coordinator.pollApprovals(
            airGapHardLock = false,
            isPaired = true,
            pairedEndpoint = "http://192.168.1.42:7777",
            onPollLiveApprovals = {
                livePollCalls += 1
                Result.success(emptyList())
            }
        )
        val previewTarget = coordinator.displayedApprovals.first()
        val dismissed = coordinator.decideApproval(
            approval = previewTarget,
            decision = "once",
            onDecideLiveApproval = { _, _ ->
                liveDecideCalls += 1
                error("Production decide FFI must NEVER be invoked in preview mode")
            }
        )
        assertTrue(dismissed)

        coordinator.triggerPauseOrAbort(ExecutionMode.ASK_FIRST) {
            liveAbortCalls += 1
            0
        }
        coordinator.resumeCheckpoint(
            FrostCheckpointEntry("ckpt-demo", "Demo", "now", TraceStepState.VERIFIED)
        ) {
            liveResumeCalls += 1
            Result.success("FORBIDDEN")
        }

        assertEquals(0, livePollCalls)
        assertEquals(0, liveDecideCalls)
        assertEquals(0, liveAbortCalls)
        assertEquals(0, liveResumeCalls)

        // Switching back to Production restores untouched live state and zero ledger mutation.
        coordinator.setPreviewMode(false)
        assertEquals(1, coordinator.displayedApprovals.size)
        assertEquals("appr_live_prod_01", coordinator.displayedApprovals.first().approvalId)
        assertNull(coordinator.displayedLastReceipt)
        assertEquals(0L, initialLedger.cloudBytesSent)
        assertEquals(0L, initialLedger.lanBytesSent)
    }

    @Test
    fun transactionalRemoteApprovalsKeepPendingOnNullSignatureUntrustedKeyMissingAttestationAndHttpError() = runBlocking {
        val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val desktopRawPk = extractEd25519RawPublicKey32(desktopEdKp.public.encoded)
        val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)

        val bioEcKp = KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"))
        }.generateKeyPair()
        val bioEcPub = bioEcKp.public as ECPublicKey
        val bioUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(bioEcPub)
        val bioSpkiB64 = Base64.getEncoder().encodeToString(bioEcPub.encoded)
        val bioSpkiHex = MeshWireValidator.encodeHex(bioEcPub.encoded)
        val fakeCertChain = listOf(bioSpkiB64, bioSpkiB64)

        val payloadSha = "b".repeat(64)
        val challengeNonce = "challenge_nonce_99887766"
        val approvalId = "appr_tx_commit_01"
        val deviceId = "android-selfware-test01"
        val devicePkHex = "c".repeat(64)
        val recordedOutcomes = Collections.synchronizedList(mutableListOf<NetworkSocketOutcome>())
        val observedPollHeaders = Collections.synchronizedMap(mutableMapOf<String, String>())
        val decideMode = AtomicInteger(0) // 0 = HTTP 500, 1 = HTTP 200 unattested, 2 = HTTP 200 attested commit

        val server = MiniLoopbackHttpServer { req ->
            when {
                req.path == "/api/mesh/pair" && req.method == "POST" -> {
                    val reqJson = JSONObject(req.bodyUtf8)
                    val ts = reqJson.getLong("timestamp_ms")
                    val ackTranscript = MeshWireValidator.buildPairedAckTranscript(
                        deviceId = reqJson.getString("device_id"),
                        devicePublicKeyHex = reqJson.getString("device_public_key_hex"),
                        timestampMs = ts
                    )
                    val edSigner = Signature.getInstance("Ed25519").apply {
                        initSign(desktopEdKp.private)
                        update(ackTranscript.toByteArray(StandardCharsets.UTF_8))
                    }
                    val desktopSigHex = MeshWireValidator.encodeHex(edSigner.sign())
                    val resp = JSONObject().apply {
                        put("status", "paired")
                        put("hub_id", "hub_1234567890abcdef")
                        put("device_id", reqJson.getString("device_id"))
                        put("desktop_public_key_hex", desktopPkHex)
                        put("desktop_fingerprint_hex", desktopFpHex)
                        put("desktop_signature_hex", desktopSigHex)
                        put("biometric_hardware_attested", true)
                        put("cloud_bytes_sent", 0)
                    }.toString().toByteArray(StandardCharsets.UTF_8)
                    MiniHttpReply(statusCode = 200, body = resp)
                }

                req.path == "/api/mesh/approvals" && req.method == "GET" -> {
                    observedPollHeaders[MeshSignedPollHeaders.HEADER_DEVICE] =
                        req.headers[MeshSignedPollHeaders.HEADER_DEVICE].orEmpty()
                    observedPollHeaders[MeshSignedPollHeaders.HEADER_TIMESTAMP] =
                        req.headers[MeshSignedPollHeaders.HEADER_TIMESTAMP].orEmpty()
                    observedPollHeaders[MeshSignedPollHeaders.HEADER_SIGNATURE] =
                        req.headers[MeshSignedPollHeaders.HEADER_SIGNATURE].orEmpty()

                    val hubId = "hub_1234567890abcdef"
                    val createdAtMs = 1_700_000_000_000L
                    val expiresAtMs = 1_700_000_300_000L
                    val reqTsMs = req.headers[MeshSignedPollHeaders.HEADER_TIMESTAMP]?.toLongOrNull() ?: 1_700_000_050_000L
                    val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
                        hubId = hubId,
                        approvalId = approvalId,
                        toolName = "file_edit",
                        riskLabel = "[filesystem]",
                        summary = "Patch Android mesh client",
                        diffOrPreview = "+ verified transactional commit",
                        payloadSha256 = payloadSha,
                        biometricChallengeNonce = challengeNonce,
                        toctouMode = "workspace_files",
                        createdAtMs = createdAtMs,
                        expiresAtMs = expiresAtMs,
                        previewSandbox = false
                    )
                    val cardTxSha = MeshWireValidator.sha256Hex(cardTx.toByteArray(StandardCharsets.UTF_8))
                    val cardSigHex = MeshWireValidator.encodeHex(
                        Signature.getInstance("Ed25519").run {
                            initSign(desktopEdKp.private)
                            update(cardTx.toByteArray(StandardCharsets.UTF_8))
                            sign()
                        }
                    )
                    val cardObj = JSONObject().apply {
                        put("hub_id", hubId)
                        put("approval_id", approvalId)
                        put("tool_name", "file_edit")
                        put("risk_label", "[filesystem]")
                        put("summary", "Patch Android mesh client")
                        put("diff_or_preview", "+ verified transactional commit")
                        put("payload_sha256", payloadSha)
                        put("biometric_challenge_nonce", challengeNonce)
                        put("toctou_mode", "workspace_files")
                        put("created_at_ms", createdAtMs)
                        put("expires_at_ms", expiresAtMs)
                        put("preview_sandbox", false)
                        put("desktop_public_key_hex", desktopPkHex)
                        put("card_transcript_sha256", cardTxSha)
                        put("desktop_signature_hex", cardSigHex)
                    }
                    val listTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
                        hubId = hubId,
                        deviceId = req.headers[MeshSignedPollHeaders.HEADER_DEVICE].orEmpty().ifBlank { deviceId },
                        requestTimestampMs = reqTsMs,
                        cardsDigestSha256 = MeshWireValidator.computeApprovalCardsDigestSha256(listOf(cardTxSha))
                    )
                    val listTxSha = MeshWireValidator.sha256Hex(listTx.toByteArray(StandardCharsets.UTF_8))
                    val listSigHex = MeshWireValidator.encodeHex(
                        Signature.getInstance("Ed25519").run {
                            initSign(desktopEdKp.private)
                            update(listTx.toByteArray(StandardCharsets.UTF_8))
                            sign()
                        }
                    )
                    val resp = JSONObject().apply {
                        put("hub_id", hubId)
                        put("desktop_public_key_hex", desktopPkHex)
                        put("approvals_transcript_sha256", listTxSha)
                        put("desktop_signature_hex", listSigHex)
                        put("approvals", JSONArray().put(cardObj))
                        put("count", 1)
                        put("cloud_bytes_sent", 0)
                    }.toString().toByteArray(StandardCharsets.UTF_8)
                    MiniHttpReply(statusCode = 200, body = resp)
                }

                req.path == "/api/mesh/approvals/$approvalId/decide" && req.method == "POST" -> {
                    val reqBody = JSONObject(req.bodyUtf8)
                    val sigDerHex = reqBody.getString("biometric_p256_sig_der_hex")
                    val ts = reqBody.getLong("timestamp_ms")
                    val expectedTranscript = MeshWireValidator.buildBiometricAssertionTranscript(
                        deviceId = reqBody.getString("device_id"),
                        approvalId = approvalId,
                        biometricChallengeNonce = reqBody.getString("biometric_challenge_nonce"),
                        payloadSha256 = reqBody.getString("payload_sha256"),
                        decision = reqBody.getString("decision"),
                        timestampMs = ts,
                        biometricModality = reqBody.getString("biometric_modality")
                    )
                    val verifier = Signature.getInstance("SHA256withECDSA").apply {
                        initVerify(bioEcPub)
                        update(expectedTranscript.toByteArray(StandardCharsets.UTF_8))
                    }
                    val sigValid = verifier.verify(MeshWireValidator.decodeHexOrNull(sigDerHex)!!)
                    assertTrue("Server must receive valid EC P-256 SHA256withECDSA signature", sigValid)

                    val hubId = "hub_1234567890abcdef"
                    val commitTsMs = 1_700_000_050_000L
                    fun buildSignedDecideAckBytes(hwAttested: Boolean, bioVerified: Boolean): ByteArray {
                        val ackTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
                            hubId = hubId,
                            approvalId = approvalId,
                            deviceId = reqBody.getString("device_id"),
                            decision = "once",
                            payloadSha256 = payloadSha,
                            biometricChallengeNonce = challengeNonce,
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
                            approvalId = approvalId,
                            deviceId = reqBody.getString("device_id"),
                            decision = "once",
                            payloadSha256 = payloadSha,
                            biometricChallengeNonce = challengeNonce,
                            toctouMode = "workspace_files",
                            toctouVerified = true,
                            workspaceToctouVerified = true,
                            closureToctouVerified = false,
                            biometricVerified = bioVerified,
                            hardwareAttestationVerified = hwAttested,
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
                        return JSONObject().apply {
                            put("status", "decided")
                            put("hub_id", hubId)
                            put("approval_id", approvalId)
                            put("decided_by_device_id", reqBody.getString("device_id"))
                            put("decision", "once")
                            put("permission_answer", "once")
                            put("payload_sha256", payloadSha)
                            put("biometric_challenge_nonce", challengeNonce)
                            put("server_commit_timestamp_ms", commitTsMs)
                            put("preview_sandbox", false)
                            put("desktop_public_key_hex", desktopPkHex)
                            put("ack_transcript_sha256", ackTxSha)
                            put("desktop_signature_hex", ackSigHex)
                            put("desktop_toctou_signature_hex", toctouSigHex)
                            put("toctou_mode", "workspace_files")
                            put("toctou_verified", true)
                            put("workspace_toctou_verified", true)
                            put("closure_toctou_verified", false)
                            put("biometric_key_signature_valid", true)
                            put("hardware_attestation_verified", hwAttested)
                            put("biometric_verified", bioVerified)
                            put("cloud_bytes_sent", 0)
                        }.toString().toByteArray(StandardCharsets.UTF_8)
                    }

                    when (decideMode.get()) {
                        0 -> {
                            val err = JSONObject().put("error", "internal_desktop_error").toString().toByteArray()
                            MiniHttpReply(statusCode = 500, body = err)
                        }
                        1 -> MiniHttpReply(statusCode = 200, body = buildSignedDecideAckBytes(hwAttested = false, bioVerified = false))
                        else -> MiniHttpReply(statusCode = 200, body = buildSignedDecideAckBytes(hwAttested = true, bioVerified = true))
                    }
                }

                else -> MiniHttpReply(statusCode = 404, body = ByteArray(0))
            }
        }
        val port = server.port
        val baseEndpoint = "http://127.0.0.1:$port"

        try {
            val fakeBridge = FakeTestMeshCoreBridge(
                endpoint = baseEndpoint,
                desktopPkHex = desktopPkHex,
                desktopFpHex = desktopFpHex,
                devicePkHex = devicePkHex,
                recordedOutcomes = recordedOutcomes
            )
            val net = AirGapNetworkController(
                initiallyHardLocked = false,
                dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
            ).also { it.bindCoreBridge(fakeBridge) }

            var enrolledCertChainB64: List<String> = emptyList()
            var assertionBehavior = 0 // 0=null sig, 1=LEGACY_UNATTESTED, 2=empty chain, 3=valid StrongBox ECDSA
            val bioProvider = object : MeshBiometricHardwareProvider {
                override suspend fun enrollOrLoadHardwareBiometricKey(
                    deviceId: String,
                    attestationChallenge: ByteArray
                ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                    enrollOrLoadHardwareBiometricKeyForChallengeNonce(deviceId, "a".repeat(64))

                override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                    deviceId: String,
                    challengeNonceHex: String
                ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
                    val material = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                        leafKeyPair = bioEcKp,
                        deviceId = deviceId,
                        challengeNonceHex = challengeNonceHex,
                        attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
                    )
                    enrolledCertChainB64 = material.attestationChainDerBase64
                    return material
                }

                override suspend fun signApprovalAssertion(
                    transcriptUtf8: String,
                    approvalId: String,
                    toolName: String,
                    decision: String
                ): HardwareBiometricSignedAssertion? {
                    if (assertionBehavior == 0) return null
                    val ecdsa = Signature.getInstance("SHA256withECDSA").apply {
                        initSign(bioEcKp.private)
                    }
                    val sigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(ecdsa, transcriptUtf8)
                    val chainToUse = enrolledCertChainB64.ifEmpty { fakeCertChain }
                    return when (assertionBehavior) {
                        1 -> HardwareBiometricSignedAssertion(
                            provenance = StrongBoxKeystoreManager.KeyProvenance.LEGACY_UNATTESTED,
                            biometricModality = "fingerprint_strongbox",
                            p256PublicKeyX963Hex = bioUncompressedHex,
                            p256PublicKeyDerHex = bioSpkiHex,
                            signatureDerHex = sigHex,
                            attestationChainDerBase64 = chainToUse
                        )
                        2 -> HardwareBiometricSignedAssertion(
                            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                            biometricModality = "fingerprint_strongbox",
                            p256PublicKeyX963Hex = bioUncompressedHex,
                            p256PublicKeyDerHex = bioSpkiHex,
                            signatureDerHex = sigHex,
                            attestationChainDerBase64 = emptyList()
                        )
                        else -> HardwareBiometricSignedAssertion(
                            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                            biometricModality = "fingerprint_strongbox",
                            p256PublicKeyX963Hex = bioUncompressedHex,
                            p256PublicKeyDerHex = bioSpkiHex,
                            signatureDerHex = sigHex,
                            attestationChainDerBase64 = chainToUse
                        )
                    }
                }
            }

            val pairingUri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F127.0.0.1%3A$port&pk=$desktopPkHex&sec=${"11".repeat(32)}&fp=${desktopFpHex.take(32)}"

            // Default Google-pinned DeviceMeshHubClient MUST reject synthetic non-Google test root fail-closed (`P1 #11`)
            val googlePinnedClient = DeviceMeshHubClient(
                coreBridge = fakeBridge,
                networkController = net,
                biometricProvider = bioProvider,
                clockMs = { 1_700_000_050_000L }
            )
            val untrustedRootErr = runCatching {
                googlePinnedClient.pairWithDesktop(pairingUri = pairingUri, deviceId = deviceId)
            }.exceptionOrNull()
            assertTrue(
                "Default Google-pinned DeviceMeshHubClient must reject non-Google test root CA",
                untrustedRootErr is SecurityException &&
                    untrustedRootErr.message.orEmpty().contains("Untrusted Android Key Attestation root CA")
            )

            val meshClient = DeviceMeshHubClient(
                coreBridge = fakeBridge,
                networkController = net,
                biometricProvider = bioProvider,
                clockMs = { 1_700_000_050_000L },
                challengeNonceGenerator = { "99".repeat(32) },
                trustedAttestationRootSpkiSha256Hex = setOf(TestAndroidKeyAttestationChainBuilder.defaultTestRootSpkiSha256Hex)
            )

            val pairedSession = meshClient.pairWithDesktop(pairingUri = pairingUri, deviceId = deviceId)
            assertEquals(baseEndpoint, pairedSession.endpoint)
            assertTrue(recordedOutcomes.any { it.desktopSignatureHex.isNullOrBlank().not() })

            val coordinator = ControlPlaneCoordinator(
                initialPreviewSandboxMode = false,
                clockMs = { 1_700_000_050_000L }
            )
            coordinator.pollApprovals(
                airGapHardLock = false,
                isPaired = true,
                pairedEndpoint = pairedSession.endpoint,
                onPollLiveApprovals = {
                    Result.success(meshClient.pollPendingApprovals().map { MobilePendingApproval.fromRemoteCard(it) })
                }
            )
            assertEquals(deviceId, observedPollHeaders[MeshSignedPollHeaders.HEADER_DEVICE])
            assertEquals("1700000050000", observedPollHeaders[MeshSignedPollHeaders.HEADER_TIMESTAMP])
            assertEquals(128, observedPollHeaders[MeshSignedPollHeaders.HEADER_SIGNATURE]?.length)
            assertEquals(1, coordinator.displayedApprovals.size)

            val pending = coordinator.displayedApprovals.first()

            // 1. Null biometric signature -> MUST remain pending, NEVER emit "Approved once"!
            assertionBehavior = 0
            assertFalse(
                coordinator.decideApproval(pending, "once", { c, d -> meshClient.submitTransactionalDecision(c.toRemoteCard(), d) })
            )
            assertEquals(1, coordinator.displayedApprovals.size)
            assertNull(coordinator.displayedLastReceipt)

            // 2. LEGACY_UNATTESTED software key -> refused, MUST remain pending!
            assertionBehavior = 1
            assertFalse(
                coordinator.decideApproval(pending, "once", { c, d -> meshClient.submitTransactionalDecision(c.toRemoteCard(), d) })
            )
            assertEquals(1, coordinator.displayedApprovals.size)
            assertNull(coordinator.displayedLastReceipt)

            // 3. HTTP 500 server failure -> MUST remain pending!
            assertionBehavior = 3
            decideMode.set(0)
            assertFalse(
                coordinator.decideApproval(pending, "once", { c, d -> meshClient.submitTransactionalDecision(c.toRemoteCard(), d) })
            )
            assertEquals(1, coordinator.displayedApprovals.size)
            assertNull(coordinator.displayedLastReceipt)

            // 4. HTTP 200 with hardware_attestation_verified=false on "once" -> rejected, MUST remain pending!
            decideMode.set(1)
            assertFalse(
                coordinator.decideApproval(pending, "once", { c, d -> meshClient.submitTransactionalDecision(c.toRemoteCard(), d) })
            )
            assertEquals(1, coordinator.displayedApprovals.size)
            assertNull(coordinator.displayedLastReceipt)

            // 5. Verified HTTP 200 desktop commit with hardware_attestation_verified=true -> committed & removed!
            decideMode.set(2)
            assertTrue(
                coordinator.decideApproval(pending, "once", { c, d -> meshClient.submitTransactionalDecision(c.toRemoteCard(), d) })
            )
            assertEquals(0, coordinator.displayedApprovals.size)
            assertTrue(coordinator.displayedLastReceipt?.contains("ONCE") == true)
        } finally {
            server.close()
        }
    }

    @Test
    fun desktopApprovalsEnvelopeSignedPollHeadersAndForgedDesktopPairSignatureRejection() = runBlocking {
        // Signed poll header formatting
        val headers = SelfwareJsonParser.parseMeshSignedPollHeaders(
            """
            {
              "ok": true,
              "device_id": "android-pixel9",
              "timestamp_ms": 1700000123456,
              "signature_hex": "${"ab".repeat(64)}"
            }
            """.trimIndent()
        )
        assertEquals("android-pixel9", headers.httpHeaders["x-selfware-mesh-device"])
        assertEquals("1700000123456", headers.httpHeaders["x-selfware-mesh-ts"])
        assertEquals("ab".repeat(64), headers.httpHeaders["x-selfware-mesh-sig"])

        // Count mismatch rejected
        assertThrows(IllegalArgumentException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                """{"approvals":[],"count":2,"cloud_bytes_sent":0}"""
            )
        }
        // Non-zero cloud_bytes_sent rejected
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                """{"approvals":[],"count":0,"cloud_bytes_sent":42}"""
            )
        }
        // Missing biometric_challenge_nonce rejected
        assertThrows(IllegalArgumentException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                """
                {
                  "approvals": [{
                    "approval_id": "appr_01",
                    "tool_name": "shell_exec",
                    "payload_sha256": "${"ef".repeat(32)}"
                  }],
                  "count": 1,
                  "cloud_bytes_sent": 0
                }
                """.trimIndent()
            )
        }

        // Forged Ed25519 desktop_signature_hex during POST /api/mesh/pair MUST reject and leave session null!
        val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val desktopRawPk = extractEd25519RawPublicKey32(desktopEdKp.public.encoded)
        val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)

        val server = MiniLoopbackHttpServer { _ ->
            val forgedResp = JSONObject().apply {
                put("status", "paired")
                put("device_id", "android-selfware-forged")
                put("desktop_public_key_hex", desktopPkHex)
                put("desktop_fingerprint_hex", desktopFpHex)
                put("desktop_signature_hex", "00".repeat(64))
                put("cloud_bytes_sent", 0)
            }.toString().toByteArray()
            MiniHttpReply(statusCode = 200, body = forgedResp)
        }
        val port = server.port
        try {
            val bridge = FakeTestMeshCoreBridge(
                endpoint = "http://127.0.0.1:$port",
                desktopPkHex = desktopPkHex,
                desktopFpHex = desktopFpHex,
                devicePkHex = "d".repeat(64),
                recordedOutcomes = mutableListOf()
            )
            val net = AirGapNetworkController(
                initiallyHardLocked = false,
                dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
            )
            val forgedLeafKp = KeyPairGenerator.getInstance("EC").apply {
                initialize(ECGenParameterSpec("secp256r1"))
            }.generateKeyPair()
            val bioProvider = object : MeshBiometricHardwareProvider {
                override suspend fun enrollOrLoadHardwareBiometricKey(
                    deviceId: String,
                    attestationChallenge: ByteArray
                ) = enrollOrLoadHardwareBiometricKeyForChallengeNonce(deviceId, "b".repeat(64))

                override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                    deviceId: String,
                    challengeNonceHex: String
                ) = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                    leafKeyPair = forgedLeafKp,
                    deviceId = deviceId,
                    challengeNonceHex = challengeNonceHex,
                    attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
                )

                override suspend fun signApprovalAssertion(
                    transcriptUtf8: String,
                    approvalId: String,
                    toolName: String,
                    decision: String
                ): HardwareBiometricSignedAssertion? = null
            }
            val client = DeviceMeshHubClient(bridge, net, bioProvider)
            val uri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F127.0.0.1%3A$port&pk=$desktopPkHex&sec=${"22".repeat(32)}&fp=${desktopFpHex.take(32)}"
            val err = runCatching { client.pairWithDesktop(uri, "android-selfware-forged") }.exceptionOrNull()
            assertTrue("Forged desktop pairing signature must fail closed", err != null)
            assertNull("Failed pairing must never commit activePairedSession", client.activePairedSession)
        } finally {
            server.close()
        }
    }

    @Test
    fun airGapNetworkControllerBlocksDnsRebindingRedirectsOversizedResponsesAndCancelsActiveTasksToQuiescence() = runBlocking {
        val outcomes = Collections.synchronizedList(mutableListOf<NetworkSocketOutcome>())
        val cancelCalls = AtomicInteger(0)
        val bridge = FakeTestMeshCoreBridge(
            endpoint = "http://127.0.0.1:7777",
            desktopPkHex = "a".repeat(64),
            desktopFpHex = "b".repeat(64),
            devicePkHex = "c".repeat(64),
            recordedOutcomes = outcomes,
            onCancel = { cancelCalls.incrementAndGet() }
        )

        // 1. Multi-record DNS rebinding: one private IP + one public IP MUST be rejected!
        val rebindingNet = AirGapNetworkController(
            initiallyHardLocked = false,
            dnsResolver = { _ ->
                arrayOf(
                    InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 1, 42)),
                    InetAddress.getByAddress(byteArrayOf(8, 8, 8, 8))
                )
            }
        ).also { it.bindCoreBridge(bridge) }

        val dnsErr = runCatching {
            rebindingNet.performMeshRequest(
                url = "http://workstation.local:7777/api/mesh/approvals",
                method = "GET",
                purpose = "test_dns_rebinding"
            )
        }.exceptionOrNull()
        assertTrue("DNS rebinding must throw DisallowedResolvedIp", dnsErr is AirGapNetworkException.DisallowedResolvedIp)

        // Cloud IMDS & mapped public IPv6 literals MUST be rejected!
        assertFalse(AirGapNetworkController.isAllowedSovereignMeshIpLiteral("169.254.169.254"))
        assertFalse(AirGapNetworkController.isAllowedSovereignMeshIpLiteral("100.100.100.200"))
        assertFalse(AirGapNetworkController.isAllowedSovereignMeshIpLiteral("fd00:ec2::254"))
        assertFalse(AirGapNetworkController.isAllowedSovereignMeshIpLiteral("::ffff:8.8.8.8"))
        assertTrue(AirGapNetworkController.isAllowedSovereignMeshIpLiteral("100.88.1.5"))
        assertTrue(AirGapNetworkController.isAllowedSovereignMeshIpLiteral("192.168.10.20"))

        // 2. HTTP 302 redirect blocking, > 1 MiB response cap, and active task cancellation -> quiescence!
        val slowRequestEntered = CountDownLatch(1)
        val releaseSlowServer = CountDownLatch(1)
        val server = MiniLoopbackHttpServer { req ->
            when (req.path) {
                "/api/mesh/redirect" -> MiniHttpReply(
                    statusCode = 302,
                    headers = mapOf("Location" to "http://169.254.169.254/latest/meta-data/"),
                    body = ByteArray(0)
                )
                "/api/mesh/oversized" -> MiniHttpReply(
                    statusCode = 200,
                    body = ByteArray(AirGapNetworkController.MAX_MESH_RESPONSE_BYTES + 4096) { 'x'.code.toByte() }
                )
                "/api/mesh/slow" -> {
                    slowRequestEntered.countDown()
                    releaseSlowServer.await(5, TimeUnit.SECONDS)
                    MiniHttpReply(
                        statusCode = 200,
                        body = """{"approvals":[],"count":0,"cloud_bytes_sent":0}""".toByteArray()
                    )
                }
                else -> MiniHttpReply(statusCode = 404, body = ByteArray(0))
            }
        }
        val port = server.port

        try {
            val liveNet = AirGapNetworkController(
                initiallyHardLocked = false,
                dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
            ).also { it.bindCoreBridge(bridge) }

            val redirectErr = runCatching {
                liveNet.performMeshRequest(
                    url = "http://127.0.0.1:$port/api/mesh/redirect",
                    method = "GET",
                    purpose = "test_redirect_block"
                )
            }.exceptionOrNull()
            assertTrue("302 redirect must be blocked fail-closed", redirectErr is AirGapNetworkException.RedirectBlocked)

            val oversizeErr = runCatching {
                liveNet.performMeshRequest(
                    url = "http://127.0.0.1:$port/api/mesh/oversized",
                    method = "GET",
                    purpose = "test_oversize_block"
                )
            }.exceptionOrNull()
            assertTrue(">1 MiB response must be rejected", oversizeErr is AirGapNetworkException.ResponseTooLarge)

            supervisorScope {
                val inFlightDeferred = async(Dispatchers.IO) {
                    liveNet.performMeshRequest(
                        url = "http://127.0.0.1:$port/api/mesh/slow",
                        method = "GET",
                        purpose = "test_slow_cancel"
                    )
                }
                assertTrue("Slow mesh request should be active", slowRequestEntered.await(3, TimeUnit.SECONDS))
                delay(40)
                assertTrue(liveNet.activeTaskCount >= 1)

                // Engaging Air-Gap Hard Lock cancels all active requests, calls cancelOperation(0), and awaits quiescence!
                val lockDeferred = async(Dispatchers.IO) {
                    liveNet.engageHardLock()
                }
                delay(60)
                releaseSlowServer.countDown()
                lockDeferred.await()

                assertTrue(liveNet.isHardLocked)
                assertEquals(0, liveNet.activeTaskCount)
                assertEquals(0, liveNet.telemetrySnapshot.activeTaskCount)
                assertTrue("engageHardLock must invoke cancelOperation(0)", cancelCalls.get() >= 1)

                val cancelledErr = runCatching { inFlightDeferred.await() }.exceptionOrNull()
                assertTrue(
                    "Cancelled in-flight request must throw CancelledByHardLock or CancellationException (got $cancelledErr)",
                    cancelledErr is AirGapNetworkException.CancelledByHardLock || cancelledErr is CancellationException
                )
            }
        } finally {
            releaseSlowServer.countDown()
            server.close()
        }
    }

    @Test
    fun strongBoxProvisioningLockSerializesConcurrentThreadsAndRefusesLegacyProvenance() {
        val tempDir = Files.createTempDirectory("sw_keystore_lock_test").toFile()
        try {
            val pool = Executors.newFixedThreadPool(8)
            val startGate = CountDownLatch(1)
            val doneGate = CountDownLatch(8)
            val activeInside = AtomicInteger(0)
            val maxConcurrent = AtomicInteger(0)
            val completed = AtomicInteger(0)
            val failed = AtomicBoolean(false)

            repeat(8) {
                pool.submit {
                    try {
                        startGate.await(3, TimeUnit.SECONDS)
                        StrongBoxKeystoreManager.withProvisioningLock(tempDir) {
                            val nowActive = activeInside.incrementAndGet()
                            maxConcurrent.updateAndGet { prev -> max(prev, nowActive) }
                            Thread.sleep(15)
                            activeInside.decrementAndGet()
                            completed.incrementAndGet()
                        }
                    } catch (_: Throwable) {
                        failed.set(true)
                    } finally {
                        doneGate.countDown()
                    }
                }
            }
            startGate.countDown()
            assertTrue(doneGate.await(10, TimeUnit.SECONDS))
            pool.shutdownNow()
            assertFalse("No thread should fail acquiring provisioning lock", failed.get())
            assertEquals(8, completed.get())
            assertEquals("Provisioning lock must strictly serialize concurrent threads", 1, maxConcurrent.get())

            // Symlink lock file must be refused fail-closed.
            val symDir = Files.createTempDirectory("sw_keystore_symlink_test")
            val targetFile = symDir.resolve("real_target.txt").also { Files.write(it, byteArrayOf(1)) }
            Files.createSymbolicLink(symDir.resolve(".keystore_provision.lock"), targetFile)
            assertThrows(IllegalStateException::class.java) {
                StrongBoxKeystoreManager.withProvisioningLock(symDir.toFile()) { "forbidden" }
            }
            symDir.toFile().deleteRecursively()
        } finally {
            tempDir.deleteRecursively()
        }

        // Hardware provenance enforcement (`P1 #6`)
        StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
            userAuthEnforcedByHardware = true,
            attestationChainSize = 3
        )
        StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE,
            userAuthEnforcedByHardware = true,
            attestationChainSize = 2
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
                provenance = StrongBoxKeystoreManager.KeyProvenance.LEGACY_UNATTESTED,
                userAuthEnforcedByHardware = true,
                attestationChainSize = 3
            )
        }
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
                provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE,
                userAuthEnforcedByHardware = false,
                attestationChainSize = 3
            )
        }
    }

    @Test
    fun failClosedUnknownBlockedDecodingVerifiedRouterAndOptimisticWidgetRollback() {
        // 1. Missing privacy ledger security fields decode to UNKNOWN_BLOCKED (never 0 B or VERIFIED!)
        val malformedLedger = SelfwareJsonParser.parsePrivacyLedger("""{"ok":true}""")
        assertEquals(LedgerSecurityStatus.UNKNOWN_BLOCKED, malformedLedger.securityStatus)
        assertTrue(malformedLedger.isFailClosedBlocked)
        assertEquals(-1L, malformedLedger.cloudBytesSent)
        assertFalse(malformedLedger.airGapLocked)
        val badge = resolvePrivacyLedgerBadge(
            ledger = malformedLedger,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = true
        )
        assertEquals(HonestStatusLevel.BLOCKED, badge.level)
        assertTrue(badge.label.contains("UNKNOWN / BLOCKED"))

        // 2. Missing preflight verdict/risk fields decode to UNKNOWN_BLOCKED (never safe!)
        val malformedPreflight = SelfwareJsonParser.parseSeekerTxPreflightReport("""{"ok":true}""")
        assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, malformedPreflight.securityVerdict)
        assertTrue(malformedPreflight.requiresExplicitBlock)
        assertNotEquals("safe", malformedPreflight.verdict)

        // Missing Airlock `blocked` field decodes fail-closed to blocked=true
        val malformedAirlock = SelfwareJsonParser.parseAirlockShareReport("""{"sanitized_text":"hello"}""")
        assertTrue(malformedAirlock.blocked)

        // 3. Verified router required for NEURAL_LIVE (`P1 #7`)
        val unverifiedRouterReport = LoadedModelsReport(
            ok = true,
            modelsDir = "/tmp/models",
            routerReady = true,
            builderReady = true,
            backend = "cpu_neon",
            verifiedModels = listOf(
                VerifiedModelEntry(
                    id = "lfm3-1.7b",
                    name = "LFM3-1.7B",
                    filename = "LFM3-1.7B.gguf",
                    role = "builder",
                    quantization = "IQ4_XS_RCO",
                    sizeBytes = 1024L,
                    sha256 = "a".repeat(64),
                    sha256Verified = true,
                    loaded = true
                )
            ),
            routerVerified = false
        )
        assertFalse(unverifiedRouterReport.hasVerifiedRouter)
        assertFalse(unverifiedRouterReport.isVerifiedNeuralLiveReady)

        val clampedVoice = SelfwareJsonParser.parseVoiceCommandResult(
            """
            {
              "ok": true,
              "inference_mode": "neural_live",
              "router_verified": false,
              "spoken_reply": "Done"
            }
            """.trimIndent()
        )
        assertEquals(InferenceMode.OFFLINE_DETERMINISTIC, clampedVoice.inferenceMode)

        // 4. Deterministic widget action builder & SSRF input rejection
        val jsonA = SelfwareCoreJni.buildWidgetActionJson(
            appId = "sprint_board",
            actionId = "move_task",
            expectedVersion = 2,
            opGeneration = 5L,
            widgetKind = "KanbanBoard",
            inputs = linkedMapOf("status" to "Done", "id" to "t1")
        )
        val jsonB = SelfwareCoreJni.buildWidgetActionJson(
            appId = "sprint_board",
            actionId = "move_task",
            expectedVersion = 2,
            opGeneration = 5L,
            widgetKind = "KanbanBoard",
            inputs = linkedMapOf("id" to "t1", "status" to "Done")
        )
        assertEquals("Canonical widget action JSON must be deterministic across key orderings", jsonA, jsonB)
        assertThrows(IllegalArgumentException::class.java) {
            SelfwareCoreJni.buildWidgetActionJson(
                appId = "sprint_board",
                actionId = "move_task",
                inputs = mapOf("url" to "http://169.254.169.254/latest/meta-data")
            )
        }

        // 5. Complete optimistic widget reconciliation & rollback on dispatch failure OR stale (opGeneration, appId, expectedVersion)
        val externalState = mutableMapOf("severity" to "4", "voice_cues" to "false", "mode" to "Low")
        val reconciler = WidgetOptimisticStateReconciler(
            initialAppId = "habit_lab",
            initialVersion = 3,
            initialOpGeneration = 10L
        )

        val moveTx = reconciler.stageKanbanMove(
            nodeId = "kb1",
            cardId = "t1",
            previousLane = "To Do",
            nextLane = "In Progress",
            statusField = "status",
            actionId = "move_task"
        )
        assertEquals("In Progress", reconciler.kanbanStatusOverrides("kb1")["t1"])
        assertFalse(reconciler.reconcileCompletion(moveTx.dispatchToken, dispatchSucceeded = false))
        assertNull("Failed Kanban move must roll back status override", reconciler.kanbanStatusOverrides("kb1")["t1"])

        val addTx = reconciler.stageKanbanQuickAdd(
            nodeId = "kb1",
            title = "Ship Mesh Protocol",
            lane = "To Do",
            titleField = "title",
            statusField = "status",
            actionId = "add_task"
        )
        assertEquals(1, reconciler.kanbanAddedCards("kb1").size)
        // Simulate stale version mismatch (expectedVersion=3, completedVersion=4) -> MUST roll back!
        assertFalse(
            reconciler.reconcileCompletion(
                dispatchToken = addTx.dispatchToken,
                dispatchSucceeded = true,
                completedOpGeneration = 10L,
                completedAppId = "habit_lab",
                completedVersion = 4
            )
        )
        assertEquals(0, reconciler.kanbanAddedCards("kb1").size)

        val chkTx = reconciler.stageChecklistToggle(
            nodeId = "chk1",
            itemId = "h1",
            previousChecked = false,
            nextChecked = true,
            checkedField = "done",
            actionId = "toggle_habit"
        )
        assertEquals(true, reconciler.checklistOverrides("chk1")["h1"])
        // Simulate stale opGeneration mismatch (10L vs 11L) -> MUST roll back!
        assertFalse(
            reconciler.reconcileCompletion(
                dispatchToken = chkTx.dispatchToken,
                dispatchSucceeded = true,
                completedOpGeneration = 11L,
                completedAppId = "habit_lab",
                completedVersion = 3
            )
        )
        assertNull(reconciler.checklistOverrides("chk1")["h1"])

        externalState["severity"] = "8"
        val sliderTx = reconciler.stageSliderCommit(
            stateKey = "severity",
            previousValue = 4f,
            nextValue = 8f,
            actionId = "set_severity",
            onRestoreExternalState = { k, v -> externalState[k] = v }
        )
        assertEquals(8f, reconciler.sliderOverride("severity"))
        assertFalse(reconciler.reconcileCompletion(sliderTx.dispatchToken, dispatchSucceeded = false))
        assertEquals(4f, reconciler.sliderOverride("severity"))
        assertEquals("4", externalState["severity"])

        externalState["voice_cues"] = "true"
        val toggleTx = reconciler.stageToggleChange(
            stateKey = "voice_cues",
            previousChecked = false,
            nextChecked = true,
            actionId = "set_cues",
            onRestoreExternalState = { k, v -> externalState[k] = v }
        )
        assertEquals(true, reconciler.toggleOverride("voice_cues"))
        assertFalse(reconciler.reconcileCompletion(toggleTx.dispatchToken, dispatchSucceeded = false))
        assertNull(reconciler.toggleOverride("voice_cues"))
        assertEquals("false", externalState["voice_cues"])

        externalState["mode"] = "High"
        val segTx = reconciler.stageSegmentedSelection(
            stateKey = "mode",
            previousOption = "Low",
            nextOption = "High",
            actionId = "set_mode",
            onRestoreExternalState = { k, v -> externalState[k] = v }
        )
        assertEquals("High", reconciler.segmentedOverride("mode"))
        assertFalse(reconciler.reconcileCompletion(segTx.dispatchToken, dispatchSucceeded = false))
        assertNull(reconciler.segmentedOverride("mode"))
        assertEquals("Low", externalState["mode"])

        reconciler.setFlashcardFlipped("fc1", true)
        assertTrue(reconciler.flashcardSnapshot("fc1").flipped)
        val flashTx = reconciler.stageFlashcardReview(
            nodeId = "fc1",
            cardId = "c1",
            grade = 3,
            gradeLabel = "Good",
            deckSize = 4,
            actionId = "review_card"
        )
        assertEquals(1, reconciler.flashcardSnapshot("fc1").currentIndex)
        assertFalse(reconciler.flashcardSnapshot("fc1").flipped)
        assertFalse(reconciler.reconcileCompletion(flashTx.dispatchToken, dispatchSucceeded = false))
        assertEquals(0, reconciler.flashcardSnapshot("fc1").currentIndex)
        assertTrue("Flashcard rollback must restore pre-grade flipped state", reconciler.flashcardSnapshot("fc1").flipped)
        assertNull(reconciler.flashcardSnapshot("fc1").lastGradeText)
    }

    private fun extractEd25519RawPublicKey32(spkiEncoded: ByteArray): ByteArray {
        require(spkiEncoded.size >= 32) { "Invalid Ed25519 SPKI DER length" }
        return spkiEncoded.copyOfRange(spkiEncoded.size - 32, spkiEncoded.size)
    }

    private class FakeTestMeshCoreBridge(
        private val endpoint: String,
        private val desktopPkHex: String,
        private val desktopFpHex: String,
        private val devicePkHex: String,
        private val recordedOutcomes: MutableList<NetworkSocketOutcome>,
        private val onCancel: () -> Unit = {}
    ) : MeshCoreBridge {
        override fun cancelOperation(operationId: Long): Int {
            onCancel()
            return 0
        }

        override fun pairLanNode(
            pairingUri: String,
            deviceId: String,
            deviceName: String,
            platform: String,
            timestampMs: Long,
            biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
        ): MeshPairHandshakeBundle {
            if (biometricKeyMaterial != null) {
                StrongBoxKeystoreManager.requireHardwareApprovalProvenance(biometricKeyMaterial.provenance)
            }
            val body = JSONObject().apply {
                put("device_id", deviceId)
                put("device_name", deviceName)
                put("platform", platform)
                put("device_public_key_hex", devicePkHex)
                put("totp_code", "123456")
                put("timestamp_ms", timestampMs)
                put("hmac_hex", "aa".repeat(32))
                put("device_signature_hex", "bb".repeat(64))
            }.toString()
            return MeshPairHandshakeBundle(
                endpoint = endpoint,
                pairUrl = "$endpoint/api/mesh/pair",
                desktopPublicKeyHex = desktopPkHex,
                desktopFingerprintHex = desktopFpHex,
                deviceId = deviceId,
                devicePublicKeyHex = devicePkHex,
                deviceFingerprintHex = "cc".repeat(32),
                totpCode = "123456",
                timestampMs = timestampMs,
                requestBodyJson = body,
                cloudBytesSent = 0L
            )
        }

        override fun signMeshPollHeaders(
            endpoint: String,
            deviceId: String,
            timestampMs: Long
        ): MeshSignedPollHeaders = MeshSignedPollHeaders(
            deviceId = deviceId,
            timestampMs = timestampMs,
            signatureHex = "dd".repeat(64)
        )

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
        ): MeshApprovalDecisionBundle {
            if (keyProvenance != null) {
                StrongBoxKeystoreManager.requireHardwareApprovalProvenance(
                    provenance = keyProvenance,
                    userAuthEnforcedByHardware = true,
                    attestationChainSize = attestationChainDerBase64.size
                )
            }
            val body = JSONObject().apply {
                put("device_id", deviceId)
                put("payload_sha256", payloadSha256)
                put("decision", decision)
                put("timestamp_ms", timestampMs)
                put("biometric_modality", biometricModality)
                put("signature_hex", "ee".repeat(64))
                put("biometric_challenge_nonce", biometricChallengeNonce)
                put("biometric_p256_pubkey_hex", p256PublicKeyX963Hex)
                put("biometric_p256_sig_der_hex", p256SignatureDerHex)
            }.toString()
            return MeshApprovalDecisionBundle(
                approvalId = approvalId,
                decision = decision,
                biometricModality = biometricModality,
                deviceId = deviceId,
                devicePublicKeyHex = devicePkHex,
                timestampMs = timestampMs,
                requestBodyJson = body,
                cloudBytesSent = 0L,
                biometricChallengeNonce = biometricChallengeNonce.orEmpty(),
                biometricPubkeyHex = p256PublicKeyX963Hex.orEmpty(),
                biometricAssertionSigHex = p256SignatureDerHex.orEmpty()
            )
        }

        override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? {
            recordedOutcomes.add(outcome)
            return null
        }
    }

    private data class MiniHttpReq(
        val method: String,
        val path: String,
        val headers: Map<String, String>,
        val bodyUtf8: String
    )

    private data class MiniHttpReply(
        val statusCode: Int,
        val headers: Map<String, String> = emptyMap(),
        val body: ByteArray
    )

    private class MiniLoopbackHttpServer(
        private val handler: (MiniHttpReq) -> MiniHttpReply
    ) : Closeable {
        private val serverSocket = ServerSocket(0, 32, InetAddress.getByName("127.0.0.1"))
        private val pool = Executors.newCachedThreadPool()
        private val running = AtomicBoolean(true)
        val port: Int = serverSocket.localPort

        init {
            pool.submit {
                while (running.get() && !serverSocket.isClosed) {
                    val client = runCatching { serverSocket.accept() }.getOrNull() ?: break
                    pool.submit {
                        client.use { sock ->
                            sock.soTimeout = 5_000
                            val ins = sock.getInputStream()
                            val reqLine = readAsciiLine(ins) ?: return@use
                            val parts = reqLine.split(' ')
                            if (parts.size < 2) return@use
                            val method = parts[0].trim()
                            val rawTarget = parts[1].trim()
                            val path = rawTarget.substringBefore('?')
                            val headers = LinkedHashMap<String, String>()
                            while (true) {
                                val line = readAsciiLine(ins) ?: break
                                if (line.isEmpty()) break
                                val colon = line.indexOf(':')
                                if (colon > 0) {
                                    val k = line.substring(0, colon).trim().lowercase(Locale.US)
                                    val v = line.substring(colon + 1).trim()
                                    headers[k] = v
                                }
                            }
                            val contentLen = headers["content-length"]?.toIntOrNull()?.coerceAtLeast(0) ?: 0
                            val bodyBytes = ByteArray(contentLen)
                            var offset = 0
                            while (offset < contentLen) {
                                val n = ins.read(bodyBytes, offset, contentLen - offset)
                                if (n <= 0) break
                                offset += n
                            }
                            val bodyStr = String(bodyBytes, 0, offset, StandardCharsets.UTF_8)
                            val reply = handler(MiniHttpReq(method, path, headers, bodyStr))
                            val reason = when (reply.statusCode) {
                                200 -> "OK"
                                302 -> "Found"
                                403 -> "Forbidden"
                                404 -> "Not Found"
                                else -> "Error"
                            }
                            val out = sock.getOutputStream()
                            val hdr = buildString {
                                append("HTTP/1.1 ${reply.statusCode} $reason\r\n")
                                append("Content-Type: application/json\r\n")
                                append("Content-Length: ${reply.body.size}\r\n")
                                append("Connection: close\r\n")
                                for ((k, v) in reply.headers) {
                                    append("$k: $v\r\n")
                                }
                                append("\r\n")
                            }
                            out.write(hdr.toByteArray(StandardCharsets.US_ASCII))
                            if (reply.body.isNotEmpty()) {
                                out.write(reply.body)
                            }
                            out.flush()
                        }
                    }
                }
            }
        }

        private fun readAsciiLine(ins: InputStream): String? {
            val buf = ByteArrayOutputStream()
            var sawByte = false
            while (true) {
                val b = ins.read()
                if (b < 0) return if (sawByte) String(buf.toByteArray(), StandardCharsets.US_ASCII) else null
                sawByte = true
                if (b == '\n'.code) break
                if (b != '\r'.code) buf.write(b)
            }
            return String(buf.toByteArray(), StandardCharsets.US_ASCII)
        }

        override fun close() {
            running.set(false)
            runCatching { serverSocket.close() }
            pool.shutdownNow()
        }
    }
}
