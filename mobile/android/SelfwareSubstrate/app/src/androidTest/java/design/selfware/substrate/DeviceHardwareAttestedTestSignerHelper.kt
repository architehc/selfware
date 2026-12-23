package design.selfware.substrate

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import androidx.biometric.BiometricManager
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.BiometricIntentSigner
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.HardwareBiometricIntentProofBuilder
import design.selfware.substrate.bridge.HonestKeystoreKeyProvenance
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import java.io.File
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.Signature
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import java.util.Locale
import java.util.UUID

/**
 * Physical-device hardware attestation enrollment helper for headless `am instrument` tests (`[Crit-2]`):
 * - On physical Android devices with hardware KeyMint/Keymaster (`!isEmulator && hasHardwareKeystore`),
 *   provisions a genuine `"AndroidKeyStore"` EC P-256 (`secp256r1`) keypair with
 *   `setAttestationChallenge(SHA-256(canonicalTranscript))` (StrongBox first -> Hardware TEE fallback),
 *   extracts the real Google Hardware Attestation Root CA X.509 certificate chain (`android_key_attestation_x509_v1`),
 *   enrolls via `client.enrollGoogleAttestedHardwareBiometricKey(...)` with `allow_debug_seams == false`,
 *   and attaches a hardware `BiometricIntentSigner` (`"strongbox"` or `"hardware_tee"`).
 * - Falls back to the `BuildConfig.DEBUG` software root seam ONLY on emulators lacking hardware attestation.
 */
object DeviceHardwareAttestedTestSignerHelper {

    data class EnrolledHardwareSignerSession(
        val alias: String?,
        val publicKeyUncompressedHex: String,
        val provenance: HonestKeystoreKeyProvenance,
        val googleRootSpkiSha256Hex: String,
        val strongBoxUsed: Boolean,
        val interactiveBiometricEnrolled: Boolean,
        val material: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?,
        val usedEmulatorDebugFallback: Boolean,
        val adoptedExistingAfterRestart: Boolean = false
    ) {
        fun cleanupKeystoreAliasQuietly() {
            val targetAlias = alias ?: return
            runCatching {
                val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                if (ks.containsAlias(targetAlias)) {
                    ks.deleteEntry(targetAlias)
                }
            }
        }
    }

    fun enrollDeviceHardwareAttestedKeystoreSigner(
        client: SelfwareSubstrateClient,
        context: Context = InstrumentationRegistry.getInstrumentation().targetContext,
        deviceId: String = "android-hw-attested-${UUID.randomUUID().toString().replace("-", "").take(8)}",
        alias: String = "design.selfware.substrate.androidtest.hw.${UUID.randomUUID().toString().replace("-", "").take(10)}",
        challengeNonceHex: String = StrongBoxKeystoreManager.generateFreshChallengeNonceHex(16),
        preferStrongBox: Boolean = true,
        adoptExistingIfEnrolled: Boolean = true
    ): EnrolledHardwareSignerSession {
        val isEmulator = DeviceConditionBridge.isAndroidEmulatorBuild()
        val hasHardwareKeystore = AndroidPeripheralBridge.probeVerifiedHardwareKeystore(context)

        if (!isEmulator && hasHardwareKeystore) {
            val cleanDeviceId = deviceId.trim()
            val cleanNonce = challengeNonceHex.trim().lowercase(Locale.US)
            val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val enrollFile = File(client.vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
            val rootsFile = File(client.vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)

            // Restart adoption path: when mesh_biometric.enc + trusted_attestation_roots.enc already exist
            // and AndroidKeyStore already holds `alias` with matching leaf EC P-256 public key, adopt it
            // WITHOUT regenerating the Keystore key or overwriting mesh_biometric.enc!
            if (adoptExistingIfEnrolled && enrollFile.isFile && rootsFile.isFile && keyStore.containsAlias(alias)) {
                val existingPriv = keyStore.getKey(alias, null) as? PrivateKey
                val existingCerts = keyStore.getCertificateChain(alias)?.mapNotNull { it as? X509Certificate }.orEmpty()
                val existingLeafPub = existingCerts.firstOrNull()?.publicKey as? ECPublicKey
                if (existingPriv != null && existingCerts.size >= 2 && existingLeafPub != null) {
                    val existingPubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(existingLeafPub)
                    val persisted = client.readPersistedVaultBiometricEnrollmentOrNull()
                    if (persisted != null && persisted.biometricPubkeyHex.equals(existingPubHex, ignoreCase = true)) {
                        val kf = KeyFactory.getInstance(existingPriv.algorithm, "AndroidKeyStore")
                        val keyInfo = kf.getKeySpec(existingPriv, KeyInfo::class.java)
                        val secLevel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) keyInfo.securityLevel else -1
                        val mappedKeyProv = if (secLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX) {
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
                        client.adoptPersistedGoogleAttestedBiometricEnrollment(
                            pubkeyHex = existingPubHex,
                            provenance = honestProv,
                            deviceId = persisted.deviceId.ifBlank { cleanDeviceId }
                        )
                        client.registerBiometricIntentSigner(
                            BiometricIntentSigner { challenge ->
                                HardwareBiometricIntentProofBuilder.signWithP256PrivateKey(
                                    privateKey = existingPriv,
                                    publicKeyUncompressedHex = existingPubHex,
                                    challenge = challenge,
                                    provenance = honestProv
                                )
                            }
                        )
                        val canonicalTx = StrongBoxKeystoreManager.buildCanonicalHardwareAttestationTranscript(
                            deviceId = cleanDeviceId,
                            platform = "android",
                            challengeNonceHex = cleanNonce
                        )
                        val sigEngine = Signature.getInstance("SHA256withECDSA").apply { initSign(existingPriv) }
                        val freshSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sigEngine, canonicalTx)
                        val rootSpkiSha = MeshWireValidator.sha256Hex(existingCerts.last().publicKey.encoded).lowercase(Locale.US)
                        val adoptedMaterial = StrongBoxKeystoreManager.MeshBiometricKeyMaterial(
                            alias = alias,
                            publicKeyUncompressedHex = existingPubHex,
                            publicKeySpkiDerBase64 = Base64.getEncoder().encodeToString(existingLeafPub.encoded),
                            attestationChallengeSha256Hex = "",
                            attestationChainDerBase64 = existingCerts.map { Base64.getEncoder().encodeToString(it.encoded) },
                            attestationRootPubkeyHex = null,
                            securityLevel = mappedSecLevel,
                            provenance = mappedKeyProv,
                            userAuthEnforcedByHardware = false,
                            publicKeySpkiDerHex = StrongBoxKeystoreManager.bytesToLowerHex(existingLeafPub.encoded),
                            x509ChainDerHex = existingCerts.map { StrongBoxKeystoreManager.bytesToLowerHex(it.encoded) },
                            attestationFormat = StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1,
                            biometricEnrollmentSignatureHex = freshSigHex,
                            challengeNonceHex = cleanNonce,
                            deviceId = cleanDeviceId,
                            attestationSecurityLevel = if (mappedKeyProv == StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX) {
                                StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
                            } else {
                                StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT
                            }
                        )
                        val interactiveBio = BiometricManager.from(context)
                            .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) ==
                            BiometricManager.BIOMETRIC_SUCCESS
                        return EnrolledHardwareSignerSession(
                            alias = alias,
                            publicKeyUncompressedHex = existingPubHex,
                            provenance = honestProv,
                            googleRootSpkiSha256Hex = rootSpkiSha,
                            strongBoxUsed = (honestProv == HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE),
                            interactiveBiometricEnrolled = interactiveBio,
                            material = adoptedMaterial,
                            usedEmulatorDebugFallback = false,
                            adoptedExistingAfterRestart = true
                        )
                    }
                }
            }

            val canonicalTranscript = StrongBoxKeystoreManager.buildCanonicalHardwareAttestationTranscript(
                deviceId = cleanDeviceId,
                platform = "android",
                challengeNonceHex = cleanNonce
            )
            val challengeBytes = MessageDigest.getInstance("SHA-256")
                .digest(canonicalTranscript.toByteArray(StandardCharsets.UTF_8))
            if (keyStore.containsAlias(alias)) {
                keyStore.deleteEntry(alias)
            }
            val deviceHasStrongBox = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)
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
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    specBuilder.setIsStrongBoxBacked(tryStrongBox)
                }
                kpg.initialize(specBuilder.build())
                kpg.generateKeyPair()
            }

            if (preferStrongBox && deviceHasStrongBox) {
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
                usedStrongBox = false
            }

            val privKey = keyStore.getKey(alias, null) as? PrivateKey
                ?: error("AndroidKeyStore missing generated EC P-256 private key for $alias")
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

            val sigEngine = Signature.getInstance("SHA256withECDSA")
            sigEngine.initSign(privKey)
            val enrollSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sigEngine, canonicalTranscript)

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
                challengeNonceHex = cleanNonce,
                deviceId = cleanDeviceId
            )

            // Enrolls with allow_debug_seams == false pinned to Google Hardware Attestation Root CAs!
            val enrollResp = client.enrollGoogleAttestedHardwareBiometricKey(material)
            assertTrue("Google Hardware Attestation enrollment failed: $enrollResp", enrollResp.optBoolean("ok", false))
            val rootSpkiSha = enrollResp.optString("root_spki_sha256_hex", "")
            assertTrue(
                "Enrolled root must be an official Google Hardware Attestation Root CA",
                rootSpkiSha in StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
            )

            client.registerBiometricIntentSigner(
                BiometricIntentSigner { challenge ->
                    HardwareBiometricIntentProofBuilder.signWithP256PrivateKey(
                        privateKey = privKey,
                        publicKeyUncompressedHex = pubUncompressedHex,
                        challenge = challenge,
                        provenance = honestProv
                    )
                }
            )
            val interactiveBio = BiometricManager.from(context)
                .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) ==
                BiometricManager.BIOMETRIC_SUCCESS

            return EnrolledHardwareSignerSession(
                alias = alias,
                publicKeyUncompressedHex = pubUncompressedHex,
                provenance = honestProv,
                googleRootSpkiSha256Hex = rootSpkiSha,
                strongBoxUsed = (honestProv == HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE),
                interactiveBiometricEnrolled = interactiveBio,
                material = material.copy(
                    publicKeySpkiDerHex = StrongBoxKeystoreManager.bytesToLowerHex(leafEcPub.encoded),
                    attestationSecurityLevel = if (mappedKeyProv == StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX) {
                        StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
                    } else {
                        StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT
                    }
                ),
                usedEmulatorDebugFallback = false,
                adoptedExistingAfterRestart = false
            )
        }

        // Emulator-only debug seam fallback when running on an Android emulator without hardware KeyMint attestation
        val rootKp = KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"))
        }.generateKeyPair()
        val bioKp = KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"))
        }.generateKeyPair()
        val bioPubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(bioKp.public as ECPublicKey)
        val enrollResp = client.enrollHardwareBiometricIntentKey(
            deviceId = deviceId.trim(),
            biometricPubkeyUncompressedHex = bioPubHex,
            attestationRootKeyPair = rootKp,
            provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
        )
        assertTrue("Emulator debug biometric enrollment failed: $enrollResp", enrollResp.optBoolean("ok", false))
        client.registerBiometricIntentSigner(
            BiometricIntentSigner { challenge ->
                HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                    keyPair = bioKp,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
                )
            }
        )
        return EnrolledHardwareSignerSession(
            alias = null,
            publicKeyUncompressedHex = bioPubHex,
            provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT,
            googleRootSpkiSha256Hex = "",
            strongBoxUsed = false,
            interactiveBiometricEnrolled = false,
            material = null,
            usedEmulatorDebugFallback = true,
            adoptedExistingAfterRestart = false
        )
    }

    /**
     * End-to-end physical-device verification of:
     * `enrollment -> cold restart #1 -> mesh pairing -> PQ sign/seal/open/export -> remote /decide approval -> cold restart #2 -> PQ & remote /decide approval`
     * with identical `biometric_pubkey_hex` and `mesh_biometric.enc` preserved across restarts (`0` ambient network sockets).
     */
    fun verifyUnifiedEnrollmentRestartPairingPqAndApprovalLifecycle(
        context: Context = InstrumentationRegistry.getInstrumentation().targetContext,
        preferStrongBox: Boolean
    ) {
        val isEmulator = DeviceConditionBridge.isAndroidEmulatorBuild()
        val hasHardwareKeystore = AndroidPeripheralBridge.probeVerifiedHardwareKeystore(context)
        if (isEmulator || !hasHardwareKeystore) return
        val deviceHasStrongBox = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)
        if (preferStrongBox && !deviceHasStrongBox) return

        val runTag = "${if (preferStrongBox) "sb" else "tee"}_${UUID.randomUUID().toString().replace("-", "").take(8)}"
        val rootDir = File(context.cacheDir, "sw_wave29_continuity_$runTag").apply { mkdirs() }
        val modelsDir = File(rootDir, "models").apply { mkdirs() }
        val vaultDir = File(rootDir, "vault").apply { mkdirs() }
        val vaultAlias = "design.selfware.substrate.wave29.vault.$runTag"
        val wrappedName = "wave29_wrap_$runTag.gcm"
        val attestAlias = "design.selfware.substrate.wave29.attest.$runTag"
        val deviceId = "android-wave29-$runTag"
        val challengeNonce = StrongBoxKeystoreManager.generateFreshChallengeNonceHex(16)

        val desktopSeed = ByteArray(32).also { java.security.SecureRandom().nextBytes(it) }
        val desktopRawPk = MeshWireValidator.ed25519PublicKeyFromSeedPureRfc8032(desktopSeed)
        val desktopPkHex = MeshWireValidator.encodeHex(desktopRawPk)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopRawPk)
        val hubId = "hub_wave29_phys_$runTag"
        val encodedEp = URLEncoder.encode("http://127.0.0.1:48443", StandardCharsets.UTF_8.name())
        val pairingUri =
            "selfware://mesh/pair?v=1&ep=$encodedEp&pk=$desktopPkHex&sec=${"33".repeat(32)}&fp=${desktopFpHex.take(32)}"

        fun signDesktopEd25519(tx: String): String =
            MeshWireValidator.encodeHex(
                MeshWireValidator.signEd25519PureRfc8032(
                    desktopSeed,
                    tx.toByteArray(StandardCharsets.UTF_8)
                )
            )

        fun buildSignedApprovalCardJson(
            approvalId: String,
            payloadSha256: String,
            biometricChallengeNonce: String,
            nowMs: Long
        ): String {
            val createdAtMs = nowMs - 1_000L
            val expiresAtMs = nowMs + 300_000L
            val toolName = "file_edit"
            val riskLabel = "workspace_write"
            val summary = "Wave29 physical continuity check ($approvalId)"
            val diffPreview = "@@ -1 +1 @@\n-old\n+new"
            val toctouMode = "workspace_files"
            val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                toolName = toolName,
                riskLabel = riskLabel,
                summary = summary,
                diffOrPreview = diffPreview,
                payloadSha256 = payloadSha256,
                biometricChallengeNonce = biometricChallengeNonce,
                toctouMode = toctouMode,
                createdAtMs = createdAtMs,
                expiresAtMs = expiresAtMs,
                previewSandbox = false
            )
            val cardTxSha = MeshWireValidator.sha256Hex(cardTx.toByteArray(StandardCharsets.UTF_8))
            return org.json.JSONObject()
                .put("approval_id", approvalId)
                .put("hub_id", hubId)
                .put("tool_name", toolName)
                .put("risk_label", riskLabel)
                .put("summary", summary)
                .put("diff_or_preview", diffPreview)
                .put("payload_sha256", payloadSha256)
                .put("biometric_challenge_nonce", biometricChallengeNonce)
                .put("created_at_ms", createdAtMs)
                .put("expires_at_ms", expiresAtMs)
                .put("status", "pending")
                .put("toctou_mode", toctouMode)
                .put("preview_sandbox", false)
                .put("card_transcript_sha256", cardTxSha)
                .put("desktop_public_key_hex", desktopPkHex)
                .put("desktop_signature_hex", signDesktopEd25519(cardTx))
                .toString()
        }

        val ks1 = StrongBoxKeystoreManager(context, keyAlias = vaultAlias, wrappedKeyFilename = wrappedName, isolatedWipeOnly = true)
        var initialSession: EnrolledHardwareSignerSession? = null
        try {
            val expectedPubHex: String
            val sealedBackupJson: String
            val initialMeshBioBytes: ByteArray

            // 1. Enrollment + PQ seal on Handle #1
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = ks1,
                privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING,
                maxContext = 4096,
                kvPrecision = KvPrecision.GSQ_Q4_0
            ).use { client1 ->
                val enrolled = enrollDeviceHardwareAttestedKeystoreSigner(
                    client = client1,
                    context = context,
                    deviceId = deviceId,
                    alias = attestAlias,
                    challengeNonceHex = challengeNonce,
                    preferStrongBox = preferStrongBox,
                    adoptExistingIfEnrolled = false
                )
                initialSession = enrolled
                assertFalse(enrolled.adoptedExistingAfterRestart)
                if (!preferStrongBox) {
                    assertEquals(HonestKeystoreKeyProvenance.TEE_HARDWARE, enrolled.provenance)
                }
                expectedPubHex = enrolled.publicKeyUncompressedHex
                assertEquals(expectedPubHex, client1.enrolledBiometricPubkeyHex)
                client1.getOrCreatePqIdentity()
                val sealed = client1.sealPqPortableBackup("wave29-phys-$runTag", "wave29-aad")
                assertTrue(sealed.optBoolean("ok"))
                sealedBackupJson = sealed.getJSONObject("envelope").toString()
                val bioFile = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
                assertTrue("mesh_biometric.enc must exist", bioFile.isFile)
                initialMeshBioBytes = bioFile.readBytes()
            }

            // 2. Cold Restart #1 -> Adopt without overwriting mesh_biometric.enc -> Pairing -> PQ -> /decide
            val ks2 = StrongBoxKeystoreManager(context, keyAlias = vaultAlias, wrappedKeyFilename = wrappedName, isolatedWipeOnly = true)
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = ks2,
                privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING,
                maxContext = 4096,
                kvPrecision = KvPrecision.GSQ_Q4_0
            ).use { client2 ->
                val adopted = enrollDeviceHardwareAttestedKeystoreSigner(
                    client = client2,
                    context = context,
                    deviceId = deviceId,
                    alias = attestAlias,
                    challengeNonceHex = challengeNonce,
                    preferStrongBox = preferStrongBox,
                    adoptExistingIfEnrolled = true
                )
                assertTrue("Cold restart #1 must adopt existing Keystore key without re-enrolling", adopted.adoptedExistingAfterRestart)
                assertEquals(expectedPubHex, adopted.publicKeyUncompressedHex)
                assertEquals(expectedPubHex, client2.enrolledBiometricPubkeyHex)
                assertTrue(
                    "Cold restart #1 adoption must NOT overwrite mesh_biometric.enc",
                    File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME).readBytes().contentEquals(initialMeshBioBytes)
                )

                val tsPair = System.currentTimeMillis()
                val handshake = client2.pairLanNode(
                    pairingUri = pairingUri,
                    deviceId = deviceId,
                    deviceName = "Wave29 Physical Android",
                    platform = "android",
                    timestampMs = tsPair,
                    biometricKeyMaterial = initialSession!!.material
                )
                val pairAckTx = MeshWireValidator.buildPairedAckTranscript(
                    deviceId = handshake.deviceId,
                    devicePublicKeyHex = handshake.devicePublicKeyHex,
                    timestampMs = handshake.timestampMs
                )
                client2.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_pair_ack_verified",
                        url = handshake.pairUrl,
                        resolvedIp = "127.0.0.1",
                        method = "POST",
                        statusCode = 200,
                        txBytes = 512L,
                        rxBytes = 256L,
                        blocked = false,
                        hardLocked = false,
                        deviceId = handshake.deviceId,
                        devicePublicKeyHex = handshake.devicePublicKeyHex,
                        timestampMs = handshake.timestampMs,
                        desktopPublicKeyHex = desktopPkHex,
                        desktopFingerprintHex = desktopFpHex,
                        desktopSignatureHex = signDesktopEd25519(pairAckTx),
                        estimatedHeaderTxBytes = 128L,
                        measuredBodyTxBytes = 384L,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    )
                )

                val pqOpened = client2.openPqPortableBackup(sealedBackupJson)
                assertTrue(pqOpened.optBoolean("ok"))
                assertEquals("wave29-phys-$runTag", pqOpened.optString("plaintext_utf8"))
                assertTrue(client2.signPqChallenge("wave29-pq-after-pair-$runTag").optBoolean("ok"))
                assertTrue(client2.exportPqRecoveryKey().optBoolean("ok"))

                val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                val priv = ks.getKey(attestAlias, null) as PrivateKey
                val tsDecide1 = System.currentTimeMillis()
                val nonce1 = "a1b2c3d4e5f60718293a4b5c6d7e8f90"
                val sha1 = "aa".repeat(32)
                val modality = initialSession!!.material!!.biometricModality
                val assertTx1 = MeshWireValidator.buildBiometricAssertionTranscript(
                    deviceId = deviceId,
                    approvalId = "appr_phys_1",
                    biometricChallengeNonce = nonce1,
                    payloadSha256 = sha1,
                    decision = "once",
                    timestampMs = tsDecide1,
                    biometricModality = modality
                )
                val sig1 = Signature.getInstance("SHA256withECDSA").apply { initSign(priv) }
                val sigHex1 = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sig1, assertTx1)
                val decide1 = client2.decideRemoteApproval(
                    approvalId = "appr_phys_1",
                    payloadSha256 = sha1,
                    decision = "once",
                    biometricModality = modality,
                    deviceId = deviceId,
                    endpoint = "http://127.0.0.1:48443",
                    timestampMs = tsDecide1,
                    biometricChallengeNonce = nonce1,
                    keyProvenance = initialSession!!.material!!.provenance,
                    p256PublicKeyX963Hex = expectedPubHex,
                    p256PublicKeyDerHex = initialSession!!.material!!.publicKeySpkiDerHex,
                    p256SignatureDerHex = sigHex1,
                    attestationChainDerBase64 = initialSession!!.material!!.attestationChainDerBase64,
                    ed25519BiometricPubkeyHex = null,
                    ed25519AssertionSigHex = null,
                    approvalCardJson = buildSignedApprovalCardJson("appr_phys_1", sha1, nonce1, tsDecide1)
                )
                assertEquals(expectedPubHex, decide1.biometricPubkeyHex)
            }

            // 3. Cold Restart #2 -> PQ & /decide continuity without re-enrolling or re-pairing!
            val bytesBeforeRestart2 = File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME).readBytes()
            val ks3 = StrongBoxKeystoreManager(context, keyAlias = vaultAlias, wrappedKeyFilename = wrappedName, isolatedWipeOnly = true)
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = ks3,
                privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING,
                maxContext = 4096,
                kvPrecision = KvPrecision.GSQ_Q4_0
            ).use { client3 ->
                val adopted2 = enrollDeviceHardwareAttestedKeystoreSigner(
                    client = client3,
                    context = context,
                    deviceId = deviceId,
                    alias = attestAlias,
                    challengeNonceHex = challengeNonce,
                    preferStrongBox = preferStrongBox,
                    adoptExistingIfEnrolled = true
                )
                assertTrue(adopted2.adoptedExistingAfterRestart)
                assertEquals(expectedPubHex, adopted2.publicKeyUncompressedHex)

                val pqOpened2 = client3.openPqPortableBackup(sealedBackupJson)
                assertTrue(pqOpened2.optBoolean("ok"))
                assertEquals("wave29-phys-$runTag", pqOpened2.optString("plaintext_utf8"))

                val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                val priv = ks.getKey(attestAlias, null) as PrivateKey
                val tsDecide2 = System.currentTimeMillis()
                val nonce2 = "ffeeddccbbaa99887766554433221100"
                val sha2 = "bb".repeat(32)
                val modality = initialSession!!.material!!.biometricModality
                val assertTx2 = MeshWireValidator.buildBiometricAssertionTranscript(
                    deviceId = deviceId,
                    approvalId = "appr_phys_2",
                    biometricChallengeNonce = nonce2,
                    payloadSha256 = sha2,
                    decision = "once",
                    timestampMs = tsDecide2,
                    biometricModality = modality
                )
                val sig2 = Signature.getInstance("SHA256withECDSA").apply { initSign(priv) }
                val sigHex2 = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sig2, assertTx2)
                val decide2 = client3.decideRemoteApproval(
                    approvalId = "appr_phys_2",
                    payloadSha256 = sha2,
                    decision = "once",
                    biometricModality = modality,
                    deviceId = deviceId,
                    endpoint = "http://127.0.0.1:48443",
                    timestampMs = tsDecide2,
                    biometricChallengeNonce = nonce2,
                    keyProvenance = initialSession!!.material!!.provenance,
                    p256PublicKeyX963Hex = expectedPubHex,
                    p256PublicKeyDerHex = initialSession!!.material!!.publicKeySpkiDerHex,
                    p256SignatureDerHex = sigHex2,
                    attestationChainDerBase64 = initialSession!!.material!!.attestationChainDerBase64,
                    ed25519BiometricPubkeyHex = null,
                    ed25519AssertionSigHex = null,
                    approvalCardJson = buildSignedApprovalCardJson("appr_phys_2", sha2, nonce2, tsDecide2)
                )
                assertEquals(expectedPubHex, decide2.biometricPubkeyHex)
                assertTrue(
                    "mesh_biometric.enc must remain untouched across restart #2 + PQ + /decide",
                    File(vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME).readBytes().contentEquals(bytesBeforeRestart2)
                )
            }
        } finally {
            initialSession?.cleanupKeystoreAliasQuietly()
            ks1.deleteVaultKey()
            rootDir.deleteRecursively()
        }
    }
}
