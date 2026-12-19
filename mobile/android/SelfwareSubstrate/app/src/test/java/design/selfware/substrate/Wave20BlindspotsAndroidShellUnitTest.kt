package design.selfware.substrate

import android.content.pm.ApplicationInfo
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareBiometricSignedAssertion
import design.selfware.substrate.bridge.LanTlsServerPin
import design.selfware.substrate.bridge.MeshApprovalDecisionBundle
import design.selfware.substrate.bridge.MeshBiometricHardwareProvider
import design.selfware.substrate.bridge.MeshCoreBridge
import design.selfware.substrate.bridge.MeshPairHandshakeBundle
import design.selfware.substrate.bridge.MeshProtocolVerificationException
import design.selfware.substrate.bridge.MeshRemoteApprovalCard
import design.selfware.substrate.bridge.MeshSignedPollHeaders
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PinnedLanServerTrustManager
import design.selfware.substrate.bridge.PreflightFinding
import design.selfware.substrate.bridge.PreflightSecurityVerdict
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SeekerTxPreflightReport
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.TransactionalDecisionOutcome
import design.selfware.substrate.ui.AndroidModelCatalogEntry
import design.selfware.substrate.ui.ControlPlaneCoordinator
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LiveApprovalLifecycleState
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelDownloadState
import design.selfware.substrate.ui.PairedDesktopNodeSummary
import design.selfware.substrate.ui.SovereignLanControlClient
import design.selfware.substrate.ui.Swpqp1MultiQrEngine
import design.selfware.substrate.ui.WidgetOptimisticStateReconciler
import design.selfware.substrate.ui.buildCanonicalFsrs5ReviewInputs
import design.selfware.substrate.ui.downloadResumableSha256
import design.selfware.substrate.ui.estimateHttpRequestTxBytes
import design.selfware.substrate.ui.recoverInterruptedModelInstallIfNeeded
import design.selfware.substrate.ui.resolveAuthoritativeLanByteAccounting
import design.selfware.substrate.ui.resolvePrivacyLedgerBadge
import design.selfware.substrate.ui.sanitizePairedDesktopEndpointOrNull
import design.selfware.substrate.ui.shouldRenderControlPreviewModeToggle
import design.selfware.substrate.ui.verifyAndInstallDownloadedPartFile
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
import java.net.InetAddress
import java.net.SocketTimeoutException
import java.net.URL
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.util.Base64
import java.util.Collections
import java.util.Date
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

class Wave20BlindspotsAndroidShellUnitTest {

    private fun hexToBytes(hex: String): ByteArray {
        val clean = hex.trim()
        return ByteArray(clean.length / 2) { i ->
            clean.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }
    }

    private fun signEnrollmentTranscriptHex(
        leafKp: KeyPair,
        deviceId: String,
        challengeNonceHex: String
    ): String {
        val transcript = MeshWireValidator.buildHardwareBiometricAttestationTranscript(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        ).toByteArray(StandardCharsets.UTF_8)
        val sig = Signature.getInstance(StrongBoxKeystoreManager.ECDSA_SHA256_ALGORITHM).apply {
            initSign(leafKp.private)
            update(transcript)
        }.sign()
        return MeshWireValidator.encodeHex(sig)
    }

    private fun buildTestBiometricKeyMaterial(
        leafKp: KeyPair,
        rootKp: KeyPair,
        deviceId: String,
        challengeNonceHex: String,
        nowMs: Long = System.currentTimeMillis()
    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
        val challengeBytes = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        val chainHex = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = challengeBytes,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = Date(nowMs - 60_000L),
            notAfter = Date(nowMs + 3_600_000L)
        )
        val enrollmentSigHex = signEnrollmentTranscriptHex(
            leafKp = leafKp,
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex
        )
        val leafUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(
            leafKp.public as ECPublicKey
        )
        val rootUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(
            rootKp.public as ECPublicKey
        )
        val chainB64 = chainHex.map { hex ->
            Base64.getEncoder().encodeToString(hexToBytes(hex))
        }
        return StrongBoxKeystoreManager.MeshBiometricKeyMaterial(
            alias = "selfware_mesh_bio_test",
            publicKeyUncompressedHex = leafUncompressedHex,
            publicKeySpkiDerBase64 = Base64.getEncoder().encodeToString(leafKp.public.encoded),
            attestationChallengeSha256Hex = MeshWireValidator.encodeHex(challengeBytes),
            attestationChainDerBase64 = chainB64,
            attestationRootPubkeyHex = rootUncompressedHex,
            securityLevel = StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX,
            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
            userAuthEnforcedByHardware = true,
            x509ChainDerHex = chainHex,
            biometricEnrollmentSignatureHex = enrollmentSigHex,
            challengeNonceHex = challengeNonceHex,
            deviceId = deviceId,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
        )
    }

    // =========================================================================
    // A. P0 #1a & #1d — Nested hardware_attestation & Keymaster AuthorizationList
    // =========================================================================

    @Test
    fun p0_1a_nestedHardwareAttestationEnvelopeCarriesAllRequiredFieldsAndChallengeNonce() {
        val tempDir = Files.createTempDirectory("sw_w20_p0_1a").toFile()
        try {
            val deviceId = "pixel9-pro-strongbox-01"
            val challengeNonceHex = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
            val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val nowMs = 1_760_000_000_000L
            val bioMaterial = buildTestBiometricKeyMaterial(
                leafKp = leafKp,
                rootKp = rootKp,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                nowMs = nowMs
            )

            val capturedNativeRequest = AtomicReference<String?>(null)
            val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val desktopRawPk = desktopEdKp.public.encoded.takeLast(32).toByteArray()
            val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
            val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)
            val pairUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.50%3A8787&pk=$desktopPkHex&sec=${"11".repeat(32)}&fp=$desktopFpHex"

            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "models"),
                vaultDir = File(tempDir, "vault")
            ) { _, payloadJson ->
                capturedNativeRequest.set(payloadJson)
                JSONObject().apply {
                    put("ok", true)
                    put("endpoint", "https://192.168.1.50:8787")
                    put("pair_url", "https://192.168.1.50:8787/api/mesh/pair")
                    put("device_id", deviceId)
                    put("device_public_key_hex", "22".repeat(32))
                    put("desktop_public_key_hex", desktopPkHex)
                    put("desktop_fingerprint_hex", desktopFpHex)
                    put("timestamp_ms", nowMs)
                    put("totp_code", "123456")
                    put("hmac_proof_hex", "33".repeat(32))
                    put("device_signature_hex", "44".repeat(64))
                    put("cloud_bytes_sent", 0L)
                    put("request_body_json", payloadJson)
                }.toString()
            }

            client.pairLanNode(
                pairingUri = pairUri,
                deviceId = deviceId,
                deviceName = "Pixel 9 Pro",
                platform = "android",
                timestampMs = nowMs,
                biometricKeyMaterial = bioMaterial
            )

            val rawPayload = capturedNativeRequest.get()
            assertNotNull("pairLanNode must invoke native bridge with JSON payload", rawPayload)
            val root = JSONObject(rawPayload!!)
            assertFalse("Top-level flattened biometric_p256_pubkey_hex must be omitted", root.has("biometric_p256_pubkey_hex"))
            assertTrue("Nested hardware_attestation JSON object is mandatory", root.has("hardware_attestation"))
            val hw = root.getJSONObject("hardware_attestation")
            assertEquals(StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1, hw.getString("attestation_format"))
            assertEquals(challengeNonceHex, hw.getString("challenge_nonce_hex"))
            assertEquals(bioMaterial.biometricEnrollmentSignatureHex, hw.getString("biometric_enrollment_signature_hex"))
            assertEquals(bioMaterial.publicKeyUncompressedHex, hw.getString("biometric_pubkey_hex"))
            assertFalse("Legacy attestation_root_pubkey_hex must be omitted from v1 hardware_attestation", hw.has("attestation_root_pubkey_hex"))
            assertFalse("Legacy attestation_cert_signature_hex must be omitted from v1 hardware_attestation", hw.has("attestation_cert_signature_hex"))
            assertEquals(StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX.wireValue, hw.getString("key_provenance"))
            assertTrue(hw.getBoolean("hardware_backed"))
            assertEquals(2, hw.getJSONArray("x509_chain_der_hex").length())
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun p0_1d_keymasterAuthorizationListEnforcesAllTagsAndRejectsEveryMutatedTag() {
        val deviceId = "android-km-audit-01"
        val challengeNonceHex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val rootKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val leafUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(
            leafKp.public as ECPublicKey
        )
        val challenge = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        val nowMs = 1_760_000_000_000L
        val notBefore = Date(nowMs - 60_000L)
        val notAfter = Date(nowMs + 3_600_000L)
        val nowDate = Date(nowMs)

        val baseHw = TestAndroidKeyAttestationChainBuilder.DEFAULT_HARDWARE_ENFORCED_BIOMETRIC_ELEMENTS
        val baseSw = TestAndroidKeyAttestationChainBuilder.DEFAULT_SOFTWARE_ENFORCED_ELEMENTS

        fun validateChain(
            hw: List<ByteArray> = baseHw,
            sw: List<ByteArray> = baseSw,
            expectedPkg: String? = "design.selfware.substrate"
        ) {
            val chain = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
                leafKp = leafKp,
                rootKp = rootKp,
                attestationChallenge = challenge,
                attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
                keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
                notBefore = notBefore,
                notAfter = notAfter,
                softwareEnforcedElements = sw,
                hardwareEnforcedElements = hw
            )
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = chain,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                requireEnrollmentSignature = false,
                validationTime = nowDate,
                expectedPackageName = expectedPkg
            )
        }

        // Baseline valid chain + explicit AUTH_TIMEOUT == 0 in both lists must pass
        validateChain()
        validateChain(
            hw = baseHw + TestAndroidKeyAttestationChainBuilder.AUTH_TIMEOUT_0S_DER,
            sw = baseSw + TestAndroidKeyAttestationChainBuilder.AUTH_TIMEOUT_0S_DER
        )

        // [1] KM_TAG_PURPOSE mutations: missing, empty, encrypt-only, or containing disallowed purpose (0=ENCRYPT)
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.filterNot { it.contentEquals(TestAndroidKeyAttestationChainBuilder.PURPOSE_SIGN_VERIFY_DER) })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.map {
                if (it.contentEquals(TestAndroidKeyAttestationChainBuilder.PURPOSE_SIGN_VERIFY_DER)) {
                    TestAndroidKeyAttestationChainBuilder.PURPOSE_EMPTY_DER
                } else it
            })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.map {
                if (it.contentEquals(TestAndroidKeyAttestationChainBuilder.PURPOSE_SIGN_VERIFY_DER)) {
                    TestAndroidKeyAttestationChainBuilder.PURPOSE_ENCRYPT_ONLY_DER
                } else it
            })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.map {
                if (it.contentEquals(TestAndroidKeyAttestationChainBuilder.PURPOSE_SIGN_VERIFY_DER)) {
                    TestAndroidKeyAttestationChainBuilder.PURPOSE_SIGN_PLUS_ENCRYPT_DER
                } else it
            })
        }

        // [2] KM_TAG_ALGORITHM mutations: missing or RSA (1 != 3)
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.filterNot { it.contentEquals(TestAndroidKeyAttestationChainBuilder.ALGORITHM_EC_DER) })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.map {
                if (it.contentEquals(TestAndroidKeyAttestationChainBuilder.ALGORITHM_EC_DER)) {
                    TestAndroidKeyAttestationChainBuilder.ALGORITHM_RSA_DER
                } else it
            })
        }

        // [5] KM_TAG_DIGEST mutations: missing, SHA-512-only without SHA_2_256(4), or DIGEST_NONE(0) in hw or sw
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.filterNot { it.contentEquals(TestAndroidKeyAttestationChainBuilder.DIGEST_SHA256_DER) })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.map {
                if (it.contentEquals(TestAndroidKeyAttestationChainBuilder.DIGEST_SHA256_DER)) {
                    TestAndroidKeyAttestationChainBuilder.DIGEST_SHA256_AND_NONE_DER
                } else it
            })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.map {
                if (it.contentEquals(TestAndroidKeyAttestationChainBuilder.DIGEST_SHA256_DER)) {
                    TestAndroidKeyAttestationChainBuilder.DIGEST_NONE_DER
                } else it
            })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(sw = baseSw + TestAndroidKeyAttestationChainBuilder.DIGEST_NONE_DER)
        }

        // [505] KM_TAG_AUTH_TIMEOUT > 0 in hardwareEnforced OR softwareEnforced -> rejected!
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw + TestAndroidKeyAttestationChainBuilder.AUTH_TIMEOUT_15S_DER)
        }
        assertThrows(SecurityException::class.java) {
            validateChain(sw = baseSw + TestAndroidKeyAttestationChainBuilder.AUTH_TIMEOUT_15S_DER)
        }

        // [702] KM_TAG_ORIGIN mutations: missing, IMPORTED(1) in hw, or IMPORTED(1) in sw
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.filterNot { it.contentEquals(TestAndroidKeyAttestationChainBuilder.ORIGIN_GENERATED_DER) })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(hw = baseHw.map {
                if (it.contentEquals(TestAndroidKeyAttestationChainBuilder.ORIGIN_GENERATED_DER)) {
                    TestAndroidKeyAttestationChainBuilder.ORIGIN_IMPORTED_DER
                } else it
            })
        }
        assertThrows(SecurityException::class.java) {
            validateChain(sw = baseSw + TestAndroidKeyAttestationChainBuilder.ORIGIN_IMPORTED_DER)
        }

        // [709] KM_TAG_ATTESTATION_APPLICATION_ID mutations: missing, wrong package name, or <32B signature digest
        assertThrows(SecurityException::class.java) {
            validateChain(sw = emptyList())
        }
        assertThrows(SecurityException::class.java) {
            validateChain(expectedPkg = "com.attacker.spoofed")
        }
        assertThrows(SecurityException::class.java) {
            validateChain(
                sw = listOf(
                    TestAndroidKeyAttestationChainBuilder.buildAttestationApplicationIdDer(
                        packageName = "design.selfware.substrate",
                        signatureDigest = ByteArray(16) { 0x42 }
                    )
                )
            )
        }
    }

    // =========================================================================
    // B. P0 #2a, #2b, #2c — Reconcilable Decision Envelope & Server Commit Time
    // =========================================================================

    @Test
    fun p0_2a_2b_2c_decisionEnvelopeDualToctouDelayedArrivalCommitTimestampAndStrictRequiredFields(): Unit = runBlocking {
        val desktopEdKp: KeyPair = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val desktopRawPk = desktopEdKp.public.encoded.takeLast(32).toByteArray()
        val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)
        val deviceId = "android-strongbox-mesh-02"
        val approvalId = "appr_closure_delay_01"
        val toolName = "closure_eval"
        val diff = "@@ -1 +1 @@\n-old\n+new"
        val payloadSha = SovereignLanChannelValidator.computeApprovalPayloadSha256(toolName, diff)

        val createdAtMs = 1_760_000_000_000L
        val serverCommitMs = 1_760_000_010_000L
        val expiresAtMs = 1_760_000_015_000L
        // HTTP response arrives 30s AFTER expiresAtMs due to mobile network latency!
        val delayedClientArrivalMs = expiresAtMs + 30_000L

        fun signTranscript(
            decision: String,
            answer: String,
            toctou: Boolean,
            commitTs: Long,
            toctouMode: String = "closure",
            workspaceToctou: Boolean = false,
            closureToctou: Boolean = true,
            idempotentReplay: Boolean = false
        ): String {
            val transcript = MeshWireValidator.buildDecideAckTranscript(
                approvalId = approvalId,
                deviceId = deviceId,
                decision = decision,
                permissionAnswer = answer,
                payloadSha256 = payloadSha,
                toctouMode = toctouMode,
                toctouVerified = toctou,
                workspaceToctouVerified = workspaceToctou,
                closureToctouVerified = closureToctou,
                idempotentReplay = idempotentReplay,
                hardwareAttestationVerified = true,
                decidedAtUnixMs = commitTs
            )
            val sig = Signature.getInstance("Ed25519").apply {
                initSign(desktopEdKp.private)
                update(transcript.toByteArray(StandardCharsets.UTF_8))
            }.sign()
            return MeshWireValidator.encodeHex(sig)
        }

        // 1. P0 #2a + #2b: Generic closure approval (toctou_mode="closure", toctou_verified=true, workspace_toctou_verified=false,
        // closure_toctou_verified=true) arriving AFTER expiresAtMs when server_commit_timestamp_ms < expiresAtMs -> SUCCEEDS!
        val closureDelayedAckJson = JSONObject().apply {
            put("status", "decided")
            put("approval_id", approvalId)
            put("decision", "once")
            put("permission_answer", "once")
            put("payload_sha256", payloadSha)
            put("toctou_mode", "closure")
            put("toctou_verified", true)
            put("workspace_toctou_verified", false)
            put("closure_toctou_verified", true)
            put("idempotent_replay", false)
            put("biometric_key_signature_valid", true)
            put("hardware_attestation_verified", true)
            put("biometric_verified", true)
            put("decided_by_device_id", deviceId)
            put("server_commit_timestamp_ms", serverCommitMs)
            put("expires_at_unix_ms", expiresAtMs)
            put("desktop_public_key_hex", desktopPkHex)
            put("desktop_fingerprint_hex", desktopFpHex)
            put("desktop_signature_hex", signTranscript("once", "once", true, serverCommitMs))
            put("cloud_bytes_sent", 0)
        }.toString()

        val verifiedClosureAck = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
            json = closureDelayedAckJson,
            expectedApprovalId = approvalId,
            expectedPayloadSha256 = payloadSha,
            requestedDecision = "once",
            approvalExpiresAtUnixMs = expiresAtMs,
            approvalCreatedAtUnixMs = createdAtMs,
            nowUnixMs = delayedClientArrivalMs,
            expectedDeviceId = deviceId,
            expectedDesktopPublicKeyHex = desktopPkHex,
            requireDesktopSignature = true
        )
        assertTrue(verifiedClosureAck.toctouVerified)
        assertEquals(false, verifiedClosureAck.workspaceToctouVerified)
        assertEquals(true, verifiedClosureAck.closureToctouVerified)
        assertEquals(serverCommitMs, verifiedClosureAck.serverCommitTimestampMs)

        // Verify ControlPlaneCoordinator also commits the delayed response without reverting to pending
        val card = MobilePendingApproval(
            approvalId = approvalId,
            toolName = toolName,
            riskLabel = "[closure]",
            summary = "Closure approval",
            diffOrPreview = diff,
            payloadSha256 = payloadSha,
            serverNonce = "nonce_closure_0123456789abcdef",
            biometricChallengeNonce = "nonce_closure_0123456789abcdef",
            createdAtMs = createdAtMs,
            expiresAtMs = expiresAtMs,
            isLocalPreview = false
        )
        var simulatedClock = serverCommitMs - 1_000L
        val coordinator = ControlPlaneCoordinator(
            initialPreviewSandboxMode = false,
            initialLiveApprovals = listOf(card),
            clockMs = { simulatedClock }
        )
        val committed = coordinator.decideApproval(
            approval = card,
            decision = "once",
            nowUnixMs = simulatedClock,
            expectedDeviceId = deviceId,
            expectedDesktopPublicKeyHex = desktopPkHex,
            onDecideLiveApproval = { _, _ ->
                // Advance clock past expiresAtMs to simulate slow HTTP response transit
                simulatedClock = delayedClientArrivalMs
                TransactionalDecisionOutcome(
                    committed = true,
                    keepPending = false,
                    approvalId = approvalId,
                    decision = "once",
                    serverAck = verifiedClosureAck,
                    verifiedDeviceId = deviceId,
                    verifiedDesktopPublicKeyHex = desktopPkHex
                )
            }
        )
        assertTrue("Valid server commit before expiry must succeed despite delayed HTTP arrival", committed)
        assertTrue(coordinator.displayedApprovals.isEmpty())

        // 2. P0 #2a negative: both workspace_toctou_verified=false AND closure_toctou_verified=false -> rejected!
        val bothFalseJson = JSONObject(closureDelayedAckJson).apply {
            put("workspace_toctou_verified", false)
            put("closure_toctou_verified", false)
        }.toString()
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = bothFalseJson,
                expectedApprovalId = approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "once",
                approvalExpiresAtUnixMs = expiresAtMs,
                nowUnixMs = serverCommitMs,
                expectedDeviceId = deviceId,
                expectedDesktopPublicKeyHex = desktopPkHex
            )
        }

        // 3. P0 #2c negative: missing permission_answer, missing cloud_bytes_sent, missing commit timestamp,
        // mismatched server_commit_timestamp_ms != decided_at_unix_ms, or missing decided_by_device_id -> rejected!
        for (missingField in listOf(
            "permission_answer",
            "cloud_bytes_sent",
            "server_commit_timestamp_ms",
            "decided_by_device_id",
            "toctou_verified"
        )) {
            val mutated = JSONObject(closureDelayedAckJson).apply { remove(missingField) }.toString()
            assertThrows("Missing '$missingField' must be rejected", Exception::class.java) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = mutated,
                    expectedApprovalId = approvalId,
                    expectedPayloadSha256 = payloadSha,
                    requestedDecision = "once",
                    approvalExpiresAtUnixMs = expiresAtMs,
                    nowUnixMs = serverCommitMs,
                    expectedDeviceId = deviceId,
                    expectedDesktopPublicKeyHex = desktopPkHex
                )
            }
        }

        val mismatchedTimestampsJson = JSONObject(closureDelayedAckJson).apply {
            put("decided_at_unix_ms", serverCommitMs - 500L)
        }.toString()
        assertThrows(Exception::class.java) {
            SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = mismatchedTimestampsJson,
                expectedApprovalId = approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "once",
                approvalExpiresAtUnixMs = expiresAtMs,
                nowUnixMs = serverCommitMs,
                expectedDeviceId = deviceId,
                expectedDesktopPublicKeyHex = desktopPkHex
            )
        }

        // Poll response missing cloud_bytes_sent MUST also be rejected (no optLong(..., 0L) fallback!)
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope("""{"approvals":[],"count":0}""")
        }
        Unit
    }

    // =========================================================================
    // C. P1 #6 — Honest Network Accounting, Pre-Response Header TX, & Ledger Degraded
    // =========================================================================

    @Test
    fun p1_6_honestNetworkAccountingOmitsLanBytesOnDownloadsPreResponseHeaderTxAndObservableLedgerDegraded(): Unit = runBlocking {
        // 1. Non-LAN download outcome MUST NOT emit lan_bytes_sent / lan_bytes_received
        val dlOutcome = NetworkSocketOutcome(
            purpose = "verified_model_download",
            url = "https://huggingface.co/selfware/models/resolve/main/router.gguf",
            finalUrl = "https://cas-bridge.xethub.hf.co/xet-bridge/blob123",
            method = "GET",
            statusCode = 200,
            txBytes = 180L,
            rxBytes = 4096L,
            estimatedHeaderTxBytes = 180L,
            measuredBodyTxBytes = 0L,
            unlockVerifiedDownloadWindow = true,
            osSocketMeasured = false
        )
        val dlJson = JSONObject(dlOutcome.toJsonString())
        assertFalse("verified_model_download must NOT emit lan_bytes_sent", dlJson.has("lan_bytes_sent"))
        assertFalse("verified_model_download must NOT emit lan_bytes_received", dlJson.has("lan_bytes_received"))
        assertEquals(180L, dlJson.getLong("estimated_header_tx_bytes"))
        assertEquals(0L, dlJson.getLong("measured_body_tx_bytes"))
        assertEquals(false, dlJson.getBoolean("os_socket_measured"))
        assertTrue(dlJson.getBoolean("unlock_verified_download_window"))
        assertEquals("https://huggingface.co/selfware/models/resolve/main/router.gguf", dlJson.getString("url"))
        assertEquals("https://cas-bridge.xethub.hf.co/xet-bridge/blob123", dlJson.getString("final_url"))

        // LAN purpose MUST continue emitting lan_bytes_sent / lan_bytes_received
        val lanOutcome = NetworkSocketOutcome(
            purpose = "mesh_lan_pair",
            url = "https://192.168.1.50:8787/api/mesh/pair",
            method = "POST",
            estimatedHeaderTxBytes = 140L,
            measuredBodyTxBytes = 360L,
            rxBytes = 256L
        )
        val lanJson = JSONObject(lanOutcome.toJsonString())
        assertFalse("Default null osSocketMeasured must omit os_socket_measured key", lanJson.has("os_socket_measured"))
        assertEquals(500L, lanJson.getLong("tx_bytes"))
        assertEquals(500L, lanJson.getLong("lan_bytes_sent"))
        assertEquals(256L, lanJson.getLong("lan_bytes_received"))

        // 2. Redirected HuggingFace download records canonical entry.downloadUrl + unlockVerifiedDownloadWindow=true,
        // AND failed/disconnected opened.responseCode STILL credits estimatedHeaderTxBytes > 0!
        val tempDir = Files.createTempDirectory("sw_w20_p1_6_dl").toFile()
        try {
            val body = "GGUF_PINNED_WEIGHTS_PAYLOAD".toByteArray(StandardCharsets.UTF_8)
            val entry = AndroidModelCatalogEntry(
                id = "w20-tx-model",
                displayName = "W20 TX Model",
                filename = "w20-tx-model.gguf",
                role = "Router",
                quantization = "Q4_K_M",
                approxSizeBytes = body.size.toLong(),
                minRamGiB = 4,
                expectedSha256 = MeshWireValidator.sha256Hex(body),
                expectedSizeBytes = body.size.toLong(),
                downloadUrl = "https://huggingface.co/selfware/test/resolve/main/w20-tx-model.gguf"
            )
            val cdnUrl = "https://cas-bridge.xethub.hf.co/xet-bridge-us/sha256-payload"
            val policy = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)

            // 2a. Redirect hop -> 200 OK: url MUST be canonical entry.downloadUrl, finalUrl == cdnUrl
            val redirectOutcomes = Collections.synchronizedList(mutableListOf<NetworkSocketOutcome>())
            downloadResumableSha256(
                entry = entry,
                modelsDir = tempDir,
                policyController = policy,
                dnsResolver = { arrayOf(InetAddress.getByAddress(byteArrayOf(34, 120, 10, 5))) },
                connectionFactory = { targetUrl ->
                    if (targetUrl.host == "huggingface.co") {
                        MiniStubHttpConnection(targetUrl, statusCode = 302, headers = mapOf("Location" to cdnUrl))
                    } else {
                        MiniStubHttpConnection(
                            targetUrl,
                            statusCode = 200,
                            body = body,
                            headers = mapOf("Content-Length" to body.size.toString())
                        )
                    }
                },
                onRecordNetworkOutcome = { redirectOutcomes += it },
                onState = {}
            )
            val redirRecorded = redirectOutcomes.single()
            assertEquals(entry.downloadUrl, redirRecorded.url)
            assertEquals(cdnUrl, redirRecorded.finalUrl)
            assertTrue(redirRecorded.unlockVerifiedDownloadWindow)
            val expectedTwoHopTx = estimateHttpRequestTxBytes("GET", URL(entry.downloadUrl), mapOf("User-Agent" to "SelfwareSubstrateAndroid/1.0")) +
                estimateHttpRequestTxBytes("GET", URL(cdnUrl), mapOf("User-Agent" to "SelfwareSubstrateAndroid/1.0"))
            assertEquals(expectedTwoHopTx, redirRecorded.estimatedHeaderTxBytes)
            assertEquals(expectedTwoHopTx, redirRecorded.txBytes)

            // 2b. Disconnected / timeout inside opened.responseCode -> STILL records estimatedHeaderTxBytes > 0!
            val timeoutOutcomes = Collections.synchronizedList(mutableListOf<NetworkSocketOutcome>())
            File(tempDir, entry.filename).delete()
            downloadResumableSha256(
                entry = entry,
                modelsDir = tempDir,
                policyController = policy,
                dnsResolver = { arrayOf(InetAddress.getByAddress(byteArrayOf(34, 120, 10, 5))) },
                connectionFactory = { targetUrl ->
                    MiniStubHttpConnection(
                        targetUrl,
                        statusCode = 500,
                        throwOnResponseCode = SocketTimeoutException("Read timed out after sending GET headers")
                    )
                },
                onRecordNetworkOutcome = { timeoutOutcomes += it },
                onState = {}
            )
            val failedOutcome = timeoutOutcomes.single()
            val expectedSingleHopTx = estimateHttpRequestTxBytes(
                "GET",
                URL(entry.downloadUrl),
                mapOf("User-Agent" to "SelfwareSubstrateAndroid/1.0")
            )
            assertEquals("Failed HTTP attempt must still credit transmitted header TX bytes", expectedSingleHopTx, failedOutcome.estimatedHeaderTxBytes)
            assertEquals(expectedSingleHopTx, failedOutcome.txBytes)
            assertNull(failedOutcome.osSocketMeasured)

            // 3. Observable ledgerDegraded = true when recordNetworkOutcome returns ok=false or throws
            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "models"),
                vaultDir = File(tempDir, "vault")
            ) { _, _ -> null }
            client.nativeRecordNetworkOutcomeOverride = { _, _ ->
                """{"ok":false,"error":"ledger_poisoned","ledger_degraded":true}"""
            }
            val controller = AirGapNetworkController(initiallyHardLocked = false)
            controller.bindCoreBridge(client)
            assertFalse(client.ledgerDegraded)
            assertFalse(controller.isLedgerDegraded)

            controller.emitOutcome(lanOutcome)

            assertTrue("SelfwareSubstrateClient must set ledgerDegraded=true on failed recordNetworkOutcome", client.ledgerDegraded)
            assertTrue("AirGapNetworkController must expose ledgerDegraded=true", controller.isLedgerDegraded)
            assertTrue(controller.telemetrySnapshot.ledgerDegraded)

            val cleanLedger = PrivacyLedger(
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                airGapLocked = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                activeModels = emptyList(),
                lanBytesReceived = 0L
            )
            val badge = resolvePrivacyLedgerBadge(
                ledger = cleanLedger,
                airGapHardLock = true,
                sovereignLanPairingEnabled = false,
                uidTxBytes = 0L,
                ledgerMeasured = true,
                ledgerDegraded = controller.telemetrySnapshot.ledgerDegraded
            )
            assertEquals("LEDGER DEGRADED", badge.label)
            assertEquals(HonestStatusLevel.PARTIAL, badge.level)
            val accounting = resolveAuthoritativeLanByteAccounting(
                ledger = cleanLedger,
                ledgerMeasured = true,
                socketTelemetry = controller.telemetrySnapshot,
                hasCoreBridgeBound = true
            )
            assertFalse(accounting.measured)
            assertEquals("ledger_degraded", accounting.accountingSource)
        } finally {
            tempDir.deleteRecursively()
        }
    }

    // =========================================================================
    // D. P1 #8a, #8b, #8c, #8d — Preview Gating, Bounded Drain, .bak Restore, Preflight & Pairing Rollback
    // =========================================================================

    @Test
    fun p1_8a_8b_8c_8d_previewDefaultsBoundedDrainDeferredDestroyBakRestoreSeekerFailClosedAndPairingRollback(): Unit = runBlocking {
        // 1. P1 #8a: Release builds hide preview toggle; omitting SELFWARE_PREVIEW_SANDBOX on onNewIntent resets state to false!
        assertFalse(shouldRenderControlPreviewModeToggle(allowDebugPreviewToggle = null, isContextDebuggable = false))
        assertTrue(shouldRenderControlPreviewModeToggle(allowDebugPreviewToggle = null, isContextDebuggable = true))
        assertFalse(shouldRenderControlPreviewModeToggle(allowDebugPreviewToggle = false, isContextDebuggable = true))

        val debugFlags = ApplicationInfo.FLAG_DEBUGGABLE
        val enabledPreview = MainActivity.computeNextControlPreviewIntentStates(
            extrasMap = mapOf(MainActivity.EXTRA_SELFWARE_PREVIEW_SANDBOX to true),
            applicationFlags = debugFlags
        )
        assertTrue(enabledPreview.first)
        // New intent without SELFWARE_PREVIEW_SANDBOX resets preview state to false!
        val resetOnNewIntent = MainActivity.computeNextControlPreviewIntentStates(
            extrasMap = emptyMap(),
            applicationFlags = debugFlags
        )
        assertFalse("Omitting SELFWARE_PREVIEW_SANDBOX on onNewIntent must reset preview state to false", resetOnNewIntent.first)
        assertFalse(resetOnNewIntent.second)
        // Release build (applicationFlags = 0) ignores preview extra even when passed!
        val releaseIgnored = MainActivity.computeNextControlPreviewIntentStates(
            extrasMap = mapOf(MainActivity.EXTRA_SELFWARE_PREVIEW_SANDBOX to true),
            applicationFlags = 0
        )
        assertFalse(releaseIgnored.first)

        // 2. P1 #8b: Lock-free cancelOperation + bounded closeWithBoundedDrain + deferred nativeDestroy on releaseHandle
        val tempDir = Files.createTempDirectory("sw_w20_p1_8").toFile()
        try {
            val destroyCount = AtomicInteger(0)
            val cancelCount = AtomicInteger(0)
            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "models"),
                vaultDir = File(tempDir, "vault")
            ) { _, _ -> null }
            client.nativeDestroyOverride = { destroyCount.incrementAndGet() }
            client.nativeCancelOperationOverride = { _, _ ->
                cancelCount.incrementAndGet()
                0
            }

            // Simulate an active FFI call holding activeCalls = 1
            val acquiredHandle = client.acquireHandleForTest()
            assertTrue(acquiredHandle != 0L)
            assertEquals(1, client.activeInFlightCallCount)

            // cancelOperation MUST execute lock-free and never block
            val cancelRc = client.cancelOperation(77L)
            assertEquals(0, cancelRc)
            assertEquals(1, cancelCount.get())

            // closeWithBoundedDrain times out cleanly while FFI call is active, deferring nativeDestroy (0 UAF!)
            val drainOutcome = client.closeWithBoundedDrain(timeoutMs = 25L)
            assertEquals(SelfwareSubstrateClient.DrainOutcome.TIMED_OUT_DEFERRED, drainOutcome)
            assertTrue(client.isDeferredDestroyPending)
            assertEquals("nativeDestroy MUST NOT run while activeCalls > 0", 0, destroyCount.get())

            // When the in-flight FFI call finishes and calls releaseHandle(), deferred nativeDestroy fires exactly once!
            client.releaseHandleForTest()
            assertFalse(client.isDeferredDestroyPending)
            assertEquals("Deferred nativeDestroy must fire immediately when activeCalls hits 0", 1, destroyCount.get())

            // 3. P1 #8c: recoverInterruptedModelInstallIfNeeded restores .bak even when corrupt dest is LARGER than .bak!
            val modelsDir = File(tempDir, "bak_models").apply { mkdirs() }
            val goodBytes = "VERIFIED_GOOD_GGUF_WEIGHTS_32B!!".toByteArray(StandardCharsets.UTF_8)
            val goodSha = MeshWireValidator.sha256Hex(goodBytes)
            val largerCorruptBytes = "CORRUPT_LARGER_TRUNCATED_OR_GARBAGE_GGUF_FILE_PAYLOAD_999999".toByteArray(StandardCharsets.UTF_8)
            assertTrue(largerCorruptBytes.size > goodBytes.size)

            val destFile = File(modelsDir, "router.gguf").apply { writeBytes(largerCorruptBytes) }
            val bakFile = File(modelsDir, "router.gguf.bak").apply { writeBytes(goodBytes) }

            val restored = recoverInterruptedModelInstallIfNeeded(
                dest = destFile.toPath(),
                expectedMinBytes = 1L,
                expectedSha256 = goodSha
            )
            assertTrue("Must restore .bak even when corrupt destination is larger than .bak", restored)
            assertFalse(bakFile.exists())
            assertEquals(goodSha, MeshWireValidator.sha256Hex(destFile.readBytes()))

            // Also test verifyAndInstallDownloadedPartFile post-move corruption rollback
            val newValidBytes = "NEW_VALID_MODEL_WEIGHTS_V2_PAYLOAD".toByteArray(StandardCharsets.UTF_8)
            val newValidSha = MeshWireValidator.sha256Hex(newValidBytes)
            val partFile = File(modelsDir, "router.gguf.part").apply { writeBytes(newValidBytes) }
            val catalogEntry = AndroidModelCatalogEntry(
                id = "router-bak",
                displayName = "Router",
                filename = "router.gguf",
                role = "Router",
                quantization = "Q4_K_M",
                approxSizeBytes = newValidBytes.size.toLong(),
                minRamGiB = 4,
                expectedSha256 = newValidSha,
                expectedSizeBytes = newValidBytes.size.toLong(),
                downloadUrl = "https://huggingface.co/selfware/test/resolve/main/router.gguf"
            )
            // 3a. Size mismatch during atomicMover -> throws & restores prior verified .bak!
            assertThrows(IllegalStateException::class.java) {
                verifyAndInstallDownloadedPartFile(
                    entry = catalogEntry,
                    partFile = partFile,
                    finalFile = destFile,
                    atomicMover = { src, dst ->
                        Files.deleteIfExists(src)
                        Files.write(dst, largerCorruptBytes)
                    }
                )
            }
            assertEquals("Prior verified .bak must be restored after size-mismatch move failure", goodSha, MeshWireValidator.sha256Hex(destFile.readBytes()))
            assertFalse(File(modelsDir, "router.gguf.bak").exists())

            // 3b. Same-size byte corruption during move -> post-relocation SHA-256 fails, returns Failed, and restores .bak!
            partFile.writeBytes(newValidBytes)
            val failedInstall = verifyAndInstallDownloadedPartFile(
                entry = catalogEntry,
                partFile = partFile,
                finalFile = destFile,
                atomicMover = { src, dst ->
                    val mutated = Files.readAllBytes(src)
                    mutated[0] = (mutated[0].toInt() xor 0xFF).toByte()
                    Files.deleteIfExists(src)
                    Files.write(dst, mutated)
                }
            )
            assertTrue(failedInstall is ModelDownloadState.Failed)
            assertEquals("Prior verified .bak must be restored after post-move SHA-256 failure", goodSha, MeshWireValidator.sha256Hex(destFile.readBytes()))
            assertFalse(File(modelsDir, "router.gguf.bak").exists())

            // 4. P1 #8d: seekerTxPreflight fail-closed on UnsatisfiedLinkError / JSONException / empty / ok=false
            try {
                for (overrideFn in listOf<(String) -> String?>(
                    { throw UnsatisfiedLinkError("dlopen failed") },
                    { "" },
                    { null },
                    { "{not-valid-json" },
                    { """{"ok":false,"error":"decoder_unavailable"}""" }
                )) {
                    SelfwareCoreJni.nativeSeekerTxPreflightOverride = overrideFn
                    val report = SelfwareCoreJni.seekerTxPreflight("""{"instructions":[]}""")
                    assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, report.securityVerdict)
                    assertEquals("UNKNOWN_BLOCKED", report.verdict)
                    assertEquals("unknown", report.riskLevel)
                    assertTrue(report.requiresExplicitBlock)
                }
            } finally {
                SelfwareCoreJni.nativeSeekerTxPreflightOverride = null
            }

            // reconcileConsistentVerdict: medium/moderate upgrades ALLOW -> WARN; high/critical/block finding rejects ALLOW -> UNKNOWN_BLOCKED;
            // BLOCK / UNKNOWN_BLOCKED never exposes "low" or "safe" risk badge!
            assertEquals(
                PreflightSecurityVerdict.WARN,
                PreflightSecurityVerdict.reconcileConsistentVerdict("allow", "medium", requiresExplicitBlock = false)
            )
            assertEquals(
                PreflightSecurityVerdict.WARN,
                PreflightSecurityVerdict.reconcileConsistentVerdict("safe", "moderate", requiresExplicitBlock = false)
            )
            assertEquals(
                PreflightSecurityVerdict.UNKNOWN_BLOCKED,
                PreflightSecurityVerdict.reconcileConsistentVerdict(
                    rawVerdict = "allow",
                    rawRiskLevel = "low",
                    requiresExplicitBlock = false,
                    findings = listOf(PreflightFinding(code = "drain", severity = "high", summary = "High severity finding"))
                )
            )
            val blockWithLowRisk = SeekerTxPreflightReport(
                rawRiskLevel = "low",
                rawVerdict = "block",
                rawRequiresExplicitBlock = true
            )
            assertEquals("high", blockWithLowRisk.riskLevel)
            val unknownWithSafeRisk = SeekerTxPreflightReport(
                rawRiskLevel = "safe",
                rawVerdict = "unknown_blocked",
                rawRequiresExplicitBlock = true
            )
            assertEquals("unknown", unknownWithSafeRisk.riskLevel)

            // 5. P1 #8d: pairWithDesktopLan restores snapshot ONLY when native paired_mesh_session.desktop_ack_verified == true!
            val nowMs = 1_760_000_000_000L
            val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val desktopRawPk = desktopEdKp.public.encoded.takeLast(32).toByteArray()
            val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
            val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)
            val pairClient = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "pair_models"),
                vaultDir = File(tempDir, "pair_vault")
            ) { _, payloadJson ->
                val obj = JSONObject(payloadJson)
                JSONObject().apply {
                    put("ok", true)
                    put("endpoint", "https://192.168.1.60:8787")
                    put("pair_url", "https://192.168.1.60:8787/api/mesh/pair")
                    put("device_id", obj.optString("device_id", "dev1"))
                    put("device_public_key_hex", "22".repeat(32))
                    put("desktop_public_key_hex", desktopPkHex)
                    put("desktop_fingerprint_hex", desktopFpHex)
                    put("timestamp_ms", nowMs)
                    put("totp_code", "123456")
                    put("hmac_proof_hex", "33".repeat(32))
                    put("device_signature_hex", "44".repeat(64))
                    put("cloud_bytes_sent", 0L)
                    put("request_body_json", payloadJson)
                }.toString()
            }
            var nativeDesktopAckVerified = true
            var allowHttp200 = true

            pairClient.nativeRecordNetworkOutcomeOverride = { _, _ ->
                """{"ok":true,"privacy_mode":"allow_private_lan_pairing","air_gap_locked":false,"cloud_bytes_sent":0,"lan_bytes_sent":100,"lan_bytes_received":100,"paired_mesh_session":{"endpoint":"https://192.168.1.60:8787","device_id":"dev1","desktop_public_key_hex":"$desktopPkHex","desktop_ack_verified":$nativeDesktopAckVerified}}"""
            }
            pairClient.nativePrivacyLedgerOverride = {
                """{"privacy_mode":"allow_private_lan_pairing","air_gap_locked":false,"cloud_bytes_sent":0,"lan_bytes_sent":100,"lan_bytes_received":100,"paired_mesh_session":{"endpoint":"https://192.168.1.60:8787","device_id":"dev1","desktop_public_key_hex":"$desktopPkHex","desktop_ack_verified":$nativeDesktopAckVerified}}"""
            }

            val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val rootKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val netCtrl = AirGapNetworkController(
                initiallyHardLocked = false,
                dnsResolver = { arrayOf(InetAddress.getByName("192.168.1.60")) },
                connectionOpener = { targetUrl ->
                    if (allowHttp200) {
                        val pairAckTranscript = MeshWireValidator.buildPairedAckTranscript(
                            deviceId = "dev1",
                            devicePublicKeyHex = "22".repeat(32),
                            timestampMs = nowMs
                        )
                        val ackSigHex = MeshWireValidator.encodeHex(
                            Signature.getInstance("Ed25519").apply {
                                initSign(desktopEdKp.private)
                                update(pairAckTranscript.toByteArray(StandardCharsets.UTF_8))
                            }.sign()
                        )
                        val ackBody = JSONObject().apply {
                            put("status", "paired")
                            put("device_id", "dev1")
                            put("desktop_public_key_hex", desktopPkHex)
                            put("desktop_fingerprint_hex", desktopFpHex)
                            put("desktop_signature_hex", ackSigHex)
                            put("cloud_bytes_sent", 0)
                        }.toString().toByteArray(StandardCharsets.UTF_8)
                        MiniStubHttpConnection(targetUrl, statusCode = 200, body = ackBody)
                    } else {
                        MiniStubHttpConnection(targetUrl, statusCode = 503, body = """{"error":"busy"}""".toByteArray())
                    }
                }
            )
            val bioProvider = object : MeshBiometricHardwareProvider {
                override suspend fun enrollOrLoadHardwareBiometricKey(
                    deviceId: String,
                    attestationChallenge: ByteArray
                ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                    error("must call challenge overload")

                override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                    deviceId: String,
                    challengeNonceHex: String
                ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                    buildTestBiometricKeyMaterial(
                        leafKp = leafKp,
                        rootKp = rootKp,
                        deviceId = deviceId,
                        challengeNonceHex = challengeNonceHex,
                        nowMs = System.currentTimeMillis()
                    )

                override suspend fun signApprovalAssertion(
                    transcriptUtf8: String,
                    approvalId: String,
                    toolName: String,
                    decision: String
                ) = null
            }

            val meshClient = DeviceMeshHubClient(
                coreBridge = pairClient,
                networkController = netCtrl,
                biometricProvider = bioProvider,
                clockMs = { nowMs }
            )
            val validUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.60%3A8787&pk=$desktopPkHex&sec=${"11".repeat(32)}&fp=$desktopFpHex"
            val initialSession = pairClient.pairWithDesktopLan(
                pairingUri = validUri,
                deviceId = "dev1",
                meshClient = meshClient
            )
            assertEquals("https://192.168.1.60:8787", initialSession.endpoint)
            assertTrue(pairClient.isDesktopAckVerified)

            // Failed re-pair while native desktop_ack_verified == true -> restores verified prior session!
            allowHttp200 = false
            nativeDesktopAckVerified = true
            assertThrows(Exception::class.java) {
                runBlocking {
                    pairClient.pairWithDesktopLan(pairingUri = validUri, deviceId = "dev1", meshClient = meshClient)
                }
            }
            assertNotNull("Verified native session must be restored on failed re-pair", meshClient.activePairedSession)
            assertTrue(pairClient.isDesktopAckVerified)

            // Failed re-pair when native desktop_ack_verified == false -> transitions cleanly to unpaired!
            nativeDesktopAckVerified = false
            assertThrows(Exception::class.java) {
                runBlocking {
                    pairClient.pairWithDesktopLan(pairingUri = validUri, deviceId = "dev1", meshClient = meshClient)
                }
            }
            assertNull("Unverified native session must NOT be restored on failed re-pair", meshClient.activePairedSession)
            assertNull(pairClient.verifiedPairedMeshSession)
            assertFalse(pairClient.isDesktopAckVerified)
        } finally {
            tempDir.deleteRecursively()
        }
    }

    // =========================================================================
    // E. P2 #10b & #10c — Weak PQ Seeds, Explicit Version/OpGen, & Brand-New FSRS-5 State
    // =========================================================================

    @Test
    fun p2_10b_10c_rejectWeakPqSeedsRequireExplicitVersionAndCanonicalBrandNewVsReviewedFsrs5State() {
        // 1. P2 #10b: Reject public example, sequential, all-zero, all-same-byte, and low-entropy PQ seeds
        val rejectedWeakSeeds = listOf(
            "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
            "1f1e1d1c1b1a191817161514131211100f0e0d0c0b0a09080706050403020100",
            "00".repeat(32),
            "ff".repeat(32),
            "aa".repeat(32),
            "deadbeef".repeat(8),
            "01020304".repeat(8)
        )
        for (weak in rejectedWeakSeeds) {
            assertThrows("Weak/example seed '$weak' must be rejected", IllegalArgumentException::class.java) {
                Swpqp1MultiQrEngine.generateTenQrFrames(seedHex = weak)
            }
        }
        val strongDeterministicSeed = "7c9e3b51a4f028d6e19b47c2038fa56d92c47e18b0536ad94f12e87c3a650b4e"
        val frames = Swpqp1MultiQrEngine.generateTenQrFrames(seedHex = strongDeterministicSeed)
        assertEquals(10, frames.size)

        // 2. P2 #10c: Brand-new unreviewed FlashcardDeck card (reps == 0 && stability == null)
        // leaves prev_stability_days and prev_difficulty omitted/null, reads current_day from appState,
        // and forwards widget_kind="FlashcardDeck" + *_field names!
        val brandNewRecord = mapOf<String, Any?>(
            "id" to "card_new_01",
            "front" to "What is ML-DSA-65?",
            "back" to "FIPS 204 lattice signature scheme",
            "custom_reps" to 0L
        )
        val newCardInputs = buildCanonicalFsrs5ReviewInputs(
            cardId = "card_new_01",
            grade = 4,
            record = brandNewRecord,
            appState = mapOf("current_day" to "20450"),
            stabilityField = "custom_stability",
            difficultyField = "custom_difficulty",
            dueField = "custom_due",
            repsField = "custom_reps",
            lapsesField = "custom_lapses"
        )
        assertEquals("FlashcardDeck", newCardInputs["widget_kind"])
        assertEquals(20_450L, newCardInputs["current_day"])
        assertEquals(0L, newCardInputs["reps"])
        assertFalse("Brand-new card must omit stability_days", newCardInputs.containsKey("stability_days"))
        assertFalse("Brand-new card must omit prev_stability_days", newCardInputs.containsKey("prev_stability_days"))
        assertFalse("Brand-new card must omit difficulty", newCardInputs.containsKey("difficulty"))
        assertFalse("Brand-new card must omit prev_difficulty", newCardInputs.containsKey("prev_difficulty"))
        assertEquals("custom_stability", newCardInputs["stability_field"])
        assertEquals("custom_difficulty", newCardInputs["difficulty_field"])
        assertEquals("custom_due", newCardInputs["due_field"])
        assertEquals("custom_reps", newCardInputs["reps_field"])
        assertEquals("custom_lapses", newCardInputs["lapses_field"])

        val reconciler = WidgetOptimisticStateReconciler(
            initialAppId = "pq_flashcards",
            initialVersion = 7,
            initialOpGeneration = 14L
        )
        val stagedNew = reconciler.stageFlashcardReview(
            nodeId = "deck_pq",
            cardId = "card_new_01",
            grade = 4,
            gradeLabel = "Easy",
            deckSize = 3,
            actionId = "review_card",
            record = brandNewRecord,
            appState = mapOf("current_day" to "20450"),
            stabilityField = "custom_stability",
            difficultyField = "custom_difficulty",
            dueField = "custom_due",
            repsField = "custom_reps",
            lapsesField = "custom_lapses"
        )
        val wireNew = JSONObject(stagedNew.canonicalActionJson)
        val wireInputs = wireNew.getJSONObject("inputs")
        assertEquals("FlashcardDeck", wireInputs.getString("widget_kind"))
        assertEquals(7, wireNew.getInt("expected_version"))
        assertEquals(14L, wireNew.getLong("op_generation"))
        assertEquals(20_450L, wireInputs.getLong("current_day"))
        assertEquals(0L, wireInputs.getLong("prev_reps"))
        assertFalse("Brand-new card wire JSON must NOT fabricate prev_stability_days", wireInputs.has("prev_stability_days"))
        assertFalse("Brand-new card wire JSON must NOT fabricate prev_difficulty", wireInputs.has("prev_difficulty"))
        assertEquals("custom_stability", wireInputs.getString("stability_field"))
        assertEquals("custom_difficulty", wireInputs.getString("difficulty_field"))
        assertEquals("custom_due", wireInputs.getString("due_field"))
        assertEquals("custom_reps", wireInputs.getString("reps_field"))
        assertEquals("custom_lapses", wireInputs.getString("lapses_field"))
    }

    @Test
    fun wave20_p0_1_and_p0_3_nullBiometricFailClosedDecideAckV2AndSignedPollReconciliation(): Unit = runBlocking {
        val tempDir = Files.createTempDirectory("sw_w20_p0_3_recon").toFile()
        try {
            val desktopEdKp = java.security.KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val desktopRawPk = desktopEdKp.public.encoded.takeLast(32).toByteArray()
            val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
            val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)
            val deviceId = "android-p03-recon-01"
            val nowMs = 1_765_000_000_000L

            // 1. P0 #1: pairLanNode MUST fail closed when biometricKeyMaterial is null!
            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "models"),
                vaultDir = File(tempDir, "vault")
            ) { _, _ -> error("must not invoke native bridge without biometricKeyMaterial") }
            val pairUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.77%3A8787&pk=$desktopPkHex&sec=${"11".repeat(32)}&fp=$desktopFpHex"
            assertThrows(SecurityException::class.java) {
                client.pairLanNode(
                    pairingUri = pairUri,
                    deviceId = deviceId,
                    deviceName = "Pixel 9 Pro",
                    platform = "android",
                    timestampMs = nowMs,
                    biometricKeyMaterial = null
                )
            }

            // 2. P0 #3: Locked v2 decide-ack transcript string & dishonest toctou_mode rejections
            val approvalId = "appr_v2_recon_01"
            val payloadSha = SovereignLanChannelValidator.computeApprovalPayloadSha256("file_edit", "@@ -1 +1 @@\n-a\n+b")
            val lockedTx = MeshWireValidator.buildDecideAckTranscript(
                approvalId = approvalId,
                deviceId = deviceId,
                decision = "once",
                permissionAnswer = "once",
                payloadSha256 = payloadSha,
                toctouMode = "closure",
                toctouVerified = true,
                workspaceToctouVerified = false,
                closureToctouVerified = true,
                idempotentReplay = true,
                hardwareAttestationVerified = true,
                decidedAtUnixMs = nowMs,
                cloudBytesSent = 0L
            )
            assertEquals(
                "selfware-mesh-decide-ack:v2:$approvalId:$deviceId:once:once:$payloadSha:closure:true:false:true:true:true:$nowMs:0",
                lockedTx
            )

            fun signV2(
                decision: String,
                toctouMode: String,
                toctouVerified: Boolean,
                wsToctou: Boolean,
                clToctou: Boolean,
                replay: Boolean
            ): String {
                val tx = MeshWireValidator.buildDecideAckTranscript(
                    approvalId = approvalId,
                    deviceId = deviceId,
                    decision = decision,
                    permissionAnswer = decision,
                    payloadSha256 = payloadSha,
                    toctouMode = toctouMode,
                    toctouVerified = toctouVerified,
                    workspaceToctouVerified = wsToctou,
                    closureToctouVerified = clToctou,
                    idempotentReplay = replay,
                    hardwareAttestationVerified = true,
                    decidedAtUnixMs = nowMs,
                    cloudBytesSent = 0L
                )
                return MeshWireValidator.encodeHex(
                    java.security.Signature.getInstance("Ed25519").apply {
                        initSign(desktopEdKp.private)
                        update(tx.toByteArray(StandardCharsets.UTF_8))
                    }.sign()
                )
            }

            // 2a. toctou_mode == "none" MUST be rejected on "once"
            val noneOnOnceJson = JSONObject().apply {
                put("status", "decided")
                put("approval_id", approvalId)
                put("decision", "once")
                put("permission_answer", "once")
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
                put("desktop_signature_hex", signV2("once", "none", false, false, false, false))
                put("cloud_bytes_sent", 0)
            }.toString()
            assertThrows(IllegalStateException::class.java) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = noneOnOnceJson,
                    expectedApprovalId = approvalId,
                    expectedPayloadSha256 = payloadSha,
                    requestedDecision = "once",
                    approvalExpiresAtUnixMs = nowMs + 60_000L,
                    nowUnixMs = nowMs,
                    expectedDeviceId = deviceId,
                    expectedDesktopPublicKeyHex = desktopPkHex
                )
            }

            // 2b. Dishonest toctou_mode == "closure" && workspace_toctou_verified == true MUST be rejected!
            val dishonestClosureJson = JSONObject().apply {
                put("status", "decided")
                put("approval_id", approvalId)
                put("decision", "once")
                put("permission_answer", "once")
                put("payload_sha256", payloadSha)
                put("toctou_mode", "closure")
                put("toctou_verified", true)
                put("workspace_toctou_verified", true)
                put("closure_toctou_verified", true)
                put("idempotent_replay", false)
                put("biometric_key_signature_valid", true)
                put("hardware_attestation_verified", true)
                put("biometric_verified", true)
                put("decided_by_device_id", deviceId)
                put("decided_at_unix_ms", nowMs)
                put("desktop_public_key_hex", desktopPkHex)
                put("desktop_fingerprint_hex", desktopFpHex)
                put("desktop_signature_hex", signV2("once", "closure", true, true, true, false))
                put("cloud_bytes_sent", 0)
            }.toString()
            assertThrows(IllegalStateException::class.java) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = dishonestClosureJson,
                    expectedApprovalId = approvalId,
                    expectedPayloadSha256 = payloadSha,
                    requestedDecision = "once",
                    approvalExpiresAtUnixMs = nowMs + 60_000L,
                    nowUnixMs = nowMs,
                    expectedDeviceId = deviceId,
                    expectedDesktopPublicKeyHex = desktopPkHex
                )
            }

            // 2c. Missing approvalExpiresAtUnixMs MUST be rejected!
            val validClosureReplayJson = JSONObject().apply {
                put("status", "decided")
                put("approval_id", approvalId)
                put("decision", "once")
                put("permission_answer", "once")
                put("payload_sha256", payloadSha)
                put("toctou_mode", "closure")
                put("toctou_verified", true)
                put("workspace_toctou_verified", false)
                put("closure_toctou_verified", true)
                put("idempotent_replay", true)
                put("biometric_key_signature_valid", true)
                put("hardware_attestation_verified", true)
                put("biometric_verified", true)
                put("decided_by_device_id", deviceId)
                put("decided_at_unix_ms", nowMs)
                put("desktop_public_key_hex", desktopPkHex)
                put("desktop_fingerprint_hex", desktopFpHex)
                put("desktop_signature_hex", signV2("once", "closure", true, false, true, true))
                put("cloud_bytes_sent", 0)
            }.toString()
            assertThrows(IllegalStateException::class.java) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = validClosureReplayJson,
                    expectedApprovalId = approvalId,
                    expectedPayloadSha256 = payloadSha,
                    requestedDecision = "once",
                    approvalExpiresAtUnixMs = null,
                    nowUnixMs = nowMs,
                    expectedDeviceId = deviceId,
                    expectedDesktopPublicKeyHex = desktopPkHex
                )
            }

            // 3. P0 #3: Reconcile 200 OK (idempotent_replay=true), 409, 410, and 404 via desktop-signed pollPendingApprovals()!
            val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
            val enrolled = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(leafKp, deviceId, "a".repeat(64))
            var decideHttpStatus = 409
            var decideHttpBody = """{"error":"approval_already_decided"}"""
            var pollIncludesCard = false
            val recordedBridgeOutcomes = java.util.Collections.synchronizedList(mutableListOf<NetworkSocketOutcome>())

            val bridge = object : MeshCoreBridge {
                override fun pairLanNode(
                    pairingUri: String,
                    deviceId: String,
                    deviceName: String,
                    platform: String,
                    timestampMs: Long,
                    biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
                ): MeshPairHandshakeBundle = MeshPairHandshakeBundle(
                    endpoint = "https://192.168.1.77:8787",
                    pairUrl = "https://192.168.1.77:8787/api/mesh/pair",
                    desktopPublicKeyHex = desktopPkHex,
                    desktopFingerprintHex = desktopFpHex,
                    deviceId = deviceId,
                    devicePublicKeyHex = "22".repeat(32),
                    deviceFingerprintHex = "33".repeat(32),
                    totpCode = "123456",
                    timestampMs = timestampMs,
                    requestBodyJson = "{}"
                )

                override fun signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: Long): MeshSignedPollHeaders =
                    MeshSignedPollHeaders(deviceId, timestampMs, "44".repeat(64))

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
                    p256SignatureDerHex: String?
                ): MeshApprovalDecisionBundle = MeshApprovalDecisionBundle(
                    approvalId = approvalId,
                    decision = decision,
                    biometricModality = biometricModality,
                    deviceId = deviceId,
                    devicePublicKeyHex = "22".repeat(32),
                    timestampMs = timestampMs,
                    requestBodyJson = """{"approval_id":"$approvalId","decision":"$decision"}""",
                    cloudBytesSent = 0L
                )

                override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? {
                    recordedBridgeOutcomes += outcome
                    return null
                }

                override fun cancelOperation(operationId: Long): Int = 0
            }

            val cardNonce = "nonce_p03_reconcile_1234"
            val expiresAtMs = nowMs + 120_000L
            val card = MeshRemoteApprovalCard(
                approvalId = approvalId,
                toolName = "file_edit",
                riskLabel = "[fs]",
                summary = "Patch file",
                diffOrPreview = "@@ -1 +1 @@\n-a\n+b",
                payloadSha256 = payloadSha,
                biometricChallengeNonce = cardNonce,
                createdAtMs = nowMs - 5_000L,
                expiresAtMs = expiresAtMs
            )

            val net = AirGapNetworkController(
                initiallyHardLocked = false,
                dnsResolver = { arrayOf(InetAddress.getByName("192.168.1.77")) },
                connectionOpener = { targetUrl ->
                    when {
                        targetUrl.path.endsWith("/api/mesh/pair") -> {
                            val pairTx = MeshWireValidator.buildPairedAckTranscript(deviceId, "22".repeat(32), nowMs)
                            val pairSig = MeshWireValidator.encodeHex(
                                java.security.Signature.getInstance("Ed25519").apply {
                                    initSign(desktopEdKp.private)
                                    update(pairTx.toByteArray(StandardCharsets.UTF_8))
                                }.sign()
                            )
                            val body = JSONObject().apply {
                                put("status", "paired")
                                put("device_id", deviceId)
                                put("desktop_public_key_hex", desktopPkHex)
                                put("desktop_fingerprint_hex", desktopFpHex)
                                put("desktop_signature_hex", pairSig)
                                put("cloud_bytes_sent", 0)
                            }.toString().toByteArray(StandardCharsets.UTF_8)
                            MiniStubHttpConnection(targetUrl, statusCode = 200, body = body)
                        }
                        targetUrl.path.endsWith("/api/mesh/approvals") -> {
                            val cardsList = if (pollIncludesCard) listOf(card) else emptyList()
                            val digest = MeshWireValidator.computeApprovalsDigestSha256Hex(cardsList)
                            val pollTx = MeshWireValidator.buildPollAckTranscript(
                                deviceId = deviceId,
                                requestTsMs = nowMs,
                                polledAtUnixMs = nowMs,
                                count = cardsList.size,
                                approvalsDigestSha256Lower = digest
                            )
                            val pollSig = MeshWireValidator.encodeHex(
                                java.security.Signature.getInstance("Ed25519").apply {
                                    initSign(desktopEdKp.private)
                                    update(pollTx.toByteArray(StandardCharsets.UTF_8))
                                }.sign()
                            )
                            val arr = JSONArray()
                            if (pollIncludesCard) {
                                arr.put(
                                    JSONObject().apply {
                                        put("approval_id", card.approvalId)
                                        put("tool_name", card.toolName)
                                        put("risk_label", card.riskLabel)
                                        put("summary", card.summary)
                                        put("diff_or_preview", card.diffOrPreview)
                                        put("payload_sha256", card.payloadSha256)
                                        put("biometric_challenge_nonce", card.biometricChallengeNonce)
                                        put("created_at_ms", card.createdAtMs)
                                        put("expires_at_ms", card.expiresAtMs)
                                    }
                                )
                            }
                            val body = JSONObject().apply {
                                put("approvals", arr)
                                put("count", cardsList.size)
                                put("polled_at_unix_ms", nowMs)
                                put("approvals_digest_sha256", digest)
                                put("desktop_public_key_hex", desktopPkHex)
                                put("desktop_fingerprint_hex", desktopFpHex)
                                put("desktop_signature_hex", pollSig)
                                put("cloud_bytes_sent", 0)
                            }.toString().toByteArray(StandardCharsets.UTF_8)
                            MiniStubHttpConnection(targetUrl, statusCode = 200, body = body)
                        }
                        else -> MiniStubHttpConnection(
                            targetUrl,
                            statusCode = decideHttpStatus,
                            body = decideHttpBody.toByteArray(StandardCharsets.UTF_8)
                        )
                    }
                }
            ).also { it.bindCoreBridge(bridge) }

            val bioProvider = object : MeshBiometricHardwareProvider {
                override suspend fun enrollOrLoadHardwareBiometricKey(deviceId: String, attestationChallenge: ByteArray) = enrolled
                override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(deviceId: String, challengeNonceHex: String) =
                    TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(leafKp, deviceId, challengeNonceHex)
                override suspend fun signApprovalAssertion(
                    transcriptUtf8: String,
                    approvalId: String,
                    toolName: String,
                    decision: String
                ) = HardwareBiometricSignedAssertion(
                    provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                    biometricModality = enrolled.biometricModality,
                    p256PublicKeyX963Hex = enrolled.publicKeySec1UncompressedHex,
                    p256PublicKeyDerHex = enrolled.publicKeySpkiDerHex,
                    signatureDerHex = TestAndroidKeyAttestationChainBuilder.signTranscriptHex(leafKp.private, transcriptUtf8),
                    attestationChainDerBase64 = enrolled.attestationChainDerBase64
                )
            }

            val meshClient = DeviceMeshHubClient(
                coreBridge = bridge,
                networkController = net,
                biometricProvider = bioProvider,
                clockMs = { nowMs }
            )
            meshClient.pairWithDesktop(pairUri, deviceId)

            // 3a. HTTP 409 when signed poll STILL lists card -> keepPending = true!
            decideHttpStatus = 409
            pollIncludesCard = true
            val stillPending409 = meshClient.submitTransactionalDecision(card, "once")
            assertTrue("Unsigned 409 contradicted by signed poll MUST stay keepPending=true", stillPending409.keepPending)
            assertFalse(stillPending409.committed)

            // 3b. HTTP 409 when signed poll confirms card is gone -> keepPending = false, ALREADY_DECIDED!
            pollIncludesCard = false
            val reconciled409 = meshClient.submitTransactionalDecision(card, "once")
            assertFalse(reconciled409.keepPending)
            assertTrue(reconciled409.reconciledViaSignedPoll)
            assertEquals("ALREADY_DECIDED", reconciled409.reconciledTerminalState)

            // Verify ControlPlaneCoordinator evicts reconciled 409 into LiveApprovalLifecycleState.ALREADY_DECIDED
            val uiCard = MobilePendingApproval.fromRemoteCard(card)
            val coord = ControlPlaneCoordinator(initialLiveApprovals = listOf(uiCard), clockMs = { nowMs })
            assertFalse(coord.decideApproval(uiCard, "once", onDecideLiveApproval = { _, _ -> reconciled409 }))
            assertTrue("Reconciled 409 card must be evicted from displayedApprovals", coord.displayedApprovals.isEmpty())
            assertEquals(LiveApprovalLifecycleState.ALREADY_DECIDED, coord.reconciledLifecycleStateFor(card.approvalId))

            // 3c. HTTP 410 when signed poll confirms card is gone -> EXPIRED!
            decideHttpStatus = 410
            decideHttpBody = """{"error":"approval_expired"}"""
            val reconciled410 = meshClient.submitTransactionalDecision(card, "once")
            assertFalse(reconciled410.keepPending)
            assertEquals("EXPIRED", reconciled410.reconciledTerminalState)

            // 3d. HTTP 200 with idempotent_replay == true -> triggers signed poll & reconciles ALREADY_DECIDED + forwards decide_response_json!
            decideHttpStatus = 200
            decideHttpBody = validClosureReplayJson
            recordedBridgeOutcomes.clear()
            val reconciledReplay = meshClient.submitTransactionalDecision(card, "once")
            assertTrue(reconciledReplay.committed)
            assertFalse(reconciledReplay.keepPending)
            assertTrue(reconciledReplay.reconciledViaSignedPoll)
            assertEquals("ALREADY_DECIDED", reconciledReplay.reconciledTerminalState)
            assertTrue(
                "recordNetworkOutcome must receive decide_response_json",
                recordedBridgeOutcomes.any { !it.decideResponseJson.isNullOrBlank() && it.expectedApprovalId == card.approvalId }
            )
            assertTrue(
                "recordNetworkOutcome must receive poll_response_json",
                recordedBridgeOutcomes.any { !it.pollResponseJson.isNullOrBlank() && it.expectedPollRequestTimestampMs == nowMs }
            )
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun wave20_p1_5_and_p1_6_pinnedLanTlsRollbackWorkerFirstCancelBakPreservationAndSeekerVerdicts(): Unit = runBlocking {
        val tempDir = Files.createTempDirectory("sw_w20_p1_5_6").toFile()
        try {
            // 1. PinnedLanServerTrustManager + Pinned HostnameVerifier (Ed25519 SPKI pin & cert SHA-256 pin)
            val edKp = java.security.KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val edRawPk = edKp.public.encoded.takeLast(32).toByteArray()
            val edPkHex = MeshWireValidator.encodeHex(edRawPk)
            val edTlsBundle = TestAndroidKeyAttestationChainBuilder.buildSelfSignedLanTlsBundle(
                ipSans = listOf("127.0.0.1"),
                dnsSans = listOf("workstation.local"),
                ed25519KeyPair = edKp,
                desktopPubkeyHex = edPkHex
            )
            val trustMgr = PinnedLanServerTrustManager(
                pin = LanTlsServerPin(desktopPubkeyHex = edPkHex),
                expectedHost = "127.0.0.1"
            )
            trustMgr.checkServerTrusted(arrayOf(edTlsBundle.certificate), "UNKNOWN")

            // Wrong Ed25519 key pin MUST reject!
            val wrongPinMgr = PinnedLanServerTrustManager(
                pin = LanTlsServerPin(desktopPubkeyHex = "ff".repeat(32)),
                expectedHost = "127.0.0.1"
            )
            assertThrows(java.security.cert.CertificateException::class.java) {
                wrongPinMgr.checkServerTrusted(arrayOf(edTlsBundle.certificate), "UNKNOWN")
            }
            // Wrong host against SAN MUST reject!
            val wrongHostMgr = PinnedLanServerTrustManager(
                pin = LanTlsServerPin(desktopPubkeyHex = edPkHex),
                expectedHost = "192.168.99.99"
            )
            assertThrows(java.security.cert.CertificateException::class.java) {
                wrongHostMgr.checkServerTrusted(arrayOf(edTlsBundle.certificate), "UNKNOWN")
            }

            // Cleartext http:// rejected by sanitizePairedDesktopEndpointOrNull
            assertNull(sanitizePairedDesktopEndpointOrNull("http://192.168.1.42:8787"))
            assertEquals("https://192.168.1.42:8787", sanitizePairedDesktopEndpointOrNull("https://192.168.1.42:8787/"))

            // 2. recordNetworkOutcome: desktop_paired_ack_unverified with ledger_degraded=false MUST NOT poison ledgerDegraded!
            val nonDegradedClient = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "nd_models"),
                vaultDir = File(tempDir, "nd_vault")
            ) { _, _ -> null }
            nonDegradedClient.nativeRecordNetworkOutcomeOverride = { _, _ ->
                """{"ok":false,"error":"desktop_paired_ack_unverified","detail":"forged desktop sig","ledger_degraded":false}"""
            }
            assertThrows(MeshProtocolVerificationException::class.java) {
                nonDegradedClient.recordNetworkOutcome(
                    NetworkSocketOutcome(purpose = "mesh_lan_pair", url = "https://192.168.1.42:8787/api/mesh/pair", method = "POST")
                )
            }
            assertFalse("Protocol ack verification failure with ledger_degraded=false must NOT mark ledgerDegraded=true", nonDegradedClient.ledgerDegraded)

            // 3. Worker-first cancellation race on AirGapTransferPolicyController: worker closes BEFORE engageHardLock snapshots!
            val policy = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)
            val handle = policy.beginTransferOrThrow("gguf_download", "https://huggingface.co/selfware/test/resolve/main/m.gguf")
            // Simulate epoch bump seen by worker first before engageHardLockAndAwaitQuiescence snapshots activeTransfers
            policy.hardLocked.set(true)
            policy.downloadWindowUnlocked.set(false)
            assertThrows(SecurityException::class.java) {
                handle.ensurePermittedOrThrow()
            }
            handle.close()
            assertEquals(0, policy.activeCount)
            val receipt = policy.engageHardLockAndAwaitQuiescence(timeoutMs = 500L)
            assertEquals("Worker-first epoch-invalidated cancellation must still be counted once", 1, receipt.cancelledCount)
            val secondReceipt = policy.engageHardLockAndAwaitQuiescence(timeoutMs = 200L)
            assertEquals("Already-counted transfer must not be double-counted", 0, secondReceipt.cancelledCount)

            // ManagedTaskHandle.cancelForHardLock deduplication across repeated setHardLocked(true)
            val netCtrl = AirGapNetworkController(initiallyHardLocked = false)
            var cancelHookInvocations = 0
            val managed = netCtrl.registerManagedTask("test_dedup", "https://127.0.0.1:8443/api/mesh/approvals") {
                cancelHookInvocations += 1
            }
            netCtrl.setHardLocked(true)
            netCtrl.setHardLocked(true)
            assertEquals(1L, netCtrl.telemetrySnapshot.cancelledTasks)
            assertEquals(1, cancelHookInvocations)
            assertFalse(managed.cancelForHardLock())
            netCtrl.unregisterManagedTask(managed)

            // 4. SovereignLanControlClient.executeAuthenticatedLanRequest emits TX NetworkSocketOutcome (osSocketMeasured=null)
            val lanClientOutcomes = mutableListOf<NetworkSocketOutcome>()
            val lanPolicy = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)
            val sessionKey = ByteArray(32) { (it + 7).toByte() }
            val nonce = "nonce_lan_tx_accounting_001"
            val respBody = """{"ok":true}""".toByteArray(StandardCharsets.UTF_8)
            val respMac = SovereignLanChannelValidator.computeTranscriptMacHex(
                sessionKey = sessionKey,
                method = "POST",
                pathWithQuery = "/api/mesh/test",
                nonce = nonce,
                bodySha256 = MeshWireValidator.sha256Hex(respBody)
            )
            val lanControlClient = SovereignLanControlClient(
                policyController = lanPolicy,
                dnsResolver = { arrayOf(InetAddress.getByName("192.168.1.44")) },
                connectionFactory = { targetUrl ->
                    MiniStubHttpConnection(
                        url = targetUrl,
                        statusCode = 200,
                        body = respBody,
                        headers = mapOf(SovereignLanChannelValidator.HEADER_TRANSCRIPT_MAC to respMac)
                    )
                },
                onRecordNetworkOutcome = { lanClientOutcomes += it }
            )
            val reqJson = """{"ping":"pong"}"""
            lanControlClient.executeAuthenticatedLanRequest(
                endpointUrl = "https://192.168.1.44:8443/api/mesh/test",
                method = "POST",
                requestNonce = nonce,
                sessionKey = sessionKey,
                requestBodyUtf8 = reqJson
            )
            val lanTxOut = lanClientOutcomes.single()
            assertTrue(lanTxOut.estimatedHeaderTxBytes > 0L)
            assertEquals(reqJson.toByteArray(StandardCharsets.UTF_8).size.toLong(), lanTxOut.measuredBodyTxBytes)
            assertEquals(lanTxOut.estimatedHeaderTxBytes + lanTxOut.measuredBodyTxBytes, lanTxOut.txBytes)
            assertNull(lanTxOut.osSocketMeasured)

            // 5. ModelManagerScreen: preserve pre-existing valid GGUF .bak when finalPath is corrupt + finalFsyncer failure rollback!
            val modelsDir = File(tempDir, "gguf_models").apply { mkdirs() }
            val validGgufV1 = "GGUF\u0003\u0000\u0000\u0000_VERIFIED_PRIOR_V1_WEIGHTS".toByteArray(StandardCharsets.UTF_8)
            val validGgufV1Sha = MeshWireValidator.sha256Hex(validGgufV1)
            val corruptFinal = "NOT_GGUF_TRUNCATED_GARBAGE".toByteArray(StandardCharsets.UTF_8)
            val validGgufV2 = "GGUF\u0003\u0000\u0000\u0000_VERIFIED_NEXT_V2_WEIGHTS_OK".toByteArray(StandardCharsets.UTF_8)
            val validGgufV2Sha = MeshWireValidator.sha256Hex(validGgufV2)

            val finalModelFile = File(modelsDir, "preserve.gguf").apply { writeBytes(corruptFinal) }
            val bakModelFile = File(modelsDir, "preserve.gguf.bak").apply { writeBytes(validGgufV1) }
            val partModelFile = File(modelsDir, "preserve.gguf.part").apply { writeBytes(validGgufV2) }
            val entry = AndroidModelCatalogEntry(
                id = "preserve-test",
                displayName = "Preserve Test",
                filename = "preserve.gguf",
                role = "Router",
                quantization = "Q4_K_M",
                approxSizeBytes = validGgufV2.size.toLong(),
                minRamGiB = 4,
                expectedSha256 = validGgufV2Sha,
                expectedSizeBytes = validGgufV2.size.toLong(),
                downloadUrl = "https://huggingface.co/selfware/test/resolve/main/preserve.gguf"
            )
            // Inject finalFsyncer failure: MUST NOT overwrite validGgufV1 .bak with corruptFinal, and MUST restore validGgufV1!
            val fsyncFailedState = verifyAndInstallDownloadedPartFile(
                entry = entry,
                partFile = partModelFile,
                finalFile = finalModelFile,
                finalFsyncer = { throw IOException("simulated EIO during final fsync") }
            )
            assertTrue(fsyncFailedState is ModelDownloadState.Failed)
            assertEquals(
                "Pre-existing valid GGUF .bak must be preserved and restored when finalFsyncer fails",
                validGgufV1Sha,
                MeshWireValidator.sha256Hex(finalModelFile.readBytes())
            )
            assertFalse(bakModelFile.exists())

            // Also verify recoverInterruptedModelInstallIfNeeded restores GGUF .bak when dest lacks GGUF magic even with empty expectedSha256!
            finalModelFile.writeBytes(corruptFinal + corruptFinal) // larger than validGgufV1, but lacks GGUF magic!
            bakModelFile.writeBytes(validGgufV1)
            assertTrue(recoverInterruptedModelInstallIfNeeded(dest = finalModelFile.toPath(), expectedMinBytes = 4L, expectedSha256 = null))
            assertEquals(validGgufV1Sha, MeshWireValidator.sha256Hex(finalModelFile.readBytes()))

            // 6. SeekerTxPreflightReport: missing severity, 0 decoded instructions, unknown/drainer codes, contradictory BLOCK
            try {
                // Missing finding severity defaults to "unknown" -> UNKNOWN_BLOCKED when raw verdict claims "safe"
                SelfwareCoreJni.nativeSeekerTxPreflightOverride = {
                    """{"verdict":"safe","requires_explicit_block":false,"decoded_instruction_count":1,"findings":[{"code":"info_note","title":"t","explanation":"e"}]}"""
                }
                assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, SelfwareCoreJni.seekerTxPreflight("{}").securityVerdict)

                // decoded_instruction_count == 0 claiming "safe" -> UNKNOWN_BLOCKED
                SelfwareCoreJni.nativeSeekerTxPreflightOverride = {
                    """{"verdict":"safe","requires_explicit_block":false,"decoded_instruction_count":0,"findings":[]}"""
                }
                assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, SelfwareCoreJni.seekerTxPreflight("{}").securityVerdict)

                // Contradictory BLOCK + requires_explicit_block == false -> UNKNOWN_BLOCKED
                SelfwareCoreJni.nativeSeekerTxPreflightOverride = {
                    """{"verdict":"block","requires_explicit_block":false,"decoded_instruction_count":1,"findings":[{"code":"authority_hijack","severity":"critical","title":"t","explanation":"e"}]}"""
                }
                val coercedBlock = SelfwareCoreJni.seekerTxPreflight("{}")
                assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, coercedBlock.securityVerdict)
                assertTrue(coercedBlock.requiresExplicitBlock)

                // Unknown/raw/drainer finding code with "warn" verdict -> UNKNOWN_BLOCKED
                SelfwareCoreJni.nativeSeekerTxPreflightOverride = {
                    """{"verdict":"warn","requires_explicit_block":false,"decoded_instruction_count":1,"findings":[{"code":"raw_unparsed_ix","severity":"warn","title":"t","explanation":"e"}]}"""
                }
                assertEquals(PreflightSecurityVerdict.UNKNOWN_BLOCKED, SelfwareCoreJni.seekerTxPreflight("{}").securityVerdict)
            } finally {
                SelfwareCoreJni.nativeSeekerTxPreflightOverride = null
            }
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun wave20_p1_p2_8_fsrsStaleZeroElapsedIgnoreValidPrevPairWidgetKindAliasesAndConcurrentReconciler() {
        // 1. Stale elapsed_days == 0.0 on 2nd+ review is ignored when reviewed_at_day / last_review_day is known!
        val reviewedCardRecord = mapOf<String, Any?>(
            "id" to "card-2nd",
            "reps" to 2L,
            "lapses" to 0L,
            "stability_days" to 4.5,
            "difficulty" to 5.2,
            "reviewed_at_day" to 20_100L,
            "last_review_day" to 20_100L,
            "current_day" to 20_100L, // stale persisted current_day from review 1
            "elapsed_days" to 0.0     // stale persisted elapsed_days == 0.0 from review 1
        )
        val inputs = buildCanonicalFsrs5ReviewInputs(
            cardId = "card-2nd",
            grade = 3,
            record = reviewedCardRecord,
            appState = mapOf("current_day" to "20106")
        )
        assertEquals(20_106L, inputs["current_day"])
        assertEquals(6.0, (inputs["elapsed_days"] as Number).toDouble(), 0.0001)
        assertEquals(4.5, (inputs["prev_stability_days"] as Number).toDouble(), 0.0001)
        assertEquals(5.2, (inputs["prev_difficulty"] as Number).toDouble(), 0.0001)

        val wireAction = JSONObject(
            SelfwareCoreJni.buildWidgetActionJson(
                appId = "study_deck",
                actionId = "review_card",
                expectedVersion = 3,
                opGeneration = 2L,
                widgetKind = "flashcards",
                inputs = inputs
            )
        )
        assertEquals(6.0, wireAction.getDouble("elapsed_days"), 0.0001)
        assertEquals(20_106L, wireAction.getLong("current_day"))
        val persistedInputs = wireAction.getJSONObject("inputs")
        assertEquals(20_106L, persistedInputs.getLong("reviewed_at_day"))
        assertEquals(20_106L, persistedInputs.getLong("last_review_day"))
        assertEquals(6.0, persistedInputs.getDouble("elapsed_days"), 0.0001)

        // 2. Half-populated FSRS state (stability without difficulty) omits both so Rust runs clean first-review
        val halfInputs = buildCanonicalFsrs5ReviewInputs(
            cardId = "card-half",
            grade = 4,
            record = mapOf("reps" to 1L, "stability_days" to 3.2) // missing difficulty!
        )
        assertFalse(halfInputs.containsKey("prev_stability_days"))
        assertFalse(halfInputs.containsKey("prev_difficulty"))
        assertEquals(0L, halfInputs["prev_reps"])

        // 3. Container/alias widget_kind normalization & top-level reqObj fields
        assertEquals("DatePicker", SelfwareCoreJni.normalizeNativeWidgetKind("TimePicker"))
        assertEquals("Button", SelfwareCoreJni.normalizeNativeWidgetKind("Card"))
        assertEquals("Button", SelfwareCoreJni.normalizeNativeWidgetKind("List"))
        assertEquals("Button", SelfwareCoreJni.normalizeNativeWidgetKind("Table"))
        assertEquals("FlashcardDeck", SelfwareCoreJni.normalizeNativeWidgetKind("flashcards"))

        val kanbanJson = JSONObject(
            SelfwareCoreJni.buildWidgetActionJson(
                appId = "board_app",
                actionId = "move_card",
                expectedVersion = 2,
                opGeneration = 1L,
                widgetKind = "KanbanBoard",
                inputs = mapOf("id" to "task-7", "status_field" to "lane_state", "lane_state" to "Done")
            )
        )
        assertEquals("task-7", kanbanJson.getString("record_id"))
        assertEquals("lane_state", kanbanJson.getString("status_field"))
        assertEquals("Done", kanbanJson.getString("selected"))
        assertEquals("Done", kanbanJson.getString("value"))

        // 4. Concurrent optimistic dispatches: acknowledgeServerStateSync() MUST NOT wipe in-flight pending tokens!
        val reconciler = WidgetOptimisticStateReconciler("app_conc", initialVersion = 1, initialOpGeneration = 1L)
        val p1 = reconciler.stageToggleChange("wifi", previousChecked = false, nextChecked = true, actionId = "toggle_wifi")
        val p2 = reconciler.stageToggleChange("bt", previousChecked = false, nextChecked = true, actionId = "toggle_bt")
        assertEquals(2, reconciler.pendingCount)

        // Token 1 commits and server state syncs while Token 2 is still in flight!
        assertTrue(reconciler.reconcileCompletion(p1.dispatchToken, dispatchSucceeded = true))
        reconciler.acknowledgeServerStateSync()
        assertEquals("In-flight Token 2 must NOT be wiped by Token 1 server state sync", 1, reconciler.pendingCount)

        // Token 2 fails -> rolls back cleanly to false!
        assertFalse(reconciler.reconcileCompletion(p2.dispatchToken, dispatchSucceeded = false))
        assertNull(reconciler.toggleOverride("bt"))
        assertEquals(0, reconciler.pendingCount)
    }

    private class MiniStubHttpConnection(
        url: URL,
        private val statusCode: Int,
        private val body: ByteArray = ByteArray(0),
        private val headers: Map<String, String> = emptyMap(),
        private val throwOnResponseCode: IOException? = null
    ) : HttpURLConnection(url) {
        private val requestOut = java.io.ByteArrayOutputStream()

        override fun connect() {}
        override fun disconnect() {}
        override fun usingProxy(): Boolean = false

        override fun getOutputStream(): java.io.OutputStream = requestOut

        override fun getResponseCode(): Int {
            throwOnResponseCode?.let { throw it }
            return statusCode
        }

        override fun getHeaderField(name: String?): String? {
            if (name == null) return null
            return headers.entries.firstOrNull { it.key.equals(name, ignoreCase = true) }?.value
        }

        override fun getHeaderFields(): Map<String, List<String>> =
            headers.mapValues { listOf(it.value) }

        override fun getContentLengthLong(): Long =
            getHeaderField("Content-Length")?.toLongOrNull() ?: body.size.toLong()

        override fun getInputStream(): InputStream {
            if (statusCode >= 400) throw IOException("HTTP $statusCode")
            return ByteArrayInputStream(body)
        }

        override fun getErrorStream(): InputStream? =
            if (statusCode >= 400) ByteArrayInputStream(body) else null
    }
}
