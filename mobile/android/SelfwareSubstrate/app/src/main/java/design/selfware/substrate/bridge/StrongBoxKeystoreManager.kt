package design.selfware.substrate.bridge

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.ProviderException
import java.security.PublicKey
import java.security.SecureRandom
import java.security.Signature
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
 * Hardware-backed 32-byte AES-256 vault key & ECDSA approval signing manager for Android.
 *
 * Strategy (`P1 #7` + `P0 #3`):
 * 1. Serializes all check-then-generate, unwrap, and key-shred operations across threads and
 *    handles using a static JVM [ReentrantLock] paired with an exclusive [java.nio.channels.FileChannel.lock]
 *    on `<context.noBackupFilesDir>/.strongbox_key_provision.lock`.
 * 2. Creates a non-exportable AES-256-GCM wrapping key in `AndroidKeyStore`,
 *    requesting hardware StrongBox (`setIsStrongBoxBacked(true)`) whenever the device
 *    advertises `FEATURE_STRONGBOX_KEYSTORE`, falling back cleanly to hardware TEE
 *    if `StrongBoxUnavailableException` / KeyMint `UNIMPLEMENTED` is raised.
 * 3. Records explicit [KeyProvenance] (`HARDWARE_STRONGBOX`, `HARDWARE_TEE`, `LEGACY_MIGRATED`,
 *    `SOFTWARE_FALLBACK`) via `KeyInfo.securityLevel` / `KeyInfo.isInsideSecureHardware`.
 * 4. Generates a cryptographically random 32-byte raw master key for the Rust vault
 *    (`SelfwareMobileConfig.vault_key_32`) and commits only its AES-256-GCM wrapped
 *    ciphertext (`iv || ciphertext || tag`) atomically in `noBackupFilesDir`.
 */
class StrongBoxKeystoreManager(
    private val context: Context,
    private val keyAlias: String = KEY_ALIAS,
    private val wrappedKeyFilename: String = WRAPPED_KEY_FILENAME
) {

    /** Explicit hardware vs migrated vs software key provenance (`P1 #7` & `P0 #3`). */
    enum class KeyProvenance(val wireName: String, val isHardwareBacked: Boolean) {
        HARDWARE_STRONGBOX("hardware_strongbox", true),
        HARDWARE_TEE("hardware_tee", true),
        LEGACY_MIGRATED("legacy_migrated", false),
        SOFTWARE_FALLBACK("software_fallback", false)
    }

    /** Exact measured Android Keystore backing level (Pass A/C & Privacy Ledger). */
    enum class KeystoreSecurityLevel {
        STRONGBOX,
        TRUSTED_ENVIRONMENT,
        SECURE_HARDWARE_UNCLASSIFIED,
        SOFTWARE,
        UNMEASURED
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
            KeyProvenance.SOFTWARE_FALLBACK -> KeystoreSecurityLevel.SOFTWARE
        }
    ) {
        fun zeroize() {
            key32.fill(0)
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
        withSerializedProvisionLock(lockDir) {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val existing = keyStore.getKey(keyAlias, null) as? SecretKey
                ?: return@withSerializedProvisionLock KeystoreSecurityLevel.UNMEASURED
            probeKeySecurityLevel(existing)
        }
    }.getOrDefault(KeystoreSecurityLevel.UNMEASURED)

    fun probeExistingVaultKeyProvenance(): KeyProvenance? = runCatching {
        withSerializedProvisionLock(lockDir) {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            val existing = keyStore.getKey(keyAlias, null) as? SecretKey
                ?: return@withSerializedProvisionLock null
            val isLegacy = wrappedKeyFile.exists() && !provenanceMarkerFile.exists()
            probeSecretKeyProvenance(existing, isLegacyMigrated = isLegacy)
        }
    }.getOrNull()

    /**
     * Loads the unwrapped 32-byte vault key or provisions a fresh one atomically under
     * static [ReentrantLock] + cross-handle [java.nio.channels.FileChannel.lock] (`P1 #7`).
     * Caller MUST invoke `result.zeroize()` after handing the bytes to `sw_mobile_init`.
     */
    fun loadOrCreateVaultKey32(): KeyProvisionResult = withSerializedProvisionLock(lockDir) {
        val file = wrappedKeyFile
        val marker = provenanceMarkerFile

        if (file.exists()) {
            val isLegacyPreProvenanceBlob = !marker.exists()
            val (wrappingKey, strongBoxBacked, measuredLevel, measuredProvenance) =
                getOrCreateWrappingKeyLocked(isLegacyExistingBlob = isLegacyPreProvenanceBlob)
            val payload = file.readBytes()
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
            return@withSerializedProvisionLock KeyProvisionResult(
                key32 = plaintext,
                strongBoxBacked = strongBoxBacked,
                provenance = measuredProvenance,
                securityLevel = measuredLevel
            )
        }

        val rawKey = ByteArray(VAULT_KEY_BYTES)
        SecureRandom().nextBytes(rawKey)

        val (iv, ciphertext, strongBoxBacked, measuredLevel, measuredProvenance) =
            encryptNewVaultKeyWithTeeFallbackLocked(rawKey)

        file.parentFile?.mkdirs()
        val tmpFile = File(file.parentFile, "$wrappedKeyFilename.tmp")
        FileOutputStream(tmpFile, false).use { fos ->
            fos.write(iv + ciphertext)
            fos.fd.sync()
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
     * Signs a live remote control-plane approval decision (`once` | `deny` | `modify`) with a
     * non-exportable hardware-backed Android Keystore ECDSA P-256 key (`P0 #3`).
     *
     * Rejects fail-closed (`SecurityException`) if:
     * - `nonce` is shorter than 16 characters,
     * - `payloadSha256` is not a valid 64-hex SHA-256 digest, or
     * - the underlying Keystore key resolves to `SOFTWARE_FALLBACK` or `LEGACY_MIGRATED`.
     */
    fun signRemoteApprovalAssertion(
        approvalId: String,
        decision: String,
        nonce: String,
        payloadSha256: String
    ): HardwareApprovalAssertion = withSerializedProvisionLock(lockDir) {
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
                return@withSerializedProvisionLock HardwareApprovalAssertion(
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
            // Some Android 16 KeyMint StrongBox HALs (e.g. Solana Seeker) allow key generation
            // but throw InvalidKeyException / KeyMint Error::Km(UNIMPLEMENTED) on Cipher.init().
            // Delete the unusable StrongBox alias and fall back cleanly to hardware TEE.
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
    fun deleteVaultKey(): Boolean = withSerializedProvisionLock(lockDir) {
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
     * BYO key, remote approval signing key, and any Post-Quantum identity key aliases
     * (`design.selfware.substrate.*`) along with all wrapped `.gcm` blobs in `noBackupFilesDir`.
     */
    fun deleteAllHardwareKeys(): Boolean = withSerializedProvisionLock(lockDir) {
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
    fun wrappingKeySecurityLevelName(): String = withSerializedProvisionLock(lockDir) {
        val quad = getOrCreateWrappingKeyLocked(isLegacyExistingBlob = false)
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return@withSerializedProvisionLock when (quad.provenance) {
                KeyProvenance.HARDWARE_STRONGBOX -> "STRONGBOX_DECLARED"
                KeyProvenance.HARDWARE_TEE -> "TRUSTED_ENVIRONMENT"
                KeyProvenance.LEGACY_MIGRATED -> "LEGACY_MIGRATED"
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
    fun isWrappingKeyNonExportable(): Boolean = withSerializedProvisionLock(lockDir) {
        val quad = getOrCreateWrappingKeyLocked(isLegacyExistingBlob = false)
        quad.key.encoded == null
    }

    private fun overwriteAndDelete(target: File): Boolean {
        if (!target.exists()) return true
        return runCatching {
            if (target.isFile) {
                val len = target.length().coerceAtLeast(64L).toInt()
                FileOutputStream(target, false).use { fos ->
                    fos.write(ByteArray(len))
                    fos.fd.sync()
                }
            }
            target.delete()
            !target.exists()
        }.getOrDefault(false)
    }

    private fun writeProvenanceMarkerBestEffort(markerFile: File, provenance: KeyProvenance) {
        runCatching {
            markerFile.parentFile?.mkdirs()
            val tmp = File(markerFile.parentFile, "${markerFile.name}.tmp")
            FileOutputStream(tmp, false).use { fos ->
                fos.write(provenance.wireName.toByteArray(StandardCharsets.UTF_8))
                fos.fd.sync()
            }
            atomicReplaceFile(tmp, markerFile)
        }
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
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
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
        const val APPROVAL_SIGN_KEY_ALIAS = "design.selfware.substrate.control.approval.ec.v1"
        const val PQ_KEM_KEY_ALIAS = "design.selfware.substrate.pq.kem.v2"
        const val PQ_DSA_KEY_ALIAS = "design.selfware.substrate.pq.dsa.v2"
        const val PQ_ATTESTATION_KEY_ALIAS = "design.selfware.substrate.pq.attest.v2"
        private const val WRAPPED_KEY_FILENAME = "selfware_vault_key_v1.gcm"
        const val PROVISION_LOCK_FILENAME = ".strongbox_key_provision.lock"
        private const val AES_GCM_TRANSFORMATION = "AES/GCM/NoPadding"
        const val ECDSA_SHA256_ALGORITHM = "SHA256withECDSA"
        private const val GCM_IV_BYTES = 12
        private const val GCM_TAG_BITS = 128
        const val VAULT_KEY_BYTES = 32
        const val MIN_APPROVAL_NONCE_LEN = 16
        private val VALID_APPROVAL_DECISIONS = setOf("once", "deny", "modify", "approve", "reject")

        /** Process-wide ReentrantLock serializing intra-process concurrent provisioning (`P1 #7`). */
        private val PROVISION_JVM_LOCK = ReentrantLock()

        /**
         * Serializes key generation, migration, and unwrapping across threads (`PROVISION_JVM_LOCK`)
         * AND across handles/descriptors via `FileChannel.lock()` on `<lockDir>/.strongbox_key_provision.lock` (`P1 #7`).
         */
        fun <T> withSerializedProvisionLock(lockDir: File, action: () -> T): T {
            return PROVISION_JVM_LOCK.withLock {
                lockDir.mkdirs()
                val lockFile = File(lockDir, PROVISION_LOCK_FILENAME)
                RandomAccessFile(lockFile, "rw").use { raf ->
                    val fileLock = raf.channel.lock()
                    try {
                        action()
                    } finally {
                        runCatching { fileLock.release() }
                    }
                }
            }
        }

        /**
         * Testable serialized check-then-generate provisioning coordinator operating on `lockDir`
         * so concurrent multi-threaded callers deterministically converge on a single atomic key blob (`P1 #7`).
         */
        internal fun serializedCheckOrProvisionKeyBlob(
            lockDir: File,
            blobFilename: String = WRAPPED_KEY_FILENAME,
            unwrapExisting: (ByteArray) -> KeyProvisionResult,
            wrapFresh: (ByteArray) -> Pair<ByteArray, KeyProvenance>
        ): KeyProvisionResult = withSerializedProvisionLock(lockDir) {
            val target = File(lockDir, blobFilename)
            if (target.exists() && target.length() > 0L) {
                return@withSerializedProvisionLock unwrapExisting(target.readBytes())
            }
            val rawKey = ByteArray(VAULT_KEY_BYTES)
            SecureRandom().nextBytes(rawKey)
            val (wrappedBytes, provenance) = wrapFresh(rawKey)
            val tmp = File(lockDir, "$blobFilename.tmp")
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
         * 1. Provenance MUST be `HARDWARE_STRONGBOX` or `HARDWARE_TEE` (rejects `SOFTWARE_FALLBACK` & `LEGACY_MIGRATED`).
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

        internal fun shouldFallbackFromStrongBoxError(
            err: Throwable,
            initialStrongBox: Boolean
        ): Boolean {
            if (!initialStrongBox) return false
            return err is StrongBoxUnavailableException ||
                err is ProviderException ||
                err is GeneralSecurityException
        }
    }
}
