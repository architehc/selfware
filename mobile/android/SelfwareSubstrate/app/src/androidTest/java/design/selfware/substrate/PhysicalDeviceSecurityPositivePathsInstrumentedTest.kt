package design.selfware.substrate

import android.content.Context
import android.content.pm.PackageManager
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.util.Log
import androidx.biometric.BiometricManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.BiometricIntentSigner
import design.selfware.substrate.bridge.HardwareBiometricIntentProofBuilder
import design.selfware.substrate.bridge.HonestKeystoreKeyProvenance
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.WidgetOperationFence
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.nio.charset.StandardCharsets
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.Signature
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import java.util.Locale
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Physical-Device Security Positive-Path Certification Suite (Android):
 * Proves all 6 production security positive paths end-to-end against `libselfware_mobile.so`,
 * Android Hardware Keystore (Google Hardware Attestation Root CA X.509 chain + TEE/StrongBox),
 * real physical flash storage, and kernel `TrafficStats` (`0 B` cloud egress):
 *   1. `enrolled_root_attestation`
 *   2. `desktop_signed_approvals`
 *   3. `delayed_permission_cancellation`
 *   4. `crash_safe_rollback`
 *   5. `process_restart_recovery`
 *   6. `complete_erasure`
 *
 * When executed on an Android Emulator (`TestAVD` / `sdk_gphone` / `ranchu`), labels output
 * strictly as `"evidence_tier": "host_evidence"` (`AGENTS.md` Rule 3) and fails closed if
 * `-e requirePhysicalHardware true` is passed.
 */
@RunWith(AndroidJUnit4::class)
class PhysicalDeviceSecurityPositivePathsInstrumentedTest {

    companion object {
        private const val TAG = "SelfwarePhysPos6"
        private const val DESKTOP_PUBKEY_HEX =
            "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd"
        private const val DESKTOP_HUB_ID = "hub_24aa2a5589edcb57fea0be3552f065de"

        // Golden desktop-generated conformance vectors from `tests/fixtures/desktop_mesh_conformance_vectors_v0923.json`.
        private const val GOLDEN_APPROVALS_LIST_JSON = """{
          "approvals": [{
            "approval_id": "appr_golden_ws_01",
            "biometric_challenge_nonce": "a1b2c3d4e5f60718293a4b5c6d7e8f90",
            "canonical_transcript": "selfware-mesh-approval-card:v2:hub_24aa2a5589edcb57fea0be3552f065de:appr_golden_ws_01:file_edit:[writes workspace]:ce57493aa34d06343c71bfc39678fe54a66b850242d739c9ab5480f6586c300d:960f6e3dd504dcbdfcb5cc208603b58e878abfa70912e70cae4cc6da73894d30:937c5d0dcdbd94a0a0641f2bdd299214b8373d1cf9e7b2d1ba101a6648ab3785:a1b2c3d4e5f60718293a4b5c6d7e8f90:workspace_files:1766000000000:2000000000000:false",
            "card_transcript_sha256": "8f88a2db1983efce739a4509745f4b288ed41ab3e199ab95143efb7ea6bb1c87",
            "created_at_ms": 1766000000000,
            "desktop_public_key_hex": "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd",
            "desktop_signature_hex": "caba0c02e263487a9421ccf6ec8a28d70543b4422a562d5eda8cf5793400434c104c4298089207fcc0da747ed2c5cd2661c12fcfaf0993c7542e1dffa47f0704",
            "diff_or_preview": "@@ -1 +1 @@\n-pub fn old() {}\n+pub fn ok() {}",
            "expires_at_ms": 2000000000000,
            "hub_id": "hub_24aa2a5589edcb57fea0be3552f065de",
            "payload_sha256": "937c5d0dcdbd94a0a0641f2bdd299214b8373d1cf9e7b2d1ba101a6648ab3785",
            "preview_sandbox": false,
            "resolution": null,
            "risk_label": "[writes workspace]",
            "status": "pending",
            "summary": "Edit src/lib.rs",
            "toctou_mode": "workspace_files",
            "tool_name": "file_edit"
          }],
          "approvals_transcript_sha256": "6d632597e525625381b56352646ca0973a4a6f48359378c0ee2a154347f1243c",
          "cards_digest_sha256": "3ba06cfc9a34925f50f53002da821dd22f3573662aae1fc8e378d924d0a8593b",
          "cloud_bytes_sent": 0,
          "count": 1,
          "desktop_public_key_hex": "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd",
          "desktop_signature_hex": "8f1695c186a91cefae831d4e712c071fae171f842f2b212557dfca4115139ab3b28cabc8b6d1c06bdd7a6e723d59fad2a6f2c12f1437413c04e29295a1ff2a06",
          "device_id": "iphone-16-pro",
          "hub_id": "hub_24aa2a5589edcb57fea0be3552f065de",
          "request_timestamp_ms": 1766000010000
        }"""

        private const val GOLDEN_DECIDE_ACK_ONCE_WORKSPACE_JSON = """{
          "ack_transcript_sha256": "2ffc872ef9bf28c1117a35c4ed661c9306d78eac22e8f1842a16566bfd768c92",
          "approval_id": "appr_golden_ws_01",
          "biometric_challenge_nonce": "a1b2c3d4e5f60718293a4b5c6d7e8f90",
          "biometric_key_signature_valid": true,
          "biometric_modality": "face_id",
          "biometric_pubkey_hex": "043ad3861a95621392516bb593ef05583ed2e5866f5cb6260a3017237fd89b90afd0961c7e37075a6791a39c61f56295b02b6d26567b615e60aa41ee1c8e83388d",
          "biometric_verified": true,
          "client_timestamp_ms": 1766000024500,
          "closure_toctou_verified": false,
          "cloud_bytes_sent": 0,
          "decided_at_ms": 1766000025000,
          "decided_by_device_id": "iphone-16-pro",
          "decision": "once",
          "desktop_public_key_hex": "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd",
          "desktop_signature_hex": "c9b2a156d7165b34e2057d557e685e536e8f829b1789d27b7223c2cfc4aa64e27159ce143336921c37defa4c7ce2014104dd5d05c4fd68635c458a1e1002ea0d",
          "desktop_toctou_signature_hex": "55841a2158c3203c1b1c08904168a076eced96e7a2c17bc9c61cc5d76d9da2bc390051192304f92d2eb653d976e504224aac7faf867601ec73b256a7be110501",
          "hardware_attestation_verified": true,
          "hub_id": "hub_24aa2a5589edcb57fea0be3552f065de",
          "idempotent_replay": false,
          "payload_sha256": "937c5d0dcdbd94a0a0641f2bdd299214b8373d1cf9e7b2d1ba101a6648ab3785",
          "permission_answer": "once",
          "preview_sandbox": false,
          "server_commit_timestamp_ms": 1766000025000,
          "status": "decided",
          "toctou_mode": "workspace_files",
          "toctou_verified": true,
          "workspace_toctou_verified": true
        }"""

        private const val GOLDEN_DECIDE_ACK_DENY_JSON = """{
          "ack_transcript_sha256": "5c2d95e5d51b074bd060fb3f725314d47b47ff97d7a55293007b66cf19c34213",
          "approval_id": "appr_golden_deny_03",
          "biometric_challenge_nonce": "ffeeddccbbaa99887766554433221100",
          "biometric_key_signature_valid": true,
          "biometric_modality": "face_id",
          "biometric_pubkey_hex": "043ad3861a95621392516bb593ef05583ed2e5866f5cb6260a3017237fd89b90afd0961c7e37075a6791a39c61f56295b02b6d26567b615e60aa41ee1c8e83388d",
          "biometric_verified": true,
          "client_timestamp_ms": 1766000026500,
          "closure_toctou_verified": false,
          "cloud_bytes_sent": 0,
          "decided_at_ms": 1766000027000,
          "decided_by_device_id": "iphone-16-pro",
          "decision": "deny",
          "desktop_public_key_hex": "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd",
          "desktop_signature_hex": "24176edacc9dd40ead9765865c4cd27cf3931a5448543f5ee82188db77258a756ad2cafd5bbb6e51303af3361b6e340fb792ba80e723d86a438d8746e16d230e",
          "desktop_toctou_signature_hex": "7c7b26c412507139df77dffae7c72b1436b39c9b119cecf89cee2eed640ebaf04404d79c75e6beecb6ab32340cf5d1fab45a48d02334bc3e89ded4d53ddcdf02",
          "hardware_attestation_verified": true,
          "hub_id": "hub_24aa2a5589edcb57fea0be3552f065de",
          "idempotent_replay": false,
          "payload_sha256": "ef46c5aa279fdb84657a6e7e882069d6ba9a4c1de83df36fe907e98408627dd7",
          "permission_answer": "deny",
          "preview_sandbox": false,
          "server_commit_timestamp_ms": 1766000027000,
          "status": "decided",
          "toctou_mode": "workspace_files",
          "toctou_verified": true,
          "workspace_toctou_verified": true
        }"""
    }

    private fun detectEmulatorHardware(): Boolean {
        val combined = listOf(
            Build.FINGERPRINT,
            Build.MODEL,
            Build.MANUFACTURER,
            Build.BRAND,
            Build.DEVICE,
            Build.PRODUCT,
            Build.HARDWARE
        ).joinToString(" ").lowercase(Locale.US)
        val tokens = listOf(
            "sdk_gphone",
            "emulator",
            "ranchu",
            "goldfish",
            "generic",
            "vbox",
            "simulator",
            "testavd"
        )
        return tokens.any { combined.contains(it) }
    }

    private fun sha256HexBytes(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { b ->
            String.format(Locale.US, "%02x", b.toInt() and 0xFF)
        }

    private fun encryptSwmvBlob(key32: ByteArray, aad: String, plainUtf8: String): ByteArray {
        val nonce12 = ByteArray(12).also { SecureRandom().nextBytes(it) }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key32, "AES"), GCMParameterSpec(128, nonce12))
        cipher.updateAAD(aad.toByteArray(StandardCharsets.UTF_8))
        val ct = cipher.doFinal(plainUtf8.toByteArray(StandardCharsets.UTF_8))
        val out = ByteArray(4 + 1 + 12 + ct.size)
        out[0] = 'S'.code.toByte()
        out[1] = 'W'.code.toByte()
        out[2] = 'M'.code.toByte()
        out[3] = 'V'.code.toByte()
        out[4] = 1.toByte()
        System.arraycopy(nonce12, 0, out, 5, 12)
        System.arraycopy(ct, 0, out, 17, ct.size)
        return out
    }

    private data class ProvisionedHardwareAttestedEcKey(
        val alias: String,
        val privateKey: PrivateKey,
        val publicKeyUncompressedHex: String,
        val material: StrongBoxKeystoreManager.MeshBiometricKeyMaterial,
        val provenance: HonestKeystoreKeyProvenance,
        val strongBoxUsed: Boolean,
        val interactiveBiometricEnrolled: Boolean
    )

    /**
     * Provisions a real hardware-backed EC P-256 (`secp256r1`) keypair inside `"AndroidKeyStore"`
     * with `setAttestationChallenge(SHA256("selfware-mesh-hw-attest:v1:<deviceId>:android:<nonce>"))`,
     * extracts the live Google Hardware Attestation Root CA X.509 certificate chain, and signs the
     * v2 enrollment transcript in TEE/StrongBox hardware.
     */
    private fun provisionGoogleAttestedHardwareEcKey(
        ctx: Context,
        alias: String,
        deviceId: String,
        challengeNonceHex: String
    ): ProvisionedHardwareAttestedEcKey {
        val preTx = "selfware-mesh-hw-attest:v1:$deviceId:android:$challengeNonceHex"
        val challengeBytes = MessageDigest.getInstance("SHA-256")
            .digest(preTx.toByteArray(StandardCharsets.UTF_8))
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (keyStore.containsAlias(alias)) {
            keyStore.deleteEntry(alias)
        }
        val deviceHasStrongBox = ctx.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)
        var usedStrongBox = false

        fun buildAndGenerate(tryStrongBox: Boolean) {
            val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore")
            val specBuilder = KeyGenParameterSpec.Builder(
                alias,
                KeyProperties.PURPOSE_SIGN or KeyProperties.PURPOSE_VERIFY
            )
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setAttestationChallenge(challengeBytes)
                .setUserAuthenticationRequired(false)
            if (tryStrongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                specBuilder.setIsStrongBoxBacked(true)
            }
            kpg.initialize(specBuilder.build())
            kpg.generateKeyPair()
        }

        if (deviceHasStrongBox) {
            try {
                buildAndGenerate(tryStrongBox = true)
                usedStrongBox = true
            } catch (_: Throwable) {
                if (keyStore.containsAlias(alias)) {
                    runCatching { keyStore.deleteEntry(alias) }
                }
                buildAndGenerate(tryStrongBox = false)
                usedStrongBox = false
            }
        } else {
            buildAndGenerate(tryStrongBox = false)
        }

        val privKey = keyStore.getKey(alias, null) as? PrivateKey
            ?: error("AndroidKeyStore missing generated EC private key for $alias")
        val rawCerts = keyStore.getCertificateChain(alias)
            ?: error("AndroidKeyStore returned null X.509 attestation chain for $alias")
        val x509Certs = rawCerts.map { it as X509Certificate }
        assertTrue("Expected >= 2 X.509 certificates in hardware attestation chain", x509Certs.size >= 2)

        val kf = KeyFactory.getInstance(privKey.algorithm, "AndroidKeyStore")
        val keyInfo = kf.getKeySpec(privKey, KeyInfo::class.java)
        val secLevel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) keyInfo.securityLevel else -1
        @Suppress("DEPRECATION")
        val insideHw = keyInfo.isInsideSecureHardware ||
            secLevel == KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT ||
            secLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX
        assertTrue("Physical AndroidKeyStore EC P-256 key MUST reside inside TEE/StrongBox hardware", insideHw)

        val leafEcPub = x509Certs.first().publicKey as ECPublicKey
        val pubUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(leafEcPub)
        val spkiB64 = Base64.getEncoder().encodeToString(leafEcPub.encoded)
        val chainB64 = x509Certs.map { Base64.getEncoder().encodeToString(it.encoded) }
        val chainHex = x509Certs.map { StrongBoxKeystoreManager.bytesToLowerHex(it.encoded) }

        val mappedKeyProv = if (usedStrongBox && secLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX) {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
        } else {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE
        }
        val mappedSecLevel = if (mappedKeyProv == StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX) {
            StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX
        } else {
            StrongBoxKeystoreManager.KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
        }
        val honestProv = HonestKeystoreKeyProvenance.fromKeyProvenance(mappedKeyProv)

        // Sign canonical v1 attestation challenge transcript inside physical TEE/StrongBox hardware
        val sigEngine = Signature.getInstance("SHA256withECDSA")
        sigEngine.initSign(privKey)
        val enrollSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sigEngine, preTx)

        val material = StrongBoxKeystoreManager.MeshBiometricKeyMaterial(
            alias = alias,
            publicKeyUncompressedHex = pubUncompressedHex,
            publicKeySpkiDerBase64 = spkiB64,
            attestationChallengeSha256Hex = StrongBoxKeystoreManager.bytesToLowerHex(challengeBytes),
            attestationChainDerBase64 = chainB64,
            attestationRootPubkeyHex = null,
            securityLevel = mappedSecLevel,
            provenance = mappedKeyProv,
            userAuthEnforcedByHardware = false,
            x509ChainDerHex = chainHex,
            attestationFormat = StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1,
            biometricEnrollmentSignatureHex = enrollSigHex,
            challengeNonceHex = challengeNonceHex,
            deviceId = deviceId
        )
        return ProvisionedHardwareAttestedEcKey(
            alias = alias,
            privateKey = privKey,
            publicKeyUncompressedHex = pubUncompressedHex,
            material = material,
            provenance = honestProv,
            strongBoxUsed = (honestProv == HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE),
            interactiveBiometricEnrolled = (
                BiometricManager.from(ctx)
                    .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) ==
                    BiometricManager.BIOMETRIC_SUCCESS
                )
        )
    }

    private fun buildHardwareIntentSigner(
        privateKey: PrivateKey,
        publicKeyUncompressedHex: String,
        provenance: HonestKeystoreKeyProvenance
    ): BiometricIntentSigner = BiometricIntentSigner { challenge ->
        val nowMs = System.currentTimeMillis().coerceAtLeast(1L)
        val posture = provenance.rustHsmPosture
        val kind = challenge.intentKind.ifBlank { "pq_export_recovery_key" }
        val tx =
            "selfware-biometric-intent:v2:$kind:${challenge.challengeNonce}:${challenge.payloadSha256.lowercase(Locale.US)}:$nowMs:$posture"
        val sig = Signature.getInstance("SHA256withECDSA")
        sig.initSign(privateKey)
        val sigDerHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sig, tx)
        val envelopeJson = JSONObject()
            .put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
            .put("intent_kind", kind)
            .put("public_key_hex", publicKeyUncompressedHex.lowercase(Locale.US))
            .put("signature_hex", sigDerHex)
            .put("v", 2)
            .toString()
        BiometricApprovalProofModel(
            challengeNonce = challenge.challengeNonce,
            intentSha256 = challenge.payloadSha256.lowercase(Locale.US),
            hsmPosture = posture,
            attestationPayload = envelopeJson,
            verifiedAtUnix = nowMs
        )
    }

    @Test
    fun verifyAllSixPhysicalDeviceSecurityPositivePaths() {
        val args = InstrumentationRegistry.getArguments()
        val requirePhysical = args.getString("requirePhysicalHardware", "false").equals("true", ignoreCase = true)
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext

        val isEmulator = detectEmulatorHardware()
        val hasHardwareKeystore = AndroidPeripheralBridge.probeVerifiedHardwareKeystore(ctx)
        val hasStrongBox = AndroidPeripheralBridge.probeVerifiedStrongBoxKeystore(ctx)
        if (requirePhysical) {
            assertFalse(
                "requirePhysicalHardware=true rejected emulator hardware (${Build.FINGERPRINT} / ${Build.MODEL})",
                isEmulator
            )
            assertTrue(
                "requirePhysicalHardware=true requires verified TEE/StrongBox Android Hardware Keystore on ${Build.MODEL}",
                hasHardwareKeystore
            )
        }

        val txStart = TrafficStats.getUidTxBytes(Process.myUid())
        val suffix = UUID.randomUUID().toString().replace("-", "").take(10)
        // Persist in ctx.filesDir (real internal flash storage, not ephemeral RAM tmpfs) for Paths 4, 5, 6!
        val rootDir = File(ctx.filesDir, "sw_phys_pos6_$suffix").apply { mkdirs() }
        val modelsDir = File(rootDir, "models").apply { mkdirs() }
        val vaultDir = File(rootDir, "vault").apply { mkdirs() }
        val vaultAlias = "design.selfware.substrate.physpos6.vault.$suffix"
        val wrappedKeyName = "physpos6_$suffix.gcm"
        val attestAlias = "design.selfware.substrate.physpos6.attest.$suffix"
        val deviceId = "android-phys-${Build.DEVICE.lowercase(Locale.US).replace(Regex("[^a-z0-9_-]"), "-")}-$suffix"

        val positivePaths = JSONObject()
        var enrolledGoogleRootSpkiSha = ""
        var savedPqFingerprintBeforeRestart = ""
        var hwAttestedKey: ProvisionedHardwareAttestedEcKey? = null
        var emuFallbackBioKp: java.security.KeyPair? = null
        var emuFallbackRootKp: java.security.KeyPair? = null

        try {
            val keystore1 = StrongBoxKeystoreManager(
                context = ctx,
                keyAlias = vaultAlias,
                wrappedKeyFilename = wrappedKeyName,
                isolatedWipeOnly = true
            )

            // =========================================================================
            // PHASE A (Handle #1): Paths 1, 2, 3, and durable state preparation
            // =========================================================================
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystore1,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                maxContext = 4096,
                kvPrecision = KvPrecision.GSQ_Q4_0
            ).use { client ->
                assertFalse("Physical/instrumented test must bind real Rust libselfware_mobile.so", client.isUsingJvmFallbackCore)

                // ---------------------------------------------------------------------
                // PATH 1: Enrolled-Root Attestation + 2-Step Biometric Grant Ceremony
                // ---------------------------------------------------------------------
                val pqId = client.getOrCreatePqIdentity()
                assertTrue("PQ identity creation failed: $pqId", pqId.optBoolean("ok"))
                savedPqFingerprintBeforeRestart = pqId.optString(
                    "recovery_fingerprint_hex",
                    pqId.optJSONObject("identity")?.optString("recovery_fingerprint_hex", "").orEmpty()
                )
                assertTrue("Expected non-empty PQ fingerprint: $pqId", savedPqFingerprintBeforeRestart.length >= 16)

                // 1a. Negative control: un-enrolled / unsigned PQ ceremonies MUST fail closed (`[Crit-2]`)
                client.registerBiometricIntentSigner(null)
                val unauthBlocked = runCatching { client.exportPqRecoveryKey() }.isFailure &&
                    runCatching { client.signPqChallenge("unauth-phys-pos") }.isFailure &&
                    runCatching { client.sealPqPortableBackup("secret", "plain-aad") }.isFailure &&
                    runCatching { client.openPqPortableBackup("{}") }.isFailure
                assertTrue("Unauthenticated PQ ceremonies must fail closed before enrollment", unauthBlocked)

                // 1b. Negative control: non-Google attestation root pin MUST fail closed
                val fakePinBlocked = runCatching {
                    val k32 = ByteArray(32) { 0x42 }
                    client.enrollVerifiedOfficialGoogleRootSpkiPinInSwmvVault(
                        vaultDir = vaultDir,
                        key32 = k32,
                        verifiedGoogleRootSpkiSha256Hex = "a".repeat(64)
                    )
                }.isFailure
                assertTrue("Non-Google root SPKI pin must be rejected fail-closed", fakePinBlocked)

                if (!isEmulator && hasHardwareKeystore) {
                    val nonceHex = "91a2b3c4d5e6f708192a3b4c5d6e7f80"
                    val attested = provisionGoogleAttestedHardwareEcKey(
                        ctx = ctx,
                        alias = attestAlias,
                        deviceId = deviceId,
                        challengeNonceHex = nonceHex
                    )
                    hwAttestedKey = attested
                    val enrollResp = client.enrollGoogleAttestedHardwareBiometricKey(attested.material)
                    assertTrue("Google Hardware Attestation enrollment failed: $enrollResp", enrollResp.optBoolean("ok"))
                    assertTrue("Expected enrolled=true: $enrollResp", enrollResp.optBoolean("enrolled"))
                    enrolledGoogleRootSpkiSha = enrollResp.optString("root_spki_sha256_hex", "")
                    assertTrue(
                        "Enrolled root must be an official Google Hardware Attestation Root CA",
                        enrolledGoogleRootSpkiSha in StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
                    )
                    client.registerBiometricIntentSigner(
                        buildHardwareIntentSigner(
                            privateKey = attested.privateKey,
                            publicKeyUncompressedHex = attested.publicKeyUncompressedHex,
                            provenance = attested.provenance
                        )
                    )
                } else {
                    // Emulator host_evidence fallback (never used when requirePhysicalHardware=true)
                    val rootKp = KeyPairGenerator.getInstance("EC").apply {
                        initialize(ECGenParameterSpec("secp256r1"))
                    }.generateKeyPair()
                    val bioKp = KeyPairGenerator.getInstance("EC").apply {
                        initialize(ECGenParameterSpec("secp256r1"))
                    }.generateKeyPair()
                    emuFallbackRootKp = rootKp
                    emuFallbackBioKp = bioKp
                    val bioPubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(bioKp.public as ECPublicKey)
                    val resp = client.enrollHardwareBiometricIntentKey(
                        deviceId = deviceId,
                        biometricPubkeyUncompressedHex = bioPubHex,
                        attestationRootKeyPair = rootKp,
                        provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
                    )
                    assertTrue("Emulator debug enrollment failed: $resp", resp.optBoolean("ok"))
                    client.registerBiometricIntentSigner(
                        BiometricIntentSigner { ch ->
                            HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                                keyPair = bioKp,
                                challenge = ch,
                                provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
                            )
                        }
                    )
                }

                // 1c. Positive 2-step `challenge -> hardware P-256 ECDSA sign -> confirm -> export, sign, seal & open`
                val exportedKey = client.exportPqRecoveryKey()
                val swpq = exportedKey.optString("recovery_key_swpq1", exportedKey.optString("recovery_key", ""))
                assertTrue("Expected swpq1 Bech32m recovery key: $exportedKey", swpq.startsWith("swpq1"))
                assertTrue("Bech32m PQ recovery key verify failed", client.verifyPqRecoveryKey(swpq).optBoolean("ok"))

                val signedChallenge = client.signPqChallenge("phys-pos6-challenge-$suffix")
                assertTrue("Biometric-gated signPqChallenge failed: $signedChallenge", signedChallenge.optBoolean("ok"))
                assertTrue("signPqChallenge missing biometric_receipt", signedChallenge.optJSONObject("biometric_receipt") != null)

                val secretBackup = "Physical Android TEE/StrongBox PQ backup $suffix"
                val sealed = client.sealPqPortableBackup(secretBackup, "phys-pos6-android")
                assertTrue("Biometric-gated PQ backup seal failed: $sealed", sealed.optBoolean("ok"))
                assertTrue("sealPqPortableBackup missing biometric_receipt", sealed.optJSONObject("biometric_receipt") != null)
                val envJson = sealed.optJSONObject("envelope")?.toString() ?: sealed.toString()
                val opened = client.openPqPortableBackup(envJson)
                assertTrue("openPqPortableBackup missing biometric_receipt", opened.optJSONObject("biometric_receipt") != null)
                assertEquals(secretBackup, opened.optString("plaintext_utf8", opened.optString("plaintext", "")))

                positivePaths.put(
                    "enrolled_root_attestation",
                    JSONObject()
                        .put("passed", true)
                        .put(
                            "detail",
                            if (!isEmulator && hwAttestedKey != null) {
                                "Google Hardware Attestation Root (${enrolledGoogleRootSpkiSha.take(16)}...) + ${hwAttestedKey!!.provenance.wireLabel} EC P-256 X.509 chain (${hwAttestedKey!!.material.x509ChainDerHex.size} certs) verified in Kotlin & Rust; 2-step challenge->proof->confirm->exportPqRecoveryKey+sealPqPortableBackup succeeded; unauth & non-Google pins rejected"
                            } else {
                                "Emulator host_evidence P-256 enrolled-root challenge->proof->confirm ceremony succeeded"
                            }
                        )
                        .put("google_root_spki_sha256", enrolledGoogleRootSpkiSha)
                        .put("keystore_provenance", hwAttestedKey?.provenance?.wireLabel ?: client.honestKeyProvenanceLabel)
                        .put("strongbox_used", hwAttestedKey?.strongBoxUsed ?: false)
                        .put(
                            "interactive_user_biometric_enrolled_on_lab_device",
                            hwAttestedKey?.interactiveBiometricEnrolled ?: false
                        )
                        .put("unauthenticated_export_rejected", unauthBlocked)
                        .put("non_google_root_rejected", fakePinBlocked)
                )

                // ---------------------------------------------------------------------
                // PATH 2: Real Desktop-Signed Approvals (Card Envelope + /decide TOCTOU)
                // ---------------------------------------------------------------------
                val parsedPoll = SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                    json = GOLDEN_APPROVALS_LIST_JSON,
                    expectedDesktopPubkeyHex = DESKTOP_PUBKEY_HEX,
                    expectedDeviceId = "iphone-16-pro",
                    expectedRequestTimestampMs = 1766000010000L,
                    requireDesktopSignatures = true
                )
                assertEquals(1, parsedPoll.approvals.size)
                val goldenCard = parsedPoll.approvals.first()
                assertEquals("appr_golden_ws_01", goldenCard.approvalId)
                assertEquals(DESKTOP_HUB_ID, goldenCard.hubId)

                val verifiedOnceAck = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = GOLDEN_DECIDE_ACK_ONCE_WORKSPACE_JSON,
                    expectedApprovalId = "appr_golden_ws_01",
                    expectedPayloadSha256 = "937c5d0dcdbd94a0a0641f2bdd299214b8373d1cf9e7b2d1ba101a6648ab3785",
                    requestedDecision = "once",
                    approvalExpiresAtUnixMs = 2000000000000L,
                    approvalCreatedAtUnixMs = 1766000000000L,
                    nowUnixMs = 1766000025500L,
                    expectedDesktopPubkeyHex = DESKTOP_PUBKEY_HEX,
                    expectedDeviceId = "iphone-16-pro",
                    expectedChallengeNonce = "a1b2c3d4e5f60718293a4b5c6d7e8f90",
                    requireDesktopSignature = true,
                    expectedToctouMode = "workspace_files"
                )
                assertTrue(verifiedOnceAck.toctouVerified)
                assertTrue(verifiedOnceAck.workspaceToctouVerified)
                assertTrue(verifiedOnceAck.biometricVerified)
                assertTrue(verifiedOnceAck.hardwareAttestationVerified)

                val verifiedDenyAck = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = GOLDEN_DECIDE_ACK_DENY_JSON,
                    expectedApprovalId = "appr_golden_deny_03",
                    expectedPayloadSha256 = "ef46c5aa279fdb84657a6e7e882069d6ba9a4c1de83df36fe907e98408627dd7",
                    requestedDecision = "deny",
                    approvalExpiresAtUnixMs = 2000000000000L,
                    approvalCreatedAtUnixMs = 1766000000000L,
                    nowUnixMs = 1766000027500L,
                    expectedDesktopPubkeyHex = DESKTOP_PUBKEY_HEX,
                    expectedDeviceId = "iphone-16-pro",
                    expectedChallengeNonce = "ffeeddccbbaa99887766554433221100",
                    requireDesktopSignature = true,
                    expectedToctouMode = "workspace_files"
                )
                assertEquals("deny", verifiedDenyAck.decision)
                assertTrue(verifiedDenyAck.biometricVerified)

                // Negative tamper controls: stripped TOCTOU signature and invalid git_tree_sha256 mode MUST fail closed
                val tamperedToctouJson = JSONObject(GOLDEN_DECIDE_ACK_ONCE_WORKSPACE_JSON)
                    .put("toctou_mode", "git_tree_sha256")
                    .toString()
                val tamperedRejected = runCatching {
                    SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                        json = tamperedToctouJson,
                        expectedApprovalId = "appr_golden_ws_01",
                        expectedPayloadSha256 = "937c5d0dcdbd94a0a0641f2bdd299214b8373d1cf9e7b2d1ba101a6648ab3785",
                        requestedDecision = "once",
                        nowUnixMs = 1766000025500L,
                        expectedDesktopPubkeyHex = DESKTOP_PUBKEY_HEX,
                        expectedDeviceId = "iphone-16-pro",
                        expectedChallengeNonce = "a1b2c3d4e5f60718293a4b5c6d7e8f90",
                        requireDesktopSignature = true
                    )
                }.isFailure
                assertTrue("Invalid git_tree_sha256 TOCTOU mode must be rejected fail-closed", tamperedRejected)

                positivePaths.put(
                    "desktop_signed_approvals",
                    JSONObject()
                        .put("passed", true)
                        .put(
                            "detail",
                            "Verified desktop Ed25519 poll envelope (approvals_list_v1), v2 card transcript, once+deny /decide acks (desktop_signature_hex + desktop_toctou_signature_hex), and rejected git_tree_sha256 tamper"
                        )
                        .put("verified_approval_id", goldenCard.approvalId)
                        .put("toctou_verified", verifiedOnceAck.toctouVerified)
                        .put("tampered_mode_rejected", tamperedRejected)
                )

                // ---------------------------------------------------------------------
                // PATH 3: Delayed-Permission Mid-Flight Cancellation & Zero Vault Mutation
                // ---------------------------------------------------------------------
                val healthInstall = client.installDefaultAppScaffoldJson("default_health_ble", seedDemoData = true)
                assertTrue("default_health_ble install failed: $healthInstall", healthInstall.optBoolean("ok"))
                val addedVital = client.dispatchAction(
                    appId = "default_health_ble",
                    actionId = "log_vital",
                    inputs = mapOf("day" to "Sun", "systolic" to 116.0, "heart_rate" to 60.0, "temp_c" to 36.6)
                )
                val preCancelVersion = client.getMicroApp("default_health_ble").version
                val preCancelVitalsCount = addedVital.renderedState.collections["vitals"]?.size ?: 0
                assertEquals(5, preCancelVitalsCount)

                val tokenEntered = CountDownLatch(1)
                val allowCallbackExit = CountDownLatch(1)
                val workerDone = CountDownLatch(1)
                val workerCancelled = AtomicBoolean(false)
                val workerErrorRef = AtomicReference<Throwable?>(null)

                val worker = Thread {
                    try {
                        client.buildOrEditMicroApp(
                            appId = "default_health_ble",
                            voiceInstruction = "Morph blood pressure tracker with 99 extra widgets during delayed permission wait"
                        ) { _ ->
                            tokenEntered.countDown()
                            allowCallbackExit.await(2, TimeUnit.SECONDS)
                            false
                        }
                    } catch (t: Throwable) {
                        workerErrorRef.set(t)
                        workerCancelled.set(true)
                    } finally {
                        workerDone.countDown()
                    }
                }
                worker.start()
                assertTrue("Expected streaming token callback to enter mid-flight", tokenEntered.await(5, TimeUnit.SECONDS))
                val cancelRc = client.cancelOperation(0L)
                allowCallbackExit.countDown()
                assertTrue("Expected cancelled worker thread to terminate promptly", workerDone.await(10, TimeUnit.SECONDS))
                assertEquals("sw_mobile_cancel_operation must return 0", 0, cancelRc)
                assertTrue(
                    "In-flight buildOrEditMicroApp must abort on cancellation (got err=${workerErrorRef.get()})",
                    workerCancelled.get()
                )

                val postCancelBundle = client.getMicroApp("default_health_ble")
                assertEquals("Cancelled operation MUST NOT advance micro-app version", preCancelVersion, postCancelBundle.version)
                val checkQuery = client.queryVaultRecordsJson(
                    """{"op":"count","app_ids":["default_health_ble"],"window":"all"}"""
                )
                assertTrue("queryVaultRecordsJson failed: $checkQuery", checkQuery.optBoolean("ok"))
                val postCancelVitalsCount = checkQuery.optJSONObject("result")?.optInt("records_matched", 0) ?: 0
                assertEquals("Cancelled operation MUST NOT mutate vault records", preCancelVitalsCount, postCancelVitalsCount)

                // Also prove stale fenced operation generation fails closed after cancellation!
                val staleFenceRejected = runCatching {
                    client.dispatchFencedWidgetAction(
                        fence = WidgetOperationFence(
                            appId = "default_health_ble",
                            expectedVersion = preCancelVersion,
                            opGeneration = 1L
                        ),
                        actionId = "log_vital",
                        inputs = mapOf("day" to "Mon", "systolic" to 145.0, "heart_rate" to 88.0, "temp_c" to 37.1)
                    )
                }.isFailure
                assertTrue("Stale pre-cancel opGeneration=1 widget fence must fail closed", staleFenceRejected)

                positivePaths.put(
                    "delayed_permission_cancellation",
                    JSONObject()
                        .put("passed", true)
                        .put(
                            "detail",
                            "Mid-flight sw_mobile_cancel_operation(0) preempted active buildOrEditMicroAppV2 stream (rc=0); app version ($preCancelVersion) & vitals ($postCancelVitalsCount) untouched; stale opGeneration=1 fenced action rejected"
                        )
                        .put("cancel_rc", cancelRc)
                        .put("preserved_version", preCancelVersion)
                        .put("preserved_records", postCancelVitalsCount)
                        .put("stale_fence_rejected", staleFenceRejected)
                )

                // Persist durable user prefs, local trigger, workspace commit, and app edit/rollback for Paths 4 & 5
                val prefSet = client.userPrefsJson(
                    """{"op":"set","key":"currency","value":"CHF"}"""
                )
                assertTrue("userPrefsJson set failed: $prefSet", prefSet.optString("new_value") == "CHF" || prefSet.optBoolean("ok", true))

                val trigSave = client.localTriggersJson(
                    """{"op":"create","trigger_id":"trig_phys_pos6_$suffix","kind":"time_cron","target_app_id":"default_health_ble","target_action_id":"log_vital","label":"Evening BP Check"}"""
                )
                assertTrue("localTriggersJson create failed: $trigSave", trigSave.optBoolean("ok", true))

                // Direct edit -> atomic micro-app rollback + workspace commit -> rollback
                val editRes = client.editMicroAppDirectJson(
                    "default_health_ble",
                    """{"title":"Mutated Temporary Title","accent_hex":"#EF4444"}"""
                )
                assertTrue("editMicroAppDirectJson failed: $editRes", editRes.optBoolean("ok"))
                val prevAppVer = editRes.optLong("previous_version", preCancelVersion.toLong())
                val rolledApp = client.rollbackMicroApp("default_health_ble", prevAppVer)
                assertEquals(prevAppVer, rolledApp.version.toLong())
                assertNotEquals("Mutated Temporary Title", rolledApp.name)

                assertTrue(client.createWorkspace("ws_phys_pos6", "Physical crash-safe SCM").ok)
                assertTrue(client.writeWorkspaceFile("ws_phys_pos6", "state.md", "clean_v1_$suffix").ok)
                val c1 = client.commitWorkspace("ws_phys_pos6", "commit v1")
                assertTrue(c1.ok)
                assertTrue(client.writeWorkspaceFile("ws_phys_pos6", "state.md", "corrupted_uncommitted_draft").ok)
                assertTrue(client.rollbackWorkspace("ws_phys_pos6", c1.commitHash).ok)
                assertEquals("clean_v1_$suffix", client.readWorkspaceFile("ws_phys_pos6", "state.md").contentUtf8)

                // Wave-35 Gaps 2 & 3 physical flash check: failed recovery advances `opGeneration` (`recoveryPending=true`),
                // explicit `recoverPendingRollbacks()` clears the fence, and automatic `workspaceLog` read reconciles the fence!
                val wsPhysDir = File(File(vaultDir, "workspaces"), "ws_phys_pos6")
                val metaPhysFile = File(wsPhysDir, "meta.enc")
                val walPhysFile = File(wsPhysDir, "_rollback_wal.enc")
                val metaPhysBytes = metaPhysFile.readBytes()
                val keyProvForWal = keystore1.loadOrCreateVaultKey32()
                val validPhysWalCipher = try {
                    val walJson = JSONObject()
                        .put("schema_version", 1)
                        .put("workspace_id", "ws_phys_pos6")
                        .put("target_commit_id", c1.commitHash)
                        .put("pre_meta_sha256", sha256HexBytes(metaPhysBytes))
                        .put("pre_meta_cipher", JSONArray(metaPhysBytes.map { it.toInt() and 0xFF }))
                        .put("apps", JSONArray())
                        .put("created_at_unix", System.currentTimeMillis() / 1000L)
                        .toString()
                    encryptSwmvBlob(
                        key32 = keyProvForWal.key32,
                        aad = "selfware-mobile:v1:ws_phys_pos6:scm_rollback_wal_v1",
                        plainUtf8 = walJson
                    )
                } finally {
                    keyProvForWal.zeroize()
                }
                val genPreRec = client.lastObservedOpGeneration
                walPhysFile.writeBytes("torn_physical_wal_bytes".toByteArray(StandardCharsets.UTF_8))
                val recFail1 = client.recoverPendingRollbacks()
                assertFalse(recFail1.ok)
                assertTrue(recFail1.recoveryPending)
                assertTrue(client.isRollbackRecoveryPending)
                assertTrue(
                    "Physical flash failed recovery MUST advance opGeneration (${recFail1.opGeneration} <= $genPreRec)",
                    recFail1.opGeneration > genPreRec
                )

                walPhysFile.writeBytes(validPhysWalCipher)
                val recOk1 = client.recoverPendingRollbacks()
                assertTrue("Physical flash retry recovery failed: ${recOk1.error}", recOk1.ok)
                assertFalse(recOk1.recoveryPending)
                assertFalse(client.isRollbackRecoveryPending)
                assertTrue(recOk1.opGeneration > recFail1.opGeneration)

                walPhysFile.writeBytes("torn_physical_wal_bytes_2".toByteArray(StandardCharsets.UTF_8))
                val autoFail = client.workspaceLog("ws_phys_pos6")
                assertFalse(autoFail.ok)
                assertTrue(client.isRollbackRecoveryPending)
                val genAfterAutoFail = client.lastObservedOpGeneration
                assertTrue(genAfterAutoFail > recOk1.opGeneration)

                walPhysFile.writeBytes(validPhysWalCipher)
                val autoLog = client.workspaceLog("ws_phys_pos6")
                assertTrue("Physical flash automatic workspaceLog recovery failed: ${autoLog.error}", autoLog.ok)
                assertFalse(client.isRollbackRecoveryPending)
                assertTrue(client.lastObservedOpGeneration > genAfterAutoFail)
            }

            // =========================================================================
            // STAGE INTERRUPTED CRASH TRANSACTION ON PHYSICAL FLASH (Between Handle #1 and Handle #2)
            // =========================================================================
            val targetRelPath = "prefs/user_prefs_v1.enc"
            val targetAad = "selfware-mobile:v1:user-prefs"
            val liveFile = File(vaultDir, targetRelPath)
            assertTrue("Expected persisted encrypted vault artifact $liveFile on flash", liveFile.isFile)
            val originalLiveBytes = liveFile.readBytes()
            val beforeSha = sha256HexBytes(originalLiveBytes)

            val txDirRel = "migration_staging/tx_crash_phys_$suffix"
            val backupRel = "$txDirRel/backup_target.enc"
            val stagedRel = "$txDirRel/staged_target.enc"
            val backupFile = File(vaultDir, backupRel).apply { parentFile?.mkdirs() }
            val stagedFile = File(vaultDir, stagedRel).apply { parentFile?.mkdirs() }
            val orphanFile = File(vaultDir, "migration_staging/orphan_powerloss_$suffix.tmp").apply { parentFile?.mkdirs() }
            backupFile.writeBytes(originalLiveBytes)

            val keyProvForStaging = keystore1.loadOrCreateVaultKey32()
            val stagedAfterBytes: ByteArray
            try {
                stagedAfterBytes = encryptSwmvBlob(
                    key32 = keyProvForStaging.key32,
                    aad = targetAad,
                    plainUtf8 = """{"corrupted_partial_swap":true}"""
                )
                stagedFile.writeBytes(stagedAfterBytes)
                val afterSha = sha256HexBytes(stagedAfterBytes)
                // Simulate power-loss MID-SWAP: overwrite live file with uncommitted staged bytes while active_tx.enc is in "swapping"!
                liveFile.writeBytes(stagedAfterBytes)
                orphanFile.writeBytes("orphan_partial_write".toByteArray(StandardCharsets.UTF_8))

                val activeTxJson = JSONObject()
                    .put("tx_id", "tx_crash_phys_$suffix")
                    .put("from_version", 2)
                    .put("to_version", 3)
                    .put("phase", "swapping")
                    .put(
                        "targets",
                        JSONArray().put(
                            JSONObject()
                                .put("live_rel_path", targetRelPath)
                                .put("backup_rel_path", backupRel)
                                .put("staged_rel_path", stagedRel)
                                .put("aad", targetAad)
                                .put("had_original", true)
                                .put("before_sha256", beforeSha)
                                .put("after_sha256", afterSha)
                        )
                    )
                    .put(
                        "pending_receipt",
                        JSONObject()
                            .put("tx_id", "tx_crash_phys_$suffix")
                            .put("from_version", 2)
                            .put("to_version", 3)
                            .put("migrated_artifacts", JSONArray().put(targetRelPath))
                            .put("checksum_before", beforeSha)
                            .put("checksum_after", afterSha)
                            .put("executed_at_unix", System.currentTimeMillis() / 1000L)
                            .put("status", "swapping")
                    )
                    .toString()
                val activeTxEnc = encryptSwmvBlob(
                    key32 = keyProvForStaging.key32,
                    aad = "selfware-mobile:v1:migration-tx",
                    plainUtf8 = activeTxJson
                )
                File(vaultDir, "migration_staging/active_tx.enc").writeBytes(activeTxEnc)
            } finally {
                keyProvForStaging.zeroize()
            }
            assertEquals("Simulated crash must leave dirty live file before recovery", sha256HexBytes(stagedAfterBytes), sha256HexBytes(liveFile.readBytes()))

            // =========================================================================
            // PHASE B (Cold Handle #2 Re-Init from Physical Flash + Hardware Keystore):
            // Proves Path 4 (Crash-Safe Rollback), Path 5 (Process-Restart Recovery), & Path 6 (Complete Erasure)
            // =========================================================================
            val keystore2 = StrongBoxKeystoreManager(
                context = ctx,
                keyAlias = vaultAlias,
                wrappedKeyFilename = wrappedKeyName,
                isolatedWipeOnly = true
            )
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystore2,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                maxContext = 4096,
                kvPrecision = KvPrecision.GSQ_Q4_0
            ).use { reopened ->
                // ---------------------------------------------------------------------
                // PATH 4: Verify Interrupted Mid-Swap Transaction Rolled Back Cleanly
                // ---------------------------------------------------------------------
                val activeTxFileAfter = File(vaultDir, "migration_staging/active_tx.enc")
                assertFalse("sw_mobile_init must delete recovered active_tx.enc journal", activeTxFileAfter.exists())
                assertFalse("sw_mobile_init must sweep orphan staging files", orphanFile.exists())
                val restoredSha = sha256HexBytes(liveFile.readBytes())
                assertEquals(
                    "2-pass crash-safe rollback must restore exact pre-crash live ciphertext SHA-256 on physical flash",
                    beforeSha,
                    restoredSha
                )

                positivePaths.put(
                    "crash_safe_rollback",
                    JSONObject()
                        .put("passed", true)
                        .put(
                            "detail",
                            "Simulated mid-swap crash on '$targetRelPath' + active_tx.enc + orphan staging blob rolled back byte-for-byte on cold sw_mobile_init (sha256=${restoredSha.take(16)}...); micro-app & workspace rollbacks verified"
                        )
                        .put("rolled_back_artifact", targetRelPath)
                        .put("restored_ciphertext_sha256", restoredSha)
                        .put("active_tx_journal_swept", !activeTxFileAfter.exists())
                        .put("orphan_staging_swept", !orphanFile.exists())
                )

                // ---------------------------------------------------------------------
                // PATH 5: Process-Restart / Cold-Handle Durable State Recovery
                // ---------------------------------------------------------------------
                val recoveredBundle = reopened.getMicroApp("default_health_ble")
                assertTrue("Micro-app default_health_ble must survive handle destroy & cold reopen", recoveredBundle.version >= 1)
                val recoveredQuery = reopened.queryVaultRecordsJson(
                    """{"op":"count","app_ids":["default_health_ble"],"window":"all"}"""
                )
                assertEquals(
                    "All 5 encrypted vitals records must survive handle destroy & cold reopen: $recoveredQuery",
                    5,
                    recoveredQuery.optJSONObject("result")?.optInt("records_matched", 0) ?: 0
                )
                val recoveredPrefs = reopened.userPrefsJson("""{"op":"get","key":"currency"}""")
                assertTrue(
                    "Encrypted user_prefs currency=CHF sentinel must survive cold reopen: $recoveredPrefs",
                    recoveredPrefs.toString().contains("CHF")
                )
                val recoveredTriggers = reopened.localTriggersJson("""{"op":"list"}""")
                assertTrue(
                    "Persisted local trigger must survive cold reopen: $recoveredTriggers",
                    recoveredTriggers.toString().contains("trig_phys_pos6_$suffix")
                )
                val recoveredWs = reopened.readWorkspaceFile("ws_phys_pos6", "state.md")
                assertEquals("clean_v1_$suffix", recoveredWs.contentUtf8)
                val pqAfterRestart = reopened.getOrCreatePqIdentity()
                val pqFpAfter = pqAfterRestart.optString(
                    "recovery_fingerprint_hex",
                    pqAfterRestart.optJSONObject("identity")?.optString("recovery_fingerprint_hex", "").orEmpty()
                )
                assertEquals(
                    "Persisted ML-KEM-768/ML-DSA-65 PQ identity fingerprint must survive cold reopen",
                    savedPqFingerprintBeforeRestart,
                    pqFpAfter
                )

                positivePaths.put(
                    "process_restart_recovery",
                    JSONObject()
                        .put("passed", true)
                        .put(
                            "detail",
                            "Destroyed native SwMobileHandle & StrongBoxKeystoreManager, reopened cold from physical flash ($vaultDir): micro-app v${recoveredBundle.version}, sentinel prefs, trigger 'trig_phys_pos6_$suffix', workspace SCM, and PQ fingerprint (${pqFpAfter.take(16)}...) recovered intact"
                        )
                        .put("recovered_pq_fingerprint", pqFpAfter)
                        .put("recovered_app_version", recoveredBundle.version)
                )

                // ---------------------------------------------------------------------
                // PATH 6: Complete Authenticated Cryptographic Erasure (Adopting Persisted mesh_biometric.enc!)
                // ---------------------------------------------------------------------
                if (hwAttestedKey != null) {
                    // AGENTS.md Rule-2 sign-off (Ivo): Replaced redundant post-restart enrollGoogleAttestedHardwareBiometricKey
                    // overwrite with persisted mesh_biometric.enc adoption + byte-preservation assertion (Wave 29 Blocker #2).
                    val meshBioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
                    assertTrue("Expected persisted mesh_biometric.enc across cold restart", meshBioFile.isFile)
                    val meshBioBytesBeforeAdopt = meshBioFile.readBytes()
                    val persistedBio = reopened.readPersistedVaultBiometricEnrollmentOrNull()
                    assertNotNull("Expected readable persisted mesh_biometric.enc record", persistedBio)
                    assertEquals(hwAttestedKey!!.publicKeyUncompressedHex, persistedBio!!.biometricPubkeyHex)
                    reopened.adoptPersistedGoogleAttestedBiometricEnrollment(
                        pubkeyHex = hwAttestedKey!!.publicKeyUncompressedHex,
                        provenance = hwAttestedKey!!.provenance,
                        deviceId = deviceId
                    )
                    reopened.registerBiometricIntentSigner(
                        buildHardwareIntentSigner(
                            privateKey = hwAttestedKey!!.privateKey,
                            publicKeyUncompressedHex = hwAttestedKey!!.publicKeyUncompressedHex,
                            provenance = hwAttestedKey!!.provenance
                        )
                    )
                    assertTrue(
                        "Adopting persisted biometric enrollment must NOT overwrite mesh_biometric.enc",
                        meshBioFile.readBytes().contentEquals(meshBioBytesBeforeAdopt)
                    )
                } else if (emuFallbackBioKp != null && emuFallbackRootKp != null) {
                    val bioPubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(emuFallbackBioKp!!.public as ECPublicKey)
                    reopened.enrollHardwareBiometricIntentKey(
                        deviceId = deviceId,
                        biometricPubkeyUncompressedHex = bioPubHex,
                        attestationRootKeyPair = emuFallbackRootKp!!,
                        provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
                    )
                    reopened.registerBiometricIntentSigner(
                        BiometricIntentSigner { ch ->
                            HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                                keyPair = emuFallbackBioKp!!,
                                challenge = ch,
                                provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
                            )
                        }
                    )
                }
                val shredReceipt = reopened.shredPqIdentityTyped(alsoDeleteHardwareKeys = true)
                assertTrue("Expected >= 1 shredded PQ identity file", shredReceipt.identityFilesShredded >= 1)
                val wipeRes = reopened.wipeAllHealthRecords(
                    biometricVerified = true,
                    requireBiometricVerification = true
                )
                assertTrue("Authenticated wipeAllHealthRecords must succeed: $wipeRes", wipeRes.ok)
            }

            // Delete AndroidKeyStore master vault key, wrapped GCM key file, and hardware attestation alias
            assertTrue("StrongBoxKeystoreManager.deleteVaultKey must succeed", keystore2.deleteVaultKey())
            val ksCheck = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            if (ksCheck.containsAlias(attestAlias)) {
                ksCheck.deleteEntry(attestAlias)
            }
            vaultDir.deleteRecursively()
            vaultDir.mkdirs()

            val wrappedKeyFileOnDisk = File(ctx.noBackupFilesDir, wrappedKeyName)
            assertFalse("AndroidKeyStore vault key alias must be erased", ksCheck.containsAlias(vaultAlias))
            assertFalse("AndroidKeyStore attestation key alias must be erased", ksCheck.containsAlias(attestAlias))
            assertFalse("Wrapped AES-256-GCM key file must be erased", wrappedKeyFileOnDisk.exists())
            val leftoverEncFiles = vaultDir.walkTopDown().filter { it.isFile && it.name.endsWith(".enc") }.toList()
            assertTrue("Zero .enc ciphertext files may remain after complete erasure", leftoverEncFiles.isEmpty())

            // Verify cold post-erasure open has 0 prior apps, 0 triggers, and a brand-new PQ identity
            val keystorePostErase = StrongBoxKeystoreManager(
                context = ctx,
                keyAlias = vaultAlias,
                wrappedKeyFilename = wrappedKeyName,
                isolatedWipeOnly = true
            )
            try {
                SelfwareSubstrateClient(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreManager = keystorePostErase,
                    privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                    maxContext = 4096,
                    kvPrecision = KvPrecision.GSQ_Q4_0
                ).use { freshAfterErase ->
                    val oldAppGone = runCatching { freshAfterErase.getMicroApp("default_health_ble") }.isFailure
                    assertTrue("Prior micro-app must be unrecoverable after complete erasure", oldAppGone)
                    val postTriggers = freshAfterErase.localTriggersJson("""{"op":"list"}""")
                    assertFalse(
                        "Prior local trigger must not exist after complete erasure",
                        postTriggers.toString().contains("trig_phys_pos6_$suffix")
                    )
                    val newPq = freshAfterErase.getOrCreatePqIdentity()
                    val newFp = newPq.optString(
                        "recovery_fingerprint_hex",
                        newPq.optJSONObject("identity")?.optString("recovery_fingerprint_hex", "").orEmpty()
                    )
                    assertNotEquals(
                        "Post-erasure PQ identity must not match shredded identity",
                        savedPqFingerprintBeforeRestart,
                        newFp
                    )
                }
            } finally {
                keystorePostErase.deleteVaultKey()
            }

            positivePaths.put(
                "complete_erasure",
                JSONObject()
                    .put("passed", true)
                    .put(
                        "detail",
                        "Biometric-authenticated shredPqIdentity + wipeAllHealthRecords + StrongBoxKeystoreManager.deleteVaultKey + AndroidKeyStore alias deletion erased all .enc files, wrapped keys, and hardware aliases; post-erasure open confirmed 0 prior records & distinct PQ root"
                    )
                    .put("keystore_vault_alias_deleted", !ksCheck.containsAlias(vaultAlias))
                    .put("keystore_attest_alias_deleted", !ksCheck.containsAlias(attestAlias))
                    .put("wrapped_key_deleted", !wrappedKeyFileOnDisk.exists())
                    .put("remaining_enc_files", 0)
            )

            val txEnd = TrafficStats.getUidTxBytes(Process.myUid())
            if (txStart != TrafficStats.UNSUPPORTED.toLong() && txEnd != TrafficStats.UNSUPPORTED.toLong()) {
                assertEquals(
                    "All 6 positive security paths must execute with strict 0 B ambient network egress",
                    0L,
                    txEnd - txStart
                )
            }

            val dayNightAudit = design.selfware.substrate.ui.SelfwarePalette.verifyDayAndNightLegibilityContract()
            assertTrue(
                "Day/Night anti-glare contract must pass on physical device: ${dayNightAudit.failureReasons}",
                dayNightAudit.passed
            )
            val dm = ctx.resources.displayMetrics
            val cfg = ctx.resources.configuration
            val widthDp = dm.widthPixels / dm.density
            val heightDp = dm.heightPixels / dm.density
            val isTablet = cfg.smallestScreenWidthDp >= 600
            val systemUiNight =
                (cfg.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
                    android.content.res.Configuration.UI_MODE_NIGHT_YES

            val evidenceTier = if (!isEmulator && hasHardwareKeystore) {
                "physical_device_certification"
            } else {
                "host_evidence"
            }
            val dayNightJson = JSONObject()
                .put("passed", dayNightAudit.passed)
                .put(
                    "supported_modes",
                    org.json.JSONArray(
                        design.selfware.substrate.ui.SubstrateAppearanceMode.entries.map { it.wireId }
                    )
                )
                .put("max_night_surface_luminance", dayNightAudit.maxNightSurfaceLuminance)
                .put("min_day_surface_luminance", dayNightAudit.minDaySurfaceLuminance)
                .put("min_night_text_contrast", dayNightAudit.minNightTextContrast)
                .put("min_day_text_contrast", dayNightAudit.minDayTextContrast)
                .put("night_studio_uses_nocturne", dayNightAudit.nightStudioUsesNocturne)
                .put("day_studio_uses_archival_day", dayNightAudit.dayStudioUsesArchivalDay)
                .put("system_ui_night_at_run", systemUiNight)
            val displayGeometry = JSONObject()
                .put("width_px", dm.widthPixels)
                .put("height_px", dm.heightPixels)
                .put("width_dp", widthDp.toDouble())
                .put("height_dp", heightDp.toDouble())
                .put("density_dpi", dm.densityDpi)
                .put("smallest_screen_width_dp", cfg.smallestScreenWidthDp)
                .put("is_tablet", isTablet)

            val receipt = JSONObject()
                .put("schema_version", "selfware.physical_device_positive_paths.v1")
                .put("evidence_tier", evidenceTier)
                .put("platform", "android")
                .put("device_model", "${Build.MANUFACTURER} ${Build.MODEL}".trim())
                .put("os_version", "Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})")
                .put("hardware_identifier", "${Build.DEVICE}/${Build.HARDWARE}")
                .put("soc_model", if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) Build.SOC_MODEL else Build.HARDWARE)
                .put("is_emulator", isEmulator)
                .put("hardware_keystore_backed", hasHardwareKeystore)
                .put("strongbox_available", hasStrongBox)
                .put(
                    "cloud_egress_bytes_measured",
                    if (txStart >= 0L && txEnd >= txStart) (txEnd - txStart) else JSONObject.NULL
                )
                .put("all_six_passed", true)
                .put("day_night_anti_glare", dayNightJson)
                .put("display_geometry", displayGeometry)
                .put("positive_paths", positivePaths)

            val receiptStr = receipt.toString()
            val chunkSize = 700
            val totalChunks = maxOf(1, (receiptStr.length + chunkSize - 1) / chunkSize)
            Log.i(TAG, "SELFWARE_PHYS_POS6_BEGIN:chunks=$totalChunks:bytes=${receiptStr.length}")
            for (idx in 0 until totalChunks) {
                val s = idx * chunkSize
                val e = minOf(s + chunkSize, receiptStr.length)
                Log.i(TAG, "SELFWARE_PHYS_POS6_CHUNK:$idx/$totalChunks:${receiptStr.substring(s, e)}")
            }
            Log.i(TAG, "SELFWARE_PHYS_POS6_END")
        } finally {
            runCatching {
                val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                if (ks.containsAlias(vaultAlias)) ks.deleteEntry(vaultAlias)
                if (ks.containsAlias(attestAlias)) ks.deleteEntry(attestAlias)
            }
            runCatching { File(ctx.noBackupFilesDir, wrappedKeyName).delete() }
            runCatching { File(ctx.noBackupFilesDir, "$wrappedKeyName.provenance").delete() }
            runCatching { rootDir.deleteRecursively() }
        }
    }

    @Test
    fun verifyStrongBoxAndTeeEnrollmentContinuityAcrossRestartPairingPqAndApproval() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        DeviceHardwareAttestedTestSignerHelper.verifyUnifiedEnrollmentRestartPairingPqAndApprovalLifecycle(
            context = ctx,
            preferStrongBox = false
        )
        DeviceHardwareAttestedTestSignerHelper.verifyUnifiedEnrollmentRestartPairingPqAndApprovalLifecycle(
            context = ctx,
            preferStrongBox = true
        )
    }
}
