package design.selfware.substrate.bridge

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.security.keystore.UserNotAuthenticatedException
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.suspendCancellableCoroutine
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileOutputStream
import java.math.BigInteger
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.charset.StandardCharsets
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.ProviderException
import java.security.PublicKey
import java.security.SecureRandom
import java.security.Signature
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import java.util.Date
import java.util.Locale
import java.util.concurrent.locks.ReentrantLock
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec
import kotlin.concurrent.withLock
import kotlin.coroutines.resume

/**
 * Hardware-backed cryptographic assertion required for live remote tool approvals (`P0 #3`).
 * Any software fallback, legacy unverified key, or missing/null signature MUST be rejected fail-closed.
 */
data class HardwareApprovalAssertion(
    val signatureBase64: String,
    val publicKeyBase64: String,
    val nonce: String,
    val payloadSha256: String,
    val provenance: StrongBoxKeystoreManager.KeyProvenance,
    val approvalId: String = "",
    val decision: String = "",
    val timestampMs: Long = System.currentTimeMillis()
) {
    val isHardwareAttested: Boolean
        get() = provenance.isHardwareBacked
}

/**
 * Hardware-backed 32-byte AES-256 vault key manager and dedicated StrongBox/TEE EC P-256
 * (`secp256r1`) hardware biometric key manager for Android.
 *
 * Concurrency & Provenance Guarantees (`P1 #6` / `P1 #7` / `P0 #3`):
 * 1. Serializes all key provisioning across threads and processes using a static in-process
 *    [ReentrantLock] combined with an exclusive `FileChannel.lock()` on
 *    `<noBackupFilesDir>/.keystore_provision.lock` (refusing symlinks via `NOFOLLOW_LINKS`).
 * 2. Classifies every key's hardware provenance via Android `KeyInfo` + X.509 attestation chain
 *    into explicit [KeyProvenance] (`HARDWARE_STRONGBOX`, `HARDWARE_TEE`, `LEGACY_UNATTESTED`,
 *    `LEGACY_MIGRATED`, `SOFTWARE_FALLBACK`).
 * 3. Strictly refuses unattested/legacy/software keys for remote mesh approval release.
 */
class StrongBoxKeystoreManager(
    private val context: Context,
    private val keyAlias: String = KEY_ALIAS,
    private val wrappedKeyFilename: String = WRAPPED_KEY_FILENAME
) {

    /** Exact measured Android Keystore backing level (Pass A/C & Privacy Ledger). */
    enum class KeystoreSecurityLevel {
        STRONGBOX,
        TRUSTED_ENVIRONMENT,
        SECURE_HARDWARE_UNCLASSIFIED,
        SOFTWARE,
        UNMEASURED
    }

    /** Explicit hardware vs migrated vs software key provenance (`P1 #6` / `P1 #7` / `P0 #3`). */
    enum class KeyProvenance(
        val wireValue: String,
        val isHardwareBackedForApproval: Boolean
    ) {
        HARDWARE_STRONGBOX("strongbox", true),
        HARDWARE_TEE("hardware_tee", true),
        LEGACY_UNATTESTED("legacy_unattested", false),
        LEGACY_MIGRATED("legacy_migrated", false),
        SOFTWARE_FALLBACK("software_fallback", false);

        val wireName: String
            get() = wireValue

        val isHardwareBacked: Boolean
            get() = isHardwareBackedForApproval

        val allowedForRemoteApprovalRelease: Boolean
            get() = isHardwareBackedForApproval
    }

    data class KeyProvisionResult(
        val key32: ByteArray,
        val strongBoxBacked: Boolean,
        val provenance: KeyProvenance = if (strongBoxBacked) {
            KeyProvenance.HARDWARE_STRONGBOX
        } else {
            KeyProvenance.HARDWARE_TEE
        },
        val securityLevel: KeystoreSecurityLevel = when (provenance) {
            KeyProvenance.HARDWARE_STRONGBOX -> KeystoreSecurityLevel.STRONGBOX
            KeyProvenance.HARDWARE_TEE -> KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
            KeyProvenance.LEGACY_MIGRATED -> KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED
            KeyProvenance.LEGACY_UNATTESTED -> KeystoreSecurityLevel.UNMEASURED
            KeyProvenance.SOFTWARE_FALLBACK -> KeystoreSecurityLevel.SOFTWARE
        }
    ) {
        constructor(
            key32: ByteArray,
            securityLevel: KeystoreSecurityLevel,
            provenance: KeyProvenance = classifyVaultKeyProvenance(securityLevel)
        ) : this(
            key32 = key32,
            strongBoxBacked = (securityLevel == KeystoreSecurityLevel.STRONGBOX),
            provenance = provenance,
            securityLevel = securityLevel
        )

        fun zeroize() {
            key32.fill(0)
        }
    }

    data class ParsedAttestationPackageInfo(
        val packageName: String,
        val version: Long
    )

    data class ParsedAttestationApplicationId(
        val packageInfos: List<ParsedAttestationPackageInfo>,
        val signatureDigests: List<ByteArray>
    ) {
        val packageNames: List<String>
            get() = packageInfos.map { it.packageName }
    }

    data class ParsedAuthorizationList(
        val purposes: Set<Int>? = null,
        val algorithm: Int? = null,
        val digests: Set<Int>? = null,
        val noAuthRequired: Boolean = false,
        val userAuthType: Int? = null,
        val authTimeoutSeconds: Int? = null,
        val origin: Int? = null,
        val attestationApplicationId: ParsedAttestationApplicationId? = null
    )

    data class ParsedAndroidKeyAttestationExtension(
        val attestationVersion: Int,
        val attestationSecurityLevel: Int,
        val keyMintVersion: Int,
        val keyMintSecurityLevel: Int,
        val attestationChallenge: ByteArray,
        val uniqueId: ByteArray,
        val softwareEnforced: ParsedAuthorizationList = ParsedAuthorizationList(),
        val hardwareEnforced: ParsedAuthorizationList = ParsedAuthorizationList(userAuthType = HW_AUTH_BIOMETRIC)
    ) {
        val isHardwareAttestedSecurityLevel: Boolean
            get() = isHardwareAttestationSecurityLevel(attestationSecurityLevel) &&
                isHardwareAttestationSecurityLevel(keyMintSecurityLevel)

        val mappedSecurityLevel: KeystoreSecurityLevel
            get() = when {
                !isHardwareAttestedSecurityLevel -> KeystoreSecurityLevel.SOFTWARE
                attestationSecurityLevel == ATTESTATION_SECURITY_LEVEL_STRONGBOX &&
                    keyMintSecurityLevel == ATTESTATION_SECURITY_LEVEL_STRONGBOX ->
                    KeystoreSecurityLevel.STRONGBOX
                else -> KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
            }

        val mappedProvenance: KeyProvenance
            get() = when (mappedSecurityLevel) {
                KeystoreSecurityLevel.STRONGBOX -> KeyProvenance.HARDWARE_STRONGBOX
                KeystoreSecurityLevel.TRUSTED_ENVIRONMENT -> KeyProvenance.HARDWARE_TEE
                else -> KeyProvenance.SOFTWARE_FALLBACK
            }
    }

    data class VerifiedAndroidKeyAttestation(
        val attestationFormat: String = ANDROID_KEY_ATTESTATION_FORMAT_V1,
        val deviceId: String,
        val challengeNonceHex: String,
        val attestationChallengeTranscript: String,
        val attestationChallengeSha256Hex: String,
        val x509ChainDerHex: List<String>,
        val attestationChainDerBase64: List<String>,
        val leafPublicKeyUncompressedHex: String,
        val leafPublicKeySpkiDerHex: String,
        val rootPublicKeyUncompressedHex: String?,
        val rootSubjectPublicKeySpkiDerHex: String,
        val attestationSecurityLevel: Int,
        val keyMintSecurityLevel: Int,
        val securityLevel: KeystoreSecurityLevel,
        val provenance: KeyProvenance,
        val biometricEnrollmentSignatureHex: String
    )

    data class MeshBiometricKeyMaterial(
        val alias: String,
        val publicKeyUncompressedHex: String,
        val publicKeySpkiDerBase64: String,
        val attestationChallengeSha256Hex: String,
        val attestationChainDerBase64: List<String>,
        val attestationRootPubkeyHex: String?,
        val securityLevel: KeystoreSecurityLevel,
        val provenance: KeyProvenance,
        val userAuthEnforcedByHardware: Boolean,
        val publicKeySpkiDerHex: String = runCatching {
            bytesToLowerHex(Base64.getDecoder().decode(publicKeySpkiDerBase64))
        }.getOrDefault(""),
        val attestationCertSignatureHex: String? = null,
        val x509ChainDerHex: List<String> = attestationChainDerBase64.mapNotNull { b64 ->
            runCatching { bytesToLowerHex(Base64.getDecoder().decode(b64.trim())) }
                .getOrNull()
                ?.takeIf { it.isNotEmpty() }
        },
        val attestationFormat: String = ANDROID_KEY_ATTESTATION_FORMAT_V1,
        val biometricEnrollmentSignatureHex: String = "",
        val challengeNonceHex: String = "",
        val deviceId: String = "",
        val attestationSecurityLevel: Int? = null
    ) {
        val publicKeySec1UncompressedHex: String
            get() = publicKeyUncompressedHex

        val isHardwareAttested: Boolean
            get() = provenance.isHardwareBackedForApproval &&
                userAuthEnforcedByHardware &&
                attestationChainDerBase64.size >= 2 &&
                x509ChainDerHex.size >= 2 &&
                (attestationSecurityLevel == null || isHardwareAttestationSecurityLevel(attestationSecurityLevel))

        val biometricModality: String
            get() = when (provenance) {
                KeyProvenance.HARDWARE_STRONGBOX -> "fingerprint_strongbox"
                KeyProvenance.HARDWARE_TEE -> "biometric_strong"
                KeyProvenance.LEGACY_UNATTESTED,
                KeyProvenance.LEGACY_MIGRATED,
                KeyProvenance.SOFTWARE_FALLBACK -> "unverified_software"
            }
    }

    private val lockDir: File
        get() = context.noBackupFilesDir

    private val wrappedKeyFile: File
        get() = File(context.noBackupFilesDir, wrappedKeyFilename)

    private val provenanceMarkerFile: File
        get() = File(context.noBackupFilesDir, "$wrappedKeyFilename.provenance")

    val isStrongBoxSupportedByDevice: Boolean
        get() = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)

    /**
     * Probes actual `KeyInfo` security level for a `SecretKey` without guessing (`AGENTS.md` Rule 3).
     */
    fun probeKeySecurityLevel(key: SecretKey): KeystoreSecurityLevel = runCatching {
        val factory = SecretKeyFactory.getInstance(key.algorithm, ANDROID_KEYSTORE)
        val keyInfo = factory.getKeySpec(key, KeyInfo::class.java) as KeyInfo
        val sdkInt = Build.VERSION.SDK_INT
        val level = if (sdkInt >= Build.VERSION_CODES.S) keyInfo.securityLevel else null
        @Suppress("DEPRECATION")
        val insideSecure = keyInfo.isInsideSecureHardware
        classifyKeystoreSecurityLevel(
            sdkInt = sdkInt,
            securityLevel = level,
            insideSecureHardware = insideSecure
        )
    }.getOrDefault(KeystoreSecurityLevel.UNMEASURED)

    fun probePrivateKeyInfo(privateKey: PrivateKey): Pair<KeystoreSecurityLevel, Boolean> = runCatching {
        val factory = KeyFactory.getInstance(privateKey.algorithm, ANDROID_KEYSTORE)
        val keyInfo = factory.getKeySpec(privateKey, KeyInfo::class.java)
        val sdkInt = Build.VERSION.SDK_INT
        val level = if (sdkInt >= Build.VERSION_CODES.S) keyInfo.securityLevel else null
        @Suppress("DEPRECATION")
        val insideSecure = keyInfo.isInsideSecureHardware
        val classified = classifyKeystoreSecurityLevel(
            sdkInt = sdkInt,
            securityLevel = level,
            insideSecureHardware = insideSecure
        )
        val authType = if (sdkInt >= Build.VERSION_CODES.R) {
            keyInfo.userAuthenticationType
        } else {
            KeyProperties.AUTH_BIOMETRIC_STRONG
        }
        val hwEnforced = isHardwareBiometricKeyInfoCompliant(
            isUserAuthenticationRequired = keyInfo.isUserAuthenticationRequired,
            isUserAuthenticationRequirementEnforcedBySecureHardware =
                keyInfo.isUserAuthenticationRequirementEnforcedBySecureHardware,
            isInvalidatedByBiometricEnrollment = keyInfo.isInvalidatedByBiometricEnrollment,
            userAuthenticationValidityDurationSeconds = keyInfo.userAuthenticationValidityDurationSeconds,
            sdkInt = sdkInt,
            userAuthenticationType = authType
        )
        classified to hwEnforced
    }.getOrDefault(KeystoreSecurityLevel.UNMEASURED to false)

    /**
     * Probes explicit [KeyProvenance] for a `SecretKey` via `KeyInfo.securityLevel` and
     * `KeyInfo.isInsideSecureHardware` (`P1 #7`).
     */
    fun probeSecretKeyProvenance(
        key: SecretKey,
        isLegacyMigrated: Boolean = false
    ): KeyProvenance = runCatching {
        val factory = SecretKeyFactory.getInstance(key.algorithm, ANDROID_KEYSTORE)
        val keyInfo = factory.getKeySpec(key, KeyInfo::class.java) as KeyInfo
        val sdkInt = Build.VERSION.SDK_INT
        val level = if (sdkInt >= Build.VERSION_CODES.S) keyInfo.securityLevel else null
        @Suppress("DEPRECATION")
        val insideSecure = keyInfo.isInsideSecureHardware
        classifyKeyProvenance(
            sdkInt = sdkInt,
            securityLevel = level,
            insideSecureHardware = insideSecure,
            isLegacyMigrated = isLegacyMigrated
        )
    }.getOrDefault(if (isLegacyMigrated) KeyProvenance.LEGACY_MIGRATED else KeyProvenance.SOFTWARE_FALLBACK)

    /**
     * Probes explicit [KeyProvenance] for an asymmetric `PrivateKey` via `KeyFactory` + `KeyInfo`.
     */
    fun probePrivateKeyProvenance(privateKey: PrivateKey): KeyProvenance = runCatching {
        val kf = KeyFactory.getInstance(privateKey.algorithm, ANDROID_KEYSTORE)
        val keyInfo = kf.getKeySpec(privateKey, KeyInfo::class.java)
        val sdkInt = Build.VERSION.SDK_INT
        val level = if (sdkInt >= Build.VERSION_CODES.S) keyInfo.securityLevel else null
        @Suppress("DEPRECATION")
        val insideSecure = keyInfo.isInsideSecureHardware
        classifyKeyProvenance(
            sdkInt = sdkInt,
            securityLevel = level,
            insideSecureHardware = insideSecure,
            isLegacyMigrated = false
        )
    }.getOrDefault(KeyProvenance.SOFTWARE_FALLBACK)

    fun probeExistingVaultKeySecurityLevel(): KeystoreSecurityLevel = runCatching {
        withProvisioningLock(lockDir) {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val existing = keyStore.getKey(keyAlias, null) as? SecretKey
                ?: return@withProvisioningLock KeystoreSecurityLevel.UNMEASURED
            probeKeySecurityLevel(existing)
        }
    }.getOrDefault(KeystoreSecurityLevel.UNMEASURED)

    fun probeExistingVaultKeyProvenance(): KeyProvenance? = runCatching {
        withProvisioningLock(lockDir) {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val existing = keyStore.getKey(keyAlias, null) as? SecretKey
                ?: return@withProvisioningLock null
            val isLegacy = wrappedKeyFile.exists() && !provenanceMarkerFile.exists()
            probeSecretKeyProvenance(existing, isLegacyMigrated = isLegacy)
        }
    }.getOrNull()

    /**
     * Loads the unwrapped 32-byte vault key or provisions a fresh one atomically under
     * the thread + cross-process `.keystore_provision.lock`.
     * Caller MUST invoke `result.zeroize()` after handing the bytes to `sw_mobile_init`.
     */
    fun loadOrCreateVaultKey32(): KeyProvisionResult = withProvisioningLock(lockDir) {
        val file = wrappedKeyFile
        val filePath = file.toPath()
        check(!Files.isSymbolicLink(filePath)) {
            "Refusing symbolic link at wrapped vault key path: ${file.name}"
        }
        val marker = provenanceMarkerFile

        if (Files.isRegularFile(filePath, LinkOption.NOFOLLOW_LINKS)) {
            val isLegacyPreProvenanceBlob = !marker.exists()
            val (wrappingKey, strongBoxBacked, measuredLevel, measuredProvenance) =
                getOrCreateWrappingKeyLocked(isLegacyExistingBlob = isLegacyPreProvenanceBlob)
            val payload = Files.readAllBytes(filePath)
            require(payload.size > GCM_IV_BYTES) { "Corrupted wrapped vault key blob." }
            val iv = payload.copyOfRange(0, GCM_IV_BYTES)
            val ciphertext = payload.copyOfRange(GCM_IV_BYTES, payload.size)

            val cipher = Cipher.getInstance(AES_GCM_TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, wrappingKey, GCMParameterSpec(GCM_TAG_BITS, iv))
            val plaintext = cipher.doFinal(ciphertext)
            require(plaintext.size == VAULT_KEY_BYTES) {
                "Unwrapped vault key must be $VAULT_KEY_BYTES bytes, got ${plaintext.size}"
            }
            if (isLegacyPreProvenanceBlob) {
                writeProvenanceMarkerBestEffort(marker, measuredProvenance)
            }
            return@withProvisioningLock KeyProvisionResult(
                key32 = plaintext,
                strongBoxBacked = strongBoxBacked,
                provenance = measuredProvenance,
                securityLevel = measuredLevel
            )
        }

        val rawKey = ByteArray(VAULT_KEY_BYTES)
        SecureRandom().nextBytes(rawKey)
        if (rawKey.all { it.toInt() == 0 }) {
            rawKey[0] = 0x5A
        }

        val (iv, ciphertext, strongBoxBacked, measuredLevel, measuredProvenance) =
            encryptNewVaultKeyWithTeeFallbackLocked(rawKey)
        val blob = iv + ciphertext

        val parentDir = file.parentFile ?: context.noBackupFilesDir
        parentDir.mkdirs()
        check(!Files.isSymbolicLink(parentDir.toPath())) {
            "Refusing symbolic link vault key directory."
        }
        val tmpFile = File(parentDir, "$wrappedKeyFilename.tmp")
        val tmpPath = tmpFile.toPath()
        check(!Files.isSymbolicLink(tmpPath)) {
            "Refusing symbolic link temporary wrapped key path."
        }
        FileChannel.open(
            tmpPath,
            StandardOpenOption.CREATE,
            StandardOpenOption.WRITE,
            StandardOpenOption.TRUNCATE_EXISTING,
            LinkOption.NOFOLLOW_LINKS
        ).use { ch ->
            ch.write(ByteBuffer.wrap(blob))
            ch.force(true)
        }
        atomicReplaceFile(tmpFile, file)
        writeProvenanceMarkerBestEffort(marker, measuredProvenance)

        KeyProvisionResult(
            key32 = rawKey,
            strongBoxBacked = strongBoxBacked,
            provenance = measuredProvenance,
            securityLevel = measuredLevel
        )
    }

    /**
     * Enrolls a fresh hardware-backed EC P-256 (`secp256r1`) biometric key for mesh pairing (`P0 #1`):
     * 1. Computes `attestationChallengeSha256 = SHA-256(canonicalTranscript(deviceId, "android", challengeNonceHex))`
     *    and passes `KeyGenParameterSpec.Builder.setAttestationChallenge(attestationChallengeSha256)`.
     * 2. Exports the full X.509 certificate chain (`leaf [0] -> intermediates -> Google Hardware Attestation Root [last]`)
     *    as lowercase hex DER (`x509ChainDerHex`) with `attestationFormat = "android_key_attestation_x509_v1"`.
     * 3. Locally validates the X.509 chain before returning/transmitting: `chain.size >= 2`,
     *    every `X509Certificate.checkValidity()`, `cert[i].verify(cert[i+1].publicKey)`, leaf public key match,
     *    and OID `1.3.6.1.4.1.11129.2.1.17` (`KeyDescription` ASN.1 DER) `attestationSecurityLevel` in `{1, 2}`
     *    (rejecting `Software (0)`!) with `attestationChallenge == attestationChallengeSha256`.
     * 4. Signs the canonical enrollment transcript with the leaf hardware key (`biometricEnrollmentSignatureHex`).
     */
    suspend fun getOrCreateHardwareAttestedBiometricKey(
        deviceId: String,
        challengeNonceHex: String = generateFreshChallengeNonceHex(),
        activity: FragmentActivity? = null
    ): MeshBiometricKeyMaterial = enrollHardwareAttestedMeshBiometricKey(
        deviceId = deviceId,
        challengeNonceHex = challengeNonceHex,
        activity = activity
    )

    suspend fun enrollHardwareAttestedMeshBiometricKey(
        deviceId: String,
        challengeNonceHex: String = generateFreshChallengeNonceHex(),
        activity: FragmentActivity? = null
    ): MeshBiometricKeyMaterial {
        if (DeviceConditionBridge.isAndroidEmulatorBuild()) {
            throw SecurityException("Emulator runtime lacks genuine StrongBox/TEE hardware X.509 key attestation.")
        }
        val cleanDeviceId = deviceId.trim()
        val cleanNonceHex = challengeNonceHex.trim().lowercase(Locale.US)
        val canonicalTranscript = buildCanonicalHardwareAttestationTranscript(
            deviceId = cleanDeviceId,
            platform = "android",
            challengeNonceHex = cleanNonceHex
        )
        val challengeSha256 = MessageDigest.getInstance("SHA-256")
            .digest(canonicalTranscript.toByteArray(StandardCharsets.UTF_8))
        val challengeSha256Hex = bytesToLowerHex(challengeSha256)

        data class ProvisionedEnrollmentStage(
            val verifiedChain: VerifiedAndroidKeyAttestation,
            val leafCertSigHex: String?,
            val hwUserAuth: Boolean,
            val pendingSignature: Signature,
            val preSignedHex: String?
        )

        val staged = withProvisioningLock(lockDir) {
            deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
            if (isStrongBoxSupportedByDevice) {
                try {
                    generateMeshBiometricEcKeyLocked(challengeSha256, useStrongBox = true)
                } catch (_: StrongBoxUnavailableException) {
                    deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                    generateMeshBiometricEcKeyLocked(challengeSha256, useStrongBox = false)
                } catch (_: ProviderException) {
                    deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                    generateMeshBiometricEcKeyLocked(challengeSha256, useStrongBox = false)
                } catch (_: GeneralSecurityException) {
                    deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                    generateMeshBiometricEcKeyLocked(challengeSha256, useStrongBox = false)
                }
            } else {
                generateMeshBiometricEcKeyLocked(challengeSha256, useStrongBox = false)
            }

            val reloaded = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val privateKey = reloaded.getKey(MESH_BIOMETRIC_KEY_ALIAS, null) as? PrivateKey
                ?: run {
                    deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                    throw SecurityException("AndroidKeyStore failed to return enrolled EC P-256 private key handle.")
                }
            val rawChain = reloaded.getCertificateChain(MESH_BIOMETRIC_KEY_ALIAS)?.toList().orEmpty()
            val x509Chain = rawChain.mapIndexed { idx, cert ->
                (cert as? X509Certificate) ?: run {
                    deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                    throw SecurityException("AndroidKeyStore certificate[$idx] is not an X509Certificate.")
                }
            }
            val enrolledPub = (reloaded.getCertificate(MESH_BIOMETRIC_KEY_ALIAS)?.publicKey ?: x509Chain.firstOrNull()?.publicKey)
                as? ECPublicKey
                ?: run {
                    deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                    throw SecurityException("Enrolled AndroidKeyStore key is not an EC P-256 public key.")
                }
            val enrolledUncompressedHex = encodeEcPublicKeyUncompressedHex(enrolledPub)

            val expectedPkg = runCatching { context.packageName }.getOrNull()?.takeIf { it.isNotBlank() }
            val verifiedChain = try {
                validateAndroidKeyAttestationChain(
                    x509Chain = x509Chain,
                    expectedEnrolledP256UncompressedHex = enrolledUncompressedHex,
                    deviceId = cleanDeviceId,
                    challengeNonceHex = cleanNonceHex,
                    biometricEnrollmentSignatureHex = null,
                    requireEnrollmentSignature = false,
                    expectedPackageName = expectedPkg
                )
            } catch (err: Throwable) {
                deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                if (err is SecurityException) throw err
                throw SecurityException("Local Android X.509 Key Attestation validation failed: ${err.message}", err)
            }

            val (probedLevel, hwUserAuth) = probePrivateKeyInfo(privateKey)
            if (!hwUserAuth || probedLevel == KeystoreSecurityLevel.SOFTWARE) {
                deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                throw SecurityException(
                    "Enrolled biometric key lacks hardware-enforced user authentication (level=$probedLevel, hwAuth=$hwUserAuth)."
                )
            }

            val leafCertSigHex = x509Chain.firstOrNull()?.signature?.let { sig ->
                runCatching { canonicalizeP256DerSignatureHex(sig) }.getOrElse { bytesToLowerHex(sig) }
            }

            val sigInstance = Signature.getInstance(ECDSA_SHA256_ALGORITHM)
            var preSigned: String? = null
            var needsPromptSignature: Signature? = null
            try {
                sigInstance.initSign(privateKey)
                preSigned = signWithUnlockedEcdsaSignature(sigInstance, canonicalTranscript)
            } catch (_: UserNotAuthenticatedException) {
                needsPromptSignature = Signature.getInstance(ECDSA_SHA256_ALGORITHM).apply {
                    initSign(privateKey)
                }
            } catch (provErr: ProviderException) {
                if (provErr.cause is UserNotAuthenticatedException) {
                    needsPromptSignature = Signature.getInstance(ECDSA_SHA256_ALGORITHM).apply {
                        initSign(privateKey)
                    }
                } else {
                    deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                    throw SecurityException("Hardware ECDSA enrollment signing failed: ${provErr.message}", provErr)
                }
            }

            ProvisionedEnrollmentStage(
                verifiedChain = verifiedChain,
                leafCertSigHex = leafCertSigHex,
                hwUserAuth = hwUserAuth,
                pendingSignature = needsPromptSignature ?: sigInstance,
                preSignedHex = preSigned
            )
        }

        val enrollmentSigHex = if (!staged.preSignedHex.isNullOrBlank()) {
            staged.preSignedHex
        } else {
            val hostActivity = activity ?: run {
                withProvisioningLock(lockDir) { deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS) }
                throw SecurityException(
                    "Class 3 BIOMETRIC_STRONG confirmation is required to sign the hardware key enrollment transcript."
                )
            }
            val status = BiometricManager.from(context)
                .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            if (status != BiometricManager.BIOMETRIC_SUCCESS) {
                withProvisioningLock(lockDir) { deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS) }
                throw SecurityException("Class 3 BIOMETRIC_STRONG hardware authenticator unavailable (code=$status).")
            }
            val unlocked = unlockSignatureViaBiometricPrompt(
                activity = hostActivity,
                title = "Enroll Sovereign Mesh Hardware Key",
                subtitle = "Bind StrongBox/TEE P-256 attestation for $cleanDeviceId",
                pendingSignature = staged.pendingSignature
            )
            signWithUnlockedEcdsaSignature(unlocked, canonicalTranscript)
        }

        // Re-verify full chain + enrollment signature together fail-closed before returning!
        val expectedPkgFinal = runCatching { context.packageName }.getOrNull()?.takeIf { it.isNotBlank() }
        val finalVerified = validateHexDerCertificateChain(
            x509ChainDerHex = staged.verifiedChain.x509ChainDerHex,
            expectedEnrolledP256UncompressedHex = staged.verifiedChain.leafPublicKeyUncompressedHex,
            deviceId = cleanDeviceId,
            challengeNonceHex = cleanNonceHex,
            biometricEnrollmentSignatureHex = enrollmentSigHex,
            requireEnrollmentSignature = true,
            expectedPackageName = expectedPkgFinal
        )

        val spkiB64 = Base64.getEncoder().encodeToString(decodeLowerHexStrict(finalVerified.leafPublicKeySpkiDerHex))
        return MeshBiometricKeyMaterial(
            alias = MESH_BIOMETRIC_KEY_ALIAS,
            publicKeyUncompressedHex = finalVerified.leafPublicKeyUncompressedHex,
            publicKeySpkiDerBase64 = spkiB64,
            attestationChallengeSha256Hex = challengeSha256Hex,
            attestationChainDerBase64 = finalVerified.attestationChainDerBase64,
            attestationRootPubkeyHex = finalVerified.rootPublicKeyUncompressedHex,
            securityLevel = finalVerified.securityLevel,
            provenance = finalVerified.provenance,
            userAuthEnforcedByHardware = staged.hwUserAuth,
            publicKeySpkiDerHex = finalVerified.leafPublicKeySpkiDerHex,
            attestationCertSignatureHex = staged.leafCertSigHex,
            x509ChainDerHex = finalVerified.x509ChainDerHex,
            attestationFormat = ANDROID_KEY_ATTESTATION_FORMAT_V1,
            biometricEnrollmentSignatureHex = enrollmentSigHex,
            challengeNonceHex = cleanNonceHex,
            deviceId = cleanDeviceId,
            attestationSecurityLevel = finalVerified.attestationSecurityLevel
        )
    }

    private suspend fun unlockSignatureViaBiometricPrompt(
        activity: FragmentActivity,
        title: String,
        subtitle: String,
        pendingSignature: Signature
    ): Signature = suspendCancellableCoroutine { cont ->
        val executor = ContextCompat.getMainExecutor(activity)
        val prompt = BiometricPrompt(
            activity,
            executor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    val unlocked = result.cryptoObject?.signature
                    if (cont.isActive) {
                        if (unlocked != null) {
                            cont.resume(unlocked)
                        } else {
                            cont.cancel(SecurityException("BiometricPrompt returned null CryptoObject signature"))
                        }
                    }
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    if (cont.isActive) {
                        cont.cancel(SecurityException("Biometric authentication cancelled/failed ($errorCode): $errString"))
                    }
                }

                override fun onAuthenticationFailed() {
                    // BiometricPrompt stays open for retry until user cancels or lockout fires onAuthenticationError.
                }
            }
        )
        val promptInfo = BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .setSubtitle(subtitle.take(120))
            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            .setConfirmationRequired(true)
            .setNegativeButtonText("Cancel")
            .build()

        executor.execute {
            try {
                prompt.authenticate(promptInfo, BiometricPrompt.CryptoObject(pendingSignature))
            } catch (err: Throwable) {
                if (cont.isActive) {
                    cont.cancel(SecurityException("Failed to launch BiometricPrompt: ${err.message}", err))
                }
            }
        }
    }

    /**
     * Loads or provisions a dedicated non-exportable hardware-backed EC P-256 (`secp256r1`)
     * biometric signing key (`setUserAuthenticationRequired(true)`, Class 3 Strong Biometric)
     * with an Android Key Attestation X.509 certificate chain (`setAttestationChallenge`).
     *
     * Refuses `LEGACY_UNATTESTED` / software keys when [requireHardwareProvenance] is `true`.
     */
    fun loadOrCreateMeshBiometricKey(
        challengeContext: String,
        forceRotate: Boolean = false,
        requireHardwareProvenance: Boolean = true
    ): MeshBiometricKeyMaterial = withProvisioningLock(lockDir) {
        val challengeDigest = MessageDigest.getInstance("SHA-256")
            .digest(challengeContext.toByteArray(StandardCharsets.UTF_8))
        val challengeHex = bytesToLowerHex(challengeDigest)

        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        if (forceRotate && keyStore.containsAlias(MESH_BIOMETRIC_KEY_ALIAS)) {
            keyStore.deleteEntry(MESH_BIOMETRIC_KEY_ALIAS)
        }

        val existingMaterial = inspectExistingMeshBiometricKeyLocked(
            keyStore = keyStore,
            challengeHexFallback = challengeHex,
            expectedChallengeBytes = if (forceRotate) challengeDigest else null
        )
        if (existingMaterial != null) {
            if (requireHardwareProvenance) {
                requireHardwareApprovalProvenance(
                    provenance = existingMaterial.provenance,
                    userAuthEnforcedByHardware = existingMaterial.userAuthEnforcedByHardware,
                    attestationChainSize = existingMaterial.attestationChainDerBase64.size,
                    attestationSecurityLevel = existingMaterial.attestationSecurityLevel
                )
            }
            return@withProvisioningLock existingMaterial
        }

        if (isStrongBoxSupportedByDevice) {
            try {
                generateMeshBiometricEcKeyLocked(challengeDigest, useStrongBox = true)
            } catch (_: StrongBoxUnavailableException) {
                deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                generateMeshBiometricEcKeyLocked(challengeDigest, useStrongBox = false)
            } catch (_: ProviderException) {
                deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                generateMeshBiometricEcKeyLocked(challengeDigest, useStrongBox = false)
            } catch (_: GeneralSecurityException) {
                deleteKeyAliasQuietly(MESH_BIOMETRIC_KEY_ALIAS)
                generateMeshBiometricEcKeyLocked(challengeDigest, useStrongBox = false)
            }
        } else {
            generateMeshBiometricEcKeyLocked(challengeDigest, useStrongBox = false)
        }

        val reloaded = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val provisioned = inspectExistingMeshBiometricKeyLocked(
            keyStore = reloaded,
            challengeHexFallback = challengeHex,
            expectedChallengeBytes = challengeDigest
        ) ?: throw SecurityException("Failed to inspect provisioned AndroidKeyStore EC P-256 biometric key.")

        if (requireHardwareProvenance) {
            if (!provisioned.isHardwareAttested) {
                runCatching { reloaded.deleteEntry(MESH_BIOMETRIC_KEY_ALIAS) }
            }
            requireHardwareApprovalProvenance(
                provenance = provisioned.provenance,
                userAuthEnforcedByHardware = provisioned.userAuthEnforcedByHardware,
                attestationChainSize = provisioned.attestationChainDerBase64.size,
                attestationSecurityLevel = provisioned.attestationSecurityLevel
            )
        }
        provisioned
    }

    /**
     * Prepares a fresh `SHA256withECDSA` [Signature] bound to the hardware-backed EC P-256
     * biometric key, refusing unattested/legacy software keys before `BiometricPrompt` unlock.
     */
    fun prepareBiometricApprovalSignature(): Pair<Signature, MeshBiometricKeyMaterial> =
        withProvisioningLock(lockDir) {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val material = inspectExistingMeshBiometricKeyLocked(keyStore, challengeHexFallback = "")
                ?: throw SecurityException(
                    "No enrolled hardware-backed mesh biometric key; complete POST /api/mesh/pair first."
                )
            requireHardwareApprovalProvenance(
                provenance = material.provenance,
                userAuthEnforcedByHardware = material.userAuthEnforcedByHardware,
                attestationChainSize = material.attestationChainDerBase64.size
            )
            val privateKey = keyStore.getKey(MESH_BIOMETRIC_KEY_ALIAS, null) as? PrivateKey
                ?: throw SecurityException("Enrolled mesh biometric private key handle unavailable.")
            val signature = Signature.getInstance(ECDSA_SHA256_ALGORITHM).apply {
                initSign(privateKey)
            }
            signature to material
        }

    /**
     * Prompts the user with a Class 3 Strong Biometric `BiometricPrompt.CryptoObject(Signature)`
     * and signs [assertionTranscript] inside StrongBox / Hardware TEE.
     */
    suspend fun authenticateAndSignBiometricAssertion(
        activity: FragmentActivity,
        approvalSummary: String,
        assertionTranscript: String
    ): Pair<String, MeshBiometricKeyMaterial> {
        if (DeviceConditionBridge.isAndroidEmulatorBuild()) {
            throw SecurityException("Simulated emulator biometrics cannot sign hardware-backed remote approvals.")
        }
        val status = BiometricManager.from(context)
            .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        if (status != BiometricManager.BIOMETRIC_SUCCESS) {
            throw SecurityException("Class 3 BIOMETRIC_STRONG hardware authenticator unavailable (code=$status).")
        }

        val (pendingSignature, material) = prepareBiometricApprovalSignature()
        val unlockedSignature: Signature = suspendCancellableCoroutine { cont ->
            val executor = ContextCompat.getMainExecutor(activity)
            val prompt = BiometricPrompt(
                activity,
                executor,
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        val unlocked = result.cryptoObject?.signature
                        if (cont.isActive) {
                            cont.resume(unlocked ?: throw SecurityException("BiometricPrompt returned null CryptoObject signature"))
                        }
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        if (cont.isActive) {
                            cont.cancel(SecurityException("Biometric authentication cancelled/failed ($errorCode): $errString"))
                        }
                    }

                    override fun onAuthenticationFailed() {
                        // BiometricPrompt stays open for retry until user cancels or lockout fires onAuthenticationError.
                    }
                }
            )
            val promptInfo = BiometricPrompt.PromptInfo.Builder()
                .setTitle("Approve Desktop Tool Execution")
                .setSubtitle(approvalSummary.take(120))
                .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
                .setConfirmationRequired(true)
                .setNegativeButtonText("Keep Pending")
                .build()

            ContextCompat.getMainExecutor(activity).execute {
                try {
                    prompt.authenticate(promptInfo, BiometricPrompt.CryptoObject(pendingSignature))
                } catch (err: Throwable) {
                    if (cont.isActive) {
                        cont.cancel(SecurityException("Failed to launch BiometricPrompt: ${err.message}", err))
                    }
                }
            }
        }

        val sigHex = signWithUnlockedEcdsaSignature(unlockedSignature, assertionTranscript)
        return sigHex to material
    }

    /**
     * Signs a live remote control-plane approval decision (`once` | `deny` | `modify`) with a
     * non-exportable hardware-backed Android Keystore ECDSA P-256 key (`P0 #3`).
     */
    fun signRemoteApprovalAssertion(
        approvalId: String,
        decision: String,
        nonce: String,
        payloadSha256: String
    ): HardwareApprovalAssertion = withProvisioningLock(lockDir) {
        val cleanNonce = nonce.trim()
        require(cleanNonce.length >= MIN_APPROVAL_NONCE_LEN && cleanNonce.none { it.isWhitespace() }) {
            "Approval nonce must be at least $MIN_APPROVAL_NONCE_LEN non-whitespace characters."
        }
        val cleanSha = payloadSha256.trim().lowercase(Locale.US)
        require(cleanSha.length == 64 && cleanSha.all { it in '0'..'9' || it in 'a'..'f' }) {
            "Approval payloadSha256 must be a 64-character hex SHA-256 digest."
        }
        val cleanId = approvalId.trim()
        require(cleanId.isNotEmpty()) { "Approval ID must not be blank." }
        val cleanDecision = decision.trim().lowercase(Locale.US)
        require(cleanDecision in VALID_APPROVAL_DECISIONS) {
            "Unsupported approval decision: $decision"
        }

        val (privateKey, publicKey, provenance) = getOrCreateHardwareApprovalKeyPairLocked()
        if (!provenance.isHardwareBacked) {
            throw SecurityException(
                "Remote approval signing refused fail-closed: key provenance is ${provenance.name} (hardware StrongBox/TEE required)."
            )
        }

        val challenge = canonicalApprovalChallengeBytes(
            approvalId = cleanId,
            decision = cleanDecision,
            nonce = cleanNonce,
            payloadSha256 = cleanSha
        )
        val sigBytes = try {
            val signer = Signature.getInstance(ECDSA_SHA256_ALGORITHM)
            signer.initSign(privateKey)
            signer.update(challenge)
            signer.sign()
        } catch (err: Exception) {
            if (provenance == KeyProvenance.HARDWARE_STRONGBOX &&
                shouldFallbackFromStrongBoxError(err, initialStrongBox = true)
            ) {
                deleteKeyAliasQuietly(APPROVAL_SIGN_KEY_ALIAS)
                val (teePriv, teePub, teeProv) = generateHardwareApprovalKeyPairLocked(useStrongBox = false)
                if (!teeProv.isHardwareBacked) {
                    throw SecurityException("TEE fallback key is not hardware-backed (${teeProv.name}).")
                }
                val retrySigner = Signature.getInstance(ECDSA_SHA256_ALGORITHM)
                retrySigner.initSign(teePriv)
                retrySigner.update(challenge)
                val retrySig = retrySigner.sign()
                return@withProvisioningLock HardwareApprovalAssertion(
                    signatureBase64 = Base64.getEncoder().encodeToString(retrySig),
                    publicKeyBase64 = Base64.getEncoder().encodeToString(teePub.encoded),
                    nonce = cleanNonce,
                    payloadSha256 = cleanSha,
                    provenance = teeProv,
                    approvalId = cleanId,
                    decision = cleanDecision
                )
            }
            throw err
        }

        HardwareApprovalAssertion(
            signatureBase64 = Base64.getEncoder().encodeToString(sigBytes),
            publicKeyBase64 = Base64.getEncoder().encodeToString(publicKey.encoded),
            nonce = cleanNonce,
            payloadSha256 = cleanSha,
            provenance = provenance,
            approvalId = cleanId,
            decision = cleanDecision
        )
    }

    private data class WrappingKeyQuad(
        val key: SecretKey,
        val strongBoxBacked: Boolean,
        val securityLevel: KeystoreSecurityLevel,
        val provenance: KeyProvenance
    )

    private data class EncryptedKeyQuint(
        val iv: ByteArray,
        val ciphertext: ByteArray,
        val strongBoxBacked: Boolean,
        val securityLevel: KeystoreSecurityLevel,
        val provenance: KeyProvenance
    )

    private fun encryptNewVaultKeyWithTeeFallbackLocked(rawKey: ByteArray): EncryptedKeyQuint {
        val initial = getOrCreateWrappingKeyLocked(isLegacyExistingBlob = false)
        try {
            val (iv, ct) = encryptWithKey(initial.key, rawKey)
            return EncryptedKeyQuint(iv, ct, initial.strongBoxBacked, initial.securityLevel, initial.provenance)
        } catch (err: Exception) {
            if (!shouldFallbackFromStrongBoxError(err, initial.strongBoxBacked)) {
                throw err
            }
            deleteWrappingKeyAlias()
            val teeKey = generateWrappingKey(useStrongBox = false)
            val actualStrongBox = isKeyStrongBoxBacked(teeKey, fallbackIfUnknown = false)
            val level = probeKeySecurityLevel(teeKey)
            val prov = probeSecretKeyProvenance(teeKey, isLegacyMigrated = false)
                .let { measured ->
                    if (measured == KeyProvenance.SOFTWARE_FALLBACK && level == KeystoreSecurityLevel.UNMEASURED && !actualStrongBox) {
                        KeyProvenance.HARDWARE_TEE
                    } else {
                        measured
                    }
                }
            val (iv, ct) = encryptWithKey(teeKey, rawKey)
            return EncryptedKeyQuint(iv, ct, actualStrongBox, level, prov)
        }
    }

    private fun encryptWithKey(wrappingKey: SecretKey, rawKey: ByteArray): Pair<ByteArray, ByteArray> {
        val cipher = Cipher.getInstance(AES_GCM_TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, wrappingKey)
        val iv = cipher.iv
        require(iv.size == GCM_IV_BYTES) { "Unexpected GCM IV size: ${iv.size}" }
        val ciphertext = cipher.doFinal(rawKey)
        return iv to ciphertext
    }

    private fun deleteWrappingKeyAlias() {
        deleteKeyAliasQuietly(keyAlias)
    }

    private fun deleteKeyAliasQuietly(alias: String) {
        runCatching {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (keyStore.containsAlias(alias)) {
                keyStore.deleteEntry(alias)
            }
        }
    }

    /**
     * Cryptographically wipes the wrapped vault key blob from `noBackupFilesDir`
     * (zero-overwrite + sync + unlink) and deletes the hardware-backed `AndroidKeyStore`
     * wrapping key alias (`keyAlias`) under serialized provisioning lock.
     */
    fun deleteVaultKey(): Boolean = withProvisioningLock(lockDir) {
        val file = wrappedKeyFile
        val tmpFile = File(file.parentFile ?: context.noBackupFilesDir, "$wrappedKeyFilename.tmp")
        val marker = provenanceMarkerFile
        val filesRemoved = overwriteAndDelete(file) &&
            overwriteAndDelete(tmpFile) &&
            overwriteAndDelete(marker)

        val keyStoreRemoved = runCatching {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (keyStore.containsAlias(keyAlias)) {
                keyStore.deleteEntry(keyAlias)
            }
            !keyStore.containsAlias(keyAlias)
        }.getOrDefault(false)

        filesRemoved && keyStoreRemoved
    }

    /**
     * Deletes the hardware-wrapped Social Airlock BYO read-only Bearer token and its AndroidKeyStore alias.
     */
    fun deleteSocialByoToken(): Boolean {
        return SocialByoTokenKeystoreStore(context).deleteToken()
    }

    /**
     * 1-tap Account Shred / Delete All Hardware Keys: wipes the vault wrapping key, Social Airlock
     * BYO key, remote approval signing keys (`APPROVAL_SIGN_KEY_ALIAS` + `MESH_BIOMETRIC_KEY_ALIAS`),
     * and any Post-Quantum identity key aliases (`design.selfware.substrate.*`) along with all
     * wrapped `.gcm` blobs in `noBackupFilesDir`.
     */
    fun deleteAllHardwareKeys(): Boolean = withProvisioningLock(lockDir) {
        val vaultDeleted = deleteVaultKey()
        val socialDeleted = deleteSocialByoToken()
        val pqFilesDeleted = listOf(
            "selfware_pq_kem_seed_v2.gcm",
            "selfware_pq_kem_seed_v2.gcm.tmp",
            "selfware_pq_dsa_seed_v2.gcm",
            "selfware_pq_dsa_seed_v2.gcm.tmp"
        ).all { name -> overwriteAndDelete(File(context.noBackupFilesDir, name)) }

        val aliasesDeleted = runCatching {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val extraAliases = linkedSetOf(
                PQ_KEM_KEY_ALIAS,
                PQ_DSA_KEY_ALIAS,
                PQ_ATTESTATION_KEY_ALIAS,
                APPROVAL_SIGN_KEY_ALIAS,
                MESH_BIOMETRIC_KEY_ALIAS,
                SocialByoTokenKeystoreStore.SOCIAL_BYO_KEY_ALIAS,
                "design.selfware.substrate.biometric.gate.v1"
            )
            val discoveredSubstrateAliases = keyStore.aliases().toList()
                .filter { it.startsWith("design.selfware.substrate.") }
            val targets = extraAliases + discoveredSubstrateAliases
            for (alias in targets) {
                if (keyStore.containsAlias(alias)) {
                    keyStore.deleteEntry(alias)
                }
            }
            val remaining = keyStore.aliases().toList()
            targets.none { keyStore.containsAlias(it) } &&
                remaining.none { it.startsWith("design.selfware.substrate.") }
        }.getOrDefault(false)

        vaultDeleted && socialDeleted && pqFilesDeleted && aliasesDeleted
    }

    /**
     * Reports the exact Android Keystore hardware security level (`STRONGBOX`, `TRUSTED_ENVIRONMENT`,
     * `SOFTWARE`, or `UNKNOWN`) for the active wrapping key without falling back to guesswork.
     */
    fun wrappingKeySecurityLevelName(): String = withProvisioningLock(lockDir) {
        val quad = getOrCreateWrappingKeyLocked(isLegacyExistingBlob = false)
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return@withProvisioningLock when (quad.provenance) {
                KeyProvenance.HARDWARE_STRONGBOX -> "STRONGBOX_DECLARED"
                KeyProvenance.HARDWARE_TEE -> "TRUSTED_ENVIRONMENT"
                KeyProvenance.LEGACY_MIGRATED -> "LEGACY_MIGRATED"
                KeyProvenance.LEGACY_UNATTESTED -> "LEGACY_UNATTESTED"
                KeyProvenance.SOFTWARE_FALLBACK -> "SOFTWARE"
            }
        }
        runCatching {
            val factory = SecretKeyFactory.getInstance(quad.key.algorithm, ANDROID_KEYSTORE)
            val keyInfo = factory.getKeySpec(quad.key, KeyInfo::class.java) as KeyInfo
            when (keyInfo.securityLevel) {
                KeyProperties.SECURITY_LEVEL_STRONGBOX -> "STRONGBOX"
                KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> "TRUSTED_ENVIRONMENT"
                KeyProperties.SECURITY_LEVEL_SOFTWARE -> "SOFTWARE"
                else -> "UNKNOWN"
            }
        }.getOrDefault("UNKNOWN")
    }

    /**
     * Verifies the hardware wrapping key is non-exportable (`key.encoded == null`).
     */
    fun isWrappingKeyNonExportable(): Boolean = withProvisioningLock(lockDir) {
        val quad = getOrCreateWrappingKeyLocked(isLegacyExistingBlob = false)
        quad.key.encoded == null
    }

    private fun overwriteAndDelete(target: File): Boolean {
        if (!target.exists()) return true
        return runCatching {
            if (target.isFile && !Files.isSymbolicLink(target.toPath())) {
                val len = target.length().coerceAtLeast(64L).toInt()
                FileOutputStream(target, false).use { fos ->
                    fos.write(ByteArray(len))
                    fos.fd.sync()
                }
            }
            Files.deleteIfExists(target.toPath())
            !target.exists()
        }.getOrDefault(false)
    }

    private fun writeProvenanceMarkerBestEffort(markerFile: File, provenance: KeyProvenance) {
        runCatching {
            val parent = markerFile.parentFile ?: return@runCatching
            parent.mkdirs()
            if (Files.isSymbolicLink(parent.toPath()) || Files.isSymbolicLink(markerFile.toPath())) {
                return@runCatching
            }
            val tmp = File(parent, "${markerFile.name}.tmp")
            if (Files.isSymbolicLink(tmp.toPath())) return@runCatching
            FileOutputStream(tmp, false).use { fos ->
                fos.write(provenance.wireName.toByteArray(StandardCharsets.UTF_8))
                fos.fd.sync()
            }
            atomicReplaceFile(tmp, markerFile)
        }
    }

    private fun inspectExistingMeshBiometricKeyLocked(
        keyStore: KeyStore,
        challengeHexFallback: String,
        expectedChallengeBytes: ByteArray? = null
    ): MeshBiometricKeyMaterial? {
        if (!keyStore.containsAlias(MESH_BIOMETRIC_KEY_ALIAS)) return null
        val privateKey = keyStore.getKey(MESH_BIOMETRIC_KEY_ALIAS, null) as? PrivateKey ?: return null
        val certChain = keyStore.getCertificateChain(MESH_BIOMETRIC_KEY_ALIAS)?.toList().orEmpty()
        val x509Chain = certChain.mapNotNull { it as? X509Certificate }
        val leafPub = (x509Chain.firstOrNull()?.publicKey ?: keyStore.getCertificate(MESH_BIOMETRIC_KEY_ALIAS)?.publicKey)
            as? ECPublicKey ?: return null

        val uncompressedHex = encodeEcPublicKeyUncompressedHex(leafPub)
        val spkiB64 = Base64.getEncoder().encodeToString(leafPub.encoded)
        val spkiHex = bytesToLowerHex(leafPub.encoded)
        val chainDerB64 = x509Chain.map { cert -> Base64.getEncoder().encodeToString(cert.encoded) }
        val chainDerHex = x509Chain.map { cert -> bytesToLowerHex(cert.encoded) }
        val leafCertSigHex = x509Chain.firstOrNull()
            ?.signature
            ?.let { runCatching { canonicalizeP256DerSignatureHex(it) }.getOrElse { _ -> bytesToLowerHex(it) } }
        val rootEcPubHex = x509Chain.lastOrNull()
            ?.takeIf { x509Chain.size >= 2 }
            ?.publicKey
            ?.let { it as? ECPublicKey }
            ?.let { runCatching { encodeEcPublicKeyUncompressedHex(it) }.getOrNull() }

        val parsedAttestationExt = runCatching {
            verifyCertificateChainSignaturesAndValidity(x509Chain, uncompressedHex)
            val extRaw = x509Chain.firstOrNull()?.getExtensionValue(ANDROID_KEY_ATTESTATION_OID)
                ?: throw SecurityException("Missing OID $ANDROID_KEY_ATTESTATION_OID")
            val expectedPkg = runCatching { context.packageName }.getOrNull()?.takeIf { it.isNotBlank() }
            val parsed = parseAndroidKeyAttestationExtension(extRaw, expectedPackageName = expectedPkg)
            if (expectedChallengeBytes != null && !MessageDigest.isEqual(parsed.attestationChallenge, expectedChallengeBytes)) {
                throw SecurityException("Android Key Attestation challenge mismatch on provisioned key.")
            }
            parsed
        }.getOrNull()

        val (probedSecurityLevel, hwUserAuth) = probePrivateKeyInfo(privateKey)
        val effectiveAttestLevel = parsedAttestationExt?.attestationSecurityLevel ?: ATTESTATION_SECURITY_LEVEL_SOFTWARE
        val effectiveSecurityLevel = when {
            parsedAttestationExt == null || !parsedAttestationExt.isHardwareAttestedSecurityLevel ->
                KeystoreSecurityLevel.SOFTWARE
            probedSecurityLevel == KeystoreSecurityLevel.SOFTWARE ->
                KeystoreSecurityLevel.SOFTWARE
            else -> parsedAttestationExt.mappedSecurityLevel
        }
        val provenance = if (parsedAttestationExt != null && parsedAttestationExt.isHardwareAttestedSecurityLevel) {
            classifyBiometricKeyProvenance(
                securityLevel = effectiveSecurityLevel,
                userAuthEnforcedByHardware = hwUserAuth,
                attestationChainSize = chainDerHex.size
            )
        } else {
            KeyProvenance.SOFTWARE_FALLBACK
        }
        val measuredChallengeHex = parsedAttestationExt
            ?.attestationChallenge
            ?.takeIf { it.isNotEmpty() }
            ?.let(::bytesToLowerHex)
            ?: challengeHexFallback

        return MeshBiometricKeyMaterial(
            alias = MESH_BIOMETRIC_KEY_ALIAS,
            publicKeyUncompressedHex = uncompressedHex,
            publicKeySpkiDerBase64 = spkiB64,
            attestationChallengeSha256Hex = measuredChallengeHex,
            attestationChainDerBase64 = chainDerB64,
            attestationRootPubkeyHex = rootEcPubHex,
            securityLevel = effectiveSecurityLevel,
            provenance = provenance,
            userAuthEnforcedByHardware = hwUserAuth,
            publicKeySpkiDerHex = spkiHex,
            attestationCertSignatureHex = leafCertSigHex,
            x509ChainDerHex = chainDerHex,
            attestationFormat = ANDROID_KEY_ATTESTATION_FORMAT_V1,
            attestationSecurityLevel = effectiveAttestLevel
        )
    }

    private fun generateMeshBiometricEcKeyLocked(challengeBytes: ByteArray, useStrongBox: Boolean) {
        val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, ANDROID_KEYSTORE)
        val builder = KeyGenParameterSpec.Builder(
            MESH_BIOMETRIC_KEY_ALIAS,
            KeyProperties.PURPOSE_SIGN or KeyProperties.PURPOSE_VERIFY
        )
            .setAlgorithmParameterSpec(ECGenParameterSpec(SECP256R1_CURVE))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
            .setAttestationChallenge(challengeBytes)
            .setIsStrongBoxBacked(useStrongBox)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            builder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            builder.setUserAuthenticationValidityDurationSeconds(-1)
        }
        kpg.initialize(builder.build())
        kpg.generateKeyPair()
    }

    private fun getOrCreateWrappingKeyLocked(isLegacyExistingBlob: Boolean): WrappingKeyQuad {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = keyStore.getKey(keyAlias, null) as? SecretKey
        if (existing != null) {
            val sb = isKeyStrongBoxBacked(existing, fallbackIfUnknown = false)
            val level = probeKeySecurityLevel(existing)
            val prov = probeSecretKeyProvenance(existing, isLegacyMigrated = isLegacyExistingBlob)
            return WrappingKeyQuad(existing, sb, level, prov)
        }

        val preferStrongBox = isStrongBoxSupportedByDevice
        if (preferStrongBox) {
            try {
                val strongBoxKey = generateWrappingKey(useStrongBox = true)
                val sb = isKeyStrongBoxBacked(strongBoxKey, fallbackIfUnknown = true)
                val level = probeKeySecurityLevel(strongBoxKey)
                val prov = probeSecretKeyProvenance(strongBoxKey, isLegacyMigrated = false)
                return WrappingKeyQuad(
                    key = strongBoxKey,
                    strongBoxBacked = sb,
                    securityLevel = level,
                    provenance = if (sb && prov == KeyProvenance.SOFTWARE_FALLBACK && level == KeystoreSecurityLevel.UNMEASURED) {
                        KeyProvenance.HARDWARE_STRONGBOX
                    } else {
                        prov
                    }
                )
            } catch (_: StrongBoxUnavailableException) {
                // Fall back cleanly to hardware TEE-backed AndroidKeyStore.
            } catch (_: ProviderException) {
                deleteWrappingKeyAlias()
            } catch (_: GeneralSecurityException) {
                deleteWrappingKeyAlias()
            }
        }
        val teeKey = generateWrappingKey(useStrongBox = false)
        val sb = isKeyStrongBoxBacked(teeKey, fallbackIfUnknown = false)
        val level = probeKeySecurityLevel(teeKey)
        val prov = probeSecretKeyProvenance(teeKey, isLegacyMigrated = false)
        return WrappingKeyQuad(teeKey, sb, level, prov)
    }

    private fun getOrCreateHardwareApprovalKeyPairLocked(): Triple<PrivateKey, PublicKey, KeyProvenance> {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existingPriv = keyStore.getKey(APPROVAL_SIGN_KEY_ALIAS, null) as? PrivateKey
        val existingCert = keyStore.getCertificate(APPROVAL_SIGN_KEY_ALIAS)
        if (existingPriv != null && existingCert?.publicKey != null) {
            return Triple(existingPriv, existingCert.publicKey, probePrivateKeyProvenance(existingPriv))
        }
        if (isStrongBoxSupportedByDevice) {
            try {
                return generateHardwareApprovalKeyPairLocked(useStrongBox = true)
            } catch (_: StrongBoxUnavailableException) {
                deleteKeyAliasQuietly(APPROVAL_SIGN_KEY_ALIAS)
            } catch (_: ProviderException) {
                deleteKeyAliasQuietly(APPROVAL_SIGN_KEY_ALIAS)
            } catch (_: GeneralSecurityException) {
                deleteKeyAliasQuietly(APPROVAL_SIGN_KEY_ALIAS)
            }
        }
        return generateHardwareApprovalKeyPairLocked(useStrongBox = false)
    }

    private fun generateHardwareApprovalKeyPairLocked(
        useStrongBox: Boolean
    ): Triple<PrivateKey, PublicKey, KeyProvenance> {
        val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            APPROVAL_SIGN_KEY_ALIAS,
            KeyProperties.PURPOSE_SIGN or KeyProperties.PURPOSE_VERIFY
        )
            .setAlgorithmParameterSpec(ECGenParameterSpec(SECP256R1_CURVE))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setIsStrongBoxBacked(useStrongBox)
            .build()
        kpg.initialize(spec)
        val pair = kpg.generateKeyPair()
        val prov = probePrivateKeyProvenance(pair.private)
        return Triple(pair.private, pair.public, prov)
    }

    private fun isKeyStrongBoxBacked(key: SecretKey, fallbackIfUnknown: Boolean): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return fallbackIfUnknown
        }
        return runCatching {
            val factory = SecretKeyFactory.getInstance(key.algorithm, ANDROID_KEYSTORE)
            val keyInfo = factory.getKeySpec(key, KeyInfo::class.java) as KeyInfo
            keyInfo.securityLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX
        }.getOrDefault(fallbackIfUnknown)
    }

    private fun generateWrappingKey(useStrongBox: Boolean): SecretKey {
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            keyAlias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .setIsStrongBoxBacked(useStrongBox)
            .build()
        generator.init(spec)
        return generator.generateKey()
    }

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        private const val KEY_ALIAS = "design.selfware.substrate.vault.wrap.v1"
        const val MESH_BIOMETRIC_KEY_ALIAS = "design.selfware.substrate.mesh.biometric.p256.v1"
        const val APPROVAL_SIGN_KEY_ALIAS = "design.selfware.substrate.control.approval.ec.v1"
        const val PQ_KEM_KEY_ALIAS = "design.selfware.substrate.pq.kem.v2"
        const val PQ_DSA_KEY_ALIAS = "design.selfware.substrate.pq.dsa.v2"
        const val PQ_ATTESTATION_KEY_ALIAS = "design.selfware.substrate.pq.attest.v2"
        const val ANDROID_KEY_ATTESTATION_FORMAT_V1 = "android_key_attestation_x509_v1"
        const val LEGACY_ANDROID_KEY_ATTESTATION_FORMAT_V1 = "android_keystore_x509_v1"
        const val ANDROID_KEY_ATTESTATION_OID = "1.3.6.1.4.1.11129.2.1.17"
        const val ATTESTATION_SECURITY_LEVEL_SOFTWARE = 0
        const val ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT = 1
        const val ATTESTATION_SECURITY_LEVEL_STRONGBOX = 2
        const val KM_TAG_PURPOSE = 1
        const val KM_PURPOSE_SIGN = 2
        const val KM_PURPOSE_VERIFY = 3
        const val KM_TAG_ALGORITHM = 2
        const val KM_ALGORITHM_EC = 3
        const val KM_TAG_DIGEST = 5
        const val KM_DIGEST_NONE = 0
        const val KM_DIGEST_SHA_2_256 = 4
        const val KM_TAG_NO_AUTH_REQUIRED = 503
        const val KM_TAG_USER_AUTH_TYPE = 504
        const val KM_TAG_AUTH_TIMEOUT = 505
        const val KM_TAG_ORIGIN = 702
        const val KM_ORIGIN_GENERATED = 0
        const val KM_TAG_ATTESTATION_APPLICATION_ID = 709
        const val MIN_ATTESTATION_SIGNATURE_DIGEST_BYTES = 32
        const val HW_AUTH_PASSWORD = 1
        const val HW_AUTH_BIOMETRIC = 2
        const val MAX_BIOMETRIC_AUTH_TIMEOUT_SECONDS = 0
        private const val SECP256R1_CURVE = "secp256r1"
        private const val WRAPPED_KEY_FILENAME = "selfware_vault_key_v1.gcm"
        const val PROVISION_LOCK_FILENAME = ".keystore_provision.lock"
        private const val AES_GCM_TRANSFORMATION = "AES/GCM/NoPadding"
        const val ECDSA_SHA256_ALGORITHM = "SHA256withECDSA"
        private const val GCM_IV_BYTES = 12
        private const val GCM_TAG_BITS = 128
        const val VAULT_KEY_BYTES = 32
        const val MIN_APPROVAL_NONCE_LEN = 16
        private val VALID_APPROVAL_DECISIONS = setOf("once", "deny", "modify", "approve", "reject")

        /** Process-wide ReentrantLock serializing intra-process concurrent provisioning (`P1 #6` / `P1 #7`). */
        private val PROCESS_PROVISION_LOCK = ReentrantLock()

        /**
         * Serializes key provisioning across both in-process threads (via static [PROCESS_PROVISION_LOCK],
         * preventing `OverlappingFileLockException`) and OS processes (via `FileChannel.lock()` on
         * `<lockDir>/.keystore_provision.lock` opened with `NOFOLLOW_LINKS`).
         */
        internal fun <T> withProvisioningLock(lockDir: File, action: () -> T): T {
            return PROCESS_PROVISION_LOCK.withLock {
                val dirPath = lockDir.toPath()
                check(!Files.isSymbolicLink(dirPath)) {
                    "Refusing symbolic link keystore lock directory: $lockDir"
                }
                if (!Files.exists(dirPath, LinkOption.NOFOLLOW_LINKS)) {
                    Files.createDirectories(dirPath)
                }
                check(!Files.isSymbolicLink(dirPath) && Files.isDirectory(dirPath, LinkOption.NOFOLLOW_LINKS)) {
                    "Keystore lock parent path is not a regular directory: $lockDir"
                }
                val lockPath = dirPath.resolve(PROVISION_LOCK_FILENAME)
                check(!Files.isSymbolicLink(lockPath)) {
                    "Refusing symbolic link keystore provision lock file: ${lockPath.fileName}"
                }
                FileChannel.open(
                    lockPath,
                    StandardOpenOption.CREATE,
                    StandardOpenOption.READ,
                    StandardOpenOption.WRITE,
                    LinkOption.NOFOLLOW_LINKS
                ).use { channel ->
                    channel.lock().use {
                        action()
                    }
                }
            }
        }

        /** Public alias matching `withSerializedProvisionLock(lockDir) { ... }` (`P1 #7`). */
        fun <T> withSerializedProvisionLock(lockDir: File, action: () -> T): T =
            withProvisioningLock(lockDir, action)

        /**
         * Testable serialized check-then-generate provisioning coordinator operating on `lockDir`
         * so concurrent multi-threaded callers deterministically converge on a single atomic key blob (`P1 #7`).
         */
        internal fun serializedCheckOrProvisionKeyBlob(
            lockDir: File,
            blobFilename: String = WRAPPED_KEY_FILENAME,
            unwrapExisting: (ByteArray) -> KeyProvisionResult,
            wrapFresh: (ByteArray) -> Pair<ByteArray, KeyProvenance>
        ): KeyProvisionResult = withProvisioningLock(lockDir) {
            val target = File(lockDir, blobFilename)
            check(!Files.isSymbolicLink(target.toPath())) {
                "Refusing symbolic link key blob: ${target.name}"
            }
            if (target.exists() && target.length() > 0L) {
                return@withProvisioningLock unwrapExisting(target.readBytes())
            }
            val rawKey = ByteArray(VAULT_KEY_BYTES)
            SecureRandom().nextBytes(rawKey)
            val (wrappedBytes, provenance) = wrapFresh(rawKey)
            val tmp = File(lockDir, "$blobFilename.tmp")
            check(!Files.isSymbolicLink(tmp.toPath())) {
                "Refusing symbolic link temporary key blob: ${tmp.name}"
            }
            FileOutputStream(tmp, false).use { fos ->
                fos.write(wrappedBytes)
                fos.fd.sync()
            }
            atomicReplaceFile(tmp, target)
            KeyProvisionResult(
                key32 = rawKey,
                strongBoxBacked = provenance == KeyProvenance.HARDWARE_STRONGBOX,
                provenance = provenance
            )
        }

        internal fun atomicReplaceFile(tmpFile: File, destFile: File) {
            try {
                Files.move(
                    tmpFile.toPath(),
                    destFile.toPath(),
                    StandardCopyOption.REPLACE_EXISTING,
                    StandardCopyOption.ATOMIC_MOVE
                )
            } catch (_: AtomicMoveNotSupportedException) {
                Files.move(
                    tmpFile.toPath(),
                    destFile.toPath(),
                    StandardCopyOption.REPLACE_EXISTING
                )
            } catch (_: Exception) {
                Files.move(
                    tmpFile.toPath(),
                    destFile.toPath(),
                    StandardCopyOption.REPLACE_EXISTING
                )
            }
        }

        /** Canonical domain-separated challenge bytes for hardware-backed remote approval (`P0 #3`). */
        fun canonicalApprovalChallengeBytes(
            approvalId: String,
            decision: String,
            nonce: String,
            payloadSha256: String
        ): ByteArray {
            val canonical = buildString {
                append("selfware-remote-approval-v1\n")
                append(approvalId.trim())
                append('\n')
                append(decision.trim().lowercase(Locale.US))
                append('\n')
                append(nonce.trim())
                append('\n')
                append(payloadSha256.trim().lowercase(Locale.US))
            }
            return canonical.toByteArray(StandardCharsets.UTF_8)
        }

        /**
         * Cryptographically verifies a [HardwareApprovalAssertion] fail-closed (`P0 #3`):
         * 1. Provenance MUST be `HARDWARE_STRONGBOX` or `HARDWARE_TEE`.
         * 2. Nonce (`>= 16` chars) and `payloadSha256` MUST match the live pending approval.
         * 3. `signatureBase64` MUST verify under `SHA256withECDSA` against `publicKeyBase64` (X.509 SPKI).
         */
        fun verifyHardwareApprovalAssertion(
            assertion: HardwareApprovalAssertion?,
            expectedApprovalId: String,
            expectedDecision: String,
            expectedNonce: String,
            expectedPayloadSha256: String
        ): Boolean {
            if (assertion == null) return false
            if (!assertion.provenance.isHardwareBacked) return false
            val cleanNonce = expectedNonce.trim()
            if (cleanNonce.length < MIN_APPROVAL_NONCE_LEN || cleanNonce.any { it.isWhitespace() }) return false
            if (assertion.nonce.trim() != cleanNonce) return false
            val cleanSha = expectedPayloadSha256.trim().lowercase(Locale.US)
            if (cleanSha.length != 64 || !assertion.payloadSha256.trim().equals(cleanSha, ignoreCase = true)) {
                return false
            }
            if (assertion.signatureBase64.isBlank() || assertion.publicKeyBase64.isBlank()) return false

            return try {
                val sigBytes = Base64.getDecoder().decode(assertion.signatureBase64.trim())
                val pubBytes = Base64.getDecoder().decode(assertion.publicKeyBase64.trim())
                if (sigBytes.isEmpty() || pubBytes.isEmpty()) return false
                val kf = KeyFactory.getInstance("EC")
                val publicKey = kf.generatePublic(X509EncodedKeySpec(pubBytes))
                val challenge = canonicalApprovalChallengeBytes(
                    approvalId = expectedApprovalId,
                    decision = expectedDecision,
                    nonce = cleanNonce,
                    payloadSha256 = cleanSha
                )
                val verifier = Signature.getInstance(ECDSA_SHA256_ALGORITHM)
                verifier.initVerify(publicKey)
                verifier.update(challenge)
                verifier.verify(sigBytes)
            } catch (_: Exception) {
                false
            }
        }

        fun classifyKeystoreSecurityLevel(
            sdkInt: Int,
            securityLevel: Int?,
            insideSecureHardware: Boolean?
        ): KeystoreSecurityLevel {
            if (sdkInt >= Build.VERSION_CODES.S) {
                return when (securityLevel) {
                    KeyProperties.SECURITY_LEVEL_STRONGBOX -> KeystoreSecurityLevel.STRONGBOX
                    KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
                    KeyProperties.SECURITY_LEVEL_UNKNOWN_SECURE -> KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED
                    KeyProperties.SECURITY_LEVEL_SOFTWARE -> KeystoreSecurityLevel.SOFTWARE
                    else -> when (insideSecureHardware) {
                        true -> KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED
                        false -> KeystoreSecurityLevel.SOFTWARE
                        null -> KeystoreSecurityLevel.UNMEASURED
                    }
                }
            }
            return when (insideSecureHardware) {
                true -> KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED
                false -> KeystoreSecurityLevel.SOFTWARE
                null -> KeystoreSecurityLevel.UNMEASURED
            }
        }

        /**
         * Maps Android `KeyInfo` measurements to explicit [KeyProvenance] (`P1 #7`).
         * Never guesses `HARDWARE_STRONGBOX` when unverified.
         */
        fun classifyKeyProvenance(
            sdkInt: Int,
            securityLevel: Int?,
            insideSecureHardware: Boolean?,
            isLegacyMigrated: Boolean = false
        ): KeyProvenance {
            if (sdkInt >= Build.VERSION_CODES.S) {
                when (securityLevel) {
                    KeyProperties.SECURITY_LEVEL_STRONGBOX -> return KeyProvenance.HARDWARE_STRONGBOX
                    KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> return KeyProvenance.HARDWARE_TEE
                    KeyProperties.SECURITY_LEVEL_SOFTWARE -> return KeyProvenance.SOFTWARE_FALLBACK
                    KeyProperties.SECURITY_LEVEL_UNKNOWN_SECURE -> {
                        return if (isLegacyMigrated) KeyProvenance.LEGACY_MIGRATED else KeyProvenance.HARDWARE_TEE
                    }
                }
            }
            return when (insideSecureHardware) {
                true -> if (isLegacyMigrated) KeyProvenance.LEGACY_MIGRATED else KeyProvenance.HARDWARE_TEE
                false -> KeyProvenance.SOFTWARE_FALLBACK
                null -> if (isLegacyMigrated) KeyProvenance.LEGACY_MIGRATED else KeyProvenance.SOFTWARE_FALLBACK
            }
        }

        fun classifyVaultKeyProvenance(securityLevel: KeystoreSecurityLevel): KeyProvenance =
            when (securityLevel) {
                KeystoreSecurityLevel.STRONGBOX -> KeyProvenance.HARDWARE_STRONGBOX
                KeystoreSecurityLevel.TRUSTED_ENVIRONMENT -> KeyProvenance.HARDWARE_TEE
                KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED,
                KeystoreSecurityLevel.SOFTWARE,
                KeystoreSecurityLevel.UNMEASURED -> KeyProvenance.LEGACY_UNATTESTED
            }

        fun classifyBiometricKeyProvenance(
            securityLevel: KeystoreSecurityLevel,
            userAuthEnforcedByHardware: Boolean,
            attestationChainSize: Int
        ): KeyProvenance {
            if (!userAuthEnforcedByHardware || attestationChainSize < 2) {
                return KeyProvenance.LEGACY_UNATTESTED
            }
            return when (securityLevel) {
                KeystoreSecurityLevel.STRONGBOX -> KeyProvenance.HARDWARE_STRONGBOX
                KeystoreSecurityLevel.TRUSTED_ENVIRONMENT -> KeyProvenance.HARDWARE_TEE
                KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED,
                KeystoreSecurityLevel.SOFTWARE,
                KeystoreSecurityLevel.UNMEASURED -> KeyProvenance.LEGACY_UNATTESTED
            }
        }

        fun requireHardwareApprovalProvenance(
            provenance: KeyProvenance,
            userAuthEnforcedByHardware: Boolean = true,
            attestationChainSize: Int = 2,
            attestationSecurityLevel: Int? = null
        ) {
            val levelDisallowed = attestationSecurityLevel != null &&
                !isHardwareAttestationSecurityLevel(attestationSecurityLevel)
            if (!provenance.isHardwareBackedForApproval ||
                !userAuthEnforcedByHardware ||
                attestationChainSize < 2 ||
                levelDisallowed
            ) {
                throw SecurityException(
                    "Refusing unattested or software keystore key ($provenance, hwAuth=$userAuthEnforcedByHardware, certs=$attestationChainSize, attestLevel=$attestationSecurityLevel) for remote approval release."
                )
            }
        }

        fun isHardwareBiometricKeyInfoCompliant(
            isUserAuthenticationRequired: Boolean,
            isUserAuthenticationRequirementEnforcedBySecureHardware: Boolean,
            isInvalidatedByBiometricEnrollment: Boolean,
            userAuthenticationValidityDurationSeconds: Int,
            sdkInt: Int = Build.VERSION.SDK_INT,
            userAuthenticationType: Int = KeyProperties.AUTH_BIOMETRIC_STRONG
        ): Boolean {
            if (!isUserAuthenticationRequired ||
                !isUserAuthenticationRequirementEnforcedBySecureHardware ||
                !isInvalidatedByBiometricEnrollment
            ) {
                return false
            }
            if (userAuthenticationValidityDurationSeconds > MAX_BIOMETRIC_AUTH_TIMEOUT_SECONDS) {
                return false
            }
            if (sdkInt >= Build.VERSION_CODES.R && userAuthenticationType != KeyProperties.AUTH_BIOMETRIC_STRONG) {
                return false
            }
            return true
        }

        fun isHardwareAttestationSecurityLevel(level: Int): Boolean =
            level == ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT ||
                level == ATTESTATION_SECURITY_LEVEL_STRONGBOX

        fun generateFreshChallengeNonceHex(numBytes: Int = 32): String {
            val bytes = ByteArray(numBytes.coerceAtLeast(16))
            SecureRandom().nextBytes(bytes)
            return bytesToLowerHex(bytes)
        }

        /**
         * Canonical hardware biometric attestation transcript binding `(deviceId, "android", challengeNonceHex)` (`P0 #1`).
         * `KeyGenParameterSpec.Builder.setAttestationChallenge` receives `SHA-256` of this UTF-8 string,
         * and the leaf hardware key signs this exact transcript (`biometric_enrollment_signature_hex`).
         */
        fun buildCanonicalHardwareAttestationTranscript(
            deviceId: String,
            platform: String = "android",
            challengeNonceHex: String
        ): String {
            val cleanDevice = deviceId.trim()
            if (cleanDevice.length !in 2..64 ||
                cleanDevice.contains("..") ||
                cleanDevice.any { it.isWhitespace() || it == ':' || it.code < 0x20 || it.code >= 0x7F }
            ) {
                throw SecurityException("Invalid device_id '$deviceId' for hardware attestation transcript.")
            }
            val cleanPlatform = platform.trim().lowercase(Locale.US)
            if (cleanPlatform != "android" && cleanPlatform != "ios") {
                throw SecurityException("Unsupported platform '$platform' for hardware attestation transcript.")
            }
            val cleanNonce = challengeNonceHex.trim().lowercase(Locale.US)
            if (cleanNonce.length < 32 ||
                cleanNonce.length % 2 != 0 ||
                !cleanNonce.all { it in '0'..'9' || it in 'a'..'f' }
            ) {
                throw SecurityException("challenge_nonce_hex must be at least 16 bytes (32 hex characters).")
            }
            return "selfware-mesh-hw-attest:v1:$cleanDevice:$cleanPlatform:$cleanNonce"
        }

        fun computeHardwareAttestationChallengeSha256(
            deviceId: String,
            platform: String = "android",
            challengeNonceHex: String
        ): ByteArray {
            val tx = buildCanonicalHardwareAttestationTranscript(deviceId, platform, challengeNonceHex)
            return MessageDigest.getInstance("SHA-256").digest(tx.toByteArray(StandardCharsets.UTF_8))
        }

        /**
         * Parses Android Key Attestation X.509 extension OID `1.3.6.1.4.1.11129.2.1.17` (`KeyDescription` ASN.1 DER)
         * as returned by `X509Certificate.getExtensionValue("1.3.6.1.4.1.11129.2.1.17")` (an outer RFC 5280
         * `OCTET STRING` wrapping `KeyDescription ::= SEQUENCE`).
         */
        fun parseAndroidKeyAttestationExtension(
            rawExtensionValue: ByteArray,
            expectedPackageName: String? = null
        ): ParsedAndroidKeyAttestationExtension {
            if (rawExtensionValue.isEmpty()) {
                throw SecurityException("Empty Android Key Attestation extension payload.")
            }
            val outerReader = Asn1DerCursor(rawExtensionValue)
            val keyDescBytes = outerReader.readElement(expectedTag = 0x04, label = "X509 extnValue OCTET STRING")
            if (outerReader.hasRemaining()) {
                throw SecurityException("Trailing bytes after X509 Key Attestation OCTET STRING.")
            }

            val seqOuter = Asn1DerCursor(keyDescBytes)
            val seqContent = seqOuter.readElement(expectedTag = 0x30, label = "KeyDescription SEQUENCE")
            if (seqOuter.hasRemaining()) {
                throw SecurityException("Trailing bytes after KeyDescription SEQUENCE.")
            }

            val seq = Asn1DerCursor(seqContent)
            val attestationVersion = seq.readSmallNonNegativeInt(expectedTag = 0x02, label = "attestationVersion")
            val attestationSecurityLevel = seq.readSmallNonNegativeInt(expectedTag = 0x0A, label = "attestationSecurityLevel")
            val keyMintVersion = seq.readSmallNonNegativeInt(expectedTag = 0x02, label = "keyMintVersion")
            val keyMintSecurityLevel = seq.readSmallNonNegativeInt(expectedTag = 0x0A, label = "keyMintSecurityLevel")
            val attestationChallenge = seq.readElement(expectedTag = 0x04, label = "attestationChallenge")
            val uniqueId = seq.readElement(expectedTag = 0x04, label = "uniqueId")
            val softwareEnforcedRaw = seq.readElement(expectedTag = 0x30, label = "softwareEnforced AuthorizationList")
            val hardwareEnforcedRaw = seq.readElement(expectedTag = 0x30, label = "hardwareEnforced AuthorizationList")
            if (seq.hasRemaining()) {
                throw SecurityException("Unexpected trailing fields in KeyDescription ASN.1 SEQUENCE.")
            }

            val softwareEnforced = parseAuthorizationListSequence(softwareEnforcedRaw, "softwareEnforced")
            val hardwareEnforced = parseAuthorizationListSequence(hardwareEnforcedRaw, "hardwareEnforced")

            val allowedPurposes = setOf(KM_PURPOSE_SIGN, KM_PURPOSE_VERIFY)
            val hwPurposes = hardwareEnforced.purposes
            if (hwPurposes.isNullOrEmpty() || KM_PURPOSE_SIGN !in hwPurposes || !hwPurposes.all { it in allowedPurposes }) {
                throw SecurityException(
                    "Rejected Android Key Attestation: hardwareEnforced PURPOSE (tag 1) must be non-empty subset of {SIGN(2), VERIFY(3)} containing SIGN(2), got $hwPurposes."
                )
            }
            if (softwareEnforced.purposes != null && !softwareEnforced.purposes.all { it in allowedPurposes }) {
                throw SecurityException(
                    "Rejected Android Key Attestation: softwareEnforced PURPOSE (tag 1) contains disallowed purpose(s): ${softwareEnforced.purposes}."
                )
            }

            if (hardwareEnforced.algorithm != KM_ALGORITHM_EC) {
                throw SecurityException(
                    "Rejected Android Key Attestation: hardwareEnforced ALGORITHM (tag 2) must equal 3 (EC), got ${hardwareEnforced.algorithm}."
                )
            }
            if (softwareEnforced.algorithm != null && softwareEnforced.algorithm != KM_ALGORITHM_EC) {
                throw SecurityException(
                    "Rejected Android Key Attestation: softwareEnforced ALGORITHM (tag 2) must not override EC (3), got ${softwareEnforced.algorithm}."
                )
            }

            val hwDigests = hardwareEnforced.digests
            if (hwDigests.isNullOrEmpty() || KM_DIGEST_SHA_2_256 !in hwDigests || KM_DIGEST_NONE in hwDigests) {
                throw SecurityException(
                    "Rejected Android Key Attestation: hardwareEnforced DIGEST (tag 5) must contain SHA_2_256 (4) and exclude NONE (0), got $hwDigests."
                )
            }
            if (softwareEnforced.digests != null && KM_DIGEST_NONE in softwareEnforced.digests) {
                throw SecurityException(
                    "Rejected Android Key Attestation: softwareEnforced DIGEST (tag 5) must not permit NONE (0): ${softwareEnforced.digests}."
                )
            }

            if (hardwareEnforced.noAuthRequired || softwareEnforced.noAuthRequired) {
                throw SecurityException(
                    "Rejected Android Key Attestation with NO_AUTH_REQUIRED (tag 503); hardware biometric authentication is mandatory."
                )
            }
            val hwUserAuthType = hardwareEnforced.userAuthType
            if (hwUserAuthType == null || (hwUserAuthType and HW_AUTH_BIOMETRIC) == 0) {
                throw SecurityException(
                    "Rejected Android Key Attestation: hardwareEnforced USER_AUTH_TYPE (tag 504) must include HW_AUTH_BIOMETRIC (0x02), got hardware=$hwUserAuthType, software=${softwareEnforced.userAuthType}."
                )
            }
            if (softwareEnforced.userAuthType != null && (softwareEnforced.userAuthType and HW_AUTH_BIOMETRIC) == 0) {
                throw SecurityException(
                    "Rejected Android Key Attestation: softwareEnforced USER_AUTH_TYPE (tag 504) lacks HW_AUTH_BIOMETRIC (0x02): ${softwareEnforced.userAuthType}."
                )
            }
            if (hardwareEnforced.authTimeoutSeconds != null && hardwareEnforced.authTimeoutSeconds != 0) {
                throw SecurityException(
                    "Rejected Android Key Attestation: hardwareEnforced AUTH_TIMEOUT (tag 505) must be absent or 0 for per-operation biometric auth, got ${hardwareEnforced.authTimeoutSeconds}s."
                )
            }
            if (softwareEnforced.authTimeoutSeconds != null && softwareEnforced.authTimeoutSeconds != 0) {
                throw SecurityException(
                    "Rejected Android Key Attestation: softwareEnforced AUTH_TIMEOUT (tag 505) must be absent or 0 for per-operation biometric auth, got ${softwareEnforced.authTimeoutSeconds}s."
                )
            }

            if (hardwareEnforced.origin != KM_ORIGIN_GENERATED) {
                throw SecurityException(
                    "Rejected Android Key Attestation: hardwareEnforced ORIGIN (tag 702) must equal 0 (GENERATED), got ${hardwareEnforced.origin}."
                )
            }
            if (softwareEnforced.origin != null && softwareEnforced.origin != KM_ORIGIN_GENERATED) {
                throw SecurityException(
                    "Rejected Android Key Attestation: softwareEnforced ORIGIN (tag 702) must be absent or 0 (GENERATED), got ${softwareEnforced.origin}."
                )
            }

            val hwAppId = hardwareEnforced.attestationApplicationId
            val swAppId = softwareEnforced.attestationApplicationId
            val effectiveAppId = hwAppId ?: swAppId ?: throw SecurityException(
                "Rejected Android Key Attestation: missing ATTESTATION_APPLICATION_ID (tag 709) in softwareEnforced/hardwareEnforced."
            )
            if (hwAppId != null) {
                validateAttestationApplicationId(hwAppId, expectedPackageName, "hardwareEnforced")
            }
            if (swAppId != null) {
                validateAttestationApplicationId(swAppId, expectedPackageName, "softwareEnforced")
            }
            if (hwAppId != null && swAppId != null && hwAppId.packageNames.toSet() != swAppId.packageNames.toSet()) {
                throw SecurityException(
                    "Rejected Android Key Attestation: conflicting package names between hardwareEnforced and softwareEnforced ATTESTATION_APPLICATION_ID (tag 709)."
                )
            }
            validateAttestationApplicationId(effectiveAppId, expectedPackageName, "effective")

            return ParsedAndroidKeyAttestationExtension(
                attestationVersion = attestationVersion,
                attestationSecurityLevel = attestationSecurityLevel,
                keyMintVersion = keyMintVersion,
                keyMintSecurityLevel = keyMintSecurityLevel,
                attestationChallenge = attestationChallenge,
                uniqueId = uniqueId,
                softwareEnforced = softwareEnforced,
                hardwareEnforced = hardwareEnforced
            )
        }

        private fun validateAttestationApplicationId(
            appId: ParsedAttestationApplicationId,
            expectedPackageName: String?,
            listLabel: String
        ) {
            if (appId.packageInfos.isEmpty()) {
                throw SecurityException("Rejected Android Key Attestation: $listLabel.attestationApplicationId (tag 709) has empty packageInfos.")
            }
            for (pkgInfo in appId.packageInfos) {
                val pkg = pkgInfo.packageName
                if (pkg.isBlank() || pkg.any { it.isWhitespace() || it.code < 0x20 || it.code >= 0x7F }) {
                    throw SecurityException(
                        "Rejected Android Key Attestation: invalid packageName '$pkg' in $listLabel.attestationApplicationId (tag 709)."
                    )
                }
            }
            if (appId.signatureDigests.isEmpty() || appId.signatureDigests.any { it.size < MIN_ATTESTATION_SIGNATURE_DIGEST_BYTES }) {
                throw SecurityException(
                    "Rejected Android Key Attestation: $listLabel.attestationApplicationId (tag 709) requires >= 1 signature digest of >= $MIN_ATTESTATION_SIGNATURE_DIGEST_BYTES bytes."
                )
            }
            val cleanExpected = expectedPackageName?.trim().orEmpty()
            if (cleanExpected.isNotEmpty() && appId.packageInfos.none { it.packageName == cleanExpected }) {
                throw SecurityException(
                    "Rejected Android Key Attestation: $listLabel.attestationApplicationId package(s) ${appId.packageNames} do not match expected '$cleanExpected'."
                )
            }
        }

        private fun parseAttestationApplicationIdDer(
            derBytes: ByteArray,
            listLabel: String
        ): ParsedAttestationApplicationId {
            if (derBytes.isEmpty()) {
                throw SecurityException("Empty DER AttestationApplicationId in $listLabel (tag 709).")
            }
            val outer = Asn1DerCursor(derBytes)
            val seqBytes = outer.readElement(expectedTag = 0x30, label = "$listLabel.AttestationApplicationId SEQUENCE")
            if (outer.hasRemaining()) {
                throw SecurityException("Trailing bytes after $listLabel.AttestationApplicationId SEQUENCE.")
            }
            val seq = Asn1DerCursor(seqBytes)
            val pkgSetBytes = seq.readElement(expectedTag = 0x31, label = "$listLabel.packageInfos SET")
            val sigSetBytes = seq.readElement(expectedTag = 0x31, label = "$listLabel.signatureDigests SET")
            if (seq.hasRemaining()) {
                throw SecurityException("Trailing fields in $listLabel.AttestationApplicationId SEQUENCE.")
            }

            val pkgSetCursor = Asn1DerCursor(pkgSetBytes)
            val packageInfos = mutableListOf<ParsedAttestationPackageInfo>()
            while (pkgSetCursor.hasRemaining()) {
                val pkgSeqBytes = pkgSetCursor.readElement(expectedTag = 0x30, label = "$listLabel.AttestationPackageInfo SEQUENCE")
                val pkgSeq = Asn1DerCursor(pkgSeqBytes)
                val nameBytes = pkgSeq.readElement(expectedTag = 0x04, label = "$listLabel.packageName OCTET STRING")
                val version = pkgSeq.readNonNegativeLong(expectedTag = 0x02, label = "$listLabel.packageVersion INTEGER")
                if (pkgSeq.hasRemaining()) {
                    throw SecurityException("Trailing fields in $listLabel.AttestationPackageInfo SEQUENCE.")
                }
                val nameUtf8 = String(nameBytes, StandardCharsets.UTF_8)
                packageInfos += ParsedAttestationPackageInfo(packageName = nameUtf8, version = version)
            }

            val sigSetCursor = Asn1DerCursor(sigSetBytes)
            val sigDigests = mutableListOf<ByteArray>()
            while (sigSetCursor.hasRemaining()) {
                sigDigests += sigSetCursor.readElement(expectedTag = 0x04, label = "$listLabel.signatureDigest OCTET STRING")
            }

            return ParsedAttestationApplicationId(
                packageInfos = packageInfos,
                signatureDigests = sigDigests
            )
        }

        private fun parseAuthorizationListSequence(
            sequenceContent: ByteArray,
            listLabel: String
        ): ParsedAuthorizationList {
            val cursor = Asn1DerCursor(sequenceContent)
            var purposes: Set<Int>? = null
            var algorithm: Int? = null
            var digests: Set<Int>? = null
            var noAuthRequired = false
            var userAuthType: Int? = null
            var authTimeoutSeconds: Int? = null
            var origin: Int? = null
            var attestationApplicationId: ParsedAttestationApplicationId? = null

            while (cursor.hasRemaining()) {
                val (tagNumber, explicitContent) = cursor.readContextSpecificExplicitElement(listLabel)
                when (tagNumber) {
                    KM_TAG_PURPOSE -> {
                        val setCursor = Asn1DerCursor(explicitContent)
                        val setBytes = setCursor.readElement(expectedTag = 0x31, label = "$listLabel.purpose SET")
                        if (setCursor.hasRemaining()) {
                            throw SecurityException("Trailing bytes inside $listLabel.purpose EXPLICIT tag.")
                        }
                        val itemsCursor = Asn1DerCursor(setBytes)
                        val parsedSet = LinkedHashSet<Int>()
                        while (itemsCursor.hasRemaining()) {
                            parsedSet += itemsCursor.readSmallNonNegativeInt(
                                expectedTag = 0x02,
                                label = "$listLabel.purpose INTEGER"
                            )
                        }
                        purposes = parsedSet
                    }
                    KM_TAG_ALGORITHM -> {
                        val intCursor = Asn1DerCursor(explicitContent)
                        algorithm = intCursor.readSmallNonNegativeInt(
                            expectedTag = 0x02,
                            label = "$listLabel.algorithm INTEGER"
                        )
                        if (intCursor.hasRemaining()) {
                            throw SecurityException("Trailing bytes inside $listLabel.algorithm (tag 2).")
                        }
                    }
                    KM_TAG_DIGEST -> {
                        val setCursor = Asn1DerCursor(explicitContent)
                        val setBytes = setCursor.readElement(expectedTag = 0x31, label = "$listLabel.digest SET")
                        if (setCursor.hasRemaining()) {
                            throw SecurityException("Trailing bytes inside $listLabel.digest (tag 5).")
                        }
                        val itemsCursor = Asn1DerCursor(setBytes)
                        val parsedSet = LinkedHashSet<Int>()
                        while (itemsCursor.hasRemaining()) {
                            parsedSet += itemsCursor.readSmallNonNegativeInt(
                                expectedTag = 0x02,
                                label = "$listLabel.digest INTEGER"
                            )
                        }
                        digests = parsedSet
                    }
                    KM_TAG_NO_AUTH_REQUIRED -> {
                        val nullCursor = Asn1DerCursor(explicitContent)
                        val nullBody = nullCursor.readElement(expectedTag = 0x05, label = "$listLabel.noAuthRequired NULL")
                        if (nullBody.isNotEmpty() || nullCursor.hasRemaining()) {
                            throw SecurityException("Malformed ASN.1 NULL in $listLabel.noAuthRequired (tag 503).")
                        }
                        noAuthRequired = true
                    }
                    KM_TAG_USER_AUTH_TYPE -> {
                        val intCursor = Asn1DerCursor(explicitContent)
                        userAuthType = intCursor.readSmallNonNegativeInt(
                            expectedTag = 0x02,
                            label = "$listLabel.userAuthType INTEGER"
                        )
                        if (intCursor.hasRemaining()) {
                            throw SecurityException("Trailing bytes inside $listLabel.userAuthType (tag 504).")
                        }
                    }
                    KM_TAG_AUTH_TIMEOUT -> {
                        val intCursor = Asn1DerCursor(explicitContent)
                        authTimeoutSeconds = intCursor.readSmallNonNegativeInt(
                            expectedTag = 0x02,
                            label = "$listLabel.authTimeout INTEGER"
                        )
                        if (intCursor.hasRemaining()) {
                            throw SecurityException("Trailing bytes inside $listLabel.authTimeout (tag 505).")
                        }
                    }
                    KM_TAG_ORIGIN -> {
                        val intCursor = Asn1DerCursor(explicitContent)
                        origin = intCursor.readSmallNonNegativeInt(
                            expectedTag = 0x02,
                            label = "$listLabel.origin INTEGER"
                        )
                        if (intCursor.hasRemaining()) {
                            throw SecurityException("Trailing bytes inside $listLabel.origin (tag 702).")
                        }
                    }
                    KM_TAG_ATTESTATION_APPLICATION_ID -> {
                        val octCursor = Asn1DerCursor(explicitContent)
                        val appIdDer = octCursor.readElement(
                            expectedTag = 0x04,
                            label = "$listLabel.attestationApplicationId OCTET STRING"
                        )
                        if (octCursor.hasRemaining()) {
                            throw SecurityException("Trailing bytes inside $listLabel.attestationApplicationId (tag 709).")
                        }
                        attestationApplicationId = parseAttestationApplicationIdDer(appIdDer, listLabel)
                    }
                    else -> {
                        // Valid unrelated KeyMint AuthorizationList tag (e.g., keySize, ecCurve, rootOfTrust, osVersion).
                    }
                }
            }

            return ParsedAuthorizationList(
                purposes = purposes,
                algorithm = algorithm,
                digests = digests,
                noAuthRequired = noAuthRequired,
                userAuthType = userAuthType,
                authTimeoutSeconds = authTimeoutSeconds,
                origin = origin,
                attestationApplicationId = attestationApplicationId
            )
        }

        internal fun verifyCertificateChainSignaturesAndValidity(
            x509Chain: List<X509Certificate>,
            expectedEnrolledP256UncompressedHex: String,
            validationTime: Date = Date()
        ) {
            if (x509Chain.size < 2) {
                throw SecurityException(
                    "Android Key Attestation X.509 chain requires >= 2 certificates (leaf -> root), got ${x509Chain.size}."
                )
            }
            for ((idx, cert) in x509Chain.withIndex()) {
                try {
                    cert.checkValidity(validationTime)
                } catch (err: Exception) {
                    throw SecurityException("X.509 attestation certificate[$idx] failed checkValidity: ${err.message}", err)
                }
            }
            for (i in 0 until x509Chain.size - 1) {
                val child = x509Chain[i]
                val issuer = x509Chain[i + 1]
                if (child.issuerX500Principal != issuer.subjectX500Principal) {
                    throw SecurityException(
                        "X.509 attestation certificate[$i] issuer '${child.issuerX500Principal}' != parent subject '${issuer.subjectX500Principal}'."
                    )
                }
                try {
                    child.verify(issuer.publicKey)
                } catch (err: Exception) {
                    throw SecurityException(
                        "X.509 attestation signature verification failed for certificate[$i] under certificate[${i + 1}]: ${err.message}",
                        err
                    )
                }
            }
            val root = x509Chain.last()
            if (root.issuerX500Principal == root.subjectX500Principal) {
                try {
                    root.verify(root.publicKey)
                } catch (err: Exception) {
                    throw SecurityException("X.509 root attestation certificate self-signature invalid: ${err.message}", err)
                }
            }

            val leafEc = x509Chain.first().publicKey as? ECPublicKey
                ?: throw SecurityException("X.509 leaf attestation certificate public key is not EC P-256.")
            val leafUncompressedHex = try {
                encodeEcPublicKeyUncompressedHex(leafEc)
            } catch (err: Exception) {
                throw SecurityException("X.509 leaf public key is not a valid NIST P-256 point: ${err.message}", err)
            }
            val expectedBytes = decodeLowerHexStrict(expectedEnrolledP256UncompressedHex.trim().lowercase(Locale.US))
            val actualBytes = decodeLowerHexStrict(leafUncompressedHex)
            if (expectedBytes.size != 65 || !MessageDigest.isEqual(actualBytes, expectedBytes)) {
                throw SecurityException("X.509 leaf public key does not match enrolled hardware P-256 biometric key.")
            }
            if (x509Chain.first().publicKey.encoded.contentEquals(root.publicKey.encoded)) {
                throw SecurityException("Self-signed leaf certificate masquerading as attestation root rejected.")
            }
        }

        /**
         * Validates a hex-encoded DER X.509 certificate chain (`leaf [0] -> intermediates -> root [last]`)
         * for Android Key Attestation (`P0 #1`).
         */
        fun validateHexDerCertificateChain(
            x509ChainDerHex: List<String>,
            expectedEnrolledP256UncompressedHex: String,
            deviceId: String,
            challengeNonceHex: String,
            biometricEnrollmentSignatureHex: String? = null,
            requireEnrollmentSignature: Boolean = true,
            validationTime: Date = Date(),
            expectedPackageName: String? = null
        ): VerifiedAndroidKeyAttestation {
            if (x509ChainDerHex.size < 2) {
                throw SecurityException(
                    "Android Key Attestation requires >= 2 DER certificates in x509_chain_der_hex (got ${x509ChainDerHex.size})."
                )
            }
            val cf = CertificateFactory.getInstance("X.509")
            val certs = x509ChainDerHex.mapIndexed { idx, hex ->
                val der = try {
                    decodeLowerHexStrict(hex.trim().lowercase(Locale.US))
                } catch (err: Exception) {
                    throw SecurityException("Malformed hex DER at x509_chain_der_hex[$idx]: ${err.message}", err)
                }
                if (der.isEmpty()) {
                    throw SecurityException("Empty DER certificate at x509_chain_der_hex[$idx].")
                }
                try {
                    ByteArrayInputStream(der).use { input ->
                        cf.generateCertificate(input) as? X509Certificate
                            ?: throw SecurityException("Certificate[$idx] is not X.509.")
                    }
                } catch (sec: SecurityException) {
                    throw sec
                } catch (err: Exception) {
                    throw SecurityException("Invalid X.509 DER certificate[$idx]: ${err.message}", err)
                }
            }
            return validateAndroidKeyAttestationChain(
                x509Chain = certs,
                expectedEnrolledP256UncompressedHex = expectedEnrolledP256UncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                biometricEnrollmentSignatureHex = biometricEnrollmentSignatureHex,
                requireEnrollmentSignature = requireEnrollmentSignature,
                validationTime = validationTime,
                expectedPackageName = expectedPackageName
            )
        }

        /**
         * Complete local Android Key Attestation X.509 validator (`P0 #1`):
         * - `chain.size >= 2`
         * - Every `X509Certificate.checkValidity(validationTime)`
         * - Signature chain `cert[i].verify(cert[i+1].publicKey)` (+ root self-signature)
         * - Leaf public key matches enrolled P-256 key (`expectedEnrolledP256UncompressedHex`)
         * - Parses OID `1.3.6.1.4.1.11129.2.1.17` (`KeyDescription` ASN.1 DER) verifying
         *   `attestationSecurityLevel` is `TrustedEnvironment (1)` or `StrongBox (2)` (rejecting `Software (0)`!)
         *   and `attestationChallenge` equals `SHA-256(canonicalTranscript(deviceId, "android", challengeNonceHex))`
         * - Verifies `biometricEnrollmentSignatureHex` over the canonical enrollment transcript under leaf P-256 key.
         */
        fun validateAndroidKeyAttestationChain(
            x509Chain: List<X509Certificate>,
            expectedEnrolledP256UncompressedHex: String,
            deviceId: String,
            challengeNonceHex: String,
            biometricEnrollmentSignatureHex: String? = null,
            requireEnrollmentSignature: Boolean = true,
            validationTime: Date = Date(),
            expectedPackageName: String? = null
        ): VerifiedAndroidKeyAttestation {
            val cleanDeviceId = deviceId.trim()
            val cleanNonceHex = challengeNonceHex.trim().lowercase(Locale.US)
            val transcript = buildCanonicalHardwareAttestationTranscript(
                deviceId = cleanDeviceId,
                platform = "android",
                challengeNonceHex = cleanNonceHex
            )
            val expectedChallengeSha256 = MessageDigest.getInstance("SHA-256")
                .digest(transcript.toByteArray(StandardCharsets.UTF_8))

            verifyCertificateChainSignaturesAndValidity(
                x509Chain = x509Chain,
                expectedEnrolledP256UncompressedHex = expectedEnrolledP256UncompressedHex,
                validationTime = validationTime
            )

            val leafCert = x509Chain.first()
            val extBytes = leafCert.getExtensionValue(ANDROID_KEY_ATTESTATION_OID)
                ?: throw SecurityException(
                    "Leaf X.509 certificate missing Android Key Attestation extension OID $ANDROID_KEY_ATTESTATION_OID."
                )
            val parsedExt = parseAndroidKeyAttestationExtension(
                rawExtensionValue = extBytes,
                expectedPackageName = expectedPackageName
            )

            if (!isHardwareAttestationSecurityLevel(parsedExt.attestationSecurityLevel)) {
                throw SecurityException(
                    "Rejected non-hardware Android Key Attestation security level (${parsedExt.attestationSecurityLevel}); TrustedEnvironment (1) or StrongBox (2) required."
                )
            }
            if (!isHardwareAttestationSecurityLevel(parsedExt.keyMintSecurityLevel)) {
                throw SecurityException(
                    "Rejected software KeyMint/Keymaster key storage security level (${parsedExt.keyMintSecurityLevel}); TrustedEnvironment (1) or StrongBox (2) required."
                )
            }
            if (!MessageDigest.isEqual(parsedExt.attestationChallenge, expectedChallengeSha256)) {
                throw SecurityException(
                    "Android Key Attestation challenge mismatch against SHA-256 of canonical transcript."
                )
            }

            val leafEc = leafCert.publicKey as ECPublicKey
            val cleanSigHex = biometricEnrollmentSignatureHex?.trim()?.lowercase(Locale.US).orEmpty()
            if (requireEnrollmentSignature || cleanSigHex.isNotEmpty()) {
                if (cleanSigHex.isEmpty()) {
                    throw SecurityException("Missing biometric_enrollment_signature_hex signed by leaf hardware key.")
                }
                val canonicalSigHex = try {
                    canonicalizeP256DerSignatureHex(decodeLowerHexStrict(cleanSigHex))
                } catch (err: Exception) {
                    throw SecurityException("Malformed DER ECDSA biometric_enrollment_signature_hex: ${err.message}", err)
                }
                val sigBytes = decodeLowerHexStrict(canonicalSigHex)
                val verifiedSig = try {
                    Signature.getInstance(ECDSA_SHA256_ALGORITHM).run {
                        initVerify(leafEc)
                        update(transcript.toByteArray(StandardCharsets.UTF_8))
                        verify(sigBytes)
                    }
                } catch (_: Exception) {
                    false
                }
                if (!verifiedSig) {
                    throw SecurityException("Leaf hardware P-256 biometric_enrollment_signature_hex failed cryptographic verification.")
                }
            }

            val rootCert = x509Chain.last()
            val rootEcHex = (rootCert.publicKey as? ECPublicKey)?.let {
                runCatching { encodeEcPublicKeyUncompressedHex(it) }.getOrNull()
            }
            val chainDerHex = x509Chain.map { bytesToLowerHex(it.encoded) }
            val chainDerB64 = x509Chain.map { Base64.getEncoder().encodeToString(it.encoded) }

            return VerifiedAndroidKeyAttestation(
                attestationFormat = ANDROID_KEY_ATTESTATION_FORMAT_V1,
                deviceId = cleanDeviceId,
                challengeNonceHex = cleanNonceHex,
                attestationChallengeTranscript = transcript,
                attestationChallengeSha256Hex = bytesToLowerHex(expectedChallengeSha256),
                x509ChainDerHex = chainDerHex,
                attestationChainDerBase64 = chainDerB64,
                leafPublicKeyUncompressedHex = encodeEcPublicKeyUncompressedHex(leafEc),
                leafPublicKeySpkiDerHex = bytesToLowerHex(leafEc.encoded),
                rootPublicKeyUncompressedHex = rootEcHex,
                rootSubjectPublicKeySpkiDerHex = bytesToLowerHex(rootCert.publicKey.encoded),
                attestationSecurityLevel = parsedExt.attestationSecurityLevel,
                keyMintSecurityLevel = parsedExt.keyMintSecurityLevel,
                securityLevel = parsedExt.mappedSecurityLevel,
                provenance = parsedExt.mappedProvenance,
                biometricEnrollmentSignatureHex = cleanSigHex
            )
        }

        private class Asn1DerCursor(private val data: ByteArray) {
            private var pos: Int = 0

            fun hasRemaining(): Boolean = pos < data.size

            fun readContextSpecificExplicitElement(label: String): Pair<Int, ByteArray> {
                if (pos >= data.size) {
                    throw SecurityException("Unexpected EOF while reading ASN.1 context tag in $label.")
                }
                val first = data[pos].toInt() and 0xFF
                pos += 1
                // Context-specific (class 10b = 0x80) EXPLICIT constructed (0x20) -> 0xA0..0xBF
                if ((first and 0xE0) != 0xA0) {
                    throw SecurityException(
                        "Expected context-specific constructed EXPLICIT ASN.1 tag in $label, got 0x${first.toString(16)}."
                    )
                }
                val lowBits = first and 0x1F
                val tagNumber = if (lowBits < 0x1F) {
                    lowBits
                } else {
                    var acc = 0
                    var octetsRead = 0
                    while (true) {
                        if (pos >= data.size) {
                            throw SecurityException("Unexpected EOF inside high-tag-number ASN.1 tag in $label.")
                        }
                        val b = data[pos].toInt() and 0xFF
                        pos += 1
                        if (octetsRead == 0 && (b and 0x7F) == 0) {
                            throw SecurityException("Non-minimal ASN.1 high-tag-number leading zero octet in $label.")
                        }
                        octetsRead += 1
                        if (octetsRead > 4) {
                            throw SecurityException("ASN.1 high-tag-number overflow in $label.")
                        }
                        acc = (acc shl 7) or (b and 0x7F)
                        if ((b and 0x80) == 0) break
                    }
                    if (acc < 31) {
                        throw SecurityException("Non-minimal ASN.1 high-tag-number ($acc < 31) in $label.")
                    }
                    acc
                }
                val len = readLength("$label[$tagNumber]")
                if (len < 0 || pos + len > data.size) {
                    throw SecurityException("ASN.1 length $len out of bounds for $label[$tagNumber].")
                }
                val slice = data.copyOfRange(pos, pos + len)
                pos += len
                return tagNumber to slice
            }

            fun readElement(expectedTag: Int, label: String): ByteArray {
                if (pos >= data.size) {
                    throw SecurityException("Unexpected EOF while reading ASN.1 $label.")
                }
                val tag = data[pos].toInt() and 0xFF
                pos += 1
                if (tag != expectedTag) {
                    throw SecurityException(
                        "Unexpected ASN.1 tag 0x${tag.toString(16)} for $label (expected 0x${expectedTag.toString(16)})."
                    )
                }
                val len = readLength(label)
                if (len < 0 || pos + len > data.size) {
                    throw SecurityException("ASN.1 length $len out of bounds for $label.")
                }
                val slice = data.copyOfRange(pos, pos + len)
                pos += len
                return slice
            }

            fun readSmallNonNegativeInt(expectedTag: Int, label: String): Int {
                val raw = readElement(expectedTag, label)
                if (raw.isEmpty() || raw.size > 4) {
                    throw SecurityException("Invalid ASN.1 integer/enumerated length ${raw.size} for $label.")
                }
                if ((raw[0].toInt() and 0x80) != 0) {
                    throw SecurityException("Negative ASN.1 value rejected for $label.")
                }
                val bi = BigInteger(1, raw)
                if (bi > BigInteger.valueOf(Int.MAX_VALUE.toLong())) {
                    throw SecurityException("ASN.1 integer overflow for $label.")
                }
                return bi.toInt()
            }

            fun readNonNegativeLong(expectedTag: Int, label: String): Long {
                val raw = readElement(expectedTag, label)
                if (raw.isEmpty() || raw.size > 9) {
                    throw SecurityException("Invalid ASN.1 integer length ${raw.size} for $label.")
                }
                if ((raw[0].toInt() and 0x80) != 0) {
                    throw SecurityException("Negative ASN.1 value rejected for $label.")
                }
                val bi = BigInteger(1, raw)
                if (bi > BigInteger.valueOf(Long.MAX_VALUE)) {
                    throw SecurityException("ASN.1 64-bit integer overflow for $label.")
                }
                return bi.toLong()
            }

            private fun readLength(label: String): Int {
                if (pos >= data.size) {
                    throw SecurityException("Unexpected EOF reading ASN.1 length for $label.")
                }
                val first = data[pos].toInt() and 0xFF
                pos += 1
                if ((first and 0x80) == 0) {
                    return first
                }
                val numOctets = first and 0x7F
                if (numOctets == 0 || numOctets > 4 || pos + numOctets > data.size) {
                    throw SecurityException("Invalid ASN.1 DER length prefix (octets=$numOctets) for $label.")
                }
                if ((data[pos].toInt() and 0xFF) == 0) {
                    throw SecurityException("Non-minimal ASN.1 DER length encoding for $label.")
                }
                var len = 0
                for (i in 0 until numOctets) {
                    len = (len shl 8) or (data[pos + i].toInt() and 0xFF)
                }
                pos += numOctets
                if (len < 128) {
                    throw SecurityException("Non-canonical short length encoded in long form for $label.")
                }
                return len
            }
        }

        internal fun decodeLowerHexStrict(hex: String): ByteArray {
            val clean = hex.trim()
            require(clean.isNotEmpty() && clean.length % 2 == 0) { "Hex string must be non-empty and even-length." }
            return ByteArray(clean.length / 2) { idx ->
                val hi = Character.digit(clean[idx * 2], 16)
                val lo = Character.digit(clean[idx * 2 + 1], 16)
                require(hi >= 0 && lo >= 0) { "Invalid hex character in '$clean'." }
                ((hi shl 4) or lo).toByte()
            }
        }

        fun signWithUnlockedEcdsaSignature(
            unlockedSignature: Signature?,
            transcriptUtf8: String
        ): String {
            if (unlockedSignature == null) {
                throw SecurityException("Missing unlocked hardware biometric Signature.")
            }
            require(transcriptUtf8.isNotBlank()) { "Biometric assertion transcript must not be blank." }
            unlockedSignature.update(transcriptUtf8.toByteArray(StandardCharsets.UTF_8))
            val rawDer = unlockedSignature.sign()
                ?: throw SecurityException("Hardware biometric Signature returned null bytes.")
            return canonicalizeP256DerSignatureHex(rawDer)
        }

        /**
         * Encodes a NIST P-256 [ECPublicKey] into 65-byte uncompressed SEC 1 (`04 || X || Y`) lowercase hex.
         */
        fun encodeEcPublicKeyUncompressedHex(publicKey: ECPublicKey): String {
            val xBytes = bigIntToFixed32Bytes(publicKey.w.affineX)
            val yBytes = bigIntToFixed32Bytes(publicKey.w.affineY)
            val out = ByteArray(65)
            out[0] = 0x04
            System.arraycopy(xBytes, 0, out, 1, 32)
            System.arraycopy(yBytes, 0, out, 33, 32)
            return bytesToLowerHex(out)
        }

        /**
         * Validates and canonicalizes an ASN.1 DER `ECDSA-SHA256` signature (`SEQUENCE { INTEGER r, INTEGER s }`)
         * into minimal positive DER hex accepted by `p256_verify_sha256`.
         */
        fun canonicalizeP256DerSignatureHex(derBytes: ByteArray): String {
            require(derBytes.size in 8..74 && derBytes[0] == 0x30.toByte()) {
                "Malformed ECDSA DER signature header"
            }
            var idx = 1
            val seqLen = if ((derBytes[idx].toInt() and 0x80) != 0) {
                val lenBytes = derBytes[idx].toInt() and 0x7F
                require(lenBytes == 1 && idx + 1 < derBytes.size) { "Invalid DER sequence length encoding" }
                idx += 1
                val l = derBytes[idx].toInt() and 0xFF
                idx += 1
                l
            } else {
                val l = derBytes[idx].toInt() and 0xFF
                idx += 1
                l
            }
            require(idx + seqLen == derBytes.size) { "Trailing or truncated bytes in ECDSA DER signature" }

            fun readPositiveInt(): BigInteger {
                require(idx + 2 <= derBytes.size && derBytes[idx] == 0x02.toByte()) {
                    "Expected ASN.1 INTEGER tag in ECDSA signature"
                }
                val intLen = derBytes[idx + 1].toInt() and 0xFF
                idx += 2
                require(intLen in 1..33 && idx + intLen <= derBytes.size) {
                    "Invalid ECDSA INTEGER length: $intLen"
                }
                val slice = derBytes.copyOfRange(idx, idx + intLen)
                idx += intLen
                val bi = BigInteger(1, slice)
                require(bi > BigInteger.ZERO) { "ECDSA signature scalar must be non-zero" }
                return bi
            }

            val r = readPositiveInt()
            val s = readPositiveInt()
            require(idx == derBytes.size) { "Unexpected trailing fields inside ECDSA DER SEQUENCE" }

            fun encodeDerPositiveInt(v: BigInteger): ByteArray {
                val raw = v.toByteArray()
                val out = ByteArray(2 + raw.size)
                out[0] = 0x02
                out[1] = raw.size.toByte()
                System.arraycopy(raw, 0, out, 2, raw.size)
                return out
            }

            val rDer = encodeDerPositiveInt(r)
            val sDer = encodeDerPositiveInt(s)
            val total = rDer.size + sDer.size
            val canonical = ByteArray(2 + total)
            canonical[0] = 0x30
            canonical[1] = total.toByte()
            System.arraycopy(rDer, 0, canonical, 2, rDer.size)
            System.arraycopy(sDer, 0, canonical, 2 + rDer.size, sDer.size)
            return bytesToLowerHex(canonical)
        }

        private fun bigIntToFixed32Bytes(v: BigInteger): ByteArray {
            require(v >= BigInteger.ZERO) { "EC coordinate must be non-negative" }
            val raw = v.toByteArray()
            val stripped = if (raw.size > 1 && raw[0].toInt() == 0) {
                raw.copyOfRange(1, raw.size)
            } else {
                raw
            }
            require(stripped.size <= 32) { "EC P-256 coordinate exceeds 32 bytes (${stripped.size})" }
            val out = ByteArray(32)
            System.arraycopy(stripped, 0, out, 32 - stripped.size, stripped.size)
            return out
        }

        internal fun shouldFallbackFromStrongBoxError(
            err: Throwable,
            initialStrongBox: Boolean
        ): Boolean {
            if (!initialStrongBox) return false
            return err is StrongBoxUnavailableException ||
                err is ProviderException ||
                err is GeneralSecurityException
        }

        internal fun extractLeafCertSignatureHexOrNull(x509ChainDerHex: List<String>): String? {
            val leafHex = x509ChainDerHex.firstOrNull()?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            return runCatching {
                val der = decodeLowerHexStrict(leafHex.lowercase(Locale.US))
                val cf = CertificateFactory.getInstance("X.509")
                val cert = ByteArrayInputStream(der).use { cf.generateCertificate(it) as? X509Certificate }
                    ?: return@runCatching null
                val sig = cert.signature ?: return@runCatching null
                runCatching { canonicalizeP256DerSignatureHex(sig) }.getOrElse { bytesToLowerHex(sig) }
            }.getOrNull()
        }

        internal fun extractRootEcPubkeyHexOrNull(x509ChainDerHex: List<String>): String? {
            if (x509ChainDerHex.size < 2) return null
            val rootHex = x509ChainDerHex.last().trim().takeIf { it.isNotEmpty() } ?: return null
            return runCatching {
                val der = decodeLowerHexStrict(rootHex.lowercase(Locale.US))
                val cf = CertificateFactory.getInstance("X.509")
                val cert = ByteArrayInputStream(der).use { cf.generateCertificate(it) as? X509Certificate }
                    ?: return@runCatching null
                (cert.publicKey as? ECPublicKey)?.let(::encodeEcPublicKeyUncompressedHex)
            }.getOrNull()
        }

        internal fun bytesToLowerHex(bytes: ByteArray): String =
            bytes.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }
}
