package design.selfware.substrate.bridge

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import java.io.File
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec

/**
 * Hardware-backed 32-byte AES-256 vault key manager for Android.
 *
 * Strategy:
 * 1. Creates a non-exportable AES-256-GCM wrapping key in `AndroidKeyStore`,
 *    requesting hardware StrongBox (`setIsStrongBoxBacked(true)`) whenever the device
 *    advertises `FEATURE_STRONGBOX_KEYSTORE`, falling back cleanly to hardware TEE
 *    if `StrongBoxUnavailableException` is raised.
 * 2. Generates a cryptographically random 32-byte raw master key for the Rust vault
 *    (`SelfwareMobileConfig.vault_key_32`) and stores only its AES-256-GCM wrapped
 *    ciphertext (`iv || ciphertext || tag`) in private app storage excluded from backups.
 */
class StrongBoxKeystoreManager(
    private val context: Context,
    private val keyAlias: String = KEY_ALIAS,
    private val wrappedKeyFilename: String = WRAPPED_KEY_FILENAME
) {

    data class KeyProvisionResult(
        val key32: ByteArray,
        val strongBoxBacked: Boolean
    ) {
        fun zeroize() {
            key32.fill(0)
        }
    }

    private val wrappedKeyFile: File
        get() = File(context.noBackupFilesDir, wrappedKeyFilename)

    val isStrongBoxSupportedByDevice: Boolean
        get() = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)

    /**
     * Loads the unwrapped 32-byte vault key or provisions a fresh one atomically.
     * Caller MUST invoke `result.zeroize()` after handing the bytes to `sw_mobile_init`.
     */
    fun loadOrCreateVaultKey32(): KeyProvisionResult {
        val file = wrappedKeyFile

        if (file.exists()) {
            val (wrappingKey, strongBoxBacked) = getOrCreateWrappingKey()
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
            return KeyProvisionResult(key32 = plaintext, strongBoxBacked = strongBoxBacked)
        }

        val rawKey = ByteArray(VAULT_KEY_BYTES)
        SecureRandom().nextBytes(rawKey)

        val (iv, ciphertext, strongBoxBacked) = encryptNewVaultKeyWithTeeFallback(rawKey)

        file.parentFile?.mkdirs()
        val tmpFile = File(file.parentFile, "$wrappedKeyFilename.tmp")
        tmpFile.writeBytes(iv + ciphertext)
        check(tmpFile.renameTo(file)) { "Failed to atomically commit wrapped vault key." }

        return KeyProvisionResult(key32 = rawKey, strongBoxBacked = strongBoxBacked)
    }

    private fun encryptNewVaultKeyWithTeeFallback(rawKey: ByteArray): Triple<ByteArray, ByteArray, Boolean> {
        val (initialKey, initialStrongBox) = getOrCreateWrappingKey()
        try {
            val (iv, ct) = encryptWithKey(initialKey, rawKey)
            return Triple(iv, ct, initialStrongBox)
        } catch (err: Exception) {
            if (!shouldFallbackFromStrongBoxError(err, initialStrongBox)) {
                throw err
            }
            // Some Android 16 KeyMint StrongBox HALs (e.g. Solana Seeker) allow key generation
            // but throw InvalidKeyException / KeyMint Error::Km(UNIMPLEMENTED) on Cipher.init().
            // Delete the unusable StrongBox alias and fall back cleanly to hardware TEE.
            deleteWrappingKeyAlias()
            val teeKey = generateWrappingKey(useStrongBox = false)
            val actualStrongBox = isKeyStrongBoxBacked(teeKey, fallbackIfUnknown = false)
            val (iv, ct) = encryptWithKey(teeKey, rawKey)
            return Triple(iv, ct, actualStrongBox)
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
        runCatching {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (keyStore.containsAlias(keyAlias)) {
                keyStore.deleteEntry(keyAlias)
            }
        }
    }

    /**
     * Cryptographically wipes the wrapped vault key blob from `noBackupFilesDir`
     * (zero-overwrite + sync + unlink) and deletes the hardware-backed `AndroidKeyStore`
     * wrapping key alias (`keyAlias`).
     */
    fun deleteVaultKey(): Boolean {
        val file = wrappedKeyFile
        val tmpFile = File(file.parentFile ?: context.noBackupFilesDir, "$wrappedKeyFilename.tmp")
        val filesRemoved = overwriteAndDelete(file) && overwriteAndDelete(tmpFile)

        val keyStoreRemoved = runCatching {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (keyStore.containsAlias(keyAlias)) {
                keyStore.deleteEntry(keyAlias)
            }
            !keyStore.containsAlias(keyAlias)
        }.getOrDefault(false)

        return filesRemoved && keyStoreRemoved
    }

    /**
     * Deletes the hardware-wrapped Social Airlock BYO read-only Bearer token and its AndroidKeyStore alias.
     */
    fun deleteSocialByoToken(): Boolean {
        return SocialByoTokenKeystoreStore(context).deleteToken()
    }

    /**
     * 1-tap Account Shred / Delete All Hardware Keys: wipes the vault wrapping key, Social Airlock
     * BYO key, and any Post-Quantum identity key aliases (`design.selfware.substrate.*`) along with
     * all wrapped `.gcm` blobs in `noBackupFilesDir`.
     */
    fun deleteAllHardwareKeys(): Boolean {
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
                SocialByoTokenKeystoreStore.SOCIAL_BYO_KEY_ALIAS
            )
            for (alias in extraAliases) {
                if (keyStore.containsAlias(alias)) {
                    keyStore.deleteEntry(alias)
                }
            }
            extraAliases.none { keyStore.containsAlias(it) }
        }.getOrDefault(false)

        return vaultDeleted && socialDeleted && pqFilesDeleted && aliasesDeleted
    }

    /**
     * Reports the exact Android Keystore hardware security level (`STRONGBOX`, `TRUSTED_ENVIRONMENT`,
     * `SOFTWARE`, or `UNKNOWN`) for the active wrapping key without falling back to guesswork.
     */
    fun wrappingKeySecurityLevelName(): String {
        val (key, _) = getOrCreateWrappingKey()
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return if (isStrongBoxSupportedByDevice) "STRONGBOX_DECLARED" else "TRUSTED_ENVIRONMENT"
        }
        return runCatching {
            val factory = SecretKeyFactory.getInstance(key.algorithm, ANDROID_KEYSTORE)
            val keyInfo = factory.getKeySpec(key, KeyInfo::class.java) as KeyInfo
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
    fun isWrappingKeyNonExportable(): Boolean {
        val (key, _) = getOrCreateWrappingKey()
        return key.encoded == null
    }

    private fun overwriteAndDelete(target: File): Boolean {
        if (!target.exists()) return true
        return runCatching {
            if (target.isFile) {
                val len = target.length().coerceAtLeast(64L).toInt()
                java.io.FileOutputStream(target, false).use { fos ->
                    fos.write(ByteArray(len))
                    fos.fd.sync()
                }
            }
            target.delete()
            !target.exists()
        }.getOrDefault(false)
    }

    private fun getOrCreateWrappingKey(): Pair<SecretKey, Boolean> {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = keyStore.getKey(keyAlias, null) as? SecretKey
        if (existing != null) {
            return existing to isKeyStrongBoxBacked(existing, fallbackIfUnknown = isStrongBoxSupportedByDevice)
        }

        val preferStrongBox = isStrongBoxSupportedByDevice
        if (preferStrongBox) {
            try {
                val strongBoxKey = generateWrappingKey(useStrongBox = true)
                return strongBoxKey to isKeyStrongBoxBacked(strongBoxKey, fallbackIfUnknown = true)
            } catch (_: StrongBoxUnavailableException) {
                // Fall back cleanly to hardware TEE-backed AndroidKeyStore.
            } catch (_: ProviderException) {
                deleteWrappingKeyAlias()
            } catch (_: GeneralSecurityException) {
                deleteWrappingKeyAlias()
            }
        }
        val teeKey = generateWrappingKey(useStrongBox = false)
        return teeKey to isKeyStrongBoxBacked(teeKey, fallbackIfUnknown = false)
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
        const val PQ_KEM_KEY_ALIAS = "design.selfware.substrate.pq.kem.v2"
        const val PQ_DSA_KEY_ALIAS = "design.selfware.substrate.pq.dsa.v2"
        const val PQ_ATTESTATION_KEY_ALIAS = "design.selfware.substrate.pq.attest.v2"
        private const val WRAPPED_KEY_FILENAME = "selfware_vault_key_v1.gcm"
        private const val AES_GCM_TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_IV_BYTES = 12
        private const val GCM_TAG_BITS = 128
        const val VAULT_KEY_BYTES = 32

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
