package design.selfware.substrate.ui

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.PackageManager
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.view.WindowManager
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.platform.LocalView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import kotlinx.coroutines.suspendCancellableCoroutine
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.ProviderException
import java.security.PublicKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Locale
import kotlin.coroutines.resume

// MARK: - Biometric Authentication Interface & Outcomes

enum class AndroidBiometricAvailability {
    READY,
    NO_HARDWARE,
    HARDWARE_UNAVAILABLE,
    NONE_ENROLLED,
    SECURITY_UPDATE_REQUIRED,
    UNSUPPORTED
}

sealed class BiometricGateResult {
    data class Approved(val proof: BiometricApprovalProofModel) : BiometricGateResult()
    data class Cancelled(val reason: String = "Biometric confirmation cancelled.") : BiometricGateResult()
    data class Failed(val message: String) : BiometricGateResult()
}

/**
 * Injectable biometric confirmation interface enabling release hardware StrongBox/TEE
 * `BiometricPrompt` enforcement while letting unit/instrumented Compose tests inject doubles.
 */
interface BiometricGateAuthenticating {
    fun probeAvailability(): AndroidBiometricAvailability
    fun hardwarePostureLabel(): String
    suspend fun authenticate(
        nonce: String,
        intentSummary: String,
        title: String,
        subtitle: String
    ): BiometricGateResult
}

// MARK: - Android API 29+ Platform BiometricPrompt + StrongBox/TEE ECDSA Gate

/**
 * Native Android API 29+ (`minSdk = 29`) biometric confirmation manager backed by platform
 * `android.hardware.biometrics.BiometricPrompt` (works directly on `ComponentActivity` with zero
 * `FragmentActivity` dependency) and an `AndroidKeyStore` ECDSA P-256 hardware-bound signing key
 * (StrongBox preferred with clean TEE fallback, mirroring `StrongBoxKeystoreManager`).
 */
class AndroidBiometricGateManager(
    private val context: Context,
    private val strongBoxManager: StrongBoxKeystoreManager? = null
) : BiometricGateAuthenticating {

    private val isStrongBoxSupportedByDevice: Boolean
        get() = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)

    override fun probeAvailability(): AndroidBiometricAvailability {
        val manager = context.getSystemService(BiometricManager::class.java)
            ?: return AndroidBiometricAvailability.UNSUPPORTED
        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            manager.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            manager.canAuthenticate()
        }
        return when (code) {
            BiometricManager.BIOMETRIC_SUCCESS -> AndroidBiometricAvailability.READY
            BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE -> AndroidBiometricAvailability.NO_HARDWARE
            BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE -> AndroidBiometricAvailability.HARDWARE_UNAVAILABLE
            BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> AndroidBiometricAvailability.NONE_ENROLLED
            BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED -> AndroidBiometricAvailability.SECURITY_UPDATE_REQUIRED
            else -> AndroidBiometricAvailability.UNSUPPORTED
        }
    }

    override fun hardwarePostureLabel(): String {
        val key = runCatching { loadExistingPrivateKey() }.getOrNull() ?: return "unmeasured"
        return resolveKeyPosture(key)
    }

    override suspend fun authenticate(
        nonce: String,
        intentSummary: String,
        title: String,
        subtitle: String
    ): BiometricGateResult {
        val trimmedNonce = nonce.trim()
        if (trimmedNonce.length < 16) {
            return BiometricGateResult.Failed("Invalid biometric challenge nonce (minimum 16 chars required).")
        }

        when (val availability = probeAvailability()) {
            AndroidBiometricAvailability.READY -> Unit
            AndroidBiometricAvailability.NONE_ENROLLED ->
                return BiometricGateResult.Failed("No biometrics enrolled on this device. Enroll fingerprint or face unlock in Android Settings.")
            AndroidBiometricAvailability.NO_HARDWARE ->
                return BiometricGateResult.Failed("This device has no strong biometric hardware.")
            else ->
                return BiometricGateResult.Failed("Strong biometric authentication unavailable (${availability.name.lowercase(Locale.US)}).")
        }

        val (signature, posture) = try {
            initHardwareSigningSignature()
        } catch (err: Exception) {
            return BiometricGateResult.Failed(
                "Hardware keystore biometric signing setup failed: ${err.message ?: err.javaClass.simpleName}"
            )
        }

        val intentSha256 = sha256Hex("$trimmedNonce|$intentSummary")
        val executor = context.mainExecutor

        return suspendCancellableCoroutine { continuation ->
            val cancellationSignal = CancellationSignal()
            continuation.invokeOnCancellation {
                cancellationSignal.cancel()
            }

            val builder = BiometricPrompt.Builder(context)
                .setTitle(title)
                .setSubtitle(subtitle)
                .setNegativeButton("Cancel", executor) { _, _ ->
                    if (continuation.isActive) {
                        continuation.resume(BiometricGateResult.Cancelled())
                    }
                }

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            } else {
                @Suppress("DEPRECATION")
                builder.setDeviceCredentialAllowed(false)
            }

            val prompt = builder.build()
            val cryptoObject = BiometricPrompt.CryptoObject(signature)

            val callback = object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    if (!continuation.isActive) return
                    val unlockedSig = result.cryptoObject?.signature
                    if (unlockedSig == null) {
                        continuation.resume(
                            BiometricGateResult.Failed("Biometric prompt succeeded without hardware CryptoObject signature.")
                        )
                        return
                    }
                    try {
                        unlockedSig.update(intentSha256.toByteArray(Charsets.UTF_8))
                        val sigBytes = unlockedSig.sign()
                        val sigHex = sigBytes.joinToString("") { b -> "%02x".format(b) }
                        val proof = BiometricApprovalProofModel(
                            challengeNonce = trimmedNonce,
                            intentSha256 = intentSha256,
                            hsmPosture = posture,
                            attestationPayload = sigHex,
                            verifiedAtUnix = System.currentTimeMillis() / 1000L
                        )
                        continuation.resume(BiometricGateResult.Approved(proof))
                    } catch (err: Exception) {
                        continuation.resume(
                            BiometricGateResult.Failed("Hardware attestation signing failed: ${err.message ?: err.javaClass.simpleName}")
                        )
                    }
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    if (!continuation.isActive) return
                    val isCancel = errorCode == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED ||
                        errorCode == BiometricPrompt.BIOMETRIC_ERROR_CANCELED
                    if (isCancel) {
                        continuation.resume(BiometricGateResult.Cancelled(errString.toString()))
                    } else {
                        continuation.resume(BiometricGateResult.Failed(errString.toString()))
                    }
                }
            }

            prompt.authenticate(cryptoObject, cancellationSignal, executor, callback)
        }
    }

    private fun initHardwareSigningSignature(): Pair<Signature, String> {
        val existingKey = loadExistingPrivateKey()
        if (existingKey != null) {
            try {
                val sig = Signature.getInstance(SIGN_ALGORITHM)
                sig.initSign(existingKey)
                return sig to resolveKeyPosture(existingKey)
            } catch (_: KeyPermanentlyInvalidatedException) {
                deleteSigningKeyAlias()
            } catch (_: GeneralSecurityException) {
                deleteSigningKeyAlias()
            }
        }

        if (isStrongBoxSupportedByDevice) {
            try {
                val sbKey = generateSigningPrivateKey(useStrongBox = true)
                val sig = Signature.getInstance(SIGN_ALGORITHM)
                sig.initSign(sbKey)
                return sig to resolveKeyPosture(sbKey)
            } catch (_: StrongBoxUnavailableException) {
                deleteSigningKeyAlias()
            } catch (_: ProviderException) {
                deleteSigningKeyAlias()
            } catch (_: GeneralSecurityException) {
                deleteSigningKeyAlias()
            }
        }

        val teeKey = generateSigningPrivateKey(useStrongBox = false)
        val sig = Signature.getInstance(SIGN_ALGORITHM)
        sig.initSign(teeKey)
        return sig to resolveKeyPosture(teeKey)
    }

    private fun loadExistingPrivateKey(): PrivateKey? {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        return ks.getKey(BIOMETRIC_KEY_ALIAS, null) as? PrivateKey
    }

    private fun deleteSigningKeyAlias() {
        runCatching {
            val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (ks.containsAlias(BIOMETRIC_KEY_ALIAS)) {
                ks.deleteEntry(BIOMETRIC_KEY_ALIAS)
            }
        }
    }

    private fun generateSigningPrivateKey(useStrongBox: Boolean): PrivateKey {
        val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, ANDROID_KEYSTORE)
        val specBuilder = KeyGenParameterSpec.Builder(
            BIOMETRIC_KEY_ALIAS,
            KeyProperties.PURPOSE_SIGN
        )
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
            .setIsStrongBoxBacked(useStrongBox)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            specBuilder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            specBuilder.setUserAuthenticationValidityDurationSeconds(-1)
        }

        kpg.initialize(specBuilder.build())
        return kpg.generateKeyPair().private
    }

    private fun resolveKeyPosture(key: PrivateKey): String {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            return runCatching {
                val kf = KeyFactory.getInstance(key.algorithm, ANDROID_KEYSTORE)
                val info = kf.getKeySpec(key, KeyInfo::class.java)
                classifyMeasuredKeySecurityLevel(
                    sdkInt = Build.VERSION.SDK_INT,
                    probeSucceeded = true,
                    measuredSecurityLevel = info.securityLevel,
                    isInsideSecureHardwareLegacy = null
                )
            }.getOrDefault("unmeasured")
        }
        return runCatching {
            val kf = KeyFactory.getInstance(key.algorithm, ANDROID_KEYSTORE)
            val info = kf.getKeySpec(key, KeyInfo::class.java)
            @Suppress("DEPRECATION")
            val insideHardware = info.isInsideSecureHardware
            classifyMeasuredKeySecurityLevel(
                sdkInt = Build.VERSION.SDK_INT,
                probeSucceeded = true,
                measuredSecurityLevel = null,
                isInsideSecureHardwareLegacy = insideHardware
            )
        }.getOrDefault("unmeasured")
    }

    private fun sha256Hex(input: String): String {
        val bytes = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return bytes.joinToString("") { b -> "%02x".format(b) }
    }

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val BIOMETRIC_KEY_ALIAS = "design.selfware.substrate.biometric.gate.v1"
        private const val SIGN_ALGORITHM = "SHA256withECDSA"

        /**
         * Honest `KeyInfo` posture classifier (Concurrent `#14`, `AGENTS.md` Rule 3):
         * NEVER reports `"strongbox"` or `"strongbox_declared"` from device feature capability or
         * fallback defaults when `KeyInfo` probing fails or on API < 31 (`SDK_INT < 31`).
         * Returns `"strongbox"` ONLY when `measuredSecurityLevel == SECURITY_LEVEL_STRONGBOX`.
         */
        fun classifyMeasuredKeySecurityLevel(
            sdkInt: Int,
            probeSucceeded: Boolean,
            measuredSecurityLevel: Int?,
            isInsideSecureHardwareLegacy: Boolean? = null
        ): String {
            if (!probeSucceeded) return "unmeasured"
            if (sdkInt < Build.VERSION_CODES.S) {
                return if (isInsideSecureHardwareLegacy == false) "software" else "unmeasured"
            }
            return when (measuredSecurityLevel) {
                KeyProperties.SECURITY_LEVEL_STRONGBOX -> "strongbox"
                KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> "trusted_environment"
                KeyProperties.SECURITY_LEVEL_SOFTWARE -> "software"
                null -> "unmeasured"
                else -> "unknown"
            }
        }

        private fun decodeHexBytesOrNull(hex: String): ByteArray? {
            val trimmed = hex.trim()
            if (trimmed.isEmpty() || trimmed.length % 2 != 0) return null
            val out = ByteArray(trimmed.length / 2)
            for (i in out.indices) {
                val hi = Character.digit(trimmed[i * 2], 16)
                val lo = Character.digit(trimmed[i * 2 + 1], 16)
                if (hi < 0 || lo < 0) return null
                out[i] = ((hi shl 4) or lo).toByte()
            }
            return out
        }

        /** Verifies a DER-hex `SHA256withECDSA` signature over UTF-8 `challengeSha256Hex` against [publicKey]. */
        fun verifyEcdsaSignatureWithPublicKey(
            publicKey: PublicKey,
            challengeSha256Hex: String,
            signatureHex: String
        ): Boolean {
            val sigBytes = decodeHexBytesOrNull(signatureHex) ?: return false
            return runCatching {
                val verifier = Signature.getInstance(SIGN_ALGORITHM)
                verifier.initVerify(publicKey)
                verifier.update(challengeSha256Hex.trim().toByteArray(Charsets.UTF_8))
                verifier.verify(sigBytes)
            }.getOrDefault(false)
        }

        /**
         * When `AndroidKeyStore` is available and holds [BIOMETRIC_KEY_ALIAS], verifies [signatureHex]
         * cryptographically against the hardware public key; throws [SecurityException] on mismatch.
         */
        fun verifySignatureAgainstKeystoreWhenPresentOrThrow(
            challengeSha256Hex: String,
            signatureHex: String
        ) {
            val publicKey: PublicKey = runCatching {
                val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
                if (!ks.containsAlias(BIOMETRIC_KEY_ALIAS)) null
                else ks.getCertificate(BIOMETRIC_KEY_ALIAS)?.publicKey
            }.getOrNull() ?: return

            if (!verifyEcdsaSignatureWithPublicKey(publicKey, challengeSha256Hex, signatureHex)) {
                throw SecurityException(
                    "Biometric ECDSA signature verification failed against AndroidKeyStore '$BIOMETRIC_KEY_ALIAS' public key."
                )
            }
        }
    }
}

// MARK: - Lifecycle-Scoped FLAG_SECURE Effect (Blocks Screenshots, Screen Recording & Recents)

/**
 * Lifecycle-scoped Compose side effect applying `WindowManager.LayoutParams.FLAG_SECURE` to the
 * hosting `Activity` window whenever [enabled] is `true`, and clearing it cleanly on disposal
 * unless another guard had already set it. Also invokes [onPauseMask] immediately on `ON_PAUSE`
 * so secrets are hidden before Android captures a Recents thumbnail.
 */
@Composable
fun FlagSecureEffect(
    enabled: Boolean,
    onPauseMask: () -> Unit = {}
) {
    val view = LocalView.current
    val lifecycleOwner = LocalLifecycleOwner.current

    DisposableEffect(view, enabled) {
        val dialogWindow = (view.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window
        val activityWindow = view.context.findHostActivity()?.window
        val targetWindows = listOfNotNull(dialogWindow, activityWindow).distinct()
        val hadFlagBefore = targetWindows.associateWith { w ->
            (w.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE) != 0
        }
        if (enabled) {
            targetWindows.forEach { w -> w.addFlags(WindowManager.LayoutParams.FLAG_SECURE) }
        }
        onDispose {
            if (enabled) {
                targetWindows.forEach { w ->
                    if (hadFlagBefore[w] != true) {
                        w.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    }
                }
            }
        }
    }

    DisposableEffect(lifecycleOwner, enabled) {
        val observer = LifecycleEventObserver { _, event ->
            if (enabled && (event == Lifecycle.Event.ON_PAUSE || event == Lifecycle.Event.ON_STOP)) {
                onPauseMask()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
        }
    }
}

private tailrec fun Context.findHostActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findHostActivity()
    else -> null
}

// MARK: - EXTRA_IS_SENSITIVE Clipboard Helper with 60s Auto-Clear

/**
 * Sensitive clipboard utility marking copied `swpq1` / `swpqs1` secrets with
 * `ClipDescription.EXTRA_IS_SENSITIVE` (hiding preview from Android 13+ clipboard overlay & IME)
 * and wiping the primary clip automatically after 60 seconds (API 29+ compatible).
 */
object SensitiveClipboardHelper {
    const val DEFAULT_TTL_MS: Long = 60_000L
    private const val EXTRA_IS_SENSITIVE_COMPAT = "android.content.extra.IS_SENSITIVE"
    private val mainHandler = Handler(Looper.getMainLooper())

    fun copySecretWithAutoClear(
        context: Context,
        label: String,
        secret: String,
        ttlMs: Long = DEFAULT_TTL_MS
    ): Long {
        val boundedTtl = ttlMs.coerceIn(5_000L, 300_000L)
        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return 0L
        val clip = ClipData.newPlainText(label, secret).apply {
            description.extras = PersistableBundle().apply {
                val key = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    ClipDescription.EXTRA_IS_SENSITIVE
                } else {
                    EXTRA_IS_SENSITIVE_COMPAT
                }
                putBoolean(key, true)
            }
        }
        clipboard.setPrimaryClip(clip)

        val appContext = context.applicationContext
        mainHandler.postDelayed({
            val cm = appContext.getSystemService(ClipboardManager::class.java) ?: return@postDelayed
            val currentText = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
            if (currentText == secret) {
                cm.clearPrimaryClip()
            }
        }, boundedTtl)

        return System.currentTimeMillis() + boundedTtl
    }

    fun copyPublic(context: Context, label: String, value: String) {
        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
        clipboard.setPrimaryClip(ClipData.newPlainText(label, value))
    }
}
