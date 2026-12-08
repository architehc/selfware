package design.selfware.substrate

import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.security.GeneralSecurityException
import java.security.InvalidKeyException
import java.security.ProviderException

/**
 * Regression tests for native `.so` load attribution and Android KeyMint StrongBox -> TEE fallback
 * (specifically catching Android 16 Solana Seeker `KeyMint Error::Km(UNIMPLEMENTED)` failures
 * that previously left `MainActivity.client == null` and surfaced a misleading
 * `"Native libselfware_mobile.so is not loaded."` error).
 */
class StrongBoxAndNativeInitUnitTest {

    @Test
    fun unavailableMessageDoesNotBlameMissingLibraryWhenJniLoadedAndVaultInitFailed() {
        val msg = MainActivity.resolveSubstrateUnavailableMessage(
            jniLoaded = true,
            jniLoadError = null,
            clientInitError = "Keystore operation failed (KeyMint Error::Km(r#UNIMPLEMENTED))"
        )
        assertFalse(
            "Must never claim libselfware_mobile.so is not loaded when JNI is loaded: $msg",
            msg.contains("libselfware_mobile.so is not loaded", ignoreCase = true)
        )
        assertTrue(
            "Should surface actual vault initialization failure cause: $msg",
            msg.contains("KeyMint Error::Km(r#UNIMPLEMENTED)")
        )
    }

    @Test
    fun unavailableMessageSurfacesExactUnsatisfiedLinkCauseWhenJniFailedToLoad() {
        val msg = MainActivity.resolveSubstrateUnavailableMessage(
            jniLoaded = false,
            jniLoadError = "dlopen failed: library \"libselfware_mobile.so\" not found",
            clientInitError = null
        )
        assertTrue(msg.contains("libselfware_mobile.so failed to load"))
        assertTrue(msg.contains("dlopen failed"))
    }

    @Test
    fun unavailableMessageHandlesGenericUninitializedStateWithoutFalseMissingLibClaim() {
        val msg = MainActivity.resolveSubstrateUnavailableMessage(
            jniLoaded = true,
            jniLoadError = null,
            clientInitError = null
        )
        assertFalse(msg.contains("libselfware_mobile.so is not loaded", ignoreCase = true))
        assertTrue(msg.contains("not initialized", ignoreCase = true))
    }

    @Test
    fun strongBoxFallbackTriggersOnKeyMintCipherInitExceptionsOnlyForStrongBoxKeys() {
        val seekerKeyMintError = InvalidKeyException(
            "Keystore operation failed (KeyMint Error::Km(r#UNIMPLEMENTED))"
        )
        assertTrue(
            StrongBoxKeystoreManager.shouldFallbackFromStrongBoxError(
                err = seekerKeyMintError,
                initialStrongBox = true
            )
        )
        assertTrue(
            StrongBoxKeystoreManager.shouldFallbackFromStrongBoxError(
                err = ProviderException("Keystore operation failed"),
                initialStrongBox = true
            )
        )
        assertTrue(
            StrongBoxKeystoreManager.shouldFallbackFromStrongBoxError(
                err = GeneralSecurityException("KeyMint error"),
                initialStrongBox = true
            )
        )
        assertFalse(
            "Must NOT loop fallback when key is already TEE-backed",
            StrongBoxKeystoreManager.shouldFallbackFromStrongBoxError(
                err = seekerKeyMintError,
                initialStrongBox = false
            )
        )
        assertFalse(
            "Must NOT swallow unrelated argument/programming errors",
            StrongBoxKeystoreManager.shouldFallbackFromStrongBoxError(
                err = IllegalArgumentException("Corrupted wrapped vault key blob."),
                initialStrongBox = true
            )
        )
    }
}
