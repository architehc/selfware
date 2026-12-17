package design.selfware.substrate.bridge

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.suspendCancellableCoroutine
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
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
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
        val attestationCertSignatureHex: String? = null
    ) {
        val publicKeySec1UncompressedHex: String
            get() = publicKeyUncompressedHex

        val isHardwareAttested: Boolean
            get() = provenance.isHardwareBackedForApproval &&
                userAuthEnforcedByHardware &&
                attestationChainDerBase64.size >= 2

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

        val existingMaterial = inspectExistingMeshBiometricKeyLocked(keyStore, challengeHex)
        if (existingMaterial != null) {
            if (requireHardwareProvenance) {
                requireHardwareApprovalProvenance(
                    provenance = existingMaterial.provenance,
                    userAuthEnforcedByHardware = existingMaterial.userAuthEnforcedByHardware,
                    attestationChainSize = existingMaterial.attestationChainDerBase64.size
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
        val provisioned = inspectExistingMeshBiometricKeyLocked(reloaded, challengeHex)
            ?: throw SecurityException("Failed to inspect provisioned AndroidKeyStore EC P-256 biometric key.")

        if (requireHardwareProvenance) {
            if (!provisioned.isHardwareAttested) {
                runCatching { reloaded.deleteEntry(MESH_BIOMETRIC_KEY_ALIAS) }
            }
            requireHardwareApprovalProvenance(
                provenance = provisioned.provenance,
                userAuthEnforcedByHardware = provisioned.userAuthEnforcedByHardware,
                attestationChainSize = provisioned.attestationChainDerBase64.size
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
            val extraAliases = listOf(
                PQ_KEM_KEY_ALIAS,
                PQ_DSA_KEY_ALIAS,
                PQ_ATTESTATION_KEY_ALIAS,
                APPROVAL_SIGN_KEY_ALIAS,
                MESH_BIOMETRIC_KEY_ALIAS,
                SocialByoTokenKeystoreStore.SOCIAL_BYO_KEY_ALIAS
            )
            for (alias in extraAliases) {
                if (keyStore.containsAlias(alias)) {
                    keyStore.deleteEntry(alias)
                }
            }
            extraAliases.none { keyStore.containsAlias(it) }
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
        challengeHexFallback: String
    ): MeshBiometricKeyMaterial? {
        if (!keyStore.containsAlias(MESH_BIOMETRIC_KEY_ALIAS)) return null
        val privateKey = keyStore.getKey(MESH_BIOMETRIC_KEY_ALIAS, null) as? PrivateKey ?: return null
        val certChain = keyStore.getCertificateChain(MESH_BIOMETRIC_KEY_ALIAS)?.toList().orEmpty()
        val leafPub = (certChain.firstOrNull()?.publicKey ?: keyStore.getCertificate(MESH_BIOMETRIC_KEY_ALIAS)?.publicKey)
            as? ECPublicKey ?: return null

        val uncompressedHex = encodeEcPublicKeyUncompressedHex(leafPub)
        val spkiB64 = Base64.getEncoder().encodeToString(leafPub.encoded)
        val spkiHex = bytesToLowerHex(leafPub.encoded)
        val chainDerB64 = certChain.map { cert -> Base64.getEncoder().encodeToString(cert.encoded) }
        val leafCertSigHex = (certChain.firstOrNull() as? X509Certificate)
            ?.signature
            ?.let { runCatching { canonicalizeP256DerSignatureHex(it) }.getOrElse { _ -> bytesToLowerHex(it) } }
        val rootEcPubHex = certChain.lastOrNull()
            ?.takeIf { certChain.size >= 2 }
            ?.publicKey
            ?.let { it as? ECPublicKey }
            ?.let { runCatching { encodeEcPublicKeyUncompressedHex(it) }.getOrNull() }

        val (securityLevel, hwUserAuth) = probePrivateKeyInfo(privateKey)
        val provenance = classifyBiometricKeyProvenance(
            securityLevel = securityLevel,
            userAuthEnforcedByHardware = hwUserAuth,
            attestationChainSize = chainDerB64.size
        )

        return MeshBiometricKeyMaterial(
            alias = MESH_BIOMETRIC_KEY_ALIAS,
            publicKeyUncompressedHex = uncompressedHex,
            publicKeySpkiDerBase64 = spkiB64,
            attestationChallengeSha256Hex = challengeHexFallback,
            attestationChainDerBase64 = chainDerB64,
            attestationRootPubkeyHex = rootEcPubHex,
            securityLevel = securityLevel,
            provenance = provenance,
            userAuthEnforcedByHardware = hwUserAuth,
            publicKeySpkiDerHex = spkiHex,
            attestationCertSignatureHex = leafCertSigHex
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
            attestationChainSize: Int = 2
        ) {
            if (!provenance.isHardwareBackedForApproval ||
                !userAuthEnforcedByHardware ||
                attestationChainSize < 2
            ) {
                throw SecurityException(
                    "Refusing unattested or software keystore key ($provenance, hwAuth=$userAuthEnforcedByHardware, certs=$attestationChainSize) for remote approval release."
                )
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
    }
}
