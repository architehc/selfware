package design.selfware.substrate.bridge

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyPermanentlyInvalidatedException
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
    private val wrappedKeyFilename: String = WRAPPED_KEY_FILENAME,
    private val isolatedWipeOnly: Boolean = false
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
        UNKNOWN_SECURE_UNVERIFIED("unknown_secure_unverified", false),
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
            KeyProvenance.UNKNOWN_SECURE_UNVERIFIED,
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

    data class ParsedAndroidKeyAttestationExtension(
        val attestationVersion: Int,
        val attestationSecurityLevel: Int,
        val keyMintVersion: Int,
        val keyMintSecurityLevel: Int,
        val attestationChallenge: ByteArray,
        val uniqueId: ByteArray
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
        val biometricEnrollmentSignatureHex: String? = "",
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
                KeyProvenance.UNKNOWN_SECURE_UNVERIFIED -> "unknown_secure_unverified"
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
        val hwEnforced = keyInfo.isUserAuthenticationRequired &&
            keyInfo.isUserAuthenticationRequirementEnforcedBySecureHardware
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
    suspend fun enrollHardwareAttestedMeshBiometricKey(
        deviceId: String,
        challengeNonceHex: String = generateFreshChallengeNonceHex(),
        activity: FragmentActivity? = null,
        targetClient: SelfwareSubstrateClient? = null,
        keystoreProvider: HardwareBiometricKeystoreProvider = asHardwareBiometricKeystoreProvider(),
        forceRotate: Boolean = false,
        vaultDir: File? = null,
        faultInjector: ((AndroidEnrollmentTransactionStage) -> Unit)? = null
    ): MeshBiometricKeyMaterial {
        val usingCustomProvider = keystoreProvider !is AndroidHardwareBiometricKeystoreProvider
        if (usingCustomProvider) {
            SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                "enrollHardwareAttestedMeshBiometricKey.customKeystoreProvider"
            )
        }
        if (keystoreProvider.trustedAttestationRootSpkiSha256Hex != OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX) {
            SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                "enrollHardwareAttestedMeshBiometricKey.customAttestationRoots"
            )
        }
        if (faultInjector != null) {
            SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                "enrollHardwareAttestedMeshBiometricKey.faultInjector"
            )
        }
        if (!usingCustomProvider && DeviceConditionBridge.isAndroidEmulatorBuild()) {
            throw SecurityException("Emulator runtime lacks genuine StrongBox/TEE hardware X.509 key attestation.")
        }
        val cleanDeviceId = deviceId.trim()
        val cleanNonceHex = challengeNonceHex.trim().lowercase(Locale.US)
        val effectiveVaultDir = targetClient?.vaultDir ?: vaultDir
        targetClient?.ensureEnrollmentAndKeyNotLockedOrThrow("enrollHardwareAttestedMeshBiometricKey")

        // Reuse an already-enrolled Google-hardware-attested EC P-256 key at the active pointer alias
        // when not explicitly rotating (`!forceRotate`) and it matches the persisted vault enrollment
        // (`mesh_biometric.enc` + `trusted_attestation_roots.enc`) + attestation receipt for `cleanDeviceId`.
        if (!forceRotate) {
            val reusableExisting = withProvisioningLock(lockDir) {
                inspectReusableEnrolledBiometricKeyMaterialLocked(
                    cleanDeviceId = cleanDeviceId,
                    targetClient = targetClient,
                    vaultDir = effectiveVaultDir,
                    keystoreProvider = keystoreProvider
                )
            }
            if (reusableExisting != null) {
                val honestProv = HonestKeystoreKeyProvenance.fromKeyProvenance(reusableExisting.provenance)
                if (honestProv.isTrustedHardware) {
                    targetClient?.adoptPersistedGoogleAttestedBiometricEnrollment(
                        pubkeyHex = reusableExisting.publicKeyUncompressedHex,
                        provenance = honestProv,
                        deviceId = cleanDeviceId,
                        alias = reusableExisting.alias
                    )
                }
                return reusableExisting
            }
        }

        // P0 Versioned Staging Aliases:
        // 1. Resolve current active alias A fail-closed (defaulting to MESH_BIOMETRIC_KEY_ALIAS when absent).
        // 2. Persist pre-mutation WAL (recording previousActiveAlias = A AND distinct stagingAlias = B) BEFORE touching AndroidKeyStore!
        // 3. Generate key B under distinct stagingAlias B — NEVER delete active alias A before B commits!
        var preMutationWal: AndroidEnrollmentWalRecord? = if (targetClient != null) {
            targetClient.beginPreKeygenStagedEnrollmentWal(
                deviceId = cleanDeviceId,
                preferredBaseAlias = MESH_BIOMETRIC_KEY_ALIAS,
                keystoreProvider = keystoreProvider,
                faultInjector = faultInjector
            )
        } else {
            null
        }

        val previousActiveAlias: String = preMutationWal?.previousActiveAlias
            ?: resolveActiveBiometricAliasOrThrow(
                targetClient = null,
                vaultDir = effectiveVaultDir,
                keystoreProvider = keystoreProvider
            ).first

        val stagingAlias: String = preMutationWal?.stagingAlias
            ?: AndroidEnrollmentTransactionCoordinator.allocateVersionedStagingAlias(
                baseAlias = MESH_BIOMETRIC_KEY_ALIAS,
                ownerGeneration = 1L,
                avoidAliases = setOf(
                    previousActiveAlias,
                    MESH_BIOMETRIC_KEY_ALIAS,
                    LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS
                )
            )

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

        fun cleanupStagingAliasOnlyQuietly() {
            // NEVER delete previousActiveAlias (key A) or clear key A's persisted attestation receipt!
            if (stagingAlias.isNotBlank() && stagingAlias != previousActiveAlias) {
                keystoreProvider.deleteKeyEntryQuietly(stagingAlias)
            }
        }

        fun failWithCompensation(err: Throwable): Nothing {
            val activeWal = preMutationWal
            if (targetClient != null && activeWal != null) {
                targetClient.compensateStagedEnrollmentWalOnFailure(
                    walRecord = activeWal,
                    forwardErr = err,
                    keystoreProvider = keystoreProvider,
                    faultInjector = faultInjector
                )
            }
            withProvisioningLock(lockDir) { cleanupStagingAliasOnlyQuietly() }
            throw err
        }

        val staged = try {
            withProvisioningLock(lockDir) {
                // Only clear an unexpected stale entry at the brand-new stagingAlias B (NEVER touching active alias A!).
                cleanupStagingAliasOnlyQuietly()
                if (keystoreProvider.isStrongBoxSupported) {
                    try {
                        keystoreProvider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = true)
                    } catch (_: StrongBoxUnavailableException) {
                        cleanupStagingAliasOnlyQuietly()
                        keystoreProvider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = false)
                    } catch (_: ProviderException) {
                        cleanupStagingAliasOnlyQuietly()
                        keystoreProvider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = false)
                    } catch (_: GeneralSecurityException) {
                        cleanupStagingAliasOnlyQuietly()
                        keystoreProvider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = false)
                    }
                } else {
                    keystoreProvider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = false)
                }

                if (targetClient != null && preMutationWal != null) {
                    preMutationWal = targetClient.markStagedEnrollmentWalKeyCreated(
                        walRecord = preMutationWal!!,
                        keystoreProvider = keystoreProvider,
                        faultInjector = faultInjector
                    )
                }

                val loadedEntry = keystoreProvider.loadKeyEntryOrNull(stagingAlias)
                    ?: throw SecurityException("AndroidKeyStore failed to return enrolled EC P-256 private key handle for '$stagingAlias'.")
                val privateKey = loadedEntry.privateKey
                val x509Chain = loadedEntry.x509Chain
                val enrolledPub = x509Chain.firstOrNull()?.publicKey as? ECPublicKey
                    ?: throw SecurityException("Enrolled AndroidKeyStore key is not an EC P-256 public key.")
                val enrolledUncompressedHex = encodeEcPublicKeyUncompressedHex(enrolledPub)

                val verifiedChain = try {
                    validateAndroidKeyAttestationChain(
                        x509Chain = x509Chain,
                        expectedEnrolledP256UncompressedHex = enrolledUncompressedHex,
                        deviceId = cleanDeviceId,
                        challengeNonceHex = cleanNonceHex,
                        biometricEnrollmentSignatureHex = null,
                        requireEnrollmentSignature = false,
                        trustedRootSpkiSha256Hex = keystoreProvider.trustedAttestationRootSpkiSha256Hex
                    )
                } catch (err: Throwable) {
                    if (err is SecurityException) throw err
                    throw SecurityException("Local Android X.509 Key Attestation validation failed: ${err.message}", err)
                }

                val probedLevel = loadedEntry.keystoreSecurityLevel
                val hwUserAuth = loadedEntry.userAuthEnforcedByHardware
                if (!hwUserAuth || (probedLevel != KeystoreSecurityLevel.STRONGBOX && probedLevel != KeystoreSecurityLevel.TRUSTED_ENVIRONMENT)) {
                    throw SecurityException(
                        "Enrolled biometric key lacks verified StrongBox/TEE hardware-enforced user authentication (level=$probedLevel, hwAuth=$hwUserAuth)."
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
                } catch (invErr: KeyPermanentlyInvalidatedException) {
                    throw SecurityException(
                        "Biometric key permanently invalidated by new biometric enrollment; re-enrollment required.",
                        invErr
                    )
                } catch (_: UserNotAuthenticatedException) {
                    needsPromptSignature = Signature.getInstance(ECDSA_SHA256_ALGORITHM).apply {
                        initSign(privateKey)
                    }
                } catch (provErr: ProviderException) {
                    if (provErr.cause is KeyPermanentlyInvalidatedException) {
                        throw SecurityException(
                            "Biometric key permanently invalidated by new biometric enrollment; re-enrollment required.",
                            provErr
                        )
                    } else if (provErr.cause is UserNotAuthenticatedException) {
                        needsPromptSignature = Signature.getInstance(ECDSA_SHA256_ALGORITHM).apply {
                            initSign(privateKey)
                        }
                    } else {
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
        } catch (err: Throwable) {
            // If markStagedEnrollmentWalKeyCreated already compensated & threw, avoid double compensation.
            if (targetClient != null && preMutationWal != null &&
                targetClient.enrollmentCoordinator.readWalOutcome() is AndroidWalReadOutcome.Present
            ) {
                failWithCompensation(err)
            } else {
                withProvisioningLock(lockDir) { cleanupStagingAliasOnlyQuietly() }
                throw err
            }
        }

        val enrollmentSigHex = if (!staged.preSignedHex.isNullOrBlank()) {
            staged.preSignedHex
        } else {
            val hostActivity = activity ?: failWithCompensation(
                SecurityException(
                    "Class 3 BIOMETRIC_STRONG confirmation is required to sign the hardware key enrollment transcript."
                )
            )
            val status = BiometricManager.from(context)
                .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            if (status != BiometricManager.BIOMETRIC_SUCCESS) {
                failWithCompensation(
                    SecurityException("Class 3 BIOMETRIC_STRONG hardware authenticator unavailable (code=$status).")
                )
            }
            val unlocked = try {
                unlockSignatureViaBiometricPrompt(
                    activity = hostActivity,
                    title = "Enroll Sovereign Mesh Hardware Key",
                    subtitle = "Bind StrongBox/TEE P-256 attestation for $cleanDeviceId",
                    pendingSignature = staged.pendingSignature
                )
            } catch (err: Throwable) {
                failWithCompensation(err)
            }
            try {
                signWithUnlockedEcdsaSignature(unlocked, canonicalTranscript)
            } catch (err: Throwable) {
                failWithCompensation(err)
            }
        }

        // Re-verify full chain + enrollment signature together fail-closed before committing!
        val finalVerified = try {
            validateHexDerCertificateChain(
                x509ChainDerHex = staged.verifiedChain.x509ChainDerHex,
                expectedEnrolledP256UncompressedHex = staged.verifiedChain.leafPublicKeyUncompressedHex,
                deviceId = cleanDeviceId,
                challengeNonceHex = cleanNonceHex,
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                requireEnrollmentSignature = true,
                trustedRootSpkiSha256Hex = keystoreProvider.trustedAttestationRootSpkiSha256Hex
            )
        } catch (err: Throwable) {
            failWithCompensation(err)
        }

        val spkiB64 = Base64.getEncoder().encodeToString(decodeLowerHexStrict(finalVerified.leafPublicKeySpkiDerHex))
        val material = MeshBiometricKeyMaterial(
            alias = stagingAlias,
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

        if (targetClient != null && preMutationWal != null) {
            // Commits receipt + trusted roots + mesh_biometric.enc + decrypted read-back + atomic
            // active-alias pointer switch (AFTER_ALIAS_SWITCH), and deletes old alias A ONLY AFTER
            // everything succeeds! On any fault, deletes ONLY stagingAlias B and restores key A!
            targetClient.commitStagedHardwareBiometricMaterial(
                preMutationWal = preMutationWal!!,
                material = material,
                keystoreProvider = keystoreProvider,
                faultInjector = faultInjector
            )
        } else {
            withProvisioningLock(lockDir) {
                keystoreProvider.savePersistedAttestationReceipt(
                    PersistedBiometricAttestationReceipt.fromMaterial(material)
                )
                if (effectiveVaultDir != null) {
                    AndroidEnrollmentTransactionCoordinator.writeActiveAliasAtomically(
                        vaultDir = effectiveVaultDir,
                        record = AndroidBiometricActiveAliasRecord(
                            schemaVersion = 1,
                            activeAlias = stagingAlias,
                            publicKeyUncompressedHex = material.publicKeyUncompressedHex,
                            opGeneration = 1L,
                            updatedAtMs = System.currentTimeMillis()
                        )
                    )
                    if (previousActiveAlias.isNotBlank() && previousActiveAlias != stagingAlias) {
                        keystoreProvider.deleteKeyEntryQuietly(previousActiveAlias)
                    }
                }
            }
        }
        return material
    }

    private fun inspectReusableEnrolledBiometricKeyMaterialLocked(
        cleanDeviceId: String,
        targetClient: SelfwareSubstrateClient?,
        vaultDir: File? = targetClient?.vaultDir,
        keystoreProvider: HardwareBiometricKeystoreProvider
    ): MeshBiometricKeyMaterial? {
        val persistedVaultRecord = targetClient?.readPersistedVaultBiometricEnrollmentOrNull()
        val expectedPubHex = persistedVaultRecord?.biometricPubkeyHex
            ?: targetClient?.enrolledBiometricPubkeyHex?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() }
        if (targetClient != null) {
            val enrollFile = File(targetClient.vaultDir, VAULT_ENROLLED_BIOMETRIC_FILENAME)
            val rootsFile = File(targetClient.vaultDir, VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
            // When mesh_biometric.enc is absent on disk and no in-memory key is enrolled yet, do not adopt an un-enrolled orphan alias.
            if ((!enrollFile.isFile || !rootsFile.isFile) && expectedPubHex.isNullOrBlank()) {
                return null
            }
            if (persistedVaultRecord != null &&
                persistedVaultRecord.deviceId.isNotBlank() &&
                !persistedVaultRecord.deviceId.equals(cleanDeviceId, ignoreCase = false)
            ) {
                return null
            }
        }
        val (activeAlias, pointerExplicit) = resolveActiveBiometricAliasOrThrow(
            targetClient = targetClient,
            vaultDir = vaultDir,
            keystoreProvider = keystoreProvider
        )
        val inspected = inspectMatchingHardwareAttestedKeyOrNull(
            provider = keystoreProvider,
            primaryAlias = activeAlias,
            expectedPubkeyHex = expectedPubHex,
            allowLegacyFallback = !pointerExplicit || expectedPubHex != null
        ) ?: return null

        val savedReceipt = keystoreProvider.loadPersistedAttestationReceiptOrNull()
            ?.takeIf {
                it.publicKeyUncompressedHex.equals(inspected.publicKeyUncompressedHex, ignoreCase = true) &&
                    it.deviceId == cleanDeviceId &&
                    it.challengeNonceHex.isNotBlank() &&
                    it.biometricEnrollmentSignatureHex.isNotBlank()
            } ?: return null

        val verified = runCatching {
            validateHexDerCertificateChain(
                x509ChainDerHex = inspected.material.x509ChainDerHex,
                expectedEnrolledP256UncompressedHex = inspected.publicKeyUncompressedHex,
                deviceId = cleanDeviceId,
                challengeNonceHex = savedReceipt.challengeNonceHex,
                biometricEnrollmentSignatureHex = savedReceipt.biometricEnrollmentSignatureHex,
                requireEnrollmentSignature = true,
                trustedRootSpkiSha256Hex = keystoreProvider.trustedAttestationRootSpkiSha256Hex
            )
        }.getOrNull() ?: return null

        return inspected.material.copy(
            attestationChallengeSha256Hex = verified.attestationChallengeSha256Hex,
            biometricEnrollmentSignatureHex = verified.biometricEnrollmentSignatureHex,
            challengeNonceHex = savedReceipt.challengeNonceHex,
            deviceId = cleanDeviceId,
            provenance = verified.provenance,
            securityLevel = verified.securityLevel,
            attestationSecurityLevel = verified.attestationSecurityLevel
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
        requireHardwareProvenance: Boolean = true,
        vaultDir: File? = null
    ): MeshBiometricKeyMaterial = withProvisioningLock(lockDir) {
        val challengeDigest = MessageDigest.getInstance("SHA-256")
            .digest(challengeContext.toByteArray(StandardCharsets.UTF_8))
        val challengeHex = bytesToLowerHex(challengeDigest)

        val (currentActiveAlias, pointerExplicit) = resolveActiveBiometricAliasOrThrow(
            targetClient = null,
            vaultDir = vaultDir,
            keystoreProvider = asHardwareBiometricKeystoreProvider()
        )
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

        if (!forceRotate) {
            val existingMaterial = inspectExistingMeshBiometricKeyLocked(
                keyStore = keyStore,
                challengeHexFallback = challengeHex,
                expectedChallengeBytes = null,
                primaryAlias = currentActiveAlias,
                allowLegacyFallback = !pointerExplicit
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
        }

        // P0 Versioned Staging Alias: NEVER delete currentActiveAlias BEFORE replacement key B is generated & validated!
        val stagingAlias = AndroidEnrollmentTransactionCoordinator.allocateVersionedStagingAlias(
            baseAlias = MESH_BIOMETRIC_KEY_ALIAS,
            ownerGeneration = 1L,
            avoidAliases = setOf(
                currentActiveAlias,
                MESH_BIOMETRIC_KEY_ALIAS,
                LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS
            )
        )

        if (isStrongBoxSupportedByDevice) {
            try {
                generateBiometricEcKeyForAliasLocked(stagingAlias, challengeDigest, useStrongBox = true)
            } catch (_: StrongBoxUnavailableException) {
                deleteKeyAliasQuietly(stagingAlias)
                generateBiometricEcKeyForAliasLocked(stagingAlias, challengeDigest, useStrongBox = false)
            } catch (_: ProviderException) {
                deleteKeyAliasQuietly(stagingAlias)
                generateBiometricEcKeyForAliasLocked(stagingAlias, challengeDigest, useStrongBox = false)
            } catch (_: GeneralSecurityException) {
                deleteKeyAliasQuietly(stagingAlias)
                generateBiometricEcKeyForAliasLocked(stagingAlias, challengeDigest, useStrongBox = false)
            }
        } else {
            generateBiometricEcKeyForAliasLocked(stagingAlias, challengeDigest, useStrongBox = false)
        }

        val reloaded = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val provisioned = inspectExistingMeshBiometricKeyLocked(
            keyStore = reloaded,
            challengeHexFallback = challengeHex,
            expectedChallengeBytes = challengeDigest,
            primaryAlias = stagingAlias,
            allowLegacyFallback = false
        ) ?: run {
            deleteKeyAliasQuietly(stagingAlias)
            throw SecurityException("Failed to inspect provisioned AndroidKeyStore EC P-256 biometric key at '$stagingAlias'.")
        }

        if (requireHardwareProvenance) {
            try {
                requireHardwareApprovalProvenance(
                    provenance = provisioned.provenance,
                    userAuthEnforcedByHardware = provisioned.userAuthEnforcedByHardware,
                    attestationChainSize = provisioned.attestationChainDerBase64.size,
                    attestationSecurityLevel = provisioned.attestationSecurityLevel
                )
            } catch (err: Throwable) {
                deleteKeyAliasQuietly(stagingAlias)
                throw err
            }
        }

        if (vaultDir != null) {
            AndroidEnrollmentTransactionCoordinator.writeActiveAliasAtomically(
                vaultDir = vaultDir,
                record = AndroidBiometricActiveAliasRecord(
                    schemaVersion = 1,
                    activeAlias = stagingAlias,
                    publicKeyUncompressedHex = provisioned.publicKeyUncompressedHex,
                    opGeneration = 1L,
                    updatedAtMs = System.currentTimeMillis()
                )
            )
        }
        // Delete old active alias ONLY AFTER replacement key B is verified and active pointer switched!
        if (currentActiveAlias.isNotBlank() && currentActiveAlias != stagingAlias) {
            deleteKeyAliasQuietly(currentActiveAlias)
        }
        provisioned
    }

    /**
     * Prepares a fresh `SHA256withECDSA` [Signature] bound to the current active hardware-backed EC P-256
     * biometric key resolved from `<vaultDir>/mesh_biometric_active_alias.json` (falling back to
     * `MESH_BIOMETRIC_KEY_ALIAS` when absent), refusing unattested/legacy software keys before
     * `BiometricPrompt` unlock.
     */
    fun prepareBiometricApprovalSignature(
        keystoreProvider: HardwareBiometricKeystoreProvider = asHardwareBiometricKeystoreProvider(),
        targetClient: SelfwareSubstrateClient? = null,
        vaultDir: File? = targetClient?.vaultDir
    ): Pair<Signature, MeshBiometricKeyMaterial> =
        withProvisioningLock(lockDir) {
            if (keystoreProvider !is AndroidHardwareBiometricKeystoreProvider) {
                SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                    "prepareBiometricApprovalSignature.customKeystoreProvider"
                )
            }
            targetClient?.ensureEnrollmentAndKeyNotLockedOrThrow("prepareBiometricApprovalSignature")
            val (activeAlias, pointerExplicit) = resolveActiveBiometricAliasOrThrow(
                targetClient = targetClient,
                vaultDir = vaultDir,
                keystoreProvider = keystoreProvider
            )
            val inspected = inspectMatchingHardwareAttestedKeyOrNull(
                provider = keystoreProvider,
                primaryAlias = activeAlias,
                expectedPubkeyHex = targetClient?.enrolledBiometricPubkeyHex,
                allowLegacyFallback = !pointerExplicit
            ) ?: throw SecurityException(
                "No enrolled hardware-backed mesh biometric key at active alias '$activeAlias'; complete POST /api/mesh/pair first."
            )
            val material = inspected.material
            requireHardwareApprovalProvenance(
                provenance = material.provenance,
                userAuthEnforcedByHardware = material.userAuthEnforcedByHardware,
                attestationChainSize = material.attestationChainDerBase64.size,
                attestationSecurityLevel = material.attestationSecurityLevel
            )
            val privateKey = inspected.entry.privateKey
            val signature = try {
                Signature.getInstance(ECDSA_SHA256_ALGORITHM).apply {
                    initSign(privateKey)
                }
            } catch (invErr: KeyPermanentlyInvalidatedException) {
                keystoreProvider.deleteKeyEntryQuietly(material.alias)
                keystoreProvider.clearPersistedAttestationReceipt()
                targetClient?.latchBiometricRevocationLock(
                    reason = AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED,
                    detail = "Enrolled mesh biometric key '${material.alias}' permanently invalidated by new biometric enrollment; explicit reset & re-pair required.",
                    revokedAlias = material.alias
                )
                throw SecurityException(
                    "biometric_key_revoked_locked: Enrolled mesh biometric key permanently invalidated by new biometric enrollment; re-pair device.",
                    invErr
                )
            }
            signature to material
        }

    /**
     * Prompts the user with a Class 3 Strong Biometric `BiometricPrompt.CryptoObject(Signature)`
     * and signs [assertionTranscript] inside StrongBox / Hardware TEE using the current active alias.
     */
    suspend fun authenticateAndSignBiometricAssertion(
        activity: FragmentActivity,
        approvalSummary: String,
        assertionTranscript: String,
        targetClient: SelfwareSubstrateClient? = null,
        vaultDir: File? = targetClient?.vaultDir
    ): Pair<String, MeshBiometricKeyMaterial> {
        if (DeviceConditionBridge.isAndroidEmulatorBuild()) {
            throw SecurityException("Simulated emulator biometrics cannot sign hardware-backed remote approvals.")
        }
        val status = BiometricManager.from(context)
            .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        if (status != BiometricManager.BIOMETRIC_SUCCESS) {
            throw SecurityException("Class 3 BIOMETRIC_STRONG hardware authenticator unavailable (code=$status).")
        }

        val (pendingSignature, material) = prepareBiometricApprovalSignature(
            targetClient = targetClient,
            vaultDir = vaultDir
        )
        val unlockedSignature: Signature = suspendCancellableCoroutine { cont ->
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
        } catch (invErr: KeyPermanentlyInvalidatedException) {
            deleteKeyAliasQuietly(APPROVAL_SIGN_KEY_ALIAS)
            throw SecurityException(
                "Hardware approval signing key permanently invalidated by biometric enrollment change.",
                invErr
            )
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

    data class KeystoreWipeVerificationReport(
        val ok: Boolean,
        val keystoreVerifiedEmpty: Boolean,
        val remainingAliases: List<String>,
        val remainingWrappedFiles: List<String>,
        val failureReason: String? = null
    )

    /**
     * Canonical list of all AndroidKeyStore aliases managed anywhere across `mobile/android/SelfwareSubstrate`
     * (including `AndroidBiometricGateManager.BIOMETRIC_KEY_ALIAS` and custom `keyAlias` instances).
     */
    fun managedKeystoreAliases(): Set<String> = linkedSetOf(
        keyAlias,
        KEY_ALIAS,
        MESH_BIOMETRIC_KEY_ALIAS,
        PQ_BIOMETRIC_INTENT_KEY_ALIAS,
        LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS,
        APPROVAL_SIGN_KEY_ALIAS,
        PQ_KEM_KEY_ALIAS,
        PQ_DSA_KEY_ALIAS,
        PQ_ATTESTATION_KEY_ALIAS,
        SocialByoTokenKeystoreStore.SOCIAL_BYO_KEY_ALIAS,
        BIOMETRIC_GATE_KEY_ALIAS
    )

    /**
     * Canonical list of all wrapped key/seed/receipt artifacts stored under `noBackupFilesDir`.
     */
    fun managedNoBackupArtifactFiles(): List<File> {
        val baseDir = wrappedKeyFile.parentFile ?: context.noBackupFilesDir
        val names = linkedSetOf(
            wrappedKeyFilename,
            "$wrappedKeyFilename.tmp",
            "$wrappedKeyFilename.provenance",
            "$wrappedKeyFilename.provenance.tmp",
            WRAPPED_KEY_FILENAME,
            "$WRAPPED_KEY_FILENAME.tmp",
            "$WRAPPED_KEY_FILENAME.provenance",
            "$WRAPPED_KEY_FILENAME.provenance.tmp",
            BIOMETRIC_ATTESTATION_RECEIPT_FILENAME,
            "$BIOMETRIC_ATTESTATION_RECEIPT_FILENAME.tmp",
            "selfware_vault_key_pending.gcm",
            "selfware_vault_key_pending.gcm.tmp",
            "selfware_vault_key_pending.gcm.provenance",
            "selfware_vault_key_pending.gcm.provenance.tmp",
            SocialByoTokenKeystoreStore.SOCIAL_BYO_FILENAME,
            "${SocialByoTokenKeystoreStore.SOCIAL_BYO_FILENAME}.tmp",
            "selfware_pq_kem_seed_v2.gcm",
            "selfware_pq_kem_seed_v2.gcm.tmp",
            "selfware_pq_dsa_seed_v2.gcm",
            "selfware_pq_dsa_seed_v2.gcm.tmp",
            "sovereign_os_job_wake_receipt.json",
            "sovereign_os_job_wake_receipt.json.tmp"
        )
        return names.map { File(baseDir, it) }
    }

    /**
     * 1-tap Account Shred / Delete All Hardware Keys (Fail-Closed):
     * Wipes the vault wrapping key, Social Airlock BYO key, remote approval signing keys
     * (`APPROVAL_SIGN_KEY_ALIAS` + `MESH_BIOMETRIC_KEY_ALIAS`), `BIOMETRIC_GATE_KEY_ALIAS`,
     * all Post-Quantum identity key aliases, and any additional `design.selfware.substrate.*`
     * keystore entries, verifies `keyStore.containsAlias(alias) == false` for EVERY alias,
     * and zero-overwrites + unlinks all wrapped `.gcm` / `.tmp` / `.provenance` blobs in `noBackupFilesDir`.
     */
    fun deleteAllHardwareKeysDetailed(
        isolatedWipeOnly: Boolean = this.isolatedWipeOnly,
        keyStoreProvider: () -> KeyStore = { KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) } }
    ): KeystoreWipeVerificationReport = withProvisioningLock(lockDir) {
        if (isolatedWipeOnly) {
            if (!design.selfware.substrate.BuildConfig.DEBUG) {
                throw SecurityException("isolatedWipeOnly is restricted to debug/test sandboxes and forbidden in release builds")
            }
            require(keyAlias != KEY_ALIAS && wrappedKeyFilename != WRAPPED_KEY_FILENAME) {
                "isolatedWipeOnly requires a dedicated non-default test keyAlias and wrappedKeyFilename"
            }
        }
        val vaultFilesDeleted = deleteVaultKeyFilesOnlyLocked()
        val socialDeleted: Boolean
        val remainingFiles: List<String>

        if (isolatedWipeOnly) {
            socialDeleted = true
            val isolatedTargets = listOf(
                wrappedKeyFile,
                File(wrappedKeyFile.parentFile ?: context.noBackupFilesDir, "$wrappedKeyFilename.tmp"),
                provenanceMarkerFile,
                File(provenanceMarkerFile.parentFile ?: context.noBackupFilesDir, "${provenanceMarkerFile.name}.tmp")
            )
            remainingFiles = isolatedTargets.filter { it.exists() }.map { it.name }
        } else {
            socialDeleted = runCatching { deleteSocialByoToken() }.getOrDefault(false)
            val targets = managedNoBackupArtifactFiles()
            for (target in targets) {
                overwriteAndDelete(target)
            }
            // Sweep any stray *.gcm / *.gcm.tmp / *.provenance files directly in noBackupFilesDir
            runCatching {
                context.noBackupFilesDir.listFiles()?.forEach { f ->
                    if (f.isFile && (
                            f.name.endsWith(".gcm") ||
                                f.name.endsWith(".gcm.tmp") ||
                                f.name.endsWith(".provenance") ||
                                f.name.endsWith(".provenance.tmp")
                            )
                    ) {
                        overwriteAndDelete(f)
                    }
                }
            }
            remainingFiles = buildList {
                for (target in targets) {
                    if (target.exists()) add(target.name)
                }
                context.noBackupFilesDir.listFiles()?.forEach { f ->
                    if (f.isFile && f.name !in this && (
                            f.name.endsWith(".gcm") ||
                                f.name.endsWith(".gcm.tmp") ||
                                f.name.endsWith(".provenance") ||
                                f.name.endsWith(".provenance.tmp")
                            )
                    ) {
                        add(f.name)
                    }
                }
            }
        }

        val remainingAliases = mutableListOf<String>()
        var keystoreError: String? = null
        val keystoreVerifiedEmpty = try {
            val keyStore = keyStoreProvider()
            val aliasesToWipe = if (isolatedWipeOnly) {
                linkedSetOf(keyAlias)
            } else {
                LinkedHashSet<String>(managedKeystoreAliases()).also { all ->
                    runCatching {
                        val enumeration = keyStore.aliases()
                        while (enumeration != null && enumeration.hasMoreElements()) {
                            val discovered = enumeration.nextElement()
                            if (discovered != null && discovered.startsWith(SELFWARE_ALIAS_PREFIX)) {
                                all.add(discovered)
                            }
                        }
                    }
                }
            }
            for (alias in aliasesToWipe) {
                runCatching {
                    if (keyStore.containsAlias(alias)) {
                        keyStore.deleteEntry(alias)
                    }
                }.onFailure { err ->
                    if (keystoreError == null) {
                        keystoreError = err.message ?: err.javaClass.simpleName
                    }
                }
            }
            for (alias in aliasesToWipe) {
                val stillPresent = runCatching { keyStore.containsAlias(alias) }.getOrDefault(true)
                if (stillPresent) {
                    remainingAliases.add(alias)
                }
            }
            keystoreError == null && remainingAliases.isEmpty()
        } catch (err: Throwable) {
            keystoreError = err.message ?: err.javaClass.simpleName
            if (isolatedWipeOnly) {
                remainingAliases.add(keyAlias)
            } else {
                remainingAliases.addAll(managedKeystoreAliases())
            }
            false
        }

        val filesOk = vaultFilesDeleted && socialDeleted && remainingFiles.isEmpty()
        val overallOk = keystoreVerifiedEmpty && filesOk
        val reason = when {
            overallOk -> null
            !keystoreVerifiedEmpty && remainingFiles.isNotEmpty() ->
                "Hardware Keystore Deletion Failed (remaining aliases: ${remainingAliases.joinToString(",")}) and Residual Key Files Remain (${remainingFiles.joinToString(",")})"
            !keystoreVerifiedEmpty ->
                "Hardware Keystore Deletion Failed${keystoreError?.let { ": $it" }.orEmpty()}${if (remainingAliases.isNotEmpty()) " (remaining: ${remainingAliases.joinToString(",")})" else ""}"
            !socialDeleted ->
                "Hardware Keystore Social BYO Token Deletion Failed"
            else ->
                "Residual Wrapped Key Files Remain (${remainingFiles.joinToString(",")})"
        }
        KeystoreWipeVerificationReport(
            ok = overallOk,
            keystoreVerifiedEmpty = keystoreVerifiedEmpty,
            remainingAliases = remainingAliases,
            remainingWrappedFiles = remainingFiles,
            failureReason = reason
        )
    }

    fun deleteAllHardwareKeys(isolatedWipeOnly: Boolean = this.isolatedWipeOnly): Boolean =
        deleteAllHardwareKeysDetailed(isolatedWipeOnly = isolatedWipeOnly).ok

    private fun deleteVaultKeyFilesOnlyLocked(): Boolean {
        val file = wrappedKeyFile
        val tmpFile = File(file.parentFile ?: context.noBackupFilesDir, "$wrappedKeyFilename.tmp")
        val marker = provenanceMarkerFile
        val markerTmp = File(marker.parentFile ?: context.noBackupFilesDir, "${marker.name}.tmp")
        return overwriteAndDelete(file) &&
            overwriteAndDelete(tmpFile) &&
            overwriteAndDelete(marker) &&
            overwriteAndDelete(markerTmp)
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
                KeyProvenance.UNKNOWN_SECURE_UNVERIFIED -> "UNKNOWN_SECURE_UNVERIFIED"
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
                KeyProperties.SECURITY_LEVEL_UNKNOWN_SECURE -> "UNKNOWN_SECURE_UNVERIFIED"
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
        expectedChallengeBytes: ByteArray? = null,
        primaryAlias: String = MESH_BIOMETRIC_KEY_ALIAS,
        allowLegacyFallback: Boolean = true
    ): MeshBiometricKeyMaterial? {
        val candidates = if (allowLegacyFallback) {
            linkedSetOf(primaryAlias, MESH_BIOMETRIC_KEY_ALIAS, LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS)
        } else {
            linkedSetOf(primaryAlias)
        }
        val targetAlias = candidates.firstOrNull { it.isNotBlank() && keyStore.containsAlias(it) }
            ?: return null
        val privateKey = keyStore.getKey(targetAlias, null) as? PrivateKey ?: return null
        val certChain = keyStore.getCertificateChain(targetAlias)?.toList().orEmpty()
        val x509Chain = certChain.mapNotNull { it as? X509Certificate }
        val leafPub = (x509Chain.firstOrNull()?.publicKey ?: keyStore.getCertificate(targetAlias)?.publicKey)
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
            verifyCertificateChainSignaturesAndValidity(
                x509Chain = x509Chain,
                expectedEnrolledP256UncompressedHex = uncompressedHex,
                trustedRootSpkiSha256Hex = OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
            )
            val extRaw = x509Chain.firstOrNull()?.getExtensionValue(ANDROID_KEY_ATTESTATION_OID)
                ?: throw SecurityException("Missing OID $ANDROID_KEY_ATTESTATION_OID")
            val parsed = parseAndroidKeyAttestationExtension(extRaw)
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
            probedSecurityLevel != KeystoreSecurityLevel.STRONGBOX &&
                probedSecurityLevel != KeystoreSecurityLevel.TRUSTED_ENVIRONMENT ->
                probedSecurityLevel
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
            alias = targetAlias,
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
                // P1 #11: Never promote UNMEASURED KeyInfo to HARDWARE_STRONGBOX.
                val sb = isKeyStrongBoxBacked(strongBoxKey, fallbackIfUnknown = false)
                val level = probeKeySecurityLevel(strongBoxKey)
                val prov = probeSecretKeyProvenance(strongBoxKey, isLegacyMigrated = false)
                return WrappingKeyQuad(
                    key = strongBoxKey,
                    strongBoxBacked = sb,
                    securityLevel = level,
                    provenance = prov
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
        val builder = KeyGenParameterSpec.Builder(
            APPROVAL_SIGN_KEY_ALIAS,
            KeyProperties.PURPOSE_SIGN or KeyProperties.PURPOSE_VERIFY
        )
            .setAlgorithmParameterSpec(ECGenParameterSpec(SECP256R1_CURVE))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
            .setIsStrongBoxBacked(useStrongBox)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            builder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            builder.setUserAuthenticationValidityDurationSeconds(-1)
        }
        kpg.initialize(builder.build())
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

    fun asHardwareBiometricKeystoreProvider(): HardwareBiometricKeystoreProvider =
        AndroidHardwareBiometricKeystoreProvider(this)

    internal fun loadPersistedBiometricAttestationReceiptLocked(): PersistedBiometricAttestationReceipt? {
        val baseDir = wrappedKeyFile.parentFile ?: context.noBackupFilesDir
        val file = File(baseDir, BIOMETRIC_ATTESTATION_RECEIPT_FILENAME)
        val path = file.toPath()
        if (Files.isSymbolicLink(path) || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) return null
        return runCatching {
            PersistedBiometricAttestationReceipt.fromJson(
                org.json.JSONObject(String(Files.readAllBytes(path), StandardCharsets.UTF_8))
            )
        }.getOrNull()
    }

    internal fun savePersistedBiometricAttestationReceiptLocked(receipt: PersistedBiometricAttestationReceipt) {
        runCatching {
            val baseDir = wrappedKeyFile.parentFile ?: context.noBackupFilesDir
            baseDir.mkdirs()
            if (Files.isSymbolicLink(baseDir.toPath())) return@runCatching
            val file = File(baseDir, BIOMETRIC_ATTESTATION_RECEIPT_FILENAME)
            val tmp = File(baseDir, "$BIOMETRIC_ATTESTATION_RECEIPT_FILENAME.tmp")
            val filePath = file.toPath()
            val tmpPath = tmp.toPath()
            if (Files.isSymbolicLink(filePath) || Files.isSymbolicLink(tmpPath)) return@runCatching
            val bytes = receipt.toJson().toString().toByteArray(StandardCharsets.UTF_8)
            FileChannel.open(
                tmpPath,
                StandardOpenOption.CREATE,
                StandardOpenOption.WRITE,
                StandardOpenOption.TRUNCATE_EXISTING,
                LinkOption.NOFOLLOW_LINKS
            ).use { ch ->
                val buf = ByteBuffer.wrap(bytes)
                while (buf.hasRemaining()) {
                    ch.write(buf)
                }
                ch.force(true)
            }
            atomicReplaceFile(tmp, file)
        }
    }

    internal fun clearPersistedBiometricAttestationReceiptLocked() {
        val baseDir = wrappedKeyFile.parentFile ?: context.noBackupFilesDir
        overwriteAndDelete(File(baseDir, BIOMETRIC_ATTESTATION_RECEIPT_FILENAME))
        overwriteAndDelete(File(baseDir, "$BIOMETRIC_ATTESTATION_RECEIPT_FILENAME.tmp"))
    }

    private fun generateBiometricEcKeyForAliasLocked(
        alias: String,
        challengeBytes: ByteArray,
        useStrongBox: Boolean
    ) {
        val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, ANDROID_KEYSTORE)
        val builder = KeyGenParameterSpec.Builder(
            alias,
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

    data class HardwareKeystoreEntrySnapshot(
        val alias: String,
        val privateKey: PrivateKey,
        val x509Chain: List<X509Certificate>,
        val keystoreSecurityLevel: KeystoreSecurityLevel,
        val userAuthEnforcedByHardware: Boolean
    )

    data class PersistedBiometricAttestationReceipt(
        val alias: String,
        val publicKeyUncompressedHex: String,
        val deviceId: String,
        val challengeNonceHex: String,
        val biometricEnrollmentSignatureHex: String,
        val attestationSecurityLevel: Int,
        val provenanceWireValue: String
    ) {
        fun toJson(): org.json.JSONObject = org.json.JSONObject()
            .put("alias", alias)
            .put("public_key_uncompressed_hex", publicKeyUncompressedHex.trim().lowercase(Locale.US))
            .put("device_id", deviceId.trim())
            .put("challenge_nonce_hex", challengeNonceHex.trim().lowercase(Locale.US))
            .put("biometric_enrollment_signature_hex", biometricEnrollmentSignatureHex.trim().lowercase(Locale.US))
            .put("attestation_security_level", attestationSecurityLevel)
            .put("provenance", provenanceWireValue)

        companion object {
            fun fromMaterial(material: MeshBiometricKeyMaterial): PersistedBiometricAttestationReceipt =
                PersistedBiometricAttestationReceipt(
                    alias = material.alias,
                    publicKeyUncompressedHex = material.publicKeyUncompressedHex.trim().lowercase(Locale.US),
                    deviceId = material.deviceId.trim(),
                    challengeNonceHex = material.challengeNonceHex.trim().lowercase(Locale.US),
                    biometricEnrollmentSignatureHex = material.biometricEnrollmentSignatureHex.orEmpty().trim().lowercase(Locale.US),
                    attestationSecurityLevel = material.attestationSecurityLevel
                        ?: if (material.provenance == KeyProvenance.HARDWARE_STRONGBOX) {
                            ATTESTATION_SECURITY_LEVEL_STRONGBOX
                        } else {
                            ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT
                        },
                    provenanceWireValue = material.provenance.wireValue
                )

            fun fromJson(obj: org.json.JSONObject): PersistedBiometricAttestationReceipt? {
                val pub = obj.optString("public_key_uncompressed_hex", "").trim().lowercase(Locale.US)
                val dev = obj.optString("device_id", "").trim()
                val nonce = obj.optString("challenge_nonce_hex", "").trim().lowercase(Locale.US)
                val sig = obj.optString("biometric_enrollment_signature_hex", "").trim().lowercase(Locale.US)
                if (pub.isEmpty() || dev.isEmpty() || nonce.isEmpty() || sig.isEmpty()) return null
                return PersistedBiometricAttestationReceipt(
                    alias = obj.optString("alias", MESH_BIOMETRIC_KEY_ALIAS).ifBlank { MESH_BIOMETRIC_KEY_ALIAS },
                    publicKeyUncompressedHex = pub,
                    deviceId = dev,
                    challengeNonceHex = nonce,
                    biometricEnrollmentSignatureHex = sig,
                    attestationSecurityLevel = obj.optInt("attestation_security_level", ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT),
                    provenanceWireValue = obj.optString("provenance", KeyProvenance.HARDWARE_TEE.wireValue)
                )
            }
        }
    }

    interface HardwareBiometricKeystoreProvider {
        val trustedAttestationRootSpkiSha256Hex: Set<String>
            get() = OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
        val isStrongBoxSupported: Boolean
        fun loadKeyEntryOrNull(alias: String): HardwareKeystoreEntrySnapshot?
        fun generateBiometricEcP256Key(alias: String, challengeBytes: ByteArray, useStrongBox: Boolean)
        fun deleteKeyEntryQuietly(alias: String)
        fun containsAlias(alias: String): Boolean
        fun loadPersistedAttestationReceiptOrNull(): PersistedBiometricAttestationReceipt? = null
        fun savePersistedAttestationReceipt(receipt: PersistedBiometricAttestationReceipt) {}
        fun clearPersistedAttestationReceipt() {}
    }

    internal class AndroidHardwareBiometricKeystoreProvider(
        private val manager: StrongBoxKeystoreManager
    ) : HardwareBiometricKeystoreProvider {
        override val trustedAttestationRootSpkiSha256Hex: Set<String>
            get() = OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX

        override val isStrongBoxSupported: Boolean
            get() = manager.isStrongBoxSupportedByDevice

        override fun loadKeyEntryOrNull(alias: String): HardwareKeystoreEntrySnapshot? = runCatching {
            val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (!ks.containsAlias(alias)) return@runCatching null
            val priv = ks.getKey(alias, null) as? PrivateKey ?: return@runCatching null
            val certs = ks.getCertificateChain(alias)?.mapNotNull { it as? X509Certificate }.orEmpty()
            val (probedLevel, hwUserAuth) = manager.probePrivateKeyInfo(priv)
            HardwareKeystoreEntrySnapshot(
                alias = alias,
                privateKey = priv,
                x509Chain = certs,
                keystoreSecurityLevel = probedLevel,
                userAuthEnforcedByHardware = hwUserAuth
            )
        }.getOrNull()

        override fun generateBiometricEcP256Key(alias: String, challengeBytes: ByteArray, useStrongBox: Boolean) {
            manager.generateBiometricEcKeyForAliasLocked(alias, challengeBytes, useStrongBox)
        }

        override fun deleteKeyEntryQuietly(alias: String) {
            manager.deleteKeyAliasQuietly(alias)
        }

        override fun containsAlias(alias: String): Boolean = runCatching {
            val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            ks.containsAlias(alias)
        }.getOrDefault(false)

        override fun loadPersistedAttestationReceiptOrNull(): PersistedBiometricAttestationReceipt? =
            manager.loadPersistedBiometricAttestationReceiptLocked()

        override fun savePersistedAttestationReceipt(receipt: PersistedBiometricAttestationReceipt) {
            manager.savePersistedBiometricAttestationReceiptLocked(receipt)
        }

        override fun clearPersistedAttestationReceipt() {
            manager.clearPersistedBiometricAttestationReceiptLocked()
        }
    }

    data class InspectedHardwareBiometricKey(
        val entry: HardwareKeystoreEntrySnapshot,
        val publicKeyUncompressedHex: String,
        val honestProvenance: HonestKeystoreKeyProvenance,
        val material: MeshBiometricKeyMaterial
    )

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val SELFWARE_ALIAS_PREFIX = "design.selfware.substrate."
        const val DEFAULT_VAULT_WRAP_KEY_ALIAS = "design.selfware.substrate.vault.wrap.v1"
        private const val KEY_ALIAS = DEFAULT_VAULT_WRAP_KEY_ALIAS
        const val MESH_BIOMETRIC_KEY_ALIAS = "design.selfware.substrate.mesh.biometric.p256.v1"
        const val LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS = "design.selfware.substrate.pq.biometric.intent.p256.v1"
        const val PQ_BIOMETRIC_INTENT_KEY_ALIAS = MESH_BIOMETRIC_KEY_ALIAS
        const val VAULT_ENROLLED_BIOMETRIC_FILENAME = "mesh_biometric.enc"
        const val VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME = "trusted_attestation_roots.enc"
        const val BIOMETRIC_ATTESTATION_RECEIPT_FILENAME = "selfware_mesh_biometric_attestation.provenance"
        const val APPROVAL_SIGN_KEY_ALIAS = "design.selfware.substrate.control.approval.ec.v1"
        const val PQ_KEM_KEY_ALIAS = "design.selfware.substrate.pq.kem.v2"
        const val PQ_DSA_KEY_ALIAS = "design.selfware.substrate.pq.dsa.v2"
        const val PQ_ATTESTATION_KEY_ALIAS = "design.selfware.substrate.pq.attest.v2"
        const val BIOMETRIC_GATE_KEY_ALIAS = "design.selfware.substrate.biometric.gate.v1"
        const val ANDROID_KEY_ATTESTATION_FORMAT_V1 = "android_key_attestation_x509_v1"
        const val ANDROID_KEY_ATTESTATION_OID = "1.3.6.1.4.1.11129.2.1.17"
        const val ATTESTATION_SECURITY_LEVEL_SOFTWARE = 0
        const val ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT = 1
        const val ATTESTATION_SECURITY_LEVEL_STRONGBOX = 2

        /**
         * Official Google Android Hardware Key Attestation Root CA SubjectPublicKeyInfo (SPKI) SHA-256 pins
         * (`https://android.googleapis.com/attestation/root`, `P0 #2` & `P1 #11`).
         */
        val OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX: Set<String> = setOf(
            // Google Hardware Attestation RSA-4096 Root CA (serialNumber=f92009e853b6b045, factory + renewed 2022–2042)
            "feb2ea7551ee316ed4bb443c8293b884dbfdea40b603ee3e4f4a897e4580fbae",
            // Google LLC Android Key Attestation CA1 (EC P-384 Remote Key Provisioning Root CA)
            "3ee44512a1af2beb39c889490c60ea3f82e43f5d5a5532f5ab9419f676cd07ec",
            // Google LLC Android PQC Key Attestation CA1
            "448683040b314116a2de8d318812da1d14ee2102a661859d8a8750ab1e4234c1"
        )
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
         * Never promotes `SECURITY_LEVEL_UNKNOWN_SECURE` or unclassified `insideSecureHardware`
         * to `HARDWARE_TEE` or `HARDWARE_STRONGBOX`; unverified secure levels map to
         * [KeyProvenance.UNKNOWN_SECURE_UNVERIFIED] (`isHardwareBacked = false`) and are refused
         * fail-closed for remote approval signing.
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
                        return if (isLegacyMigrated) {
                            KeyProvenance.LEGACY_MIGRATED
                        } else {
                            KeyProvenance.UNKNOWN_SECURE_UNVERIFIED
                        }
                    }
                }
            }
            return when (insideSecureHardware) {
                true -> if (isLegacyMigrated) {
                    KeyProvenance.LEGACY_MIGRATED
                } else {
                    KeyProvenance.UNKNOWN_SECURE_UNVERIFIED
                }
                false -> KeyProvenance.SOFTWARE_FALLBACK
                null -> if (isLegacyMigrated) KeyProvenance.LEGACY_MIGRATED else KeyProvenance.SOFTWARE_FALLBACK
            }
        }

        fun classifyVaultKeyProvenance(securityLevel: KeystoreSecurityLevel): KeyProvenance =
            when (securityLevel) {
                KeystoreSecurityLevel.STRONGBOX -> KeyProvenance.HARDWARE_STRONGBOX
                KeystoreSecurityLevel.TRUSTED_ENVIRONMENT -> KeyProvenance.HARDWARE_TEE
                KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED -> KeyProvenance.UNKNOWN_SECURE_UNVERIFIED
                KeystoreSecurityLevel.SOFTWARE,
                KeystoreSecurityLevel.UNMEASURED -> KeyProvenance.LEGACY_UNATTESTED
            }

        fun classifyBiometricKeyProvenance(
            securityLevel: KeystoreSecurityLevel,
            userAuthEnforcedByHardware: Boolean,
            attestationChainSize: Int
        ): KeyProvenance {
            if (securityLevel == KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED) {
                return KeyProvenance.UNKNOWN_SECURE_UNVERIFIED
            }
            if (!userAuthEnforcedByHardware || attestationChainSize < 2) {
                return KeyProvenance.LEGACY_UNATTESTED
            }
            return when (securityLevel) {
                KeystoreSecurityLevel.STRONGBOX -> KeyProvenance.HARDWARE_STRONGBOX
                KeystoreSecurityLevel.TRUSTED_ENVIRONMENT -> KeyProvenance.HARDWARE_TEE
                KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED -> KeyProvenance.UNKNOWN_SECURE_UNVERIFIED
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
        fun parseAndroidKeyAttestationExtension(rawExtensionValue: ByteArray): ParsedAndroidKeyAttestationExtension {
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
            seq.readElement(expectedTag = 0x30, label = "softwareEnforced AuthorizationList")
            seq.readElement(expectedTag = 0x30, label = "hardwareEnforced AuthorizationList")
            if (seq.hasRemaining()) {
                throw SecurityException("Unexpected trailing fields in KeyDescription ASN.1 SEQUENCE.")
            }

            return ParsedAndroidKeyAttestationExtension(
                attestationVersion = attestationVersion,
                attestationSecurityLevel = attestationSecurityLevel,
                keyMintVersion = keyMintVersion,
                keyMintSecurityLevel = keyMintSecurityLevel,
                attestationChallenge = attestationChallenge,
                uniqueId = uniqueId
            )
        }

        internal fun verifyCertificateChainSignaturesAndValidity(
            x509Chain: List<X509Certificate>,
            expectedEnrolledP256UncompressedHex: String,
            validationTime: Date = Date(),
            trustedRootSpkiSha256Hex: Set<String> = OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX
        ) {
            if (x509Chain.size < 2) {
                throw SecurityException(
                    "Android Key Attestation X.509 chain requires >= 2 certificates (leaf -> root), got ${x509Chain.size}."
                )
            }
            if (trustedRootSpkiSha256Hex.isEmpty()) {
                throw SecurityException("Android Key Attestation requires at least one pinned root CA SPKI SHA-256 trust anchor.")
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
            if (root.issuerX500Principal != root.subjectX500Principal) {
                throw SecurityException(
                    "X.509 attestation root certificate must be self-issued (issuer='${root.issuerX500Principal}' != subject='${root.subjectX500Principal}')."
                )
            }
            try {
                root.verify(root.publicKey)
            } catch (err: Exception) {
                throw SecurityException("X.509 root attestation certificate self-signature invalid: ${err.message}", err)
            }

            val rootSpkiSha256Hex = bytesToLowerHex(
                MessageDigest.getInstance("SHA-256").digest(root.publicKey.encoded)
            )
            if (trustedRootSpkiSha256Hex.none { it.trim().equals(rootSpkiSha256Hex, ignoreCase = true) }) {
                throw SecurityException(
                    "Untrusted Android Key Attestation root CA (spki_sha256=$rootSpkiSha256Hex is not pinned in official Google Hardware Attestation Root CAs)."
                )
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
         * for Android Key Attestation (`P0 #1` & `P1 #11`), strictly pinned by default to
         * [OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX].
         */
        fun validateHexDerCertificateChain(
            x509ChainDerHex: List<String>,
            expectedEnrolledP256UncompressedHex: String,
            deviceId: String,
            challengeNonceHex: String,
            biometricEnrollmentSignatureHex: String? = null,
            requireEnrollmentSignature: Boolean = true,
            trustedRootSpkiSha256Hex: Set<String> = OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX,
            validationTime: Date = Date()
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
                trustedRootSpkiSha256Hex = trustedRootSpkiSha256Hex,
                validationTime = validationTime
            )
        }

        /**
         * Complete local Android Key Attestation X.509 validator (`P0 #1` & `P1 #11`):
         * - `chain.size >= 2`
         * - Every `X509Certificate.checkValidity(validationTime)`
         * - Signature chain `cert[i].verify(cert[i+1].publicKey)` (+ mandatory root self-signature & SPKI SHA-256 pin against [trustedRootSpkiSha256Hex])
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
            trustedRootSpkiSha256Hex: Set<String> = OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX,
            validationTime: Date = Date()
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
                validationTime = validationTime,
                trustedRootSpkiSha256Hex = trustedRootSpkiSha256Hex
            )

            val leafCert = x509Chain.first()
            val extBytes = leafCert.getExtensionValue(ANDROID_KEY_ATTESTATION_OID)
                ?: throw SecurityException(
                    "Leaf X.509 certificate missing Android Key Attestation extension OID $ANDROID_KEY_ATTESTATION_OID."
                )
            val parsedExt = parseAndroidKeyAttestationExtension(extBytes)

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

        internal fun bytesToLowerHex(bytes: ByteArray): String =
            bytes.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }

        internal fun resolveActiveBiometricAliasOrThrow(
            targetClient: SelfwareSubstrateClient?,
            vaultDir: File?,
            keystoreProvider: HardwareBiometricKeystoreProvider? = null
        ): Pair<String, Boolean> {
            if (targetClient != null) {
                return when (val outcome = targetClient.enrollmentCoordinator.readActiveAliasOutcome()) {
                    is AndroidActiveAliasReadOutcome.Present -> outcome.record.activeAlias to true
                    is AndroidActiveAliasReadOutcome.Absent -> {
                        val fallback = targetClient.enrolledBiometricAlias?.takeIf { it.isNotBlank() }
                            ?: keystoreProvider?.loadPersistedAttestationReceiptOrNull()?.alias?.takeIf { it.isNotBlank() }
                            ?: MESH_BIOMETRIC_KEY_ALIAS
                        fallback to false
                    }
                    is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt -> {
                        // Delegates to fail-closed latching resolver.
                        targetClient.resolveActiveBiometricAliasOrThrow() to true
                    }
                }
            }
            if (vaultDir != null) {
                return when (val outcome = AndroidEnrollmentTransactionCoordinator.readActiveAliasOutcome(vaultDir)) {
                    is AndroidActiveAliasReadOutcome.Present -> outcome.record.activeAlias to true
                    is AndroidActiveAliasReadOutcome.Absent -> {
                        val fallback = keystoreProvider?.loadPersistedAttestationReceiptOrNull()?.alias?.takeIf { it.isNotBlank() }
                            ?: MESH_BIOMETRIC_KEY_ALIAS
                        fallback to false
                    }
                    is AndroidActiveAliasReadOutcome.UnsafeOrCorrupt -> {
                        throw SecurityException("${outcome.errorCode}: ${outcome.detail}")
                    }
                }
            }
            val fallback = keystoreProvider?.loadPersistedAttestationReceiptOrNull()?.alias?.takeIf { it.isNotBlank() }
                ?: MESH_BIOMETRIC_KEY_ALIAS
            return fallback to false
        }

        internal fun inspectMatchingHardwareAttestedKeyOrNull(
            provider: HardwareBiometricKeystoreProvider,
            primaryAlias: String = MESH_BIOMETRIC_KEY_ALIAS,
            expectedPubkeyHex: String? = null,
            allowLegacyFallback: Boolean = true
        ): InspectedHardwareBiometricKey? {
            if (provider.trustedAttestationRootSpkiSha256Hex != OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX) {
                SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                    "inspectMatchingHardwareAttestedKeyOrNull.customAttestationRoots"
                )
            }
            val receiptAlias = runCatching { provider.loadPersistedAttestationReceiptOrNull()?.alias }
                .getOrNull()
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
            val candidateAliases = if (allowLegacyFallback) {
                linkedSetOf<String>().apply {
                    if (primaryAlias.isNotBlank()) add(primaryAlias)
                    if (receiptAlias != null) add(receiptAlias)
                    add(MESH_BIOMETRIC_KEY_ALIAS)
                    add(LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS)
                }
            } else {
                linkedSetOf<String>().apply {
                    if (primaryAlias.isNotBlank()) add(primaryAlias)
                }
            }
            val cleanExpectedPub = expectedPubkeyHex?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() }
            for (alias in candidateAliases) {
                val entry = provider.loadKeyEntryOrNull(alias) ?: continue
                if (!entry.userAuthEnforcedByHardware) continue
                if (entry.keystoreSecurityLevel != KeystoreSecurityLevel.STRONGBOX &&
                    entry.keystoreSecurityLevel != KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
                ) {
                    continue
                }
                val x509Chain = entry.x509Chain
                if (x509Chain.size < 2) continue
                val leafPub = x509Chain.first().publicKey as? ECPublicKey ?: continue
                val pubHex = encodeEcPublicKeyUncompressedHex(leafPub).lowercase(Locale.US)
                if (cleanExpectedPub != null && !cleanExpectedPub.equals(pubHex, ignoreCase = true)) {
                    continue
                }
                val parsedExt = runCatching {
                    verifyCertificateChainSignaturesAndValidity(
                        x509Chain = x509Chain,
                        expectedEnrolledP256UncompressedHex = pubHex,
                        trustedRootSpkiSha256Hex = provider.trustedAttestationRootSpkiSha256Hex
                    )
                    val rawExt = x509Chain.first().getExtensionValue(ANDROID_KEY_ATTESTATION_OID)
                        ?: return@runCatching null
                    parseAndroidKeyAttestationExtension(rawExt)
                }.getOrNull() ?: continue
                if (!parsedExt.isHardwareAttestedSecurityLevel) continue

                val effectiveSecLevel = if (
                    parsedExt.mappedSecurityLevel == KeystoreSecurityLevel.STRONGBOX &&
                    entry.keystoreSecurityLevel == KeystoreSecurityLevel.STRONGBOX
                ) {
                    KeystoreSecurityLevel.STRONGBOX
                } else {
                    KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
                }
                val keyProv = if (effectiveSecLevel == KeystoreSecurityLevel.STRONGBOX) {
                    KeyProvenance.HARDWARE_STRONGBOX
                } else {
                    KeyProvenance.HARDWARE_TEE
                }
                val honestProv = HonestKeystoreKeyProvenance.fromKeyProvenance(keyProv)
                if (!honestProv.isTrustedHardware) continue

                val spkiB64 = Base64.getEncoder().encodeToString(leafPub.encoded)
                val spkiHex = bytesToLowerHex(leafPub.encoded)
                val chainB64 = x509Chain.map { Base64.getEncoder().encodeToString(it.encoded) }
                val chainHex = x509Chain.map { bytesToLowerHex(it.encoded) }
                val leafCertSigHex = x509Chain.firstOrNull()
                    ?.signature
                    ?.let { runCatching { canonicalizeP256DerSignatureHex(it) }.getOrElse { _ -> bytesToLowerHex(it) } }
                val rootEcPubHex = x509Chain.lastOrNull()
                    ?.publicKey
                    ?.let { it as? ECPublicKey }
                    ?.let { runCatching { encodeEcPublicKeyUncompressedHex(it) }.getOrNull() }
                val challengeHex = bytesToLowerHex(parsedExt.attestationChallenge)
                val savedReceipt = provider.loadPersistedAttestationReceiptOrNull()
                    ?.takeIf { it.publicKeyUncompressedHex.equals(pubHex, ignoreCase = true) }

                val material = MeshBiometricKeyMaterial(
                    alias = alias,
                    publicKeyUncompressedHex = pubHex,
                    publicKeySpkiDerBase64 = spkiB64,
                    attestationChallengeSha256Hex = challengeHex,
                    attestationChainDerBase64 = chainB64,
                    attestationRootPubkeyHex = rootEcPubHex,
                    securityLevel = effectiveSecLevel,
                    provenance = keyProv,
                    userAuthEnforcedByHardware = entry.userAuthEnforcedByHardware,
                    publicKeySpkiDerHex = spkiHex,
                    attestationCertSignatureHex = leafCertSigHex,
                    x509ChainDerHex = chainHex,
                    attestationFormat = ANDROID_KEY_ATTESTATION_FORMAT_V1,
                    biometricEnrollmentSignatureHex = savedReceipt?.biometricEnrollmentSignatureHex,
                    challengeNonceHex = savedReceipt?.challengeNonceHex.orEmpty(),
                    deviceId = savedReceipt?.deviceId.orEmpty(),
                    attestationSecurityLevel = if (effectiveSecLevel == KeystoreSecurityLevel.STRONGBOX) {
                        ATTESTATION_SECURITY_LEVEL_STRONGBOX
                    } else {
                        ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT
                    }
                )
                return InspectedHardwareBiometricKey(
                    entry = entry,
                    publicKeyUncompressedHex = pubHex,
                    honestProvenance = honestProv,
                    material = material
                )
            }
            return null
        }
    }
}

/**
 * Production hardware-backed [BiometricIntentSigner] binding Post-Quantum sovereign ceremonies
 * (`signPqChallenge`, `sealPqPortableBackup`, `openPqPortableBackup`, `exportPqRecoveryKey`,
 * `shredPqIdentity`, `pqSplitShamirJson`, `pqReconstructShamirJson`, `recoverPqIdentity`) to:
 * 1. The unified `"AndroidKeyStore"` EC P-256 (`secp256r1`) signing key
 *    ([StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS]) provisioned in StrongBox
 *    (falling back cleanly to Hardware TEE) with `setUserAuthenticationRequired(true)` and
 *    `setAttestationChallenge(SHA-256(canonicalTranscript))`.
 * 2. Live Google Hardware Attestation Root CA X.509 certificate chain export (`android_key_attestation_x509_v1`)
 *    enrolled into Rust via `enrollGoogleAttestedHardwareBiometricKey` (`mesh_biometric.enc` +
 *    `trusted_attestation_roots.enc`, shared seamlessly across Mesh Pairing, PQ ceremonies,
 *    Remote `/decide` approvals, and cold process restarts).
 * 3. Interactive Class 3 `androidx.biometric.BiometricPrompt` with `BiometricPrompt.CryptoObject(signature)`
 *    dispatched onto the active [FragmentActivity] main executor while blocking the background
 *    `Dispatchers.IO` caller via [java.util.concurrent.CountDownLatch] (refusing synchronous UI main-thread invocation).
 */
class AndroidKeystoreBiometricIntentSigner(
    private val activityProvider: () -> FragmentActivity?,
    private val context: Context?,
    private val clientProvider: () -> SelfwareSubstrateClient?,
    private val keyAlias: String = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
    private val deviceId: String = "android-sovereign-pq",
    private val keystoreProviderOverride: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider? = null,
    private val lockDirOverride: File? = null,
    private val biometricUnlockPrompterOverride: ((Signature, String, String) -> Signature)? = null
) : BiometricIntentSigner {

    constructor(
        activityProvider: () -> FragmentActivity?,
        context: Context,
        clientProvider: () -> SelfwareSubstrateClient?,
        keyAlias: String = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
        deviceId: String = "android-sovereign-pq"
    ) : this(
        activityProvider = activityProvider,
        context = context,
        clientProvider = clientProvider,
        keyAlias = keyAlias,
        deviceId = deviceId,
        keystoreProviderOverride = null,
        lockDirOverride = null,
        biometricUnlockPrompterOverride = null
    )

    init {
        if (keystoreProviderOverride != null || lockDirOverride != null || biometricUnlockPrompterOverride != null) {
            SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                "AndroidKeystoreBiometricIntentSigner.injectedTestProvider"
            )
        }
    }

    private val appContext: Context? = context?.let { it.applicationContext ?: it }
    private val keystoreHelper: StrongBoxKeystoreManager? = appContext?.let { StrongBoxKeystoreManager(it) }
    private val effectiveKeystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider
        get() = keystoreProviderOverride
            ?: keystoreHelper?.asHardwareBiometricKeystoreProvider()
            ?: throw SecurityException("No Android Context or HardwareBiometricKeystoreProvider bound to AndroidKeystoreBiometricIntentSigner")

    private fun resolveLockDir(targetClient: SelfwareSubstrateClient): File =
        lockDirOverride
            ?: appContext?.noBackupFilesDir
            ?: targetClient.vaultDir

    override fun signBiometricIntent(challenge: BiometricIntentChallenge): BiometricApprovalProofModel {
        val usingInjectedTestSeam =
            keystoreProviderOverride != null || biometricUnlockPrompterOverride != null
        val mainLooper = runCatching { android.os.Looper.getMainLooper() }.getOrNull()
        if (mainLooper != null && android.os.Looper.myLooper() === mainLooper) {
            throw IllegalStateException(
                "AndroidKeystoreBiometricIntentSigner cannot run synchronously on the Android UI main thread (deadlock guard); invoke from Dispatchers.IO"
            )
        }
        if (!usingInjectedTestSeam) {
            if (DeviceConditionBridge.isAndroidEmulatorBuild()) {
                throw SecurityException("Emulator runtime lacks genuine StrongBox/TEE hardware X.509 biometric key attestation")
            }
            val ctx = appContext
                ?: throw SecurityException("Android Context is required for BiometricManager verification")
            val authStatus = BiometricManager.from(ctx)
                .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            if (authStatus != BiometricManager.BIOMETRIC_SUCCESS) {
                throw SecurityException("No hardware biometric enrolled on device")
            }
        } else {
            SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                "AndroidKeystoreBiometricIntentSigner.signBiometricIntent"
            )
        }
        val activity = activityProvider()
        if (activity == null && biometricUnlockPrompterOverride == null) {
            throw SecurityException("Active FragmentActivity is required for BiometricPrompt confirmation")
        }
        val targetClient = clientProvider()
            ?: throw SecurityException("No active SelfwareSubstrateClient bound to AndroidKeystoreBiometricIntentSigner")
        targetClient.ensureEnrollmentAndKeyNotLockedOrThrow(challenge.intentKind)

        val (privateKey, pubUncompressedHex, honestProvenance, activeSigningAlias) = ensureEnrolledHardwareBiometricKey(
            activity = activity,
            targetClient = targetClient
        )
        honestProvenance.requireTrustedHardwareOrThrow(challenge.intentKind)

        val pendingSig = try {
            Signature.getInstance(StrongBoxKeystoreManager.ECDSA_SHA256_ALGORITHM).apply {
                initSign(privateKey)
            }
        } catch (invErr: KeyPermanentlyInvalidatedException) {
            deleteSpecificAliasQuietly(activeSigningAlias)
            targetClient.latchBiometricRevocationLock(
                reason = AndroidBiometricRevocationReason.KEY_PERMANENTLY_INVALIDATED,
                detail = "Hardware biometric key '$activeSigningAlias' permanently invalidated by OS biometric enrollment change; zero protected tool effects executed.",
                revokedAlias = activeSigningAlias
            )
            throw SecurityException(
                "biometric_key_revoked_locked: Hardware biometric key invalidated by OS biometric enrollment change; explicit reset & re-enrollment required",
                invErr
            )
        }

        val unlockedSig = unlockSignature(
            activity = activity,
            title = "Authorize Sovereign Post-Quantum Operation",
            subtitle = "Confirm '${challenge.intentKind}' inside StrongBox/TEE (0 B cloud)",
            pendingSignature = pendingSig
        )
        val verifiedAtMs = System.currentTimeMillis()
        val canonicalPosture = honestProvenance.rustHsmPosture
        val cleanNonce = challenge.challengeNonce.trim()
        val cleanSha = challenge.payloadSha256.trim().lowercase(Locale.US)
        val transcript = HardwareBiometricIntentProofBuilder.buildCanonicalIntentTranscript(
            intentKind = challenge.intentKind,
            challengeNonce = cleanNonce,
            payloadSha256 = cleanSha,
            verifiedAtUnix = verifiedAtMs,
            canonicalHsmPosture = canonicalPosture
        )
        val derSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(unlockedSig, transcript)
        val envelopeJson = org.json.JSONObject().apply {
            put("v", 2)
            put("algorithm", HardwareBiometricIntentProofBuilder.BIOMETRIC_ALG_P256_ECDSA_SHA256)
            put("public_key_hex", pubUncompressedHex.lowercase(Locale.US))
            put("intent_kind", challenge.intentKind.trim())
            put("signature_hex", derSigHex)
        }.toString()
        return BiometricApprovalProofModel(
            challengeNonce = cleanNonce,
            intentSha256 = cleanSha,
            hsmPosture = canonicalPosture,
            attestationPayload = envelopeJson,
            verifiedAtUnix = verifiedAtMs
        )
    }

    private fun unlockSignature(
        activity: FragmentActivity?,
        title: String,
        subtitle: String,
        pendingSignature: Signature
    ): Signature {
        val overridePrompter = biometricUnlockPrompterOverride
        if (overridePrompter != null) {
            SelfwareSubstrateClient.enforceDebugOnlyTestEnrollmentGuard(
                "AndroidKeystoreBiometricIntentSigner.biometricUnlockPrompterOverride"
            )
            return overridePrompter(pendingSignature, title, subtitle)
        }
        val hostActivity = activity
            ?: throw SecurityException("Active FragmentActivity is required for BiometricPrompt confirmation")
        return promptCryptoBiometricUnlockOnMain(
            activity = hostActivity,
            title = title,
            subtitle = subtitle,
            pendingSignature = pendingSignature
        )
    }

    private data class EnrolledHardwareKeyHandle(
        val privateKey: PrivateKey,
        val publicKeyUncompressedHex: String,
        val honestProvenance: HonestKeystoreKeyProvenance,
        val activeAlias: String
    )

    private fun ensureEnrolledHardwareBiometricKey(
        activity: FragmentActivity?,
        targetClient: SelfwareSubstrateClient
    ): EnrolledHardwareKeyHandle {
        targetClient.ensureEnrollmentAndKeyNotLockedOrThrow("ensureEnrolledHardwareBiometricKey")
        val lockDir = resolveLockDir(targetClient)
        val provider = effectiveKeystoreProvider
        val existing = StrongBoxKeystoreManager.withProvisioningLock(lockDir) {
            inspectExistingGoogleAttestedKeyOrNull(targetClient, provider)
        }
        if (existing != null) {
            return existing
        }

        val cleanDeviceId = deviceId.trim().ifBlank { "android-sovereign-pq" }
        val challengeNonceHex = StrongBoxKeystoreManager.generateFreshChallengeNonceHex(32)
        val canonicalEnrollTranscript = StrongBoxKeystoreManager.buildCanonicalHardwareAttestationTranscript(
            deviceId = cleanDeviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        val challengeSha256 = MessageDigest.getInstance("SHA-256")
            .digest(canonicalEnrollTranscript.toByteArray(StandardCharsets.UTF_8))

        // P0 Versioned Staging Aliases (Rule-5 sweep):
        // Persist pre-mutation WAL (previousActiveAlias = A, distinct stagingAlias = B) BEFORE touching Keystore!
        // NEVER delete active alias A before B commits!
        var preMutationWal = targetClient.beginPreKeygenStagedEnrollmentWal(
            deviceId = cleanDeviceId,
            preferredBaseAlias = keyAlias,
            keystoreProvider = provider
        )
        val stagingAlias = preMutationWal.stagingAlias
        val previousActiveAlias = preMutationWal.previousActiveAlias

        fun cleanupStagingAliasOnlyQuietly() {
            if (stagingAlias.isNotBlank() && stagingAlias != previousActiveAlias) {
                provider.deleteKeyEntryQuietly(stagingAlias)
            }
        }

        data class StagedKey(
            val privateKey: PrivateKey,
            val verifiedChain: StrongBoxKeystoreManager.VerifiedAndroidKeyAttestation,
            val honestProvenance: HonestKeystoreKeyProvenance,
            val pendingEnrollSig: Signature
        )

        val staged = try {
            StrongBoxKeystoreManager.withProvisioningLock(lockDir) {
                cleanupStagingAliasOnlyQuietly()
                val strongBoxSupported = provider.isStrongBoxSupported
                if (strongBoxSupported) {
                    try {
                        provider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = true)
                    } catch (err: Throwable) {
                        if (!StrongBoxKeystoreManager.shouldFallbackFromStrongBoxError(err, initialStrongBox = true)) {
                            cleanupStagingAliasOnlyQuietly()
                            throw err
                        }
                        cleanupStagingAliasOnlyQuietly()
                        provider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = false)
                    }
                } else {
                    provider.generateBiometricEcP256Key(stagingAlias, challengeSha256, useStrongBox = false)
                }

                preMutationWal = targetClient.markStagedEnrollmentWalKeyCreated(
                    walRecord = preMutationWal,
                    keystoreProvider = provider
                )

                val loadedEntry = provider.loadKeyEntryOrNull(stagingAlias)
                    ?: throw SecurityException("AndroidKeyStore did not return generated EC P-256 private key for '$stagingAlias'")
                val priv = loadedEntry.privateKey
                val x509Chain = loadedEntry.x509Chain
                val leafPub = x509Chain.firstOrNull()?.publicKey as? ECPublicKey
                    ?: throw SecurityException("AndroidKeyStore leaf certificate missing EC P-256 public key")
                val pubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(leafPub)
                val verifiedChain = try {
                    StrongBoxKeystoreManager.validateAndroidKeyAttestationChain(
                        x509Chain = x509Chain,
                        expectedEnrolledP256UncompressedHex = pubHex,
                        deviceId = cleanDeviceId,
                        challengeNonceHex = challengeNonceHex,
                        biometricEnrollmentSignatureHex = null,
                        requireEnrollmentSignature = false,
                        trustedRootSpkiSha256Hex = provider.trustedAttestationRootSpkiSha256Hex
                    )
                } catch (err: Throwable) {
                    if (err is SecurityException) throw err
                    throw SecurityException("Android Key Attestation validation failed: ${err.message}", err)
                }
                val probedLevel = loadedEntry.keystoreSecurityLevel
                val hwUserAuth = loadedEntry.userAuthEnforcedByHardware
                if (!hwUserAuth) {
                    throw SecurityException("Generated biometric key lacks hardware-enforced user authentication")
                }
                val effectiveProvenance = if (
                    verifiedChain.provenance == StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX &&
                    probedLevel == StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX
                ) {
                    StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
                } else {
                    StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE
                }
                val honestProv = HonestKeystoreKeyProvenance.fromKeyProvenance(effectiveProvenance)
                if (!honestProv.isTrustedHardware ||
                    (probedLevel != StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX &&
                        probedLevel != StrongBoxKeystoreManager.KeystoreSecurityLevel.TRUSTED_ENVIRONMENT)
                ) {
                    throw SecurityException("Generated biometric key is not backed by StrongBox or Hardware TEE (level=$probedLevel)")
                }
                val enrollSig = Signature.getInstance(StrongBoxKeystoreManager.ECDSA_SHA256_ALGORITHM).apply {
                    initSign(priv)
                }
                StagedKey(
                    privateKey = priv,
                    verifiedChain = verifiedChain,
                    honestProvenance = honestProv,
                    pendingEnrollSig = enrollSig
                )
            }
        } catch (err: Throwable) {
            if (targetClient.enrollmentCoordinator.readWalOutcome() is AndroidWalReadOutcome.Present) {
                targetClient.compensateStagedEnrollmentWalOnFailure(preMutationWal, err, provider)
            }
            StrongBoxKeystoreManager.withProvisioningLock(lockDir) { cleanupStagingAliasOnlyQuietly() }
            throw err
        }

        val unlockedEnrollSig = try {
            unlockSignature(
                activity = activity,
                title = "Enroll Sovereign Hardware Biometric Key",
                subtitle = "Bind StrongBox/TEE P-256 attestation to local PQ vault",
                pendingSignature = staged.pendingEnrollSig
            )
        } catch (err: Throwable) {
            targetClient.compensateStagedEnrollmentWalOnFailure(preMutationWal, err, provider)
        }

        val enrollSigHex = try {
            StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(unlockedEnrollSig, canonicalEnrollTranscript)
        } catch (err: Throwable) {
            targetClient.compensateStagedEnrollmentWalOnFailure(preMutationWal, err, provider)
        }

        val spkiB64 = Base64.getEncoder().encodeToString(
            StrongBoxKeystoreManager.decodeLowerHexStrict(staged.verifiedChain.leafPublicKeySpkiDerHex)
        )
        val effectiveKeyProv = if (staged.honestProvenance == HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE) {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
        } else {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE
        }
        val effectiveSecLevel = if (staged.honestProvenance == HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE) {
            StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX
        } else {
            StrongBoxKeystoreManager.KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
        }
        val effectiveAttestLevel = if (staged.honestProvenance == HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE) {
            StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
        } else {
            StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT
        }
        val material = StrongBoxKeystoreManager.MeshBiometricKeyMaterial(
            alias = stagingAlias,
            publicKeyUncompressedHex = staged.verifiedChain.leafPublicKeyUncompressedHex,
            publicKeySpkiDerBase64 = spkiB64,
            attestationChallengeSha256Hex = staged.verifiedChain.attestationChallengeSha256Hex,
            attestationChainDerBase64 = staged.verifiedChain.attestationChainDerBase64,
            attestationRootPubkeyHex = staged.verifiedChain.rootPublicKeyUncompressedHex,
            securityLevel = effectiveSecLevel,
            provenance = effectiveKeyProv,
            userAuthEnforcedByHardware = true,
            publicKeySpkiDerHex = staged.verifiedChain.leafPublicKeySpkiDerHex,
            x509ChainDerHex = staged.verifiedChain.x509ChainDerHex,
            attestationFormat = StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1,
            biometricEnrollmentSignatureHex = enrollSigHex,
            challengeNonceHex = challengeNonceHex,
            deviceId = cleanDeviceId,
            attestationSecurityLevel = effectiveAttestLevel
        )
        // Commits receipt + trusted roots + mesh_biometric.enc + decrypted read-back + atomic
        // active-alias pointer switch (AFTER_ALIAS_SWITCH), and deletes old alias A ONLY AFTER commit!
        targetClient.commitStagedHardwareBiometricMaterial(
            preMutationWal = preMutationWal,
            material = material,
            keystoreProvider = provider
        )
        return EnrolledHardwareKeyHandle(
            privateKey = staged.privateKey,
            publicKeyUncompressedHex = staged.verifiedChain.leafPublicKeyUncompressedHex,
            honestProvenance = staged.honestProvenance,
            activeAlias = stagingAlias
        )
    }

    private fun inspectExistingGoogleAttestedKeyOrNull(
        targetClient: SelfwareSubstrateClient,
        provider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider = effectiveKeystoreProvider
    ): EnrolledHardwareKeyHandle? {
        val vaultEnrollFile = File(targetClient.vaultDir, StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
        val vaultRootsFile = File(targetClient.vaultDir, StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
        if (!vaultEnrollFile.isFile || !vaultRootsFile.isFile) {
            return null
        }
        val persistedRecord = targetClient.readPersistedVaultBiometricEnrollmentOrNull()
        val expectedPubHex = persistedRecord?.biometricPubkeyHex
            ?: targetClient.enrolledBiometricPubkeyHex?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() }
            ?: return null

        val enrolledClientHex = targetClient.enrolledBiometricPubkeyHex
        if (!enrolledClientHex.isNullOrBlank() && !enrolledClientHex.equals(expectedPubHex, ignoreCase = true)) {
            return null
        }

        val (activeAlias, pointerExplicit) = StrongBoxKeystoreManager.resolveActiveBiometricAliasOrThrow(
            targetClient = targetClient,
            vaultDir = targetClient.vaultDir,
            keystoreProvider = provider
        )
        val primaryLookupAlias = if (pointerExplicit) activeAlias else activeAlias.ifBlank { keyAlias }
        val inspected = StrongBoxKeystoreManager.inspectMatchingHardwareAttestedKeyOrNull(
            provider = provider,
            primaryAlias = primaryLookupAlias,
            expectedPubkeyHex = expectedPubHex,
            allowLegacyFallback = !pointerExplicit
        ) ?: return null

        targetClient.adoptPersistedGoogleAttestedBiometricEnrollment(
            pubkeyHex = inspected.publicKeyUncompressedHex,
            provenance = inspected.honestProvenance,
            deviceId = persistedRecord?.deviceId,
            alias = inspected.entry.alias
        )
        return EnrolledHardwareKeyHandle(
            privateKey = inspected.entry.privateKey,
            publicKeyUncompressedHex = inspected.publicKeyUncompressedHex,
            honestProvenance = inspected.honestProvenance,
            activeAlias = inspected.entry.alias
        )
    }

    private fun promptCryptoBiometricUnlockOnMain(
        activity: FragmentActivity,
        title: String,
        subtitle: String,
        pendingSignature: Signature
    ): Signature {
        val latch = java.util.concurrent.CountDownLatch(1)
        val outcomeRef = java.util.concurrent.atomic.AtomicReference<Result<Signature>?>()
        val promptRef = java.util.concurrent.atomic.AtomicReference<BiometricPrompt?>()
        val mainExecutor = ContextCompat.getMainExecutor(activity)

        mainExecutor.execute {
            try {
                val prompt = BiometricPrompt(
                    activity,
                    mainExecutor,
                    object : BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                            val unlocked = result.cryptoObject?.signature
                            if (unlocked != null) {
                                outcomeRef.compareAndSet(null, Result.success(unlocked))
                            } else {
                                outcomeRef.compareAndSet(
                                    null,
                                    Result.failure(SecurityException("BiometricPrompt returned null CryptoObject signature"))
                                )
                            }
                            latch.countDown()
                        }

                        override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                            outcomeRef.compareAndSet(
                                null,
                                Result.failure(
                                    SecurityException("BiometricPrompt authentication failed ($errorCode): $errString")
                                )
                            )
                            latch.countDown()
                        }

                        override fun onAuthenticationFailed() {
                            // BiometricPrompt stays open for retry until user cancels or lockout fires onAuthenticationError.
                        }
                    }
                )
                promptRef.set(prompt)
                val promptInfo = BiometricPrompt.PromptInfo.Builder()
                    .setTitle(title)
                    .setSubtitle(subtitle.take(120))
                    .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
                    .setConfirmationRequired(true)
                    .setNegativeButtonText("Cancel")
                    .build()
                prompt.authenticate(promptInfo, BiometricPrompt.CryptoObject(pendingSignature))
            } catch (err: Throwable) {
                outcomeRef.compareAndSet(
                    null,
                    Result.failure(SecurityException("Failed to display BiometricPrompt: ${err.message}", err))
                )
                latch.countDown()
            }
        }

        val completed = try {
            latch.await(120L, java.util.concurrent.TimeUnit.SECONDS)
        } catch (ie: InterruptedException) {
            Thread.currentThread().interrupt()
            mainExecutor.execute { runCatching { promptRef.get()?.cancelAuthentication() } }
            throw SecurityException("Interrupted while awaiting BiometricPrompt hardware confirmation", ie)
        }
        if (!completed) {
            mainExecutor.execute { runCatching { promptRef.get()?.cancelAuthentication() } }
            throw SecurityException("Timed out awaiting BiometricPrompt hardware confirmation")
        }
        val outcome = outcomeRef.get()
            ?: throw SecurityException("BiometricPrompt completed without returning an authentication result")
        return outcome.getOrElse { err ->
            if (err is SecurityException) throw err
            throw SecurityException("BiometricPrompt failed: ${err.message}", err)
        }
    }

    private fun deleteSpecificAliasQuietly(
        aliasToDelete: String,
        provider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider? = runCatching { effectiveKeystoreProvider }.getOrNull()
    ) {
        if (aliasToDelete.isBlank()) return
        if (provider != null) {
            provider.deleteKeyEntryQuietly(aliasToDelete)
            provider.clearPersistedAttestationReceipt()
            return
        }
        runCatching {
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            if (ks.containsAlias(aliasToDelete)) {
                ks.deleteEntry(aliasToDelete)
            }
        }
    }
}
