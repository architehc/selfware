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
import java.math.BigInteger
import java.nio.channels.FileChannel
import java.nio.charset.StandardCharsets
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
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
 * Hardware-backed 32-byte AES-256 vault key manager and dedicated StrongBox/TEE EC P-256
 * (`secp256r1`) hardware biometric key manager for Android.
 *
 * Concurrency & Provenance Guarantees:
 * 1. Serializes all key provisioning across threads and processes using a static in-process
 *    [ReentrantLock] combined with an exclusive `FileChannel.lock()` on
 *    `<noBackupFilesDir>/.keystore_provision.lock` (refusing symlinks via `NOFOLLOW_LINKS`).
 * 2. Classifies every key's hardware provenance via Android `KeyInfo` + X.509 attestation chain
 *    into explicit [KeyProvenance] (`HARDWARE_STRONGBOX`, `HARDWARE_TEE`, `LEGACY_UNATTESTED`).
 * 3. Strictly refuses `LEGACY_UNATTESTED` / software keys for remote mesh approval release.
 */
class StrongBoxKeystoreManager(private val context: Context) {

    enum class KeystoreSecurityLevel {
        STRONGBOX,
        TRUSTED_ENVIRONMENT,
        SECURE_HARDWARE_UNCLASSIFIED,
        SOFTWARE,
        UNMEASURED
    }

    enum class KeyProvenance(
        val wireValue: String,
        val isHardwareBackedForApproval: Boolean
    ) {
        HARDWARE_STRONGBOX("strongbox", true),
        HARDWARE_TEE("hardware_tee", true),
        LEGACY_UNATTESTED("legacy_unattested", false);

        val allowedForRemoteApprovalRelease: Boolean
            get() = isHardwareBackedForApproval
    }

    data class KeyProvisionResult(
        val key32: ByteArray,
        val securityLevel: KeystoreSecurityLevel,
        val strongBoxBacked: Boolean = (securityLevel == KeystoreSecurityLevel.STRONGBOX),
        val provenance: KeyProvenance = classifyVaultKeyProvenance(securityLevel)
    ) {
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
                KeyProvenance.LEGACY_UNATTESTED -> "unverified_software"
            }
    }

    private val lockDirectory: File
        get() = context.noBackupFilesDir

    private val wrappedKeyFile: File
        get() = File(context.noBackupFilesDir, WRAPPED_KEY_FILENAME)

    val isStrongBoxSupportedByDevice: Boolean
        get() = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)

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

    fun probeExistingVaultKeySecurityLevel(): KeystoreSecurityLevel = runCatching {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
            ?: return KeystoreSecurityLevel.UNMEASURED
        probeKeySecurityLevel(existing)
    }.getOrDefault(KeystoreSecurityLevel.UNMEASURED)

    fun probeExistingVaultKeyProvenance(): KeyProvenance =
        classifyVaultKeyProvenance(probeExistingVaultKeySecurityLevel())

    /**
     * Loads the unwrapped 32-byte vault key or provisions a fresh one atomically under
     * the thread + cross-process `.keystore_provision.lock`.
     * Caller MUST invoke `result.zeroize()` after handing the bytes to `sw_mobile_init`.
     */
    fun loadOrCreateVaultKey32(): KeyProvisionResult = withProvisioningLock(lockDirectory) {
        val (wrappingKey, securityLevel) = getOrCreateWrappingKeyLocked()
        val file = wrappedKeyFile
        val filePath = file.toPath()
        check(!Files.isSymbolicLink(filePath)) {
            "Refusing symbolic link at wrapped vault key path: ${file.name}"
        }

        if (Files.isRegularFile(filePath, LinkOption.NOFOLLOW_LINKS)) {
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
            return@withProvisioningLock KeyProvisionResult(
                key32 = plaintext,
                securityLevel = securityLevel,
                provenance = classifyVaultKeyProvenance(securityLevel)
            )
        }

        val rawKey = ByteArray(VAULT_KEY_BYTES)
        SecureRandom().nextBytes(rawKey)
        if (rawKey.all { it.toInt() == 0 }) {
            rawKey[0] = 0x5A
        }

        val cipher = Cipher.getInstance(AES_GCM_TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, wrappingKey)
        val iv = cipher.iv
        require(iv.size == GCM_IV_BYTES) { "Unexpected GCM IV size: ${iv.size}" }
        val ciphertext = cipher.doFinal(rawKey)
        val blob = iv + ciphertext

        val parentDir = file.parentFile ?: context.noBackupFilesDir
        parentDir.mkdirs()
        check(!Files.isSymbolicLink(parentDir.toPath())) {
            "Refusing symbolic link vault key directory."
        }
        val tmpFile = File(parentDir, "$WRAPPED_KEY_FILENAME.tmp")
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
            ch.write(java.nio.ByteBuffer.wrap(blob))
            ch.force(true)
        }
        try {
            Files.move(
                tmpPath,
                filePath,
                StandardCopyOption.REPLACE_EXISTING,
                StandardCopyOption.ATOMIC_MOVE
            )
        } catch (_: AtomicMoveNotSupportedException) {
            Files.move(tmpPath, filePath, StandardCopyOption.REPLACE_EXISTING)
        }

        KeyProvisionResult(
            key32 = rawKey,
            securityLevel = securityLevel,
            provenance = classifyVaultKeyProvenance(securityLevel)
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
    ): MeshBiometricKeyMaterial = withProvisioningLock(lockDirectory) {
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
        withProvisioningLock(lockDirectory) {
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
            val signature = Signature.getInstance(ECDSA_SHA256_SIGNATURE).apply {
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
        val leafCertSigHex = (certChain.firstOrNull() as? java.security.cert.X509Certificate)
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

    private fun getOrCreateWrappingKeyLocked(): Pair<SecretKey, KeystoreSecurityLevel> {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) {
            return existing to probeKeySecurityLevel(existing)
        }

        val preferStrongBox = isStrongBoxSupportedByDevice
        if (preferStrongBox) {
            try {
                val strongBoxKey = generateWrappingKeyLocked(useStrongBox = true)
                return strongBoxKey to probeKeySecurityLevel(strongBoxKey)
            } catch (_: StrongBoxUnavailableException) {
                // Fall back cleanly to hardware TEE-backed AndroidKeyStore.
            }
        }
        val fallbackKey = generateWrappingKeyLocked(useStrongBox = false)
        return fallbackKey to probeKeySecurityLevel(fallbackKey)
    }

    private fun generateWrappingKeyLocked(useStrongBox: Boolean): SecretKey {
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
        const val MESH_BIOMETRIC_KEY_ALIAS = "design.selfware.substrate.mesh.biometric.p256.v1"
        private const val SECP256R1_CURVE = "secp256r1"
        private const val ECDSA_SHA256_SIGNATURE = "SHA256withECDSA"
        private const val WRAPPED_KEY_FILENAME = "selfware_vault_key_v1.gcm"
        const val PROVISION_LOCK_FILENAME = ".keystore_provision.lock"
        private const val AES_GCM_TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_IV_BYTES = 12
        private const val GCM_TAG_BITS = 128
        const val VAULT_KEY_BYTES = 32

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
                val raw = v.toByteArray() // BigInteger.toByteArray() is minimal two's-complement big-endian!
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

        internal fun bytesToLowerHex(bytes: ByteArray): String =
            bytes.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }
}
