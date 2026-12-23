package design.selfware.substrate

import android.os.Build
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.BiometricIntentSigner
import design.selfware.substrate.bridge.HardwareBiometricIntentProofBuilder
import design.selfware.substrate.bridge.HonestKeystoreKeyProvenance
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.UUID

/**
 * Dedicated non-Compose instrumented test suite for NIST FIPS 203 (`ML-KEM-768`) +
 * FIPS 204 (`ML-DSA-65`) Post-Quantum Device Identity, `swpq1...` offline recovery,
 * portable `SWMV` v2 backups, hardware Keystore anti-fallback verification, and 1-tap shred.
 *
 * Strictly avoids `createAndroidComposeRule` / `Espresso.onIdle()` so it runs cleanly on
 * Android 17 (API 37) as well as Android 12–16 StrongBox / TEE devices and Solana Seeker
 * without touching personal apps, wallets, or Seed Vault.
 */
@RunWith(AndroidJUnit4::class)
class PqIdentityInstrumentedTest {

    @Test
    fun hardwareKeystoreAuthenticityAndFips203Fips204FullLifecycle() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assertTrue(
            "Native libselfware_mobile.so + JNI bridge must be loaded",
            SelfwareCoreJni.isLoaded
        )

        val runId = UUID.randomUUID().toString().replace("-", "").take(12)
        val tempRoot = File(context.cacheDir, "pq_identity_test_$runId").apply { mkdirs() }
        val dev1Dir = File(tempRoot, "dev1").apply { mkdirs() }
        val dev2Dir = File(tempRoot, "dev2").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }

        val alias1 = "design.selfware.substrate.test.pq1.$runId"
        val alias2 = "design.selfware.substrate.test.pq2.$runId"
        val wrap1 = "selfware_test_pq_wrap1_$runId.gcm"
        val wrap2 = "selfware_test_pq_wrap2_$runId.gcm"

        val ks1 = StrongBoxKeystoreManager(context, keyAlias = alias1, wrappedKeyFilename = wrap1, isolatedWipeOnly = true)
        val ks2 = StrongBoxKeystoreManager(context, keyAlias = alias2, wrappedKeyFilename = wrap2, isolatedWipeOnly = true)

        try {
            // 1. Hardware-root authenticity & anti-fallback gate (AGENTS.md Rule 3 honest telemetry):
            //    Physical devices MUST report STRONGBOX or TRUSTED_ENVIRONMENT (hard-fail SOFTWARE);
            //    ranchu/goldfish Android emulators lack physical TEE silicon and honestly report SOFTWARE.
            val isEmulator = Build.FINGERPRINT.contains("generic", ignoreCase = true) ||
                Build.HARDWARE.contains("ranchu", ignoreCase = true) ||
                Build.HARDWARE.contains("goldfish", ignoreCase = true) ||
                Build.MODEL.contains("sdk_gphone", ignoreCase = true) ||
                Build.MODEL.contains("Emulator", ignoreCase = true)
            val secLevel = ks1.wrappingKeySecurityLevelName()
            if (!isEmulator) {
                assertTrue(
                    "Physical Android device must use STRONGBOX or TRUSTED_ENVIRONMENT (got $secLevel)",
                    secLevel == "STRONGBOX" || secLevel == "TRUSTED_ENVIRONMENT"
                )
            } else {
                assertTrue(
                    "Emulator security level must be valid KeyInfo enum (got $secLevel)",
                    secLevel in setOf("STRONGBOX", "TRUSTED_ENVIRONMENT", "SOFTWARE")
                )
            }
            assertTrue("Hardware wrapping key must be non-exportable", ks1.isWrappingKeyNonExportable())

            val id1PublicJson: JSONObject
            val exportedSwpq: String
            val backupEnvelopeJson: String
            val challengeProofJson: JSONObject
            val enrolledSessions = mutableListOf<DeviceHardwareAttestedTestSignerHelper.EnrolledHardwareSignerSession>()
            val dev1DeviceId = "android-pq-dev1-$runId"
            val dev1AttestAlias = "design.selfware.substrate.androidtest.pq.dev1.$runId"
            val dev2DeviceId = "android-pq-dev2-$runId"
            val dev2AttestAlias = "design.selfware.substrate.androidtest.pq.dev2.$runId"

            fun enrollAndAttachBiometricSigner(
                client: SelfwareSubstrateClient,
                deviceId: String,
                alias: String
            ): DeviceHardwareAttestedTestSignerHelper.EnrolledHardwareSignerSession {
                val session = DeviceHardwareAttestedTestSignerHelper.enrollDeviceHardwareAttestedKeystoreSigner(
                    client = client,
                    context = context,
                    deviceId = deviceId,
                    alias = alias
                )
                enrolledSessions += session
                return session
            }

            try {
            val t0Ns = System.nanoTime()
            SelfwareSubstrateClient(modelsDir, dev1Dir, ks1).use { client1 ->
                // 2. Provision persistent FIPS 203 ML-KEM-768 + FIPS 204 ML-DSA-65 identity.
                val created = client1.getOrCreatePqIdentity()
                assertTrue(created.getBoolean("ok"))
                assertTrue(created.getBoolean("created"))
                id1PublicJson = created.getJSONObject("identity")
                assertEquals("ML-KEM-768", id1PublicJson.getString("kem_algorithm"))
                assertEquals("ML-DSA-65", id1PublicJson.getString("sig_algorithm"))
                assertEquals(1184, id1PublicJson.getInt("kem_public_key_bytes"))
                assertEquals(1952, id1PublicJson.getInt("dsa_public_key_bytes"))
                assertEquals(0L, id1PublicJson.getLong("cloud_bytes_sent"))

                // 3. Hardware-gated negative controls BEFORE biometric signer enrollment (`[Crit-2]`):
                //    unauthenticated signPqChallenge, sealPqPortableBackup (plain AAD), openPqPortableBackup,
                //    and exportPqRecoveryKey MUST ALL fail closed!
                client1.registerBiometricIntentSigner(null)
                if (!client1.honestKeyProvenance.isTrustedHardware) {
                    try {
                        client1.exportPqRecoveryKey()
                        fail("Software-only AndroidKeyStore must block un-enrolled pq_export_recovery_key fail-closed")
                    } catch (expected: SecurityException) {
                        assertTrue(
                            "Expected software_untrusted_blocked in error: ${expected.message}",
                            expected.message.orEmpty().contains("software_untrusted_blocked")
                        )
                    }
                } else {
                    assertTrue(
                        "Unauthenticated exportPqRecoveryKey must fail closed",
                        runCatching { client1.exportPqRecoveryKey() }.isFailure
                    )
                }
                assertTrue(
                    "Unauthenticated signPqChallenge must fail closed when biometricIntentSigner == null",
                    runCatching { client1.signPqChallenge("unauth-challenge") }.isFailure
                )
                assertTrue(
                    "Unauthenticated sealPqPortableBackup with plain AAD must fail closed when biometricIntentSigner == null",
                    runCatching { client1.sealPqPortableBackup("{\"secret\":1}", "plain-aad") }.isFailure
                )
                assertTrue(
                    "Unauthenticated openPqPortableBackup must fail closed when biometricIntentSigner == null",
                    runCatching { client1.openPqPortableBackup("{}") }.isFailure
                )

                // Enroll real AndroidKeyStore hardware-attested signer (allow_debug_seams == false on physical devices!)
                val dev1InitialSession = enrollAndAttachBiometricSigner(client1, dev1DeviceId, dev1AttestAlias)
                assertEquals(dev1InitialSession.publicKeyUncompressedHex, client1.enrolledBiometricPubkeyHex)

                // 4. Sign challenge with ML-DSA-65 (3,309 B) via 2-step biometric ceremony and verify tamper cases.
                challengeProofJson = client1.signPqChallenge(
                    message = "selfware-android-pq-nonce-$runId",
                    context = "selfware-android-attest-v2"
                )
                assertTrue(challengeProofJson.getBoolean("ok"))
                assertTrue(
                    "signPqChallenge must return verified biometric_receipt object",
                    challengeProofJson.optJSONObject("biometric_receipt") != null
                )
                val proof = challengeProofJson.getJSONObject("proof")
                assertEquals(3309, proof.getInt("signature_bytes"))
                val vkHex = proof.getString("verifying_key_hex")
                val sigHex = proof.getString("signature_hex")

                val okVerify = client1.verifyPqSignature(
                    verifyingKeyHex = vkHex,
                    message = "selfware-android-pq-nonce-$runId",
                    context = "selfware-android-attest-v2",
                    signatureHex = sigHex
                )
                assertTrue(okVerify.getBoolean("valid"))

                val tamperedMsgVerify = client1.verifyPqSignature(
                    verifyingKeyHex = vkHex,
                    message = "tampered-nonce",
                    context = "selfware-android-attest-v2",
                    signatureHex = sigHex
                )
                assertFalse(tamperedMsgVerify.getBoolean("valid"))

                val exportObj = client1.exportPqRecoveryKey()
                assertTrue(exportObj.getBoolean("ok"))
                assertEquals(0L, exportObj.getLong("egress_cloud_bytes"))
                exportedSwpq = exportObj.getString("recovery_key_swpq1")
                assertTrue(exportedSwpq.startsWith("swpq1"))

                val checkValid = client1.verifyPqRecoveryKey(exportedSwpq)
                assertTrue(checkValid.getBoolean("ok"))
                assertTrue(checkValid.getJSONObject("verification").getBoolean("valid"))

                val typoSwpq = exportedSwpq.dropLast(1) + if (exportedSwpq.last() == 'q') 'p' else 'q'
                val checkBad = client1.verifyPqRecoveryKey(typoSwpq)
                assertFalse(checkBad.getBoolean("ok"))

                // 5. Seal portable SWMV v2 backup (ML-KEM-768 + AES-256-GCM + ML-DSA-65) with plain AAD.
                val sealed = client1.sealPqPortableBackup(
                    plaintext = """{"vault":"android-sovereign","run":"$runId"}""",
                    aadLabel = "android-backup-v2"
                )
                assertTrue(sealed.getBoolean("ok"))
                assertTrue(
                    "sealPqPortableBackup must return verified biometric_receipt object",
                    sealed.optJSONObject("biometric_receipt") != null
                )
                val env = sealed.getJSONObject("envelope")
                assertEquals("SWMV", env.getString("magic"))
                assertEquals(2, env.getInt("version"))
                assertEquals(0L, env.getLong("cloud_bytes_sent"))
                backupEnvelopeJson = env.toString()
            }

            // 6. Restart persistence: reopening Device 1 returns the exact same identity!
            SelfwareSubstrateClient(modelsDir, dev1Dir, ks1).use { reopened1 ->
                val reloaded = reopened1.getOrCreatePqIdentity()
                assertFalse("Reloaded identity must not be newly created", reloaded.getBoolean("created"))
                assertEquals(
                    id1PublicJson.getString("kem_public_key_sha256"),
                    reloaded.getJSONObject("identity").getString("kem_public_key_sha256")
                )
                assertEquals(
                    id1PublicJson.getString("dsa_public_key_sha256"),
                    reloaded.getJSONObject("identity").getString("dsa_public_key_sha256")
                )
            }

            // 7. Device 2 starts unique, then recovers Device 1 identity offline via swpq1... and opens SWMV v2!
            SelfwareSubstrateClient(modelsDir, dev2Dir, ks2).use { client2 ->
                val id2Initial = client2.getOrCreatePqIdentity().getJSONObject("identity")
                assertNotEquals(
                    "Independent devices must generate distinct ML-KEM-768 keys",
                    id1PublicJson.getString("kem_public_key_sha256"),
                    id2Initial.getString("kem_public_key_sha256")
                )

                // Unauthenticated openPqPortableBackup before biometric signer registration MUST fail closed
                client2.registerBiometricIntentSigner(null)
                assertTrue(
                    "Unauthenticated Device 2 openPqPortableBackup must fail closed",
                    runCatching { client2.openPqPortableBackup(backupEnvelopeJson) }.isFailure
                )

                enrollAndAttachBiometricSigner(client2, dev2DeviceId, dev2AttestAlias)
                val beforeRecoveryOpen = runCatching { client2.openPqPortableBackup(backupEnvelopeJson) }
                assertTrue(
                    "Unrecovered Device 2 must fail to open Device 1 backup",
                    beforeRecoveryOpen.isFailure || !beforeRecoveryOpen.getOrThrow().optBoolean("ok", false)
                )

                val recovered = client2.recoverPqIdentity(exportedSwpq)
                assertTrue(recovered.getBoolean("ok"))
                assertEquals(
                    id1PublicJson.getString("kem_public_key_sha256"),
                    recovered.getJSONObject("identity").getString("kem_public_key_sha256")
                )

                val opened = client2.openPqPortableBackup(backupEnvelopeJson)
                assertTrue(opened.getBoolean("ok"))
                assertTrue(
                    "openPqPortableBackup must return verified biometric_receipt object",
                    opened.optJSONObject("biometric_receipt") != null
                )
                assertEquals(
                    """{"vault":"android-sovereign","run":"$runId"}""",
                    opened.getString("plaintext_utf8")
                )
            }

            // 8. 1-tap Shred adopts existing dev1 hardware biometric enrollment across restart without overwriting mesh_biometric.enc,
            //    then wipes local identity root; fresh regeneration produces distinct keys.
            val dev1BioPubBeforeRestart = enrolledSessions.first().publicKeyUncompressedHex
            val dev1MeshBioFile = File(dev1Dir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
            val dev1MeshBioBytesBefore = if (dev1MeshBioFile.isFile) dev1MeshBioFile.readBytes() else null
            SelfwareSubstrateClient(modelsDir, dev1Dir, ks1).use { client1Shred ->
                val shredSession = enrollAndAttachBiometricSigner(client1Shred, dev1DeviceId, dev1AttestAlias)
                if (!shredSession.usedEmulatorDebugFallback) {
                    assertTrue("Cold restart on dev1 must adopt persisted hardware key", shredSession.adoptedExistingAfterRestart)
                    assertEquals(dev1BioPubBeforeRestart, shredSession.publicKeyUncompressedHex)
                    assertTrue(
                        "Cold restart adoption must NOT overwrite mesh_biometric.enc",
                        dev1MeshBioBytesBefore != null && dev1MeshBioFile.readBytes().contentEquals(dev1MeshBioBytesBefore)
                    )
                }
                val shred = client1Shred.shredPqIdentity(alsoDeleteHardwareKeys = false)
                assertTrue(shred.getBoolean("ok"))
                val receipt = shred.getJSONObject("receipt")
                assertEquals(1, receipt.getInt("identity_files_shredded"))
                assertTrue(receipt.getBoolean("ram_zeroized"))
                assertEquals(0L, receipt.getLong("cloud_bytes_sent"))

                val fresh = client1Shred.getOrCreatePqIdentity()
                assertTrue(fresh.getBoolean("created"))
                assertNotEquals(
                    id1PublicJson.getString("kem_public_key_sha256"),
                    fresh.getJSONObject("identity").getString("kem_public_key_sha256")
                )
            }

            val elapsedMs = (System.nanoTime() - t0Ns) / 1_000_000L
            val telemetry = JSONObject()
                .put("model", Build.MODEL)
                .put("sdk_int", Build.VERSION.SDK_INT)
                .put("is_emulator", isEmulator)
                .put("security_level", secLevel)
                .put("strongbox_declared", ks1.isStrongBoxSupportedByDevice)
                .put("non_exportable", true)
                .put("kem_algorithm", "ML-KEM-768")
                .put("sig_algorithm", "ML-DSA-65")
                .put("kem_public_key_sha256", id1PublicJson.getString("kem_public_key_sha256"))
                .put("dsa_public_key_sha256", id1PublicJson.getString("dsa_public_key_sha256"))
                .put("elapsed_ms", elapsedMs)
                .put("cloud_bytes_sent", 0)
            emitChunkedTelemetry(telemetry.toString())
            } finally {
                enrolledSessions.forEach { it.cleanupKeystoreAliasQuietly() }
            }
        } finally {
            ks1.deleteVaultKey()
            ks2.deleteVaultKey()
            tempRoot.deleteRecursively()
        }
    }

    private fun emitChunkedTelemetry(json: String) {
        val chunkSize = 2048
        val total = ((json.length + chunkSize - 1) / chunkSize).coerceAtLeast(1)
        Log.i(TAG, "SELFWARE_PQ_MAP_BEGIN chunks=$total bytes=${json.length}")
        for (i in 0 until total) {
            val start = i * chunkSize
            val end = (start + chunkSize).coerceAtMost(json.length)
            Log.i(TAG, "SELFWARE_PQ_MAP_CHUNK $i/$total ${json.substring(start, end)}")
        }
        Log.i(TAG, "SELFWARE_PQ_MAP_END")
    }

    companion object {
        private const val TAG = "SelfwarePqIdentity"
    }

    @Test
    fun verifyStrongBoxAndTeeEnrollmentContinuityAcrossRestartPairingPqAndApproval() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        DeviceHardwareAttestedTestSignerHelper.verifyUnifiedEnrollmentRestartPairingPqAndApprovalLifecycle(
            context = context,
            preferStrongBox = false
        )
        DeviceHardwareAttestedTestSignerHelper.verifyUnifiedEnrollmentRestartPairingPqAndApprovalLifecycle(
            context = context,
            preferStrongBox = true
        )
    }
}
