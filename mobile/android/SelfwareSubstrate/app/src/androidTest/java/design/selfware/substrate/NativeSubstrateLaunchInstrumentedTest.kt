package design.selfware.substrate

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

/**
 * Non-Compose on-device instrumented regression suite verifying that:
 * 1. `libselfware_mobile.so` and `libselfware_mobile_jni.so` actually `dlopen` cleanly on device.
 * 2. `StrongBoxKeystoreManager` provisions and round-trips a 32-byte vault key on real hardware
 *    (falling back cleanly to hardware TEE on Android 16 KeyMint HALs such as Solana Seeker that
 *    throw `KeyMint Error::Km(UNIMPLEMENTED)` on StrongBox `Cipher.init`).
 * 3. `SelfwareSubstrateClient` initializes and executes a full local Micro-App morph with `0 B`
 *    cloud egress.
 *
 * Kept strictly non-Compose (`@RunWith(AndroidJUnit4::class)`, zero `createAndroidComposeRule`)
 * so it runs reliably across Android 14 emulators, Android 16 Solana Seeker (even when screen
 * is asleep), and Android 17 (API 37) BrowserStack hardware.
 */
@RunWith(AndroidJUnit4::class)
class NativeSubstrateLaunchInstrumentedTest {

    @Test
    fun nativeLibrariesDlopenCleanlyWithoutUnsatisfiedLinkError() {
        assertTrue(
            "Native libselfware_mobile.so / libselfware_mobile_jni.so failed to load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )
        assertNull(
            "Unexpected native loadError: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.loadError
        )
    }

    @Test
    fun strongBoxOrTeeKeyProvisioningAndSubstrateMorphSucceedEndToEndOnDevice() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val suffix = UUID.randomUUID().toString().replace("-", "").take(12)
        val alias = "design.selfware.substrate.test.launch.$suffix"
        val keyFileName = "selfware_launch_test_$suffix.gcm"
        val modelsDir = File(context.cacheDir, "launch_models_$suffix").apply { mkdirs() }
        val vaultDir = File(context.cacheDir, "launch_vault_$suffix").apply { mkdirs() }
        val manager = StrongBoxKeystoreManager(
            context = context,
            keyAlias = alias,
            wrappedKeyFilename = keyFileName,
            isolatedWipeOnly = true
        )

        try {
            val first = manager.loadOrCreateVaultKey32()
            val firstCopy = first.key32.copyOf()
            first.zeroize()
            assertEquals(StrongBoxKeystoreManager.VAULT_KEY_BYTES, firstCopy.size)

            val wrappedFile = File(context.noBackupFilesDir, keyFileName)
            assertTrue("Expected wrapped vault key file at ${wrappedFile.absolutePath}", wrappedFile.exists())
            assertTrue("Expected 60-byte AES-256-GCM wrapped blob, got ${wrappedFile.length()}", wrappedFile.length() == 60L)

            val reloaded = manager.loadOrCreateVaultKey32()
            val reloadedCopy = reloaded.key32.copyOf()
            reloaded.zeroize()
            assertArrayEquals(
                "Reloaded vault key must match originally provisioned 32-byte key",
                firstCopy,
                reloadedCopy
            )

            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = manager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                maxContext = 4096,
                kvPrecision = KvPrecision.ROTATED_Q4_0
            ).use { client ->
                val probe = client.probeDevice()
                assertNotNull("Expected parsed DeviceProbeReport from real native core", probe)

                val turn = client.voiceCommand(
                    transcript = "Become a Pomodoro focus timer",
                    activeAppId = null,
                    onToken = { true }
                )
                val bundle = turn.bundle
                assertNotNull("Expected morphed MicroAppBundle from real native core", bundle)
                assertTrue("Expected non-blank appId", bundle!!.appId.isNotBlank())
                assertNotNull("Expected non-null UiNode tree", bundle.ui)

                val ledger = client.privacyLedger()
                assertEquals(0L, ledger.cloudBytesSent)
                assertTrue(ledger.airGapLocked)
            }
        } finally {
            manager.deleteVaultKey()
            modelsDir.deleteRecursively()
            vaultDir.deleteRecursively()
        }
    }
}
