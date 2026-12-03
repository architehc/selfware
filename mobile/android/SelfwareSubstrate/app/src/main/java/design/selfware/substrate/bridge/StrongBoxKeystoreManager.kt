package design.selfware.substrate.bridge

import android.content.Context
import android.content.pm.PackageManager
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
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
class StrongBoxKeystoreManager(private val context: Context) {

    data class KeyProvisionResult(
        val key32: ByteArray,
        val strongBoxBacked: Boolean
    ) {
        fun zeroize() {
            key32.fill(0)
        }
    }

    private val wrappedKeyFile: File
        get() = File(context.noBackupFilesDir, WRAPPED_KEY_FILENAME)

    val isStrongBoxSupportedByDevice: Boolean
        get() = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)

    /**
     * Loads the unwrapped 32-byte vault key or provisions a fresh one atomically.
     * Caller MUST invoke `result.zeroize()` after handing the bytes to `sw_mobile_init`.
     */
    fun loadOrCreateVaultKey32(): KeyProvisionResult {
        val (wrappingKey, strongBoxBacked) = getOrCreateWrappingKey()
        val file = wrappedKeyFile

        if (file.exists()) {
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

        val cipher = Cipher.getInstance(AES_GCM_TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, wrappingKey)
        val iv = cipher.iv
        require(iv.size == GCM_IV_BYTES) { "Unexpected GCM IV size: ${iv.size}" }
        val ciphertext = cipher.doFinal(rawKey)

        file.parentFile?.mkdirs()
        val tmpFile = File(file.parentFile, "$WRAPPED_KEY_FILENAME.tmp")
        tmpFile.writeBytes(iv + ciphertext)
        check(tmpFile.renameTo(file)) { "Failed to atomically commit wrapped vault key." }

        return KeyProvisionResult(key32 = rawKey, strongBoxBacked = strongBoxBacked)
    }

    private fun getOrCreateWrappingKey(): Pair<SecretKey, Boolean> {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) {
            return existing to isStrongBoxSupportedByDevice
        }

        val preferStrongBox = isStrongBoxSupportedByDevice
        if (preferStrongBox) {
            try {
                return generateWrappingKey(useStrongBox = true) to true
            } catch (_: StrongBoxUnavailableException) {
                // Fall back cleanly to hardware TEE-backed AndroidKeyStore.
            }
        }
        return generateWrappingKey(useStrongBox = false) to false
    }

    private fun generateWrappingKey(useStrongBox: Boolean): SecretKey {
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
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
        private const val WRAPPED_KEY_FILENAME = "selfware_vault_key_v1.gcm"
        private const val AES_GCM_TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_IV_BYTES = 12
        private const val GCM_TAG_BITS = 128
        const val VAULT_KEY_BYTES = 32
    }
}
