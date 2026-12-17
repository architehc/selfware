package design.selfware.substrate

import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import java.io.File
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPairGenerator
import java.security.SecureRandom
import java.security.Signature
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * End-to-end host JNI -> Rust FFI (`libselfware_mobile` + `libselfware_mobile_jni`) contract test (`P0 #1`, `P1 #5`, `P1 #6`).
 *
 * When `-Dselfware.host.jni.dir=<path>` (or `-PselfwareHostJniDir=<path>`) is provided, loads the real
 * compiled native shared libraries into the JVM and exercises the actual production `SelfwareSubstrateClient`
 * (`pairLanNode`, `recordNetworkOutcome`, `signMeshPollHeaders`, `decideRemoteApproval`) with zero spies or fakes.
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
            val rawKey32 = ByteArray(32).also { SecureRandom().nextBytes(it) }
            rawKey32[0] = 0x5C.toByte()
            rawKey32[31] = 0x93.toByte()

            val client = SelfwareSubstrateClient.createWithRealHostJniForTest(
                modelsDir = File(tempRoot, "models").apply { mkdirs() },
                vaultDir = File(tempRoot, "vault").apply { mkdirs() },
                rawKey32 = rawKey32,
                privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
            )
            client.use { live ->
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
                    "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.50%3A8788&pk=$desktopPkHex&sec=${"33".repeat(32)}&fp=${desktopFpHex.take(32)}"

                // 1. Real `SelfwareSubstrateClient.pairLanNode` -> JNI `nativePairLanNode` -> Rust `sw_mobile_pair_lan_node`!
                val pairBundle = live.pairLanNode(
                    pairingUri = pairingUri,
                    deviceId = deviceId,
                    deviceName = "Solana Seeker Real JNI",
                    platform = "android",
                    timestampMs = pairTsMs,
                    biometricKeyMaterial = enrolled
                )
                assertEquals(deviceId, pairBundle.deviceId)
                assertEquals(64, pairBundle.devicePublicKeyHex.length)
                val reqBody = JSONObject(pairBundle.requestBodyJson)
                assertEquals(deviceId, reqBody.getString("device_id"))
                assertEquals("p256_ecdsa_sha256", reqBody.getString("biometric_key_algorithm"))
                val canonicalBioHex = reqBody.getString("biometric_pubkey_hex")
                assertEquals(enrolled.publicKeySec1UncompressedHex.lowercase(), canonicalBioHex)
                val bindSigHex = reqBody.getString("biometric_key_bind_sig_hex")
                assertEquals(128, bindSigHex.length)

                val expectedBindTx =
                    "selfware-mesh-biometric-bind:v1:$deviceId:${pairBundle.devicePublicKeyHex.lowercase()}:$canonicalBioHex:${pairBundle.timestampMs}"
                assertTrue(
                    "Rust Ed25519 biometric_key_bind_sig_hex must verify under vaulted device transport key",
                    verifyEd25519Hex(pairBundle.devicePublicKeyHex, expectedBindTx, bindSigHex)
                )
                val nestedAttest = reqBody.getJSONObject("biometric_hardware_attestation")
                assertEquals(
                    StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1,
                    nestedAttest.getString("attestation_format")
                )
                assertEquals("strongbox", nestedAttest.getString("key_provenance"))
                assertEquals(2, nestedAttest.getJSONArray("x509_chain_der_hex").length())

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
                        url = "http://192.168.1.50:8788/api/mesh/pair",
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
                        txAccountingBasis = "estimated_headers_measured_body"
                    )
                )
                assertNotNull(updatedLedger)
                assertFalse(updatedLedger!!.isFailClosedBlocked)
                assertEquals(640L, updatedLedger.lanBytesSent)
                assertEquals(320L, updatedLedger.lanBytesReceived)

                // 3. Real `signMeshPollHeaders` after desktop ack persistence!
                val pollTsMs = pairBundle.timestampMs + 1_000L
                val pollHeaders = live.signMeshPollHeaders(
                    endpoint = "http://192.168.1.50:8788",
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
                    endpoint = "http://192.168.1.50:8788",
                    timestampMs = decideTs,
                    biometricChallengeNonce = cardNonce,
                    keyProvenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                    p256PublicKeyX963Hex = enrolled.publicKeySec1UncompressedHex,
                    p256PublicKeyDerHex = enrolled.publicKeySpkiDerHex,
                    p256SignatureDerHex = p256SigDerHex,
                    attestationChainDerBase64 = enrolled.attestationChainDerBase64,
                    ed25519BiometricPubkeyHex = null,
                    ed25519AssertionSigHex = null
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
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }
}
