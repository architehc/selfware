package design.selfware.substrate

import design.selfware.substrate.bridge.MeshProtocolVerificationException
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NativeInitFailureCause
import design.selfware.substrate.bridge.NativeSubstrateInitException
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPairGenerator
import java.security.SecureRandom
import java.security.Signature
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * End-to-end host JNI -> Rust FFI (`libselfware_mobile` + `libselfware_mobile_jni`) contract test (`P0 #1`, `P1 #5`, `P1 #6`, `B-P2-7`).
 *
 * When `-Dselfware.host.jni.dir=<path>` (or `-PselfwareHostJniDir=<path>`) is provided, loads the real
 * compiled native shared libraries into the JVM and exercises the actual production `SelfwareSubstrateClient`
 * (`sw_mobile_init` diagnostic probing, `pairLanNode`, `recordNetworkOutcome`, `signMeshPollHeaders`,
 * `decideRemoteApproval`) with zero spies or fakes.
 */
class RealHostJniMeshContractTest {

    private fun verifyEd25519Hex(publicKeyHex: String, message: String, signatureHex: String): Boolean {
        val pk = MeshWireValidator.decodeHexOrNull(publicKeyHex, 32) ?: return false
        val sig = MeshWireValidator.decodeHexOrNull(signatureHex, 64) ?: return false
        return MeshWireValidator.verifyEd25519Signature(
            publicKey32 = pk,
            messageUtf8 = message.toByteArray(StandardCharsets.UTF_8),
            signature64 = sig
        )
    }

    /**
     * Pre-enrolls a trusted hardware attestation root anchor into `<vault>/mesh_biometric.enc`
     * (`SWMV` v1 AES-256-GCM with AAD `selfware-mobile:v1:_mesh_biometric:p256_enrollment`),
     * matching `EncryptedVault::save_enrolled_hardware_biometric` in `crates/selfware-mobile/src/vault.rs`.
     */
    private fun writeEnrolledBiometricRootAnchorToVault(
        vaultDir: File,
        vaultKey32: ByteArray,
        deviceId: String,
        biometricPubkeyUncompressedHex: String,
        attestationRootPubkeyUncompressedHex: String,
        enrolledAtMs: Long
    ) {
        val recordJson = JSONObject()
            .put("device_id", deviceId)
            .put("platform", "android")
            .put("algorithm", "p256_ecdsa_sha256")
            .put("key_provenance", "strongbox")
            .put("biometric_pubkey_uncompressed_hex", biometricPubkeyUncompressedHex.lowercase())
            .put("attestation_root_pubkey_uncompressed_hex", attestationRootPubkeyUncompressedHex.lowercase())
            .put("enrolled_at_ms", enrolledAtMs)
            .put("attestation_format", StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1)
            .toString()
            .toByteArray(StandardCharsets.UTF_8)

        val nonce = ByteArray(12).also { SecureRandom().nextBytes(it) }
        val aad = "selfware-mobile:v1:_mesh_biometric:p256_enrollment".toByteArray(StandardCharsets.UTF_8)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(vaultKey32, "AES"), GCMParameterSpec(128, nonce))
        cipher.updateAAD(aad)
        val ciphertextWithTag = cipher.doFinal(recordJson)

        val blob = ByteArrayOutputStream(4 + 1 + 12 + ciphertextWithTag.size).apply {
            write("SWMV".toByteArray(StandardCharsets.US_ASCII))
            write(0x01)
            write(nonce)
            write(ciphertextWithTag)
        }.toByteArray()

        File(vaultDir, "mesh_biometric.enc").writeBytes(blob)
    }

    @Test
    fun realHostJniAdapterToRustFfiPairingAckPollDecisionContract() {
        val rawDir = System.getProperty("selfware.host.jni.dir")?.trim().orEmpty()
        if (rawDir.isEmpty()) {
            // Normal unloaded-JNI `:app:testDebugUnitTest` run keeps `SelfwareCoreJni.isLoaded == false`
            // so `PersonaBridgeTest` and no-JNI fail-closed regressions execute unperturbed.
            return
        }
        val hostDir = File(rawDir)
        assertTrue("Expected host JNI directory to exist: ${hostDir.absolutePath}", hostDir.isDirectory)
        assertTrue(SelfwareCoreJni.loadHostNativeLibrariesForTest(hostDir))
        assertTrue(SelfwareCoreJni.isNativeLoaded)

        val tempRoot = Files.createTempDirectory("sw_real_host_jni_contract").toFile()
        try {
            // 0. B-P2-7: Verify real failed `sw_mobile_init` surfaces typed `error_code` and `detail`
            // via `sw_mobile_permission_guide_json(0L, "__last_init_error__")`.
            val weakKeyEx = assertThrows(NativeSubstrateInitException::class.java) {
                SelfwareSubstrateClient.createWithRealHostJniForTest(
                    modelsDir = File(tempRoot, "weak_models").apply { mkdirs() },
                    vaultDir = File(tempRoot, "weak_vault").apply { mkdirs() },
                    rawKey32 = ByteArray(32),
                    privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
                )
            }
            assertEquals(NativeInitFailureCause.WEAK_OR_EXAMPLE_KEY, weakKeyEx.causeKind)
            assertEquals("weak_or_example_key", weakKeyEx.errorCode)
            assertTrue("Expected non-blank diagnostic detail, got: ${weakKeyEx.detail}", weakKeyEx.detail.isNotBlank())
            assertFalse(weakKeyEx.recoverable)

            val rawKey32 = ByteArray(32).also { SecureRandom().nextBytes(it) }
            rawKey32[0] = 0x5C.toByte()
            rawKey32[31] = 0x93.toByte()
            val vaultKeyCopy = rawKey32.copyOf()
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }

            val client = SelfwareSubstrateClient.createWithRealHostJniForTest(
                modelsDir = File(tempRoot, "models").apply { mkdirs() },
                vaultDir = vaultDir,
                rawKey32 = rawKey32,
                privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
            )
            client.use { live ->
                // 0a. P0 #2: Fresh SelfwareSubstrateClient before any OS socket report MUST report
                // `cloudBytesMeasured == false`, `txAccountingBasis == "zero_egress_blocked"`,
                // `osSocketPosture == "unmeasured"`, and NEVER render `"MEASURED 0 B"`!
                val freshLedger = live.privacyLedger()
                assertFalse("Fresh unmeasured ledger must not claim cloudBytesMeasured=true", freshLedger.cloudBytesMeasured)
                assertEquals("zero_egress_blocked", freshLedger.txAccountingBasis)
                assertEquals("unmeasured", freshLedger.osSocketPosture)
                assertFalse(
                    "Fresh unmeasured ledger must never render 'MEASURED 0 B', got: ${freshLedger.cloudBytesDisplay}",
                    freshLedger.cloudBytesDisplay.contains("MEASURED 0 B", ignoreCase = true)
                )
                assertEquals("UNMEASURED", freshLedger.cloudBytesDisplay)

                val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
                val deviceId = "seeker-real-jni-01"
                val challengeNonceHex = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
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
                val pairTsMs = System.currentTimeMillis()
                val pairingUri =
                    "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.50%3A8788&pk=$desktopPkHex&sec=${"33".repeat(32)}&fp=$desktopFpHex"

                // 0b. Before root anchor enrollment, an unanchored self-signed test root must NOT satisfy `decideRemoteApproval`!
                val unanchoredPair = live.pairLanNode(
                    pairingUri = pairingUri,
                    deviceId = deviceId,
                    deviceName = "Solana Seeker Real JNI",
                    platform = "android",
                    timestampMs = pairTsMs,
                    biometricKeyMaterial = enrolled
                )
                val unanchoredAckTx =
                    "selfware-mesh-paired-ack:v1:$deviceId:${unanchoredPair.devicePublicKeyHex.lowercase()}:${unanchoredPair.timestampMs}"
                val unanchoredAckSigHex = MeshWireValidator.encodeHex(
                    Signature.getInstance("Ed25519").apply {
                        initSign(desktopEdKp.private)
                        update(unanchoredAckTx.toByteArray(StandardCharsets.UTF_8))
                    }.sign()
                )
                live.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_pair_ack_verified",
                        url = "https://192.168.1.50:8788/api/mesh/pair",
                        resolvedIp = "192.168.1.50",
                        method = "POST",
                        statusCode = 200,
                        txBytes = 100L,
                        rxBytes = 50L,
                        deviceId = deviceId,
                        devicePublicKeyHex = unanchoredPair.devicePublicKeyHex,
                        timestampMs = unanchoredPair.timestampMs,
                        desktopPublicKeyHex = desktopPkHex,
                        desktopFingerprintHex = desktopFpHex,
                        desktopSignatureHex = unanchoredAckSigHex,
                        estimatedHeaderTxBytes = 40L,
                        measuredBodyTxBytes = 60L,
                        txAccountingBasis = "estimated_headers_measured_body"
                    )
                )
                val unanchoredDecideTs = pairTsMs + 250L
                val unanchoredAssertionTx =
                    "selfware-mesh-biometric-assertion:v1:$deviceId:appr_unanchored:${"55".repeat(16)}:${"44".repeat(32)}:once:$unanchoredDecideTs:fingerprint_strongbox"
                val unanchoredP256SigHex = MeshWireValidator.encodeHex(
                    Signature.getInstance("SHA256withECDSA").apply {
                        initSign(leafKp.private)
                        update(unanchoredAssertionTx.toByteArray(StandardCharsets.UTF_8))
                    }.sign()
                )
                assertThrows(
                    "Unenrolled self-signed Android Key Attestation root must fail closed on decideRemoteApproval",
                    Exception::class.java
                ) {
                    live.decideRemoteApproval(
                        approvalId = "appr_unanchored",
                        payloadSha256 = "44".repeat(32),
                        decision = "once",
                        biometricModality = "fingerprint_strongbox",
                        deviceId = deviceId,
                        endpoint = "https://192.168.1.50:8788",
                        timestampMs = unanchoredDecideTs,
                        biometricChallengeNonce = "55".repeat(16),
                        keyProvenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                        p256PublicKeyX963Hex = enrolled.publicKeySec1UncompressedHex,
                        p256PublicKeyDerHex = enrolled.publicKeySpkiDerHex,
                        p256SignatureDerHex = unanchoredP256SigHex
                    )
                }

                // Pre-enroll the trusted test P-256 hardware attestation root anchor in `<vault>/mesh_biometric.enc`
                // so `sw_mobile_pair_lan_node` verifies the chain against `enrolled_roots_p256`.
                val anchoredPairTsMs = pairTsMs + 500L
                writeEnrolledBiometricRootAnchorToVault(
                    vaultDir = vaultDir,
                    vaultKey32 = vaultKeyCopy,
                    deviceId = deviceId,
                    biometricPubkeyUncompressedHex = enrolled.publicKeySec1UncompressedHex,
                    attestationRootPubkeyUncompressedHex = requireNotNull(enrolled.attestationRootPubkeyHex),
                    enrolledAtMs = anchoredPairTsMs
                )

                // 1. Real `SelfwareSubstrateClient.pairLanNode` -> JNI `nativePairLanNode` -> Rust `sw_mobile_pair_lan_node`!
                val pairBundle = live.pairLanNode(
                    pairingUri = pairingUri,
                    deviceId = deviceId,
                    deviceName = "Solana Seeker Real JNI",
                    platform = "android",
                    timestampMs = anchoredPairTsMs,
                    biometricKeyMaterial = enrolled
                )
                assertEquals(deviceId, pairBundle.deviceId)
                assertEquals(64, pairBundle.devicePublicKeyHex.length)
                val reqBody = JSONObject(pairBundle.requestBodyJson)
                assertEquals(
                    "Canonical PairDeviceRequest must emit exact 10 top-level fields without flattened biometric keys",
                    10,
                    reqBody.length()
                )
                assertEquals(deviceId, reqBody.getString("device_id"))
                assertFalse("Flattened top-level biometric_key_algorithm is forbidden", reqBody.has("biometric_key_algorithm"))
                assertFalse("Flattened top-level biometric_pubkey_hex is forbidden", reqBody.has("biometric_pubkey_hex"))

                val nestedAttest = reqBody.getJSONObject("biometric_hardware_attestation")
                assertEquals("p256_ecdsa_sha256", nestedAttest.getString("algorithm"))
                val canonicalBioHex = nestedAttest.getString("biometric_pubkey_hex")
                assertEquals(enrolled.publicKeySec1UncompressedHex.lowercase(), canonicalBioHex)
                assertEquals(
                    StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1,
                    nestedAttest.getString("attestation_format")
                )
                assertEquals("strongbox", nestedAttest.getString("key_provenance"))
                assertEquals(2, nestedAttest.getJSONArray("x509_chain_der_hex").length())

                val bindSigHex = reqBody.getString("biometric_key_bind_sig_hex")
                assertEquals(128, bindSigHex.length)
                val expectedBindTx =
                    "selfware-mesh-biometric-bind:v1:$deviceId:${pairBundle.devicePublicKeyHex.lowercase()}:$canonicalBioHex:${pairBundle.timestampMs}"
                assertTrue(
                    "Rust Ed25519 biometric_key_bind_sig_hex must verify under vaulted device transport key",
                    verifyEd25519Hex(pairBundle.devicePublicKeyHex, expectedBindTx, bindSigHex)
                )

                // 2. Real `recordNetworkOutcome` verifying desktop Ed25519 paired-ack & LAN byte counters!
                val ackTx =
                    "selfware-mesh-paired-ack:v1:$deviceId:${pairBundle.devicePublicKeyHex.lowercase()}:${pairBundle.timestampMs}"
                val desktopAckSigHex = MeshWireValidator.encodeHex(
                    Signature.getInstance("Ed25519").apply {
                        initSign(desktopEdKp.private)
                        update(ackTx.toByteArray(StandardCharsets.UTF_8))
                    }.sign()
                )
                val updatedLedger = live.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_pair_ack_verified",
                        url = "https://192.168.1.50:8788/api/mesh/pair",
                        resolvedIp = "192.168.1.50",
                        method = "POST",
                        statusCode = 200,
                        txBytes = 640L,
                        rxBytes = 320L,
                        deviceId = deviceId,
                        devicePublicKeyHex = pairBundle.devicePublicKeyHex,
                        timestampMs = pairBundle.timestampMs,
                        desktopPublicKeyHex = desktopPkHex,
                        desktopFingerprintHex = desktopFpHex,
                        desktopSignatureHex = desktopAckSigHex,
                        estimatedHeaderTxBytes = 180L,
                        measuredBodyTxBytes = 460L,
                        txAccountingBasis = "estimated_headers_measured_body"
                    )
                )
                assertNotNull(updatedLedger)
                assertFalse(updatedLedger!!.isFailClosedBlocked)
                assertEquals(true, updatedLedger.pairedAckVerified)
                assertEquals(740L, updatedLedger.lanBytesSent)
                assertEquals(370L, updatedLedger.lanBytesReceived)
                assertEquals(220L, updatedLedger.estimatedHeaderTxBytes)
                assertEquals(520L, updatedLedger.measuredBodyTxBytes)
                assertEquals("estimated_headers_measured_body", updatedLedger.txAccountingBasis)
                assertEquals("measured_lan_or_pinned_only", updatedLedger.osSocketPosture)
                assertTrue(
                    "Measured LAN socket outcome must transition cloudBytesMeasured to true",
                    updatedLedger.cloudBytesMeasured
                )

                // 3. Real `signMeshPollHeaders` after desktop ack persistence!
                val pollTsMs = pairBundle.timestampMs + 1_000L
                val pollHeaders = live.signMeshPollHeaders(
                    endpoint = "https://192.168.1.50:8788",
                    deviceId = deviceId,
                    timestampMs = pollTsMs
                )
                assertTrue(
                    verifyEd25519Hex(
                        pairBundle.devicePublicKeyHex,
                        "selfware-mesh-poll-approvals:v1:$deviceId:$pollTsMs",
                        pollHeaders.signatureHex
                    )
                )

                // 4. Real `decideRemoteApproval` with fresh P-256 ECDSA-SHA256 assertion!
                val approvalId = "appr_real_jni_01"
                val payloadSha = "44".repeat(32)
                val cardNonce = "55".repeat(16)
                val decideTs = pollTsMs + 500L
                val assertionTx =
                    "selfware-mesh-biometric-assertion:v1:$deviceId:$approvalId:$cardNonce:$payloadSha:once:$decideTs:fingerprint_strongbox"
                val p256SigDerHex = MeshWireValidator.encodeHex(
                    Signature.getInstance("SHA256withECDSA").apply {
                        initSign(leafKp.private)
                        update(assertionTx.toByteArray(StandardCharsets.UTF_8))
                    }.sign()
                )
                val decisionBundle = live.decideRemoteApproval(
                    approvalId = approvalId,
                    payloadSha256 = payloadSha,
                    decision = "once",
                    biometricModality = "fingerprint_strongbox",
                    deviceId = deviceId,
                    endpoint = "https://192.168.1.50:8788",
                    timestampMs = decideTs,
                    biometricChallengeNonce = cardNonce,
                    keyProvenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                    p256PublicKeyX963Hex = enrolled.publicKeySec1UncompressedHex,
                    p256PublicKeyDerHex = enrolled.publicKeySpkiDerHex,
                    p256SignatureDerHex = p256SigDerHex
                )
                val decideBody = JSONObject(decisionBundle.requestBodyJson)
                assertEquals("once", decideBody.getString("decision"))
                assertEquals(p256SigDerHex.lowercase(), decideBody.getString("biometric_assertion_sig_hex"))
                assertTrue(
                    verifyEd25519Hex(
                        pairBundle.devicePublicKeyHex,
                        "$approvalId:$payloadSha:once:$decideTs:fingerprint_strongbox",
                        decideBody.getString("signature_hex")
                    )
                )

                // 4b. P1 #4 & P1 #5: Verify real JNI `recordNetworkOutcome` validates desktop Ed25519
                // `selfware-mesh-decide-ack:v2` via `decideResponseJson` and rejects `git_tree_sha256`!
                val commitTsMs = decideTs + 40L
                val expiresAtMs = decideTs + 60_000L
                val validDecideAckTx = MeshWireValidator.buildDecideAckTranscript(
                    approvalId = approvalId,
                    deviceId = deviceId,
                    decision = "once",
                    permissionAnswer = "once",
                    payloadSha256 = payloadSha,
                    toctouMode = "workspace_files",
                    toctouVerified = true,
                    workspaceToctouVerified = true,
                    closureToctouVerified = false,
                    idempotentReplay = false,
                    hardwareAttestationVerified = true,
                    decidedAtUnixMs = commitTsMs,
                    cloudBytesSent = 0L
                )
                val validDecideDesktopSigHex = MeshWireValidator.encodeHex(
                    Signature.getInstance("Ed25519").apply {
                        initSign(desktopEdKp.private)
                        update(validDecideAckTx.toByteArray(StandardCharsets.UTF_8))
                    }.sign()
                )
                val invalidGitTreeTx =
                    "selfware-mesh-decide-ack:v2:$approvalId:$deviceId:once:once:$payloadSha:git_tree_sha256:true:true:false:false:true:$commitTsMs:0"
                val invalidGitTreeSigHex = MeshWireValidator.encodeHex(
                    Signature.getInstance("Ed25519").apply {
                        initSign(desktopEdKp.private)
                        update(invalidGitTreeTx.toByteArray(StandardCharsets.UTF_8))
                    }.sign()
                )
                val invalidGitTreeRespJson = JSONObject()
                    .put("status", "decided")
                    .put("approval_id", approvalId)
                    .put("decision", "once")
                    .put("permission_answer", "once")
                    .put("payload_sha256", payloadSha)
                    .put("toctou_mode", "git_tree_sha256")
                    .put("toctou_verified", true)
                    .put("workspace_toctou_verified", true)
                    .put("closure_toctou_verified", false)
                    .put("idempotent_replay", false)
                    .put("biometric_verified", true)
                    .put("hardware_attestation_verified", true)
                    .put("decided_by_device_id", deviceId)
                    .put("server_commit_timestamp_ms", commitTsMs)
                    .put("decided_at_unix_ms", commitTsMs)
                    .put("desktop_public_key_hex", desktopPkHex)
                    .put("desktop_fingerprint_hex", desktopFpHex)
                    .put("desktop_signature_hex", invalidGitTreeSigHex)
                    .put("cloud_bytes_sent", 0)
                    .toString()
                assertThrows(
                    "Unsupported toctou_mode 'git_tree_sha256' must fail closed in real Rust FFI decide verification",
                    MeshProtocolVerificationException::class.java
                ) {
                    live.recordNetworkOutcome(
                        NetworkSocketOutcome(
                            purpose = "mesh_decide_approval",
                            url = "https://192.168.1.50:8788/api/mesh/approvals/$approvalId/decide",
                            resolvedIp = "192.168.1.50",
                            method = "POST",
                            statusCode = 200,
                            txBytes = 320L,
                            rxBytes = 240L,
                            deviceId = deviceId,
                            estimatedHeaderTxBytes = 120L,
                            measuredBodyTxBytes = 200L,
                            txAccountingBasis = "estimated_headers_measured_body",
                            decideResponseJson = invalidGitTreeRespJson,
                            expectedApprovalId = approvalId,
                            expectedDecision = "once",
                            expectedPayloadSha256 = payloadSha,
                            expectedApprovalExpiresAtMs = expiresAtMs,
                            clientNowUnixMs = commitTsMs + 10L
                        )
                    )
                }

                val validDecideRespJson = JSONObject()
                    .put("status", "decided")
                    .put("approval_id", approvalId)
                    .put("decision", "once")
                    .put("permission_answer", "once")
                    .put("payload_sha256", payloadSha)
                    .put("toctou_mode", "workspace_files")
                    .put("toctou_verified", true)
                    .put("workspace_toctou_verified", true)
                    .put("closure_toctou_verified", false)
                    .put("idempotent_replay", false)
                    .put("biometric_verified", true)
                    .put("hardware_attestation_verified", true)
                    .put("decided_by_device_id", deviceId)
                    .put("server_commit_timestamp_ms", commitTsMs)
                    .put("decided_at_unix_ms", commitTsMs)
                    .put("desktop_public_key_hex", desktopPkHex)
                    .put("desktop_fingerprint_hex", desktopFpHex)
                    .put("desktop_signature_hex", validDecideDesktopSigHex)
                    .put("cloud_bytes_sent", 0)
                    .toString()
                val decideLedger = live.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_decide_approval",
                        url = "https://192.168.1.50:8788/api/mesh/approvals/$approvalId/decide",
                        resolvedIp = "192.168.1.50",
                        method = "POST",
                        statusCode = 200,
                        txBytes = 320L,
                        rxBytes = 240L,
                        deviceId = deviceId,
                        desktopPublicKeyHex = desktopPkHex,
                        desktopFingerprintHex = desktopFpHex,
                        desktopSignatureHex = validDecideDesktopSigHex,
                        estimatedHeaderTxBytes = 120L,
                        measuredBodyTxBytes = 200L,
                        txAccountingBasis = "estimated_headers_measured_body",
                        decideResponseJson = validDecideRespJson,
                        expectedApprovalId = approvalId,
                        expectedDecision = "once",
                        expectedPayloadSha256 = payloadSha,
                        expectedApprovalExpiresAtMs = expiresAtMs,
                        clientNowUnixMs = commitTsMs + 10L
                    )
                )
                assertNotNull(decideLedger)
                assertEquals(true, decideLedger!!.decideAckVerified)
                assertEquals(1380L, decideLedger.lanBytesSent)
                assertEquals(460L, decideLedger.estimatedHeaderTxBytes)
                assertEquals(920L, decideLedger.measuredBodyTxBytes)
                assertEquals("estimated_headers_measured_body", decideLedger.txAccountingBasis)

                // 5. P0 #3: On this exact enrolled P-256 handle (`live`), calling `exportPqRecoveryKeyTyped()`
                // WITHOUT a signer MUST fail closed with `hardware_biometric_assertion_required`, AND supplying
                // `biometricTranscriptSigner` executes `__stage__ -> P-256 sign canonical transcript -> confirm -> export/split/shred`!
                val pqPub = live.getOrCreatePqIdentityTyped()
                assertTrue(pqPub.recoveryFingerprintHex.isNotBlank())

                val noSignerExportErr = assertThrows(SecurityException::class.java) {
                    live.exportPqRecoveryKeyTyped()
                }
                assertTrue(
                    "Expected hardware_biometric_assertion_required on enrolled handle without P-256 signer, got: ${noSignerExportErr.message}",
                    noSignerExportErr.message.orEmpty().contains("hardware_biometric_assertion_required")
                )
                val noSignerSplitErr = assertThrows(SecurityException::class.java) {
                    live.splitPqShamirShares(thresholdM = 2, totalN = 3)
                }
                assertTrue(
                    noSignerSplitErr.message.orEmpty().contains("hardware_biometric_assertion_required")
                )
                val noSignerShredErr = assertThrows(SecurityException::class.java) {
                    live.shredPqIdentityTyped(alsoDeleteHardwareKeys = false)
                }
                assertTrue(
                    noSignerShredErr.message.orEmpty().contains("hardware_biometric_assertion_required")
                )

                val observedCriticalTranscripts = mutableListOf<String>()
                val enrolledP256TranscriptSigner: (String) -> String = { canonicalTranscript ->
                    assertTrue(
                        "Unexpected critical-intent transcript format: $canonicalTranscript",
                        canonicalTranscript.startsWith("selfware-critical-intent:v1:")
                    )
                    observedCriticalTranscripts += canonicalTranscript
                    MeshWireValidator.encodeHex(
                        Signature.getInstance("SHA256withECDSA").apply {
                            initSign(leafKp.private)
                            update(canonicalTranscript.toByteArray(StandardCharsets.UTF_8))
                        }.sign()
                    )
                }

                val exportedRecovery = live.exportPqRecoveryKeyTyped(
                    biometricTranscriptSigner = enrolledP256TranscriptSigner
                )
                assertTrue(exportedRecovery.recoveryKeySwpq1.startsWith("swpq1"))
                assertEquals(pqPub.recoveryFingerprintHex, exportedRecovery.recoveryFingerprintHex)

                val shamirKit = live.splitPqShamirShares(
                    thresholdM = 2,
                    totalN = 3,
                    biometricTranscriptSigner = enrolledP256TranscriptSigner
                )
                assertEquals(3, shamirKit.sharesBech32m.size)
                assertTrue(shamirKit.sharesBech32m.all { it.startsWith("swpqs1") })

                val shredReceipt = live.shredPqIdentityTyped(
                    biometricTranscriptSigner = enrolledP256TranscriptSigner
                )
                assertTrue("Expected >= 1 shredded PQ identity file, got: ${shredReceipt.identityFilesShredded}", shredReceipt.identityFilesShredded >= 1)
                assertEquals(3, observedCriticalTranscripts.size)
                assertTrue(observedCriticalTranscripts[0].contains(":pq_export_recovery_key:"))
                assertTrue(observedCriticalTranscripts[1].contains(":pq_split_shamir:"))
                assertTrue(observedCriticalTranscripts[2].contains(":pq_shred_identity:"))
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }
}
