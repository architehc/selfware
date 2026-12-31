package design.selfware.substrate

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.TrafficStats
import android.os.Build
import android.security.keystore.KeyProperties
import design.selfware.substrate.bridge.ActionDispatchResult
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapSocketTelemetry
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.AndroidKeyAttestationEnvelope
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.DeviceConditionSnapshot
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareBiometricSignedAssertion
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MapIntentExtrasReader
import design.selfware.substrate.bridge.MeshApprovalDecisionBundle
import design.selfware.substrate.bridge.MeshBiometricHardwareProvider
import design.selfware.substrate.bridge.MeshCoreBridge
import design.selfware.substrate.bridge.MeshDecideAckEnvelope
import design.selfware.substrate.bridge.MeshPairHandshakeBundle
import design.selfware.substrate.bridge.MeshRemoteApprovalCard
import design.selfware.substrate.bridge.MeshSignedPollHeaders
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.StrongBoxKeystoreManager.KeystoreSecurityLevel
import design.selfware.substrate.bridge.SubstrateKeystoreBackend
import design.selfware.substrate.bridge.TransactionalDecisionOutcome
import design.selfware.substrate.bridge.VerifiedLanHttpResponse
import design.selfware.substrate.bridge.VoiceCommandResult
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.AndroidModelCatalogEntry
import design.selfware.substrate.ui.ApprovalTransactionOutcome
import design.selfware.substrate.ui.ControlPlaneCoordinator
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelDownloadState
import design.selfware.substrate.ui.RemoteApprovalTransactionCoordinator
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.downloadResumableSha256
import design.selfware.substrate.ui.formatBytes
import design.selfware.substrate.ui.formatJepaLatencyBadgeLabel
import design.selfware.substrate.ui.isExpectedSha256Matched
import design.selfware.substrate.ui.isInstalledModelVerified
import design.selfware.substrate.ui.resolveAuthoritativeLanByteAccounting
import design.selfware.substrate.ui.resolveCumulativeUidTxRowStatusLevel
import design.selfware.substrate.ui.resolveCumulativeUidTxRowValueColor
import design.selfware.substrate.ui.resolveDeviceConditionsAirGapBadge
import design.selfware.substrate.ui.resolveHeroAirGapBadge
import design.selfware.substrate.ui.resolveKeystoreSecurityBadge
import design.selfware.substrate.ui.resolvePrivacyLedgerBadge
import design.selfware.substrate.ui.resolveThermalValueColor
import design.selfware.substrate.ui.verifyAndInstallDownloadedPartFile
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.math.BigInteger
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.URL
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.PublicKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.text.SimpleDateFormat
import java.util.Base64
import java.util.Collections
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AirGapHonestyAndIntentGuardTest {

    private fun sampleLedger(
        cloudBytesSent: Long = 0L,
        lanBytesSent: Long = 0L,
        airGapLocked: Boolean = true
    ) = PrivacyLedger(
        privacyMode = if (airGapLocked) PrivacyMode.SOVEREIGN_DEVICE_ONLY else PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING,
        airGapLocked = airGapLocked,
        cloudBytesSent = cloudBytesSent,
        lanBytesSent = lanBytesSent,
        kvPrecision = KvPrecision.ROTATED_Q4_0,
        kvCacheBytes = 0L,
        kvCompressionRatio = 3.56,
        vaultEncrypted = true,
        activeModels = emptyList(),
        cloudBytesMeasured = true,
        lanBytesMeasured = true,
        securityStatus = design.selfware.substrate.bridge.LedgerSecurityStatus.MEASURED,
        txAccountingBasis = design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
        osSocketPosture = if (cloudBytesSent == 0L) {
            PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO
        } else {
            PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO
        }
    )

    @Test
    fun heroAndLedgerVerifiedOnlyWhenMeasuredZeroAcrossRustAndTrafficStats() {
        val hero = resolveHeroAirGapBadge(
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            postLockUidTxDelta = 0L
        )
        assertEquals("AIR-GAP · 0 B CLOUD", hero.label)
        assertEquals(HonestStatusLevel.VERIFIED, hero.level)

        val ledgerBadge = resolvePrivacyLedgerBadge(
            ledger = sampleLedger(),
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            postLockUidTxDelta = 0L
        )
        assertEquals("AIR-GAP VERIFIED", ledgerBadge.label)
        assertEquals(HonestStatusLevel.VERIFIED, ledgerBadge.level)

        val cardBadge = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 0L,
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            ledgerMeasured = true,
            postLockUidTxDelta = 0L
        )
        assertEquals("AIR-GAP 0 B OK", cardBadge.label)
        assertEquals(HonestStatusLevel.VERIFIED, cardBadge.level)
        assertEquals(
            HonestStatusLevel.VERIFIED,
            resolveCumulativeUidTxRowStatusLevel(uidTxBytes = 256L, airGapHardLock = true, postLockUidTxDelta = 0L)
        )
        for (palette in listOf(SelfwarePalette.Dark, SelfwarePalette.Light)) {
            assertEquals(
                HonestStatusLevel.VERIFIED.resolveTextColor(palette),
                resolveCumulativeUidTxRowValueColor(
                    uidTxBytes = 256L,
                    airGapHardLock = true,
                    postLockUidTxDelta = 0L,
                    palette = palette
                )
            )
        }

        val snapshot = DeviceConditionSnapshot(uidTxBytes = 0L)
        assertTrue(snapshot.isUidTxMeasured)
        assertTrue(snapshot.airGapZeroEgressOk)
    }

    @Test
    fun unsupportedOrNegativeUidTxBytesNeverRendersVerified() {
        for (unmeasuredTx in listOf(TrafficStats.UNSUPPORTED.toLong(), -1L, -5L)) {
            val snapshot = DeviceConditionSnapshot(uidTxBytes = unmeasuredTx)
            assertFalse("uidTxBytes=$unmeasuredTx must not report measured", snapshot.isUidTxMeasured)
            assertFalse("uidTxBytes=$unmeasuredTx must not pass airGapZeroEgressOk", snapshot.airGapZeroEgressOk)

            val hero = resolveHeroAirGapBadge(
                airGapHardLock = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                uidTxBytes = unmeasuredTx,
                ledgerMeasured = true
            )
            assertEquals("AIR-GAP · UNMEASURED", hero.label)
            assertEquals(HonestStatusLevel.PARTIAL, hero.level)

            val ledgerBadge = resolvePrivacyLedgerBadge(
                ledger = sampleLedger(),
                airGapHardLock = true,
                sovereignLanPairingEnabled = false,
                uidTxBytes = unmeasuredTx,
                ledgerMeasured = true
            )
            assertEquals("AIR-GAP UNMEASURED", ledgerBadge.label)
            assertEquals(HonestStatusLevel.PARTIAL, ledgerBadge.level)

            val cardBadge = resolveDeviceConditionsAirGapBadge(
                uidTxBytes = unmeasuredTx,
                airGapHardLock = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                ledgerMeasured = true
            )
            assertEquals("OS TX UNSUPPORTED", cardBadge.label)
            assertEquals(HonestStatusLevel.PARTIAL, cardBadge.level)
            assertEquals(
                HonestStatusLevel.PARTIAL,
                resolveCumulativeUidTxRowStatusLevel(uidTxBytes = unmeasuredTx, airGapHardLock = true, postLockUidTxDelta = 0L)
            )
            for (palette in listOf(SelfwarePalette.Dark, SelfwarePalette.Light)) {
                assertEquals(
                    HonestStatusLevel.PARTIAL.resolveTextColor(palette),
                    resolveCumulativeUidTxRowValueColor(
                        uidTxBytes = unmeasuredTx,
                        airGapHardLock = true,
                        postLockUidTxDelta = 0L,
                        palette = palette
                    )
                )
            }
        }
        assertEquals("UNMEASURED", formatBytes(-1L))
    }

    @Test
    fun unmeasuredRustLedgerNeverRendersVerifiedEvenWithZeroTrafficStats() {
        val hero = resolveHeroAirGapBadge(
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            uidTxBytes = 0L,
            ledgerMeasured = false
        )
        assertEquals("AIR-GAP · UNMEASURED", hero.label)
        assertEquals(HonestStatusLevel.PARTIAL, hero.level)

        val ledgerBadge = resolvePrivacyLedgerBadge(
            ledger = sampleLedger(),
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = false
        )
        assertEquals("AIR-GAP UNMEASURED", ledgerBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, ledgerBadge.level)
    }

    @Test
    fun nonZeroOsOrCloudEgressBlocksVerificationAcrossAllSurfaces() {
        val osEgressHero = resolveHeroAirGapBadge(
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            uidTxBytes = 256L,
            ledgerMeasured = true,
            postLockUidTxDelta = 256L
        )
        assertEquals("OS EGRESS · 256 B", osEgressHero.label)
        assertEquals(HonestStatusLevel.BLOCKED, osEgressHero.level)

        val osEgressLedger = resolvePrivacyLedgerBadge(
            ledger = sampleLedger(),
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 256L,
            ledgerMeasured = true,
            postLockUidTxDelta = 256L
        )
        assertEquals("OS EGRESS OBSERVED", osEgressLedger.label)
        assertEquals(HonestStatusLevel.BLOCKED, osEgressLedger.level)

        val osEgressCard = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 256L,
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            ledgerMeasured = true,
            postLockUidTxDelta = 256L
        )
        assertEquals("EGRESS OBSERVED", osEgressCard.label)
        assertEquals(HonestStatusLevel.BLOCKED, osEgressCard.level)
        assertEquals(
            HonestStatusLevel.BLOCKED,
            resolveCumulativeUidTxRowStatusLevel(uidTxBytes = 256L, airGapHardLock = true, postLockUidTxDelta = 256L)
        )
        for (palette in listOf(SelfwarePalette.Dark, SelfwarePalette.Light)) {
            assertEquals(
                HonestStatusLevel.BLOCKED.resolveTextColor(palette),
                resolveCumulativeUidTxRowValueColor(
                    uidTxBytes = 256L,
                    airGapHardLock = true,
                    postLockUidTxDelta = 256L,
                    palette = palette
                )
            )
        }
        assertFalse(DeviceConditionSnapshot(uidTxBytes = 256L).airGapZeroEgressOk)

        for (hardLock in listOf(true, false)) {
            val cloudHero = resolveHeroAirGapBadge(
                airGapHardLock = hardLock,
                cloudBytesSent = 1L,
                lanBytesSent = 0L,
                uidTxBytes = 0L,
                ledgerMeasured = true
            )
            assertEquals("CLOUD EGRESS · 1 B", cloudHero.label)
            assertEquals(HonestStatusLevel.BLOCKED, cloudHero.level)

            val cloudLedger = resolvePrivacyLedgerBadge(
                ledger = sampleLedger(cloudBytesSent = 1L, airGapLocked = hardLock),
                airGapHardLock = hardLock,
                sovereignLanPairingEnabled = !hardLock,
                uidTxBytes = 0L,
                ledgerMeasured = true
            )
            assertEquals("UNEXPECTED EGRESS", cloudLedger.label)
            assertEquals(HonestStatusLevel.BLOCKED, cloudLedger.level)
        }
    }

    @Test
    fun lanEnabledAndLanEgressStatesRemainNonVerified() {
        val lanHero = resolveHeroAirGapBadge(
            airGapHardLock = false,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            uidTxBytes = 0L,
            ledgerMeasured = true
        )
        assertEquals("LOCAL LAN ENABLED", lanHero.label)
        assertEquals(HonestStatusLevel.INFO, lanHero.level)

        val lanLedger = resolvePrivacyLedgerBadge(
            ledger = sampleLedger(airGapLocked = false),
            airGapHardLock = false,
            sovereignLanPairingEnabled = true,
            uidTxBytes = 0L,
            ledgerMeasured = true
        )
        assertEquals("LOCAL LAN ONLY", lanLedger.label)
        assertEquals(HonestStatusLevel.INFO, lanLedger.level)

        // H3: Unlocked (!airGapHardLock) positive uidTxBytes (> 0L) and unmeasured (< 0L) must agree on
        // HonestStatusLevel.INFO across Hero badge, Privacy Ledger badge, Device Conditions badge, and N1 row styling.
        for (lanUidTx in listOf(512L, 2_048L)) {
            val expectedTxLabel = "LOCAL LAN · ${formatBytes(lanUidTx)} TX"
            val unlockedTxHero = resolveHeroAirGapBadge(
                airGapHardLock = false,
                cloudBytesSent = 0L,
                lanBytesSent = lanUidTx,
                uidTxBytes = lanUidTx,
                ledgerMeasured = true
            )
            assertEquals(expectedTxLabel, unlockedTxHero.label)
            assertEquals(HonestStatusLevel.INFO, unlockedTxHero.level)

            val unlockedTxLedger = resolvePrivacyLedgerBadge(
                ledger = sampleLedger(lanBytesSent = lanUidTx, airGapLocked = false),
                airGapHardLock = false,
                sovereignLanPairingEnabled = true,
                uidTxBytes = lanUidTx,
                ledgerMeasured = true
            )
            assertEquals("LOCAL LAN ONLY", unlockedTxLedger.label)
            assertEquals(HonestStatusLevel.INFO, unlockedTxLedger.level)

            val unlockedTxDeviceCard = resolveDeviceConditionsAirGapBadge(
                uidTxBytes = lanUidTx,
                airGapHardLock = false,
                cloudBytesSent = 0L,
                lanBytesSent = lanUidTx,
                ledgerMeasured = true
            )
            assertEquals(expectedTxLabel, unlockedTxDeviceCard.label)
            assertEquals(HonestStatusLevel.INFO, unlockedTxDeviceCard.level)

            assertEquals(
                HonestStatusLevel.INFO,
                resolveCumulativeUidTxRowStatusLevel(uidTxBytes = lanUidTx, airGapHardLock = false)
            )
            for (palette in listOf(SelfwarePalette.Dark, SelfwarePalette.Light)) {
                assertEquals(
                    HonestStatusLevel.INFO.resolveTextColor(palette),
                    resolveCumulativeUidTxRowValueColor(
                        uidTxBytes = lanUidTx,
                        airGapHardLock = false,
                        palette = palette
                    )
                )
            }
        }

        val unlockedUnmeasuredDeviceCard = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = -1L,
            airGapHardLock = false,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            ledgerMeasured = true
        )
        assertEquals("LOCAL LAN · UNMEASURED", unlockedUnmeasuredDeviceCard.label)
        assertEquals(HonestStatusLevel.INFO, unlockedUnmeasuredDeviceCard.level)

        val unexpectedLanHero = resolveHeroAirGapBadge(
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 128L,
            uidTxBytes = 0L,
            ledgerMeasured = true,
            postLockUidTxDelta = 0L
        )
        assertEquals("AIR-GAP · LAN EGRESS", unexpectedLanHero.label)
        assertEquals(HonestStatusLevel.PARTIAL, unexpectedLanHero.level)
    }

    @Test
    fun debuggableFlagDetectionMatchesApplicationInfoMask() {
        assertFalse(DeviceConditionBridge.isDebuggableFlags(0))
        assertFalse(DeviceConditionBridge.isDebuggableFlags(ApplicationInfo.FLAG_HAS_CODE))
        assertTrue(DeviceConditionBridge.isDebuggableFlags(ApplicationInfo.FLAG_DEBUGGABLE))
        assertTrue(
            DeviceConditionBridge.isDebuggableFlags(
                ApplicationInfo.FLAG_HAS_CODE or ApplicationInfo.FLAG_DEBUGGABLE
            )
        )
    }

    @Test
    fun nonDebuggableReleaseBuildIgnoresIntentOverridesWhileProgrammaticOverrideStillWorks() {
        val allSimExtras = MapIntentExtrasReader(
            mapOf(
                DeviceConditionBridge.EXTRA_SIM_THERMAL to "serious",
                DeviceConditionBridge.EXTRA_SIM_NETWORK to "2g",
                DeviceConditionBridge.EXTRA_SIM_GPS to "37.7749,-122.4194",
                DeviceConditionBridge.EXTRA_SIM_BIOMETRIC to "pass",
                DeviceConditionBridge.EXTRA_SIM_CAMERA to "qr.png"
            )
        )

        for (releaseFlags in listOf(0, ApplicationInfo.FLAG_HAS_CODE)) {
            val bridge = DeviceConditionBridge.createForTesting(applicationFlags = releaseFlags)
            bridge.applyIntentOverridesFromReader(allSimExtras)

            val afterIntent = bridge.snapshot.value
            assertFalse("Release flags=$releaseFlags must ignore intent overrides", afterIntent.overrideActive)
            assertEquals(MobileThermalLevel.UNMEASURED, afterIntent.thermalLevel)
            assertEquals("unknown", afterIntent.networkGeneration)
            assertNull(afterIntent.latitude)
            assertNull(afterIntent.longitude)
            assertEquals("unknown", afterIntent.biometricStatusLabel)
            assertNull(afterIntent.injectedMediaLabel)

            // Programmatic Espresso / test override hook must still work.
            bridge.setConditionOverride(
                thermal = MobileThermalLevel.SERIOUS,
                networkGeneration = "2g",
                gpsCoords = 37.7749 to -122.4194,
                biometricMode = "pass",
                cameraLabel = "qr.png"
            )
            val afterSet = bridge.snapshot.value
            assertTrue(afterSet.overrideActive)
            assertEquals(MobileThermalLevel.SERIOUS, afterSet.thermalLevel)
            assertEquals("2g", afterSet.networkGeneration)
            assertEquals(37.7749, afterSet.latitude ?: 0.0, 1e-4)
            assertEquals(-122.4194, afterSet.longitude ?: 0.0, 1e-4)
            assertEquals("enrolled_ready", afterSet.biometricStatusLabel)
            assertEquals("qr.png", afterSet.injectedMediaLabel)
        }
    }

    @Test
    fun debuggableBuildHonorsAndResetsIntentOverrides() {
        val bridge = DeviceConditionBridge.createForTesting(applicationFlags = ApplicationInfo.FLAG_DEBUGGABLE)
        bridge.applyIntentOverridesFromReader(
            MapIntentExtrasReader(
                mapOf(
                    DeviceConditionBridge.EXTRA_SIM_THERMAL to "serious",
                    DeviceConditionBridge.EXTRA_SIM_NETWORK to "2g",
                    DeviceConditionBridge.EXTRA_SIM_GPS to "37.7749,-122.4194",
                    DeviceConditionBridge.EXTRA_SIM_BIOMETRIC to "pass",
                    DeviceConditionBridge.EXTRA_SIM_CAMERA to "qr.png"
                )
            )
        )

        val overridden = bridge.snapshot.value
        assertTrue(overridden.overrideActive)
        assertEquals(MobileThermalLevel.SERIOUS, overridden.thermalLevel)
        assertEquals("2g", overridden.networkGeneration)
        assertEquals(37.7749, overridden.latitude ?: 0.0, 1e-4)
        assertEquals(-122.4194, overridden.longitude ?: 0.0, 1e-4)
        assertEquals("enrolled_ready", overridden.biometricStatusLabel)
        assertEquals("qr.png", overridden.injectedMediaLabel)

        bridge.applyIntentOverridesFromReader(
            MapIntentExtrasReader(
                mapOf(
                    DeviceConditionBridge.EXTRA_SIM_THERMAL to "reset",
                    DeviceConditionBridge.EXTRA_SIM_NETWORK to "reset",
                    DeviceConditionBridge.EXTRA_SIM_GPS to "reset",
                    DeviceConditionBridge.EXTRA_SIM_BIOMETRIC to "reset",
                    DeviceConditionBridge.EXTRA_SIM_CAMERA to "reset"
                )
            )
        )

        val cleared = bridge.snapshot.value
        assertFalse(cleared.overrideActive)
        assertEquals(MobileThermalLevel.UNMEASURED, cleared.thermalLevel)
        assertEquals("unknown", cleared.networkGeneration)
        assertNull(cleared.latitude)
        assertNull(cleared.longitude)
        assertEquals("unknown", cleared.biometricStatusLabel)
        assertNull(cleared.injectedMediaLabel)
    }

    @Test
    fun testSeedIntentRequiresDebuggableFlags() {
        assertNull(MainActivity.resolveDebuggableTestSeed(DeviceConditionBridge.TEST_SEED_27_WIDGETS, 0))
        assertNull(
            MainActivity.resolveDebuggableTestSeed(
                DeviceConditionBridge.TEST_SEED_27_WIDGETS,
                ApplicationInfo.FLAG_HAS_CODE
            )
        )
        assertEquals(
            DeviceConditionBridge.TEST_SEED_27_WIDGETS,
            MainActivity.resolveDebuggableTestSeed(
                " ${DeviceConditionBridge.TEST_SEED_27_WIDGETS} ",
                ApplicationInfo.FLAG_DEBUGGABLE
            )
        )
        assertNull(MainActivity.resolveDebuggableTestSeed("   ", ApplicationInfo.FLAG_DEBUGGABLE))
    }

    @Test
    fun deviceConditionsAirGapBadgeRequiresHardLockMeasuredLedgerAndZeroCloudLan() {
        val unlocked = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 0L,
            airGapHardLock = false,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            ledgerMeasured = true
        )
        assertNotEquals(HonestStatusLevel.VERIFIED, unlocked.level)
        assertEquals("LOCAL LAN ONLY", unlocked.label)

        val unmeasuredLedger = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 0L,
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            ledgerMeasured = false
        )
        assertEquals(HonestStatusLevel.PARTIAL, unmeasuredLedger.level)
        assertEquals("AIR-GAP UNMEASURED", unmeasuredLedger.label)

        val cloudEgress = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 0L,
            airGapHardLock = true,
            cloudBytesSent = 42L,
            lanBytesSent = 0L,
            ledgerMeasured = true
        )
        assertEquals(HonestStatusLevel.BLOCKED, cloudEgress.level)

        val lanEgress = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 0L,
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 128L,
            ledgerMeasured = true,
            postLockUidTxDelta = 0L
        )
        assertEquals(HonestStatusLevel.PARTIAL, lanEgress.level)
        assertEquals("LAN EGRESS OBSERVED", lanEgress.label)

        // V1: When postLockUidTxDelta is null (unanchored baseline), pre-lock cumulative uidTxBytes > 0
        // MUST render "AIR-GAP UNMEASURED" (PARTIAL), never mislabeled "EGRESS OBSERVED" (BLOCKED) or "AIR-GAP 0 B OK".
        for (preLockCumulativeTx in listOf(0L, 256L, 25_000L)) {
            val unanchoredDeviceBadge = resolveDeviceConditionsAirGapBadge(
                uidTxBytes = preLockCumulativeTx,
                airGapHardLock = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                ledgerMeasured = true,
                postLockUidTxDelta = null
            )
            assertEquals("AIR-GAP UNMEASURED", unanchoredDeviceBadge.label)
            assertEquals(HonestStatusLevel.PARTIAL, unanchoredDeviceBadge.level)

            val unanchoredLedgerBadge = resolvePrivacyLedgerBadge(
                ledger = sampleLedger(),
                airGapHardLock = true,
                sovereignLanPairingEnabled = false,
                uidTxBytes = preLockCumulativeTx,
                ledgerMeasured = true,
                postLockUidTxDelta = null
            )
            assertEquals("AIR-GAP UNMEASURED", unanchoredLedgerBadge.label)
            assertEquals(HonestStatusLevel.PARTIAL, unanchoredLedgerBadge.level)

            val unanchoredHeroBadge = resolveHeroAirGapBadge(
                airGapHardLock = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                uidTxBytes = preLockCumulativeTx,
                ledgerMeasured = true,
                postLockUidTxDelta = null
            )
            assertEquals("AIR-GAP · UNMEASURED", unanchoredHeroBadge.label)
            assertEquals(HonestStatusLevel.PARTIAL, unanchoredHeroBadge.level)

            // N1: Cumulative UID-TX rows (PrivacyLedgerScreen & DeviceConditionsCard) must render
            // UNMEASURED (PARTIAL) styling when postLockUidTxDelta is null or negative, NEVER falling
            // back to cumulative preLockCumulativeTx (neither false BLOCKED red nor false VERIFIED green at 0).
            for (unanchoredDelta in listOf<Long?>(null, -1L)) {
                assertEquals(
                    "N1: uidTxBytes=$preLockCumulativeTx delta=$unanchoredDelta must use PARTIAL status level",
                    HonestStatusLevel.PARTIAL,
                    resolveCumulativeUidTxRowStatusLevel(
                        uidTxBytes = preLockCumulativeTx,
                        airGapHardLock = true,
                        postLockUidTxDelta = unanchoredDelta
                    )
                )
                for (palette in listOf(SelfwarePalette.Dark, SelfwarePalette.Light)) {
                    val rowColor = resolveCumulativeUidTxRowValueColor(
                        uidTxBytes = preLockCumulativeTx,
                        airGapHardLock = true,
                        postLockUidTxDelta = unanchoredDelta,
                        palette = palette
                    )
                    assertEquals(HonestStatusLevel.PARTIAL.resolveTextColor(palette), rowColor)
                    assertNotEquals(HonestStatusLevel.BLOCKED.resolveTextColor(palette), rowColor)
                    assertNotEquals(HonestStatusLevel.VERIFIED.resolveTextColor(palette), rowColor)
                }
            }
            assertEquals(
                HonestStatusLevel.INFO,
                resolveCumulativeUidTxRowStatusLevel(
                    uidTxBytes = preLockCumulativeTx,
                    airGapHardLock = false,
                    postLockUidTxDelta = null
                )
            )
        }
    }

    @Test
    fun keystoreSecurityLevelClassificationAndBadgeAreHonest() {
        assertEquals(
            KeystoreSecurityLevel.STRONGBOX,
            StrongBoxKeystoreManager.classifyKeystoreSecurityLevel(
                sdkInt = Build.VERSION_CODES.S,
                securityLevel = KeyProperties.SECURITY_LEVEL_STRONGBOX,
                insideSecureHardware = true
            )
        )
        assertEquals(
            KeystoreSecurityLevel.TRUSTED_ENVIRONMENT,
            StrongBoxKeystoreManager.classifyKeystoreSecurityLevel(
                sdkInt = Build.VERSION_CODES.S,
                securityLevel = KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT,
                insideSecureHardware = true
            )
        )
        assertEquals(
            KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED,
            StrongBoxKeystoreManager.classifyKeystoreSecurityLevel(
                sdkInt = Build.VERSION_CODES.S,
                securityLevel = KeyProperties.SECURITY_LEVEL_UNKNOWN_SECURE,
                insideSecureHardware = true
            )
        )
        assertEquals(
            KeystoreSecurityLevel.SOFTWARE,
            StrongBoxKeystoreManager.classifyKeystoreSecurityLevel(
                sdkInt = Build.VERSION_CODES.S,
                securityLevel = KeyProperties.SECURITY_LEVEL_SOFTWARE,
                insideSecureHardware = false
            )
        )
        assertEquals(
            KeystoreSecurityLevel.UNMEASURED,
            StrongBoxKeystoreManager.classifyKeystoreSecurityLevel(
                sdkInt = Build.VERSION_CODES.S,
                securityLevel = KeyProperties.SECURITY_LEVEL_UNKNOWN,
                insideSecureHardware = null
            )
        )
        assertEquals(
            KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED,
            StrongBoxKeystoreManager.classifyKeystoreSecurityLevel(
                sdkInt = 30,
                securityLevel = null,
                insideSecureHardware = true
            )
        )
        assertEquals(
            KeystoreSecurityLevel.SOFTWARE,
            StrongBoxKeystoreManager.classifyKeystoreSecurityLevel(
                sdkInt = 30,
                securityLevel = null,
                insideSecureHardware = false
            )
        )

        val sbBadge = resolveKeystoreSecurityBadge(KeystoreSecurityLevel.STRONGBOX)
        assertEquals("STRONGBOX HSM", sbBadge.label)
        assertEquals(HonestStatusLevel.VERIFIED, sbBadge.level)

        val teeBadge = resolveKeystoreSecurityBadge(KeystoreSecurityLevel.TRUSTED_ENVIRONMENT)
        assertEquals("HARDWARE TEE", teeBadge.label)
        assertEquals(HonestStatusLevel.INFO, teeBadge.level)

        val unclassifiedHwBadge = resolveKeystoreSecurityBadge(KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED)
        assertEquals("SECURE HW (CLASS UNREAD)", unclassifiedHwBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, unclassifiedHwBadge.level)

        val unknownSecureProvBadge = design.selfware.substrate.ui.resolveKeystoreProvenanceBadge(
            provenance = StrongBoxKeystoreManager.KeyProvenance.UNKNOWN_SECURE_UNVERIFIED,
            securityLevel = KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED
        )
        assertEquals("UNKNOWN SECURE (UNVERIFIED)", unknownSecureProvBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, unknownSecureProvBadge.level)

        val swBadge = resolveKeystoreSecurityBadge(KeystoreSecurityLevel.SOFTWARE)
        assertEquals("SOFTWARE KEYSTORE", swBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, swBadge.level)

        val unmeasuredBadge = resolveKeystoreSecurityBadge(KeystoreSecurityLevel.UNMEASURED)
        assertEquals("UNMEASURED", unmeasuredBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, unmeasuredBadge.level)

        val nullFallbackBadge = resolveKeystoreSecurityBadge(null, strongBoxBacked = false)
        assertEquals("UNMEASURED", nullFallbackBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, nullFallbackBadge.level)

        val nullWithStrongBoxFlagBadge = resolveKeystoreSecurityBadge(null, strongBoxBacked = true)
        assertEquals("UNMEASURED", nullWithStrongBoxFlagBadge.label)
        assertEquals(HonestStatusLevel.PARTIAL, nullWithStrongBoxFlagBadge.level)
    }

    @Test
    fun unmeasuredThermalStateNeverClaimsVerifiedNominal() {
        assertEquals(MobileThermalLevel.UNMEASURED, DeviceConditionSnapshot().thermalLevel)
        assertEquals(MobileThermalLevel.UNMEASURED, DeviceConditionBridge.readThermalLevel(null))
        assertEquals(
            MobileThermalLevel.UNMEASURED,
            DeviceConditionBridge.createForTesting().refresh().thermalLevel
        )
        assertEquals(
            MobileThermalLevel.UNMEASURED,
            MainActivity.mapAndroidThermalStatus(-1)
        )
        assertEquals(
            MobileThermalLevel.NOMINAL,
            MainActivity.mapAndroidThermalStatus(android.os.PowerManager.THERMAL_STATUS_NONE)
        )
        assertEquals(
            MobileThermalLevel.NOMINAL,
            MainActivity.mapAndroidThermalStatus(android.os.PowerManager.THERMAL_STATUS_LIGHT)
        )
        assertEquals(
            "A-1: PowerManager.THERMAL_STATUS_MODERATE must map to SERIOUS (2), never FAIR (1)",
            MobileThermalLevel.SERIOUS,
            MainActivity.mapAndroidThermalStatus(android.os.PowerManager.THERMAL_STATUS_MODERATE)
        )
        assertEquals(
            MobileThermalLevel.SERIOUS,
            MainActivity.mapAndroidThermalStatus(android.os.PowerManager.THERMAL_STATUS_SEVERE)
        )
        assertEquals(
            MobileThermalLevel.CRITICAL,
            MainActivity.mapAndroidThermalStatus(android.os.PowerManager.THERMAL_STATUS_CRITICAL)
        )
        assertEquals(SelfwareColors.TextMuted, resolveThermalValueColor(MobileThermalLevel.UNMEASURED))
        assertNotEquals(SelfwareColors.StatusVerified, resolveThermalValueColor(MobileThermalLevel.UNMEASURED))
        assertEquals(SelfwareColors.StatusVerified, resolveThermalValueColor(MobileThermalLevel.NOMINAL))
        assertEquals(SelfwareColors.StatusPartial, resolveThermalValueColor(MobileThermalLevel.FAIR))
        assertEquals(SelfwareColors.StatusPartial, resolveThermalValueColor(MobileThermalLevel.SERIOUS))
        assertEquals(SelfwareColors.StatusBlocked, resolveThermalValueColor(MobileThermalLevel.CRITICAL))
    }

    @Test
    fun emptyOrBlankExpectedSha256NeverClaimsVerifiedAndFailsClosedOnInstall() {
        val sampleDigest = "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759"
        assertFalse(isExpectedSha256Matched("", sampleDigest))
        assertFalse(isExpectedSha256Matched("   ", sampleDigest))
        assertFalse(isExpectedSha256Matched(sampleDigest, ""))
        assertTrue(isExpectedSha256Matched("  $sampleDigest  ", sampleDigest.uppercase()))

        assertFalse(
            isInstalledModelVerified(
                expectedSha256 = "",
                installed = ModelDownloadState.Installed(sampleDigest, verified = true)
            )
        )
        assertFalse(
            isInstalledModelVerified(
                expectedSha256 = "   ",
                installed = ModelDownloadState.Installed(sampleDigest, verified = true)
            )
        )
        assertTrue(
            isInstalledModelVerified(
                expectedSha256 = sampleDigest,
                installed = ModelDownloadState.Installed(sampleDigest, verified = true)
            )
        )

        val tmpDir = Files.createTempDirectory("sw-sha-unpinned-test").toFile()
        try {
            val partFile = File(tmpDir, "unpinned.gguf.part").apply { writeText("payload") }
            val finalFile = File(tmpDir, "unpinned.gguf")
            val entry = AndroidModelCatalogEntry(
                id = "unpinned",
                displayName = "Unpinned",
                filename = "unpinned.gguf",
                role = "Test",
                quantization = "Q4_0",
                approxSizeBytes = 7L,
                minRamGiB = 4,
                expectedSha256 = "   ",
                downloadUrl = "https://example.invalid/unpinned.gguf"
            )
            val outcome = verifyAndInstallDownloadedPartFile(entry, partFile, finalFile)
            assertTrue("Unpinned download must fail closed", outcome is ModelDownloadState.Failed)
            assertFalse("Failed .part file must be deleted", partFile.exists())
            assertFalse("Unpinned model must not be promoted to finalFile", finalFile.exists())
        } finally {
            tmpDir.deleteRecursively()
        }
    }

    @Test
    fun inboundActionSendAirlockSanitizesTrackersPiiAndHardBlocksSecrets() {
        val clean = MainActivity.sanitizeInboundSendPayload(
            action = Intent.ACTION_SEND,
            mimeType = "text/plain",
            sharedText = "Buy groceries https://example.com/list?utm_source=msg&fbclid=abc123 contact bob@example.com GPS: 37.7749, -122.4194",
            sharedSubject = "Errands"
        )
        requireNotNull(clean)
        assertFalse(clean.blocked)
        assertTrue(clean.modified)
        assertEquals(2, clean.urlTrackersStripped)
        assertTrue(clean.piiRedacted >= 1)
        assertTrue(clean.exifTagsStripped >= 1)
        assertFalse(clean.sanitizedText.contains("utm_source"))
        assertFalse(clean.sanitizedText.contains("fbclid"))
        assertFalse(clean.sanitizedText.contains("bob@example.com"))
        assertFalse(clean.sanitizedText.contains("37.7749"))

        val leaked = MainActivity.sanitizeInboundSendPayload(
            action = Intent.ACTION_SEND,
            mimeType = "text/plain; charset=utf-8",
            sharedText = "OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnopqrstuvwxyz1234"
        )
        requireNotNull(leaked)
        assertTrue("Secrets in ACTION_SEND must be hard-blocked", leaked.blocked)
        assertEquals("warning_double", leaked.hapticTrigger?.pattern)

        assertNull(
            MainActivity.sanitizeInboundSendPayload(
                action = Intent.ACTION_VIEW,
                mimeType = "text/plain",
                sharedText = "ignored"
            )
        )
        assertNull(
            MainActivity.sanitizeInboundSendPayload(
                action = Intent.ACTION_SEND,
                mimeType = "application/octet-stream",
                sharedText = "ignored"
            )
        )
    }

    @Test
    fun jepaFallbackSeekerPreflightAndMeshPairingUriHelpersWorkWithoutJniLoaded() {
        val jepa = SelfwareCoreJni.jepaSuggestNextStepsFallback(
            transcript = "Track daily focus",
            activeBundle = null,
            topK = 3
        )
        assertEquals(3, jepa.suggestions.size)
        assertEquals(0, jepa.generatedTokens)
        assertTrue(jepa.encoderLatencyUs >= 1L)
        val badge = formatJepaLatencyBadgeLabel(jepa)
        assertTrue(badge.startsWith("JEPA · ") && badge.endsWith("µs · 0 tok"))

        val unlimitedDrainerReport = SelfwareCoreJni.seekerTxPreflight(
            """{"instructions":[{"program_id":"TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA","instruction_kind":"Approve","amount":9223372036854775807}]}"""
        )
        assertEquals("block", unlimitedDrainerReport.verdict)
        assertTrue(unlimitedDrainerReport.requiresExplicitBlock)
        assertEquals("warning_double", unlimitedDrainerReport.hapticTrigger?.pattern)

        val excessiveApproveReport = SelfwareCoreJni.seekerTxPreflight(
            """{"instructions":[{"program_id":"TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA","instruction_kind":"Approve","amount":999999999999999}]}"""
        )
        assertEquals("warn", excessiveApproveReport.verdict)
        assertFalse(excessiveApproveReport.requiresExplicitBlock)
        assertEquals("warning_double", excessiveApproveReport.hapticTrigger?.pattern)

        // RFC 6238 TOTP-SHA256 vector at 1_234_567_890_000 ms for ASCII secret "12345678901234567890123456789012" -> "819424"
        val pkHex = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        val pkBytes = ByteArray(32) { i -> pkHex.substring(i * 2, i * 2 + 2).toInt(16).toByte() }
        val fpHex = java.security.MessageDigest.getInstance("SHA-256").digest(pkBytes)
            .joinToString("") { b -> String.format("%02x", b.toInt() and 0xff) }
        val secHex = "12345678901234567890123456789012".toByteArray(Charsets.US_ASCII)
            .joinToString("") { b -> String.format("%02x", b.toInt() and 0xff) }
        val uri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.42%3A7777&pk=$pkHex&sec=$secHex&fp=$fpHex"
        val parsed = SelfwareCoreJni.meshParsePairingUri(uri, 1_234_567_890_000L)
        assertTrue(parsed.fingerprintVerified)
        assertEquals("http://192.168.1.42:7777", parsed.endpoint)
        assertEquals("819424", parsed.totpCode)
        assertEquals("private_lan_compute", parsed.privacyTier)
    }

    // =========================================================================
    // P0 #1: Real X.509 Certificate Chain + OID 1.3.6.1.4.1.11129.2.1.17 + Security Level
    // =========================================================================

    @Test
    fun p0_1_x509KeyAttestationChainValidatesStrongBoxAndTeeAndRejectsSoftwareChallengeMismatchExpiredAndBrokenChain() {
        val deviceId = "android-selfware-pixel9pro"
        val challengeNonceHex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        val now = Date(1_730_000_000_000L)
        val notBefore = Date(now.time - 3_600_000L)
        val notAfter = Date(now.time + 86_400_000L)

        val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val intermediateKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
        val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
        val leafPub = leafKp.public as ECPublicKey
        val leafUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(leafPub)

        val transcript = StrongBoxKeystoreManager.buildCanonicalHardwareAttestationTranscript(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        val expectedChallengeSha = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        val enrollmentSigHex = TestAndroidKeyAttestationChainBuilder.signTranscriptHex(leafKp.private, transcript)
        val pinnedTestRootSpkiSha256 = java.security.MessageDigest.getInstance("SHA-256")
            .digest(rootKp.public.encoded)
            .joinToString("") { "%02x".format(it) }
        val pinnedTestRoots = setOf(pinnedTestRootSpkiSha256)

        // 1. Valid 3-cert StrongBox (securityLevel = 2) chain + enrollment signature succeeds when root SPKI is pinned,
        //    AND fails closed under default production OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX!
        val strongBoxChainHex = TestAndroidKeyAttestationChainBuilder.buildThreeCertChainDerHex(
            leafKp = leafKp,
            intermediateKp = intermediateKp,
            rootKp = rootKp,
            attestationChallenge = expectedChallengeSha,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            notBefore = notBefore,
            notAfter = notAfter
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = strongBoxChainHex,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                requireEnrollmentSignature = true,
                validationTime = now
            )
        }
        val verifiedSb = StrongBoxKeystoreManager.validateHexDerCertificateChain(
            x509ChainDerHex = strongBoxChainHex,
            expectedEnrolledP256UncompressedHex = leafUncompressedHex,
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex,
            biometricEnrollmentSignatureHex = enrollmentSigHex,
            requireEnrollmentSignature = true,
            trustedRootSpkiSha256Hex = pinnedTestRoots,
            validationTime = now
        )
        assertEquals(StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1, verifiedSb.attestationFormat)
        assertEquals(StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX, verifiedSb.attestationSecurityLevel)
        assertEquals(StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX, verifiedSb.provenance)
        assertEquals(3, verifiedSb.x509ChainDerHex.size)

        val envelope = AndroidKeyAttestationEnvelope(
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex,
            attestationChallengeSha256Hex = verifiedSb.attestationChallengeSha256Hex,
            x509ChainDerHex = strongBoxChainHex,
            biometricEnrollmentSignatureHex = enrollmentSigHex,
            biometricPublicKeyUncompressedHex = leafUncompressedHex,
            attestationSecurityLevel = verifiedSb.attestationSecurityLevel,
            keyProvenance = verifiedSb.provenance.wireValue
        )
        assertThrows(SecurityException::class.java) {
            envelope.validateLocally(now)
        }
        assertEquals(
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
            envelope.validateLocally(now, trustedRootSpkiSha256Hex = pinnedTestRoots).provenance
        )

        // 2. Valid 2-cert TrustedEnvironment (securityLevel = 1) chain succeeds when root SPKI is pinned!
        val teeChainHex = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = expectedChallengeSha,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT,
            notBefore = notBefore,
            notAfter = notAfter
        )
        val verifiedTee = StrongBoxKeystoreManager.validateHexDerCertificateChain(
            x509ChainDerHex = teeChainHex,
            expectedEnrolledP256UncompressedHex = leafUncompressedHex,
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex,
            biometricEnrollmentSignatureHex = enrollmentSigHex,
            requireEnrollmentSignature = true,
            trustedRootSpkiSha256Hex = pinnedTestRoots,
            validationTime = now
        )
        assertEquals(StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE, verifiedTee.provenance)

        // 3. Software (securityLevel = 0) MUST fail closed even with pinned root!
        val softwareChainHex = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
            leafKp = leafKp,
            rootKp = rootKp,
            attestationChallenge = expectedChallengeSha,
            attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_SOFTWARE,
            keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_SOFTWARE,
            notBefore = notBefore,
            notAfter = notAfter
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = softwareChainHex,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                trustedRootSpkiSha256Hex = pinnedTestRoots,
                validationTime = now
            )
        }

        // 4. Mismatched attestationChallenge MUST fail closed!
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = strongBoxChainHex,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = "f".repeat(64),
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                trustedRootSpkiSha256Hex = pinnedTestRoots,
                validationTime = now
            )
        }

        // 5. Expired X.509 certificate MUST fail closed!
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = strongBoxChainHex,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                trustedRootSpkiSha256Hex = pinnedTestRoots,
                validationTime = Date(notAfter.time + 10_000L)
            )
        }

        // 6. Broken signature chain (cert[0] not signed by cert[1]) & chain.size < 2 MUST fail closed!
        val rogueRootKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val brokenChainHex = listOf(
            strongBoxChainHex[0],
            TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
                leafKp = leafKp,
                rootKp = rogueRootKp,
                attestationChallenge = expectedChallengeSha,
                attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
                keyMintSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
                notBefore = notBefore,
                notAfter = notAfter
            )[1]
        )
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = brokenChainHex,
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                validationTime = now
            )
        }
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = listOf(strongBoxChainHex.first()),
                expectedEnrolledP256UncompressedHex = leafUncompressedHex,
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                validationTime = now
            )
        }

        // 7. Leaf public key mismatch against enrolled P-256 key MUST fail closed!
        val otherPub = rogueRootKp.public as ECPublicKey
        assertThrows(SecurityException::class.java) {
            StrongBoxKeystoreManager.validateHexDerCertificateChain(
                x509ChainDerHex = strongBoxChainHex,
                expectedEnrolledP256UncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(otherPub),
                deviceId = deviceId,
                challengeNonceHex = challengeNonceHex,
                biometricEnrollmentSignatureHex = enrollmentSigHex,
                validationTime = now
            )
        }
    }

    // =========================================================================
    // P0 #2: Complete MeshDecideAckEnvelope.verifyForCommit (toctouVerified + Expiry)
    // =========================================================================

    @Test
    fun p0_2_meshDecideAckEnvelopeRejectsToctouFalseExpiredCardExpiredAckClockSkewAndBareReceiptString() = runBlocking {
        val nowMs = 1_730_000_100_000L
        val toolName = "file_edit"
        val diff = "@@ -1 +1 @@\n-old\n+new"
        val payloadSha = SovereignLanChannelValidator.computeApprovalPayloadSha256(toolName, diff)
        val liveCard = MobilePendingApproval(
            approvalId = "appr_toctou_gate_01",
            toolName = toolName,
            riskLabel = "[filesystem]",
            summary = "Verify TOCTOU gate",
            diffOrPreview = diff,
            payloadSha256 = payloadSha,
            serverNonce = "nonce_1234567890abcdef",
            biometricChallengeNonce = "nonce_1234567890abcdef",
            createdAtMs = nowMs - 10_000L,
            expiresAtMs = nowMs + 120_000L,
            isLocalPreview = false
        )

        // 1. toctouVerified == false MUST be rejected keeping approval pending with explicit BLOCKED error banner!
        val unverifiedAck = MeshDecideAckEnvelope(
            status = "decided",
            approvalId = liveCard.approvalId,
            decision = "once",
            permissionAnswer = "once",
            payloadSha256 = payloadSha,
            toctouVerified = false,
            biometricKeySignatureValid = true,
            hardwareAttestationVerified = true,
            biometricVerified = true,
            cloudBytesSent = 0L,
            decidedAtUnixMs = nowMs,
            expiresAtUnixMs = nowMs + 60_000L
        )
        assertThrows(IllegalStateException::class.java) {
            unverifiedAck.verifyForCommit(
                expectedApprovalId = liveCard.approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "once",
                approvalExpiresAtUnixMs = liveCard.expiresAtUnixMs,
                nowUnixMs = nowMs
            )
        }

        val coordinator = ControlPlaneCoordinator(
            initialPreviewSandboxMode = false,
            initialLiveApprovals = listOf(liveCard)
        )
        val committedFalseToctou = coordinator.decideApproval(
            approval = liveCard,
            decision = "once",
            nowUnixMs = nowMs,
            onDecideLiveApproval = { _, _ ->
                TransactionalDecisionOutcome(
                    committed = true,
                    keepPending = false,
                    approvalId = liveCard.approvalId,
                    decision = "once",
                    serverAck = unverifiedAck
                )
            }
        )
        assertFalse("toctouVerified == false must fail closed", committedFalseToctou)
        assertEquals("Approval card must stay pending", 1, coordinator.displayedApprovals.size)
        assertTrue(
            "Explicit BLOCKED error banner required",
            coordinator.displayedErrorNote.orEmpty().contains("BLOCKED:") &&
                coordinator.displayedErrorNote.orEmpty().contains("toctou_verified == false")
        )

        // 2. Expired approval card (expiresAtUnixMs <= nowUnixMs) MUST fail closed!
        val expiredCard = liveCard.copy(approvalId = "appr_expired_01", expiresAtMs = nowMs)
        val expiredCoordinator = ControlPlaneCoordinator(
            initialPreviewSandboxMode = false,
            initialLiveApprovals = listOf(expiredCard)
        )
        var networkCalledForExpired = false
        val expiredCommitted = expiredCoordinator.decideApproval(
            approval = expiredCard,
            decision = "once",
            nowUnixMs = nowMs,
            onDecideLiveApproval = { _, _ ->
                networkCalledForExpired = true
                error("Expired card must be rejected before remote submission")
            }
        )
        assertFalse(expiredCommitted)
        assertFalse(networkCalledForExpired)
        assertEquals(1, expiredCoordinator.displayedApprovals.size)
        assertTrue(expiredCoordinator.displayedErrorNote.orEmpty().contains("expired"))

        // 2b. Single-use approval replay MUST be refused fail-closed before invoking network callback!
        val replayCard = liveCard.copy(
            approvalId = "appr_single_use_replay_01",
            serverNonce = "nonce_single_use_0123456789ab",
            biometricChallengeNonce = "nonce_single_use_0123456789ab"
        )
        val validSingleUseAck = unverifiedAck.copy(
            approvalId = replayCard.approvalId,
            toctouVerified = true,
            toctouMode = "workspace_files",
            workspaceToctouVerified = true,
            closureToctouVerified = false
        )
        val replayCoordinator = ControlPlaneCoordinator(
            initialPreviewSandboxMode = false,
            initialLiveApprovals = listOf(replayCard)
        )
        var remoteDispatchCalls = 0
        val firstCommit = replayCoordinator.decideApproval(
            approval = replayCard,
            decision = "once",
            nowUnixMs = nowMs,
            onDecideLiveApproval = { _, _ ->
                remoteDispatchCalls += 1
                TransactionalDecisionOutcome(
                    committed = true,
                    keepPending = false,
                    approvalId = replayCard.approvalId,
                    decision = "once",
                    serverAck = validSingleUseAck
                )
            }
        )
        assertTrue("First valid live approval must commit once", firstCommit)
        assertEquals(1, remoteDispatchCalls)
        assertTrue(replayCoordinator.isApprovalConsumed(replayCard.approvalId, replayCard.effectiveNonce))
        // Re-injecting the consumed approval via snapshot MUST NOT resurrect it in the live queue!
        replayCoordinator.updateLiveSnapshot(approvals = listOf(replayCard))
        assertTrue("Consumed approval must not re-enter displayedApprovals", replayCoordinator.displayedApprovals.isEmpty())
        // Direct replay call MUST refuse fail-closed with ZERO second network dispatch!
        val replayedCommit = replayCoordinator.decideApproval(
            approval = replayCard,
            decision = "once",
            nowUnixMs = nowMs,
            onDecideLiveApproval = { _, _ ->
                remoteDispatchCalls += 1
                error("Reused approval must be blocked before remote dispatch")
            }
        )
        assertFalse("Reused approval MUST be refused fail-closed", replayedCommit)
        assertEquals("Reused approval must not invoke remote dispatch", 1, remoteDispatchCalls)
        assertTrue(
            replayCoordinator.displayedErrorNote.orEmpty().contains("already consumed", ignoreCase = true)
        )

        // 3. Dishonest workspaceToctouVerified=false, expired desktop ack & out-of-window decidedAtUnixMs skew MUST fail closed!
        assertThrows(SecurityException::class.java) {
            unverifiedAck.copy(toctouVerified = true, workspaceToctouVerified = false).verifyForCommit(
                expectedApprovalId = liveCard.approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "once",
                approvalExpiresAtUnixMs = liveCard.expiresAtUnixMs,
                nowUnixMs = nowMs
            )
        }
        val validBaseAck = unverifiedAck.copy(
            toctouVerified = true,
            toctouMode = "workspace_files",
            workspaceToctouVerified = true,
            closureToctouVerified = false
        )
        assertThrows(IllegalStateException::class.java) {
            validBaseAck.copy(expiresAtUnixMs = nowMs).verifyForCommit(
                expectedApprovalId = liveCard.approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "once",
                approvalExpiresAtUnixMs = liveCard.expiresAtUnixMs,
                nowUnixMs = nowMs
            )
        }
        assertThrows(IllegalStateException::class.java) {
            validBaseAck.copy(decidedAtUnixMs = nowMs - 600_000L).verifyForCommit(
                expectedApprovalId = liveCard.approvalId,
                expectedPayloadSha256 = payloadSha,
                requestedDecision = "once",
                approvalExpiresAtUnixMs = liveCard.expiresAtUnixMs,
                nowUnixMs = nowMs
            )
        }

        // 4. Bare legacy receipt JSON without verified MeshDecideAckEnvelope MUST fail closed in RemoteApprovalTransactionCoordinator!
        val signerKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val txPolicy = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)
        val txCoord = RemoteApprovalTransactionCoordinator(
            initialPreviewApprovals = emptyList(),
            initialLiveApprovals = listOf(liveCard),
            policyController = txPolicy
        )
        val ecdsa = Signature.getInstance("SHA256withECDSA").apply {
            initSign(signerKp.private)
            val msg = "selfware-approval-v1\n${liveCard.approvalId}\nonce\n${liveCard.effectiveNonce}\n${liveCard.payloadSha256.lowercase(Locale.US)}"
            update(msg.toByteArray(StandardCharsets.UTF_8))
        }
        val assertion = design.selfware.substrate.bridge.HardwareApprovalAssertion(
            signatureBase64 = Base64.getEncoder().encodeToString(ecdsa.sign()),
            publicKeyBase64 = Base64.getEncoder().encodeToString(signerKp.public.encoded),
            nonce = liveCard.effectiveNonce,
            payloadSha256 = liveCard.payloadSha256,
            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
            approvalId = liveCard.approvalId,
            decision = "once",
            timestampMs = nowMs
        )
        val bareReceiptOutcome = txCoord.executeDecision(
            approval = liveCard,
            decision = "once",
            airGapHardLock = false,
            nowUnixMs = nowMs,
            onSignHardwareApproval = { _, _ -> assertion },
            onSubmitRemoteDecision = { _, _, _, _ ->
                VerifiedLanHttpResponse(
                    statusCode = 200,
                    bodyUtf8 = """{"ok":true,"receipt":"legacy-unverified-string"}""",
                    bodySha256 = "a".repeat(64),
                    transcriptMacHex = "b".repeat(64),
                    pinnedIpLiteral = "192.168.1.10"
                )
            }
        )
        assertTrue("Bare receipt string must fail closed", bareReceiptOutcome is ApprovalTransactionOutcome.BlockedFailClosed)
        assertEquals(1, txCoord.livePendingApprovals.size)

        // 5. Verified MeshDecideAckEnvelope with toctouVerified == true commits cleanly!
        val committedOk = coordinator.decideApproval(
            approval = liveCard,
            decision = "once",
            nowUnixMs = nowMs,
            onDecideLiveApproval = { _, _ ->
                TransactionalDecisionOutcome(
                    committed = true,
                    keepPending = false,
                    approvalId = liveCard.approvalId,
                    decision = "once",
                    serverAck = validBaseAck
                )
            }
        )
        assertTrue(committedOk)
        assertTrue(coordinator.displayedApprovals.isEmpty())
    }

    // =========================================================================
    // P0 #3 & P1 #5: Validated Per-Hop Hugging Face Redirects, Global Unicast DNS, Size Ceiling & TLS SNI
    // =========================================================================

    @Test
    fun p0_3_validatedHuggingFaceRedirectLoopAllows3HttpsHopsStripsAuthEnforcesGlobalUnicastAndExpectedSizeAndBlocksSsrf() = runBlocking {
        val modelBytes = "GGUF-v3-verified-sovereign-model-payload-bytes-0123456789".toByteArray(StandardCharsets.UTF_8)
        val modelSha = MeshWireValidator.sha256Hex(modelBytes)
        val baseEntry = AndroidModelCatalogEntry(
            id = "hf-redirect-test",
            displayName = "HF Redirect Test",
            filename = "hf-redirect-test.gguf",
            role = "Router",
            quantization = "Q4_K_M",
            approxSizeBytes = modelBytes.size.toLong(),
            minRamGiB = 4,
            expectedSha256 = modelSha,
            downloadUrl = "https://huggingface.co/selfware/test/resolve/main/hf-redirect-test.gguf",
            expectedSizeBytes = modelBytes.size.toLong()
        )
        val globalUnicastResolver: (String) -> Array<InetAddress> = { host ->
            when (host.lowercase(Locale.US)) {
                "huggingface.co" -> arrayOf(InetAddress.getByAddress(byteArrayOf(18, 67, 10, 25)))
                "cdn-lfs.hf.co" -> arrayOf(InetAddress.getByAddress(byteArrayOf(18, 67, 10, 26)))
                "cas-bridge.xethub.hf.co" -> arrayOf(InetAddress.getByAddress(byteArrayOf(18, 67, 10, 27)))
                "xethub.huggingface.co" -> arrayOf(
                    InetAddress.getByAddress(
                        byteArrayOf(0x26, 0x00, 0x90.toByte(), 0x00, 0x24, 0xeb.toByte(), 0xdc.toByte(), 0x00, 0, 0, 0, 0, 0, 0, 0, 1)
                    )
                )
                else -> error("Unexpected DNS lookup for $host")
            }
        }

        // 1. Valid 3-hop HTTPS redirect chain strips Authorization/Cookie across host transitions & verifies relocated SHA-256!
        val dir1 = Files.createTempDirectory("sw_hf_3hop_ok").toFile()
        try {
            val policy = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)
            val observedHeadersByHost = LinkedHashMap<String, Map<String, String>>()
            val observedFollowRedirects = mutableListOf<Boolean>()

            val hopFactory: (URL) -> HttpURLConnection = { url ->
                when (url.host) {
                    "huggingface.co" -> TestRedirectHttpConnection(
                        url = url,
                        code = 302,
                        location = "https://cdn-lfs.hf.co/repos/12/34/blob",
                        onInspect = { follow, hdrs ->
                            observedFollowRedirects += follow
                            observedHeadersByHost[url.host] = hdrs
                        }
                    )
                    "cdn-lfs.hf.co" -> TestRedirectHttpConnection(
                        url = url,
                        code = 307,
                        location = "https://cas-bridge.xethub.hf.co/xet/cas/5678",
                        onInspect = { follow, hdrs ->
                            observedFollowRedirects += follow
                            observedHeadersByHost[url.host] = hdrs
                        }
                    )
                    "cas-bridge.xethub.hf.co" -> TestRedirectHttpConnection(
                        url = url,
                        code = 308,
                        location = "https://xethub.huggingface.co/final/hf-redirect-test.gguf",
                        onInspect = { follow, hdrs ->
                            observedFollowRedirects += follow
                            observedHeadersByHost[url.host] = hdrs
                        }
                    )
                    "xethub.huggingface.co" -> TestRedirectHttpConnection(
                        url = url,
                        code = 200,
                        body = modelBytes,
                        contentLength = modelBytes.size.toLong(),
                        onInspect = { follow, hdrs ->
                            observedFollowRedirects += follow
                            observedHeadersByHost[url.host] = hdrs
                        }
                    )
                    else -> error("Unexpected host ${url.host}")
                }
            }

            val states = Collections.synchronizedList(mutableListOf<ModelDownloadState>())
            downloadResumableSha256(
                entry = baseEntry,
                modelsDir = dir1,
                policyController = policy,
                connectionFactory = hopFactory,
                dnsResolver = globalUnicastResolver,
                requestHeaders = mapOf(
                    "Authorization" to "Bearer hf_secret_token",
                    "Cookie" to "hf_session=secret",
                    "X-Custom-Trace" to "keep-me"
                ),
                onState = { states.add(it) }
            )
            assertEquals(ModelDownloadState.Installed(modelSha, true), states.last())
            assertTrue("instanceFollowRedirects must be false on every hop", observedFollowRedirects.all { !it })
            assertEquals("Bearer hf_secret_token", observedHeadersByHost["huggingface.co"]?.get("Authorization"))
            assertNull("Authorization must be stripped on cross-host redirect", observedHeadersByHost["cdn-lfs.hf.co"]?.get("Authorization"))
            assertNull("Cookie must be stripped on cross-host redirect", observedHeadersByHost["cas-bridge.xethub.hf.co"]?.get("Cookie"))
            assertEquals("keep-me", observedHeadersByHost["xethub.huggingface.co"]?.get("X-Custom-Trace"))
            assertEquals(modelBytes.size.toLong(), File(dir1, baseEntry.filename).length())
        } finally {
            dir1.deleteRecursively()
        }

        // 2. Exceeding maxHops = 3 (4th redirect), HTTP downgrade, and non-HF SSRF host MUST all fail closed!
        val dir2 = Files.createTempDirectory("sw_hf_ssrf_block").toFile()
        try {
            val policy = AirGapTransferPolicyController(initialHardLocked = false, initialDownloadWindowUnlocked = true)

            // 4th redirect hop blocked
            val states4Hops = mutableListOf<ModelDownloadState>()
            downloadResumableSha256(
                entry = baseEntry,
                modelsDir = dir2,
                policyController = policy,
                dnsResolver = globalUnicastResolver,
                connectionFactory = { url ->
                    TestRedirectHttpConnection(url = url, code = 302, location = "https://cas-bridge.xethub.hf.co/loop")
                },
                onState = { states4Hops.add(it) }
            )
            assertTrue(states4Hops.last() is ModelDownloadState.Failed)

            // HTTP downgrade blocked
            val statesHttpDowngrade = mutableListOf<ModelDownloadState>()
            downloadResumableSha256(
                entry = baseEntry,
                modelsDir = dir2,
                policyController = policy,
                dnsResolver = globalUnicastResolver,
                connectionFactory = { url ->
                    TestRedirectHttpConnection(url = url, code = 302, location = "http://cas-bridge.xethub.hf.co/model.gguf")
                },
                onState = { statesHttpDowngrade.add(it) }
            )
            assertTrue(statesHttpDowngrade.last() is ModelDownloadState.Failed)

            // Non-HF SSRF host blocked
            val statesEvilHost = mutableListOf<ModelDownloadState>()
            downloadResumableSha256(
                entry = baseEntry,
                modelsDir = dir2,
                policyController = policy,
                dnsResolver = globalUnicastResolver,
                connectionFactory = { url ->
                    TestRedirectHttpConnection(url = url, code = 302, location = "https://evil.attacker.invalid/model.gguf")
                },
                onState = { statesEvilHost.add(it) }
            )
            assertTrue(statesEvilHost.last() is ModelDownloadState.Failed)

            // DNS rebind to non-global-unicast IPs (loopback, RFC-1918, IMDS 169.254.169.254, CGNAT 100.64.0.1, ULA fd00:ec2::254) blocked!
            val forbiddenIps = listOf(
                InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1)),
                InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 1, 10)),
                InetAddress.getByAddress(byteArrayOf(169.toByte(), 254.toByte(), 169.toByte(), 254.toByte())),
                InetAddress.getByAddress(byteArrayOf(100, 64, 0, 1)),
                InetAddress.getByName("[fd00:ec2::254]")
            )
            for (badAddr in forbiddenIps) {
                assertFalse("Address $badAddr must NOT be classified global unicast", AirGapNetworkController.isGlobalUnicastWanAddress(badAddr))
                val statesRebind = mutableListOf<ModelDownloadState>()
                downloadResumableSha256(
                    entry = baseEntry,
                    modelsDir = dir2,
                    policyController = policy,
                    dnsResolver = { _ -> arrayOf(badAddr) },
                    connectionFactory = { url ->
                        TestRedirectHttpConnection(url = url, code = 200, body = modelBytes)
                    },
                    onState = { statesRebind.add(it) }
                )
                assertTrue("DNS rebind to $badAddr must fail closed", statesRebind.last() is ModelDownloadState.Failed)
            }

            // Oversized stream (> expectedSizeBytes) aborts immediately and deletes .part!
            val oversizedBytes = modelBytes + ByteArray(32) { 0x7F }
            val statesOversize = mutableListOf<ModelDownloadState>()
            downloadResumableSha256(
                entry = baseEntry,
                modelsDir = dir2,
                policyController = policy,
                dnsResolver = globalUnicastResolver,
                connectionFactory = { url ->
                    TestRedirectHttpConnection(url = url, code = 200, body = oversizedBytes, contentLength = -1L)
                },
                onState = { statesOversize.add(it) }
            )
            assertTrue("Oversized stream must fail closed", statesOversize.last() is ModelDownloadState.Failed)
            assertFalse(".part file must be deleted on expectedSizeBytes overflow", File(dir2, "${baseEntry.filename}.part").exists())
            assertFalse("Destination file must never exist on overflow", File(dir2, baseEntry.filename).exists())
        } finally {
            dir2.deleteRecursively()
        }

        // 3. HTTPS mesh URL pinning NEVER replaces hostname in URL with a raw IP literal (preserving TLS SNI & HostnameVerifier)!
        val httpsNet = AirGapNetworkController(
            initiallyHardLocked = false,
            dnsResolver = { host ->
                assertEquals("mac-studio.local", host)
                arrayOf(InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 50, 12)))
            }
        )
        val pinnedHttps = httpsNet.resolveAndPinMeshUrl("https://mac-studio.local:8443/api/mesh/pair")
        assertEquals("mac-studio.local", pinnedHttps.pinnedUrl.host)
        assertEquals("192.168.50.12", pinnedHttps.resolvedIp)
        val pinnedLanHttps = SovereignLanChannelValidator.resolveAndPinEndpoint(
            "https://mac-studio.local:8443/api/mesh/approvals",
            dnsResolver = { arrayOf(InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 50, 12))) }
        )
        assertEquals("https://mac-studio.local:8443/api/mesh/approvals", pinnedLanHttps.pinnedUrl)
    }

    // =========================================================================
    // P1 #5: QR-Pinned Session Requirement & Single-Source Byte Accounting
    // =========================================================================

    @Test
    fun p1_5_qrPinnedSessionRequiredAndSingleSourceByteAccountingNeverDoubleCounts() = runBlocking {
        val outcomes = Collections.synchronizedList(mutableListOf<NetworkSocketOutcome>())
        val fakeBridge = object : MeshCoreBridge {
            override fun pairLanNode(
                pairingUri: String,
                deviceId: String,
                deviceName: String,
                platform: String,
                timestampMs: Long,
                biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
            ): MeshPairHandshakeBundle = error("Must not be called for unpinned URI")

            override fun signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: Long): MeshSignedPollHeaders =
                MeshSignedPollHeaders(deviceId, timestampMs, "a".repeat(128))

            override fun decideRemoteApproval(
                approvalId: String,
                payloadSha256: String,
                decision: String,
                biometricModality: String,
                deviceId: String,
                endpoint: String?,
                timestampMs: Long,
                biometricChallengeNonce: String?,
                keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
                p256PublicKeyX963Hex: String?,
                p256PublicKeyDerHex: String?,
                p256SignatureDerHex: String?,
                attestationChainDerBase64: List<String>,
                ed25519BiometricPubkeyHex: String?,
                ed25519AssertionSigHex: String?
            ): MeshApprovalDecisionBundle = error("Must not be called without QR-pinned session")

            override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? {
                outcomes += outcome
                return null
            }

            override fun cancelOperation(operationId: Long): Int = 0
        }

        // Zero construction-time LAN byte increments!
        val net = AirGapNetworkController(
            initiallyHardLocked = false,
            dnsResolver = { arrayOf(InetAddress.getByAddress(byteArrayOf(192.toByte(), 168.toByte(), 1, 55))) },
            connectionOpener = { url ->
                TestRedirectHttpConnection(
                    url = url,
                    code = 200,
                    body = """{"approvals":[],"count":0,"cloud_bytes_sent":0}""".toByteArray(StandardCharsets.UTF_8)
                )
            }
        ).also { it.bindCoreBridge(fakeBridge) }
        assertEquals(0L, net.telemetrySnapshot.lanTxBytes)
        assertEquals(0L, net.telemetrySnapshot.lanRxBytes)
        assertTrue(outcomes.isEmpty())

        val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val bioProvider = object : MeshBiometricHardwareProvider {
            override suspend fun enrollOrLoadHardwareBiometricKey(deviceId: String, attestationChallenge: ByteArray) =
                TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(leafKp, deviceId, "1".repeat(64))

            override suspend fun signApprovalAssertion(
                transcriptUtf8: String,
                approvalId: String,
                toolName: String,
                decision: String
            ): HardwareBiometricSignedAssertion? = null
        }
        val meshClient = DeviceMeshHubClient(fakeBridge, net, bioProvider)

        // 1. Bare unpinned HTTP endpoint without QR-pinned pk=<64-hex> MUST be refused!
        assertTrue(
            runCatching {
                meshClient.pairWithDesktop("http://192.168.1.55:8844", "android-selfware-dev")
            }.isFailure
        )
        // 2. Desktop pairing ack without staged QR-pinned pending session MUST be refused!
        val dummyHandshake = MeshPairHandshakeBundle(
            endpoint = "http://192.168.1.55:8844",
            pairUrl = "http://192.168.1.55:8844/api/mesh/pair",
            desktopPublicKeyHex = "c".repeat(64),
            desktopFingerprintHex = "d".repeat(64),
            deviceId = "android-selfware-dev",
            devicePublicKeyHex = "a".repeat(64),
            deviceFingerprintHex = "b".repeat(64),
            totpCode = "123456",
            timestampMs = 1_730_000_000_000L,
            requestBodyJson = "{}"
        )
        assertThrows(IllegalStateException::class.java) {
            meshClient.verifyDesktopPairingAck("""{"status":"paired"}""", dummyHandshake)
        }
        // 3. Polling and approval decisions without active QR-pinned paired session MUST be refused!
        assertTrue(runCatching { meshClient.pollPendingApprovals() }.isFailure)
        val unpinnedDecision = meshClient.submitTransactionalDecision(
            card = MeshRemoteApprovalCard(
                approvalId = "appr_qr_01",
                toolName = "shell_exec",
                riskLabel = "[exec]",
                summary = "Run cargo test",
                diffOrPreview = "cargo test --lib",
                payloadSha256 = "f".repeat(64),
                biometricChallengeNonce = "nonce_1234567890abcdef",
                createdAtMs = 1_730_000_000_000L,
                expiresAtMs = 1_730_000_300_000L
            ),
            decision = "once"
        )
        assertFalse(unpinnedDecision.committed)
        assertTrue(unpinnedDecision.keepPending)

        // 4. Single HTTP socket request emits outcome strictly ONCE with tx_accounting_basis = "estimated_headers_measured_body"
        val resp = net.performMeshRequest(
            url = "http://192.168.1.55:8844/api/mesh/approvals",
            method = "GET",
            headers = mapOf("X-Test" to "1"),
            purpose = "mesh_poll_approvals"
        )
        assertEquals(200, resp.statusCode)
        assertEquals(1, outcomes.size)
        val recorded = outcomes.single()
        assertEquals(
            NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
            recorded.txAccountingBasis
        )
        assertTrue(JSONObject(recorded.toJsonString()).getString("tx_accounting_basis") == "estimated_headers_measured_body")
        assertEquals(recorded.txBytes, net.telemetrySnapshot.lanTxBytes)

        // 5. PrivacyLedgerScreen authoritative LAN byte accounting NEVER double-sums native + controller totals!
        val rustLedgerAfterForwarding = sampleLedger(
            cloudBytesSent = 0L,
            lanBytesSent = recorded.txBytes,
            airGapLocked = false
        )
        val resolvedAccounting = resolveAuthoritativeLanByteAccounting(
            ledger = rustLedgerAfterForwarding,
            ledgerMeasured = true,
            socketTelemetry = AirGapSocketTelemetry(
                lanTxBytes = recorded.txBytes,
                lanRxBytes = recorded.rxBytes,
                hardLocked = false
            ),
            hasCoreBridgeBound = true
        )
        assertEquals(
            "Must NOT add native ledger.lanBytesSent and controller socketTelemetry.lanTxBytes a second time!",
            recorded.txBytes,
            resolvedAccounting.lanTxBytes
        )
        assertEquals(
            NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
            resolvedAccounting.txAccountingBasis
        )
    }

    // =========================================================================
    // P1/P2 #8: Transactional Rollback, appId Guard, TTS Generation Fencing & 30s Sensor Freshness
    // =========================================================================

    @Test
    fun p1_8_transactionalRollbackAppIdValidationTtsUtteranceGenerationFencingAnd30sCameraGnssFreshness() = runBlocking {
        // 1. Transactional privacy/pairing rollback restores prior committed runtime + UI state on failure!
        val initialSnapshot = MainActivity.Companion.PrivacyPairingCommittedState(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            pairedLanEndpoint = null
        )
        var committedUi = initialSnapshot
        var runtimeRolledBackTo: MainActivity.Companion.PrivacyPairingCommittedState? = null

        val failedTx = MainActivity.executeTransactionalPrivacyOrPairingTransition<Unit>(
            snapshot = initialSnapshot,
            applyAttempt = {
                committedUi = initialSnapshot.copy(
                    privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING,
                    airGapHardLock = false,
                    sovereignLanPairingEnabled = true
                )
                throw IllegalStateException("Desktop pairing handshake failed")
            },
            rollbackToSnapshot = { prior -> runtimeRolledBackTo = prior },
            commitUiState = { state -> committedUi = state }
        )
        assertTrue(failedTx.isFailure)
        assertEquals(initialSnapshot, runtimeRolledBackTo)
        assertEquals("UI state must roll back cleanly to air-gapped snapshot", initialSnapshot, committedUi)

        // 2. MainActivity result.ok & appId regex/match guard rejects false ok, traversal, and mismatched appId!
        assertTrue(MainActivity.isValidMicroAppId("habit_tracker_v2"))
        assertFalse(MainActivity.isValidMicroAppId(""))
        assertFalse(MainActivity.isValidMicroAppId("../escape"))
        assertFalse(MainActivity.isValidMicroAppId("bad id with spaces"))

        val validRendered = RenderedAppState(appId = "focus_app", version = 1, accentHex = "#00FFAA")
        assertFalse(
            MainActivity.canCommitActionDispatchMutation(
                requestedAppId = "focus_app",
                activeAppId = "focus_app",
                result = ActionDispatchResult(ok = false, appId = "focus_app", actionId = "tap", renderedState = validRendered)
            )
        )
        assertFalse(
            MainActivity.canCommitActionDispatchMutation(
                requestedAppId = "focus_app",
                activeAppId = "focus_app",
                result = ActionDispatchResult(ok = true, appId = "other_app", actionId = "tap", renderedState = validRendered)
            )
        )
        assertTrue(
            MainActivity.canCommitActionDispatchMutation(
                requestedAppId = "focus_app",
                activeAppId = "focus_app",
                result = ActionDispatchResult(ok = true, appId = "focus_app", actionId = "tap", renderedState = validRendered)
            )
        )
        assertFalse(
            MainActivity.canCommitVoiceCommandStateMutation(
                VoiceCommandResult(
                    ok = false,
                    inferenceMode = InferenceMode.OFFLINE_DETERMINISTIC,
                    toolName = "build_app",
                    spokenReply = "Failed",
                    activeAppId = "focus_app"
                )
            )
        )
        assertFalse(
            MainActivity.canCommitVoiceCommandStateMutation(
                VoiceCommandResult(
                    ok = true,
                    inferenceMode = InferenceMode.OFFLINE_DETERMINISTIC,
                    toolName = "build_app",
                    spokenReply = "Done",
                    activeAppId = "../traversal"
                )
            )
        )

        // 3. Monotonic AtomicLong TTS utterance generation fencing ignores stale onDone/onError/onStop callbacks!
        val voiceGuide = VoiceGuideManager.createForTesting { }
        try {
            val (gen1, gen1Ids) = voiceGuide.stageGeneratedUtteranceForTesting("First older reply")
            val (gen2, gen2Ids) = voiceGuide.stageGeneratedUtteranceForTesting("Second newer reply")
            assertTrue(gen2 > gen1)
            assertEquals(VoiceGuideState.Speaking("Second newer reply"), voiceGuide.state.value)

            // Stale callbacks from gen1 (and null utteranceId) MUST NOT clobber gen2 Speaking state!
            voiceGuide.handleUtteranceDone(gen1Ids.last())
            assertEquals(VoiceGuideState.Speaking("Second newer reply"), voiceGuide.state.value)
            voiceGuide.handleUtteranceError(gen1Ids.first(), errorCode = -1)
            assertEquals(VoiceGuideState.Speaking("Second newer reply"), voiceGuide.state.value)
            voiceGuide.handleUtteranceStop(gen1Ids.last(), interrupted = true)
            assertEquals(VoiceGuideState.Speaking("Second newer reply"), voiceGuide.state.value)
            voiceGuide.handleUtteranceDone(null)
            assertEquals(VoiceGuideState.Speaking("Second newer reply"), voiceGuide.state.value)

            // Current generation's intermediate clause keeps Speaking active; final clause transitions to Idle!
            voiceGuide.handleUtteranceDone(gen2Ids.first())
            assertEquals(VoiceGuideState.Speaking("Second newer reply"), voiceGuide.state.value)
            voiceGuide.handleUtteranceDone(gen2Ids.last())
            assertEquals(VoiceGuideState.Idle, voiceGuide.state.value)
        } finally {
            voiceGuide.shutdown()
        }

        // 4. Camera ImageProxy.imageInfo.timestamp & GNSS Location.elapsedRealtimeNanos 30s freshness!
        val nowElapsedNs = 100_000_000_000L // 100s since boot
        val freshFrameProxy = object : AndroidPeripheralBridge.CameraImageProxyTimestampView {
            override val imageInfo = object : AndroidPeripheralBridge.CameraImageInfoTimestampView {
                override val timestamp: Long = nowElapsedNs - 12_000_000_000L // 12s old <= 30s
            }
        }
        val staleFrameProxy = object {
            // Reflective ImageProxy duck-typed shape: getImageInfo().getTimestamp()
            @Suppress("unused")
            fun getImageInfo(): Any = object {
                @Suppress("unused")
                fun getTimestamp(): Long = nowElapsedNs - 30_000_000_001L // 30s + 1ns -> STALE!
            }
        }
        assertTrue(AndroidPeripheralBridge.validateCameraFrameFreshness(freshFrameProxy, nowElapsedNs).fresh)
        val staleCamVerdict = AndroidPeripheralBridge.validateCameraFrameFreshness(staleFrameProxy, nowElapsedNs)
        assertFalse("Camera frame > 30s old must be rejected", staleCamVerdict.fresh)

        assertTrue(
            AndroidPeripheralBridge.validateGnssElapsedRealtimeFreshness(
                locationElapsedRealtimeNanos = nowElapsedNs - AndroidPeripheralBridge.MAX_SENSOR_FRESHNESS_NANOS,
                nowElapsedRealtimeNanos = nowElapsedNs
            ).fresh
        )
        val staleGnssVerdict = AndroidPeripheralBridge.validateGnssElapsedRealtimeFreshness(
            locationElapsedRealtimeNanos = nowElapsedNs - AndroidPeripheralBridge.MAX_SENSOR_FRESHNESS_NANOS - 1L,
            nowElapsedRealtimeNanos = nowElapsedNs
        )
        assertFalse("Cached getLastKnownLocation fix > 30s old must be rejected", staleGnssVerdict.fresh)
        assertFalse(
            "Zero/uninitialized elapsedRealtimeNanos must be rejected",
            AndroidPeripheralBridge.validateGnssElapsedRealtimeFreshness(0L, nowElapsedNs).fresh
        )
    }

    @Test
    fun bug12_enrollGoogleAttestedHardwareBiometricKeyRejectsNullOrBlankSignatureAndUnsignedDecideNeverVerifies() {
        val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val rootKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
        val pinnedRoot = setOf(MeshWireValidator.sha256Hex(rootKp.public.encoded))
        val deviceId = "android-bug12-device"
        val challengeNonceHex = "0123456789abcdef0123456789abcdef"
        val validMaterial = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
            leafKeyPair = leafKp,
            deviceId = deviceId,
            challengeNonceHex = challengeNonceHex,
            rootKeyPair = rootKp
        )

        val tempRoot = Files.createTempDirectory("sw_bug12_enroll_sig").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "no_backup/vault").apply { mkdirs() }
            val backend = object : SubstrateKeystoreBackend {
                private val key32 = ByteArray(32) { idx -> (0x41 + idx).toByte() }
                override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
                    StrongBoxKeystoreManager.KeyProvisionResult(
                        key32 = key32.copyOf(),
                        strongBoxBacked = true
                    )

                override fun deleteVaultKey(): Boolean = true
                override fun deleteSocialByoToken(): Boolean = true
                override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport =
                    StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                        ok = true,
                        keystoreVerifiedEmpty = true,
                        remainingAliases = emptyList(),
                        remainingWrappedFiles = emptyList(),
                        failureReason = null
                    )
            }

            SelfwareSubstrateClient.openJvmFallbackTwinForTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
            ).use { client ->
                assertNull(client.enrolledBiometricPubkeyHex)

                for (missingSig in listOf<String?>("", "   ", "\t\n", null)) {
                    val badMaterial = validMaterial.copy(biometricEnrollmentSignatureHex = missingSig)
                    val thrown = assertThrows(SecurityException::class.java) {
                        client.enrollGoogleAttestedHardwareBiometricKey(badMaterial)
                    }
                    assertTrue(
                        "Expected missing biometric_enrollment_signature_hex rejection, got: ${thrown.message}",
                        thrown.message.orEmpty().contains("biometric_enrollment_signature_hex")
                    )
                    assertNull(
                        "Failed enrollment with sig='$missingSig' must NEVER populate enrolledBiometricPubkeyHex",
                        client.enrolledBiometricPubkeyHex
                    )

                    assertThrows(SecurityException::class.java) {
                        StrongBoxKeystoreManager.validateHexDerCertificateChain(
                            x509ChainDerHex = badMaterial.x509ChainDerHex,
                            expectedEnrolledP256UncompressedHex = badMaterial.publicKeyUncompressedHex,
                            deviceId = deviceId,
                            challengeNonceHex = challengeNonceHex,
                            biometricEnrollmentSignatureHex = missingSig,
                            trustedRootSpkiSha256Hex = pinnedRoot
                        )
                    }
                }

                for (blankEnvSig in listOf("", "   ")) {
                    val badEnvelope = AndroidKeyAttestationEnvelope(
                        deviceId = deviceId,
                        challengeNonceHex = challengeNonceHex,
                        attestationChallengeSha256Hex = validMaterial.attestationChallengeSha256Hex,
                        x509ChainDerHex = validMaterial.x509ChainDerHex,
                        biometricEnrollmentSignatureHex = blankEnvSig,
                        biometricPublicKeyUncompressedHex = validMaterial.publicKeyUncompressedHex,
                        attestationSecurityLevel = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
                        keyProvenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX.wireValue
                    )
                    assertThrows(SecurityException::class.java) {
                        badEnvelope.validateLocally(trustedRootSpkiSha256Hex = pinnedRoot)
                    }
                }
            }
        } finally {
            tempRoot.deleteRecursively()
        }

        // Unsigned /decide JSON must NEVER produce biometricVerified=true or hardwareAttestationVerified=true
        // under ANY requireDesktopSignature setting!
        val nowMs = 1_760_000_100_000L
        val payloadSha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        val unsignedDecideJson = JSONObject()
            .put("status", "decided")
            .put("approval_id", "appr_unsigned_bug12")
            .put("decision", "once")
            .put("permission_answer", "once")
            .put("payload_sha256", payloadSha)
            .put("toctou_mode", "workspace_files")
            .put("toctou_verified", true)
            .put("workspace_toctou_verified", true)
            .put("closure_toctou_verified", false)
            .put("biometric_verified", true)
            .put("hardware_attestation_verified", true)
            .put("biometric_key_signature_valid", true)
            .put("preview_sandbox", false)
            .put("server_commit_timestamp_ms", nowMs)
            .toString()

        for (reqSig in listOf(true, false)) {
            assertThrows(SecurityException::class.java) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = unsignedDecideJson,
                    expectedApprovalId = "appr_unsigned_bug12",
                    expectedPayloadSha256 = payloadSha,
                    requestedDecision = "once",
                    nowUnixMs = nowMs,
                    requireDesktopSignature = reqSig
                )
            }
        }

        // Unmeasured thermal statuses (< 0 or unrecognized) must return "unmeasured", never "nominal".
        assertEquals("unmeasured", AndroidPeripheralBridge.mapThermalStatus(-1))
        assertEquals("unmeasured", AndroidPeripheralBridge.mapThermalStatus(99))
    }

    @Test
    fun officialGoogleRootPinPersistsOnlyAllowlistedSpkiAndPureEd25519VerifiesGoldenDesktopCard() {
        val tempRoot = Files.createTempDirectory("sw_phys_pos6_google_pin").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "no_backup/vault").apply { mkdirs() }
            val rawKey = ByteArray(32) { idx -> (0x21 + idx).toByte() }
            val backend = object : SubstrateKeystoreBackend {
                override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
                    StrongBoxKeystoreManager.KeyProvisionResult(
                        key32 = rawKey.copyOf(),
                        strongBoxBacked = true
                    )

                override fun deleteVaultKey(): Boolean = true
                override fun deleteSocialByoToken(): Boolean = true
                override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport =
                    StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                        ok = true,
                        keystoreVerifiedEmpty = true,
                        remainingAliases = emptyList(),
                        remainingWrappedFiles = emptyList(),
                        failureReason = null
                    )
            }

            SelfwareSubstrateClient.openJvmFallbackTwinForTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                assertThrows(SecurityException::class.java) {
                    client.enrollVerifiedOfficialGoogleRootSpkiPinInSwmvVault(
                        vaultDir = vaultDir,
                        key32 = rawKey,
                        verifiedGoogleRootSpkiSha256Hex = "a".repeat(64)
                    )
                }
                assertFalse(File(vaultDir, "trusted_attestation_roots.enc").exists())

                val officialPin = StrongBoxKeystoreManager.OFFICIAL_GOOGLE_ATTESTATION_ROOT_SPKI_SHA256_HEX.first()
                client.enrollVerifiedOfficialGoogleRootSpkiPinInSwmvVault(
                    vaultDir = vaultDir,
                    key32 = rawKey,
                    verifiedGoogleRootSpkiSha256Hex = officialPin
                )
                val rootsEnc = File(vaultDir, "trusted_attestation_roots.enc")
                assertTrue("Expected SWMV v1 encrypted trusted_attestation_roots.enc", rootsEnc.isFile && rootsEnc.length() > 33L)
            }
        } finally {
            tempRoot.deleteRecursively()
        }

        // Golden desktop Ed25519 poll-envelope + approval-card vector (Android 15 BouncyCastle/Conscrypt split regression guard)
        val goldenPollJson = """
            {
              "approvals": [{
                "approval_id": "appr_golden_ws_01",
                "biometric_challenge_nonce": "a1b2c3d4e5f60718293a4b5c6d7e8f90",
                "card_transcript_sha256": "8f88a2db1983efce739a4509745f4b288ed41ab3e199ab95143efb7ea6bb1c87",
                "created_at_ms": 1766000000000,
                "desktop_public_key_hex": "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd",
                "desktop_signature_hex": "caba0c02e263487a9421ccf6ec8a28d70543b4422a562d5eda8cf5793400434c104c4298089207fcc0da747ed2c5cd2661c12fcfaf0993c7542e1dffa47f0704",
                "diff_or_preview": "@@ -1 +1 @@\n-pub fn old() {}\n+pub fn ok() {}",
                "expires_at_ms": 2000000000000,
                "hub_id": "hub_24aa2a5589edcb57fea0be3552f065de",
                "payload_sha256": "937c5d0dcdbd94a0a0641f2bdd299214b8373d1cf9e7b2d1ba101a6648ab3785",
                "preview_sandbox": false,
                "resolution": null,
                "risk_label": "[writes workspace]",
                "status": "pending",
                "summary": "Edit src/lib.rs",
                "toctou_mode": "workspace_files",
                "tool_name": "file_edit"
              }],
              "approvals_transcript_sha256": "6d632597e525625381b56352646ca0973a4a6f48359378c0ee2a154347f1243c",
              "cards_digest_sha256": "3ba06cfc9a34925f50f53002da821dd22f3573662aae1fc8e378d924d0a8593b",
              "cloud_bytes_sent": 0,
              "count": 1,
              "desktop_public_key_hex": "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd",
              "desktop_signature_hex": "8f1695c186a91cefae831d4e712c071fae171f842f2b212557dfca4115139ab3b28cabc8b6d1c06bdd7a6e723d59fad2a6f2c12f1437413c04e29295a1ff2a06",
              "device_id": "iphone-16-pro",
              "hub_id": "hub_24aa2a5589edcb57fea0be3552f065de",
              "request_timestamp_ms": 1766000010000
            }
        """.trimIndent()
        val parsed = SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
            json = goldenPollJson,
            expectedDesktopPubkeyHex = "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd",
            expectedDeviceId = "iphone-16-pro",
            expectedRequestTimestampMs = 1_766_000_010_000L,
            requireDesktopSignatures = true
        )
        assertEquals(1, parsed.approvals.size)
        assertEquals("appr_golden_ws_01", parsed.approvals.first().approvalId)

        // Urgent thermal wire normalization MUST preserve UNMEASURED (-1 -> 255), never coercing -1 to 0 (Nominal)!
        assertEquals(
            SelfwareCoreJni.URGENT_THERMAL_CODE_UNMEASURED,
            SelfwareCoreJni.normalizeUrgentThermalWireCode(MobileThermalLevel.UNMEASURED)
        )
        assertEquals(
            SelfwareCoreJni.URGENT_THERMAL_CODE_UNMEASURED,
            SelfwareCoreJni.normalizeUrgentThermalWireCode(-1)
        )
        assertEquals(0, SelfwareCoreJni.normalizeUrgentThermalWireCode(MobileThermalLevel.NOMINAL))
        assertEquals(1, SelfwareCoreJni.normalizeUrgentThermalWireCode(MobileThermalLevel.FAIR))
        assertEquals(2, SelfwareCoreJni.normalizeUrgentThermalWireCode(MobileThermalLevel.SERIOUS))
        assertEquals(3, SelfwareCoreJni.normalizeUrgentThermalWireCode(MobileThermalLevel.CRITICAL))
    }

    @Test
    fun wave29_vaultBiometricFilenameAlignedToMeshBiometricEncAndUnifiedAliasSweptAcrossAndroidTree() {
        assertEquals("mesh_biometric.enc", StrongBoxKeystoreManager.VAULT_ENROLLED_BIOMETRIC_FILENAME)
        assertEquals("trusted_attestation_roots.enc", StrongBoxKeystoreManager.VAULT_TRUSTED_ATTESTATION_ROOTS_FILENAME)
        assertEquals(
            "PQ_BIOMETRIC_INTENT_KEY_ALIAS must unify onto MESH_BIOMETRIC_KEY_ALIAS",
            StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            StrongBoxKeystoreManager.PQ_BIOMETRIC_INTENT_KEY_ALIAS
        )
        assertNotEquals(
            StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS
        )

        val srcRoot = sequenceOf(
            File("src/main/java/design/selfware/substrate"),
            File("app/src/main/java/design/selfware/substrate"),
            File("mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate")
        ).firstOrNull { File(it, "MainActivity.kt").isFile }
        assertNotNull("Expected to locate Android main source directory", srcRoot)

        val ktFiles = buildList {
            srcRoot!!.walkTopDown().filter { it.isFile && it.extension == "kt" }.forEach { add(it) }
            val androidTestDir = File(srcRoot.parentFile?.parentFile?.parentFile, "androidTest")
            if (androidTestDir.isDirectory) {
                androidTestDir.walkTopDown().filter { it.isFile && it.extension == "kt" }.forEach { add(it) }
            }
        }
        assertTrue("Expected non-empty Kotlin source set", ktFiles.isNotEmpty())
        for (file in ktFiles) {
            val text = file.readText(StandardCharsets.UTF_8)
            assertFalse(
                "Stale filename enrolled_biometric_key.enc found in ${file.path}",
                text.contains("enrolled_biometric_key.enc")
            )
            assertFalse(
                "Stale filename enrolled_hardware_biometric.enc found in ${file.path}",
                text.contains("enrolled_hardware_biometric.enc")
            )
        }
    }
}

private class TestRedirectHttpConnection(
    url: URL,
    private val code: Int,
    private val location: String? = null,
    private val body: ByteArray = ByteArray(0),
    private val contentLength: Long = body.size.toLong(),
    private val onInspect: ((Boolean, Map<String, String>) -> Unit)? = null
) : HttpURLConnection(url) {
    private val reqHeaders = LinkedHashMap<String, String>()

    override fun setRequestProperty(key: String?, value: String?) {
        if (key != null && value != null) {
            reqHeaders[key] = value
        }
    }

    override fun getRequestProperty(key: String?): String? = key?.let { reqHeaders[it] }

    override fun connect() {
        connected = true
    }

    override fun disconnect() {
        connected = false
    }

    override fun usingProxy(): Boolean = false

    override fun getResponseCode(): Int {
        onInspect?.invoke(instanceFollowRedirects, reqHeaders.toMap())
        return code
    }

    override fun getHeaderField(name: String?): String? {
        if (name.equals("Location", ignoreCase = true)) return location
        if (name.equals("Content-Length", ignoreCase = true) && contentLength >= 0L) return contentLength.toString()
        return null
    }

    override fun getContentLengthLong(): Long = contentLength

    override fun getInputStream(): InputStream = ByteArrayInputStream(body)

    override fun getErrorStream(): InputStream = ByteArrayInputStream(body)
}

/**
 * Pure-Kotlin + JCA X.509 v3 DER certificate chain synthesizer producing real `SHA256withECDSA`-signed
 * Android Key Attestation chains (`OID 1.3.6.1.4.1.11129.2.1.17`) parseable by `CertificateFactory.getInstance("X.509")`.
 */
internal object TestAndroidKeyAttestationChainBuilder {
    // OID 1.2.840.10045.4.3.2 (ecdsa-with-SHA256)
    private val OID_ECDSA_WITH_SHA256 = byteArrayOf(
        0x2A, 0x86.toByte(), 0x48, 0xCE.toByte(), 0x3D, 0x04, 0x03, 0x02
    )

    // OID 1.2.840.10045.4.3.3 (ecdsa-with-SHA384)
    private val OID_ECDSA_WITH_SHA384 = byteArrayOf(
        0x2A, 0x86.toByte(), 0x48, 0xCE.toByte(), 0x3D, 0x04, 0x03, 0x03
    )

    // OID 2.5.4.3 (commonName)
    private val OID_COMMON_NAME = byteArrayOf(0x55, 0x04, 0x03)

    // OID 2.5.29.19 (basicConstraints)
    private val OID_BASIC_CONSTRAINTS = byteArrayOf(0x55, 0x1D, 0x13)

    // OID 1.3.6.1.4.1.11129.2.1.17 (Android Key Attestation KeyDescription)
    private val OID_ANDROID_KEY_ATTESTATION = byteArrayOf(
        0x2B, 0x06, 0x01, 0x04, 0x01, 0xD6.toByte(), 0x79, 0x02, 0x01, 0x11
    )

    fun newP256KeyPair(): KeyPair =
        KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"))
        }.generateKeyPair()

    /**
     * Generates an ECDSA P-384 (`secp384r1`) OEM Root CA keypair matching Google's real
     * Hardware Attestation Root CA algorithm family (never software P-256).
     */
    fun newP384KeyPair(): KeyPair =
        KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp384r1"))
        }.generateKeyPair()

    fun signTranscriptHex(privateKey: PrivateKey, transcript: String): String {
        val sig = Signature.getInstance("SHA256withECDSA").apply {
            initSign(privateKey)
        }
        return StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sig, transcript)
    }

    val DEFAULT_TEST_ROOT_KEYPAIR: KeyPair by lazy { newP384KeyPair() }

    val defaultTestRootSpkiSha256Hex: String by lazy {
        MeshWireValidator.sha256Hex(DEFAULT_TEST_ROOT_KEYPAIR.public.encoded)
    }

    fun buildEnrolledKeyMaterial(
        leafKeyPair: KeyPair,
        deviceId: String,
        challengeNonceHex: String,
        attestationSecurityLevel: Int = StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
        rootKeyPair: KeyPair = DEFAULT_TEST_ROOT_KEYPAIR
    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
        val rootKp = rootKeyPair
        val now = Date()
        val notBefore = Date(now.time - 3_600_000L)
        val notAfter = Date(now.time + 86_400_000L)
        val transcript = StrongBoxKeystoreManager.buildCanonicalHardwareAttestationTranscript(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        val challengeSha = StrongBoxKeystoreManager.computeHardwareAttestationChallengeSha256(
            deviceId = deviceId,
            platform = "android",
            challengeNonceHex = challengeNonceHex
        )
        val chainHex = buildTwoCertChainDerHex(
            leafKp = leafKeyPair,
            rootKp = rootKp,
            attestationChallenge = challengeSha,
            attestationSecurityLevel = attestationSecurityLevel,
            keyMintSecurityLevel = attestationSecurityLevel,
            notBefore = notBefore,
            notAfter = notAfter
        )
        val enrollmentSigHex = signTranscriptHex(leafKeyPair.private, transcript)
        val leafEc = leafKeyPair.public as ECPublicKey
        val rootEc = rootKp.public as ECPublicKey
        val chainB64 = chainHex.map { hex ->
            Base64.getEncoder().encodeToString(SovereignLanChannelValidator.decodeHex(hex))
        }
        val provenance = if (attestationSecurityLevel == StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX) {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
        } else {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE
        }
        val secLevel = if (attestationSecurityLevel == StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX) {
            KeystoreSecurityLevel.STRONGBOX
        } else {
            KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
        }
        return StrongBoxKeystoreManager.MeshBiometricKeyMaterial(
            alias = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
            publicKeyUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(leafEc),
            publicKeySpkiDerBase64 = Base64.getEncoder().encodeToString(leafEc.encoded),
            attestationChallengeSha256Hex = MeshWireValidator.encodeHex(challengeSha),
            attestationChainDerBase64 = chainB64,
            attestationRootPubkeyHex = runCatching {
                StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(rootEc)
            }.getOrNull(),
            securityLevel = secLevel,
            provenance = provenance,
            userAuthEnforcedByHardware = true,
            publicKeySpkiDerHex = MeshWireValidator.encodeHex(leafEc.encoded),
            x509ChainDerHex = chainHex,
            attestationFormat = StrongBoxKeystoreManager.ANDROID_KEY_ATTESTATION_FORMAT_V1,
            biometricEnrollmentSignatureHex = enrollmentSigHex,
            challengeNonceHex = challengeNonceHex,
            deviceId = deviceId,
            attestationSecurityLevel = attestationSecurityLevel
        )
    }

    fun buildTwoCertChainDerHex(
        leafKp: KeyPair,
        rootKp: KeyPair,
        attestationChallenge: ByteArray,
        attestationSecurityLevel: Int,
        keyMintSecurityLevel: Int,
        notBefore: Date,
        notAfter: Date
    ): List<String> {
        val rootDer = buildX509V3CertificateDer(
            serial = 1L,
            issuerCn = "Google Hardware Attestation Root Test",
            subjectCn = "Google Hardware Attestation Root Test",
            subjectPublicKey = rootKp.public,
            issuerPrivateKey = rootKp.private,
            notBefore = notBefore,
            notAfter = notAfter,
            isCa = true,
            keyDescriptionDer = null
        )
        val keyDesc = buildKeyDescriptionDer(
            attestationSecurityLevel = attestationSecurityLevel,
            keyMintSecurityLevel = keyMintSecurityLevel,
            attestationChallenge = attestationChallenge
        )
        val leafDer = buildX509V3CertificateDer(
            serial = 2L,
            issuerCn = "Google Hardware Attestation Root Test",
            subjectCn = "Android Keystore Leaf Key",
            subjectPublicKey = leafKp.public,
            issuerPrivateKey = rootKp.private,
            notBefore = notBefore,
            notAfter = notAfter,
            isCa = false,
            keyDescriptionDer = keyDesc
        )
        return listOf(MeshWireValidator.encodeHex(leafDer), MeshWireValidator.encodeHex(rootDer))
    }

    fun buildThreeCertChainDerHex(
        leafKp: KeyPair,
        intermediateKp: KeyPair,
        rootKp: KeyPair,
        attestationChallenge: ByteArray,
        attestationSecurityLevel: Int,
        keyMintSecurityLevel: Int,
        notBefore: Date,
        notAfter: Date
    ): List<String> {
        val rootCn = "Google Hardware Attestation Root Test"
        val interCn = "Android StrongBox Attestation Intermediate CA"
        val rootDer = buildX509V3CertificateDer(
            serial = 1L,
            issuerCn = rootCn,
            subjectCn = rootCn,
            subjectPublicKey = rootKp.public,
            issuerPrivateKey = rootKp.private,
            notBefore = notBefore,
            notAfter = notAfter,
            isCa = true,
            keyDescriptionDer = null
        )
        val interDer = buildX509V3CertificateDer(
            serial = 2L,
            issuerCn = rootCn,
            subjectCn = interCn,
            subjectPublicKey = intermediateKp.public,
            issuerPrivateKey = rootKp.private,
            notBefore = notBefore,
            notAfter = notAfter,
            isCa = true,
            keyDescriptionDer = null
        )
        val keyDesc = buildKeyDescriptionDer(
            attestationSecurityLevel = attestationSecurityLevel,
            keyMintSecurityLevel = keyMintSecurityLevel,
            attestationChallenge = attestationChallenge
        )
        val leafDer = buildX509V3CertificateDer(
            serial = 3L,
            issuerCn = interCn,
            subjectCn = "Android Keystore Leaf Key",
            subjectPublicKey = leafKp.public,
            issuerPrivateKey = intermediateKp.private,
            notBefore = notBefore,
            notAfter = notAfter,
            isCa = false,
            keyDescriptionDer = keyDesc
        )
        return listOf(
            MeshWireValidator.encodeHex(leafDer),
            MeshWireValidator.encodeHex(interDer),
            MeshWireValidator.encodeHex(rootDer)
        )
    }

    private fun buildKeyDescriptionDer(
        attestationSecurityLevel: Int,
        keyMintSecurityLevel: Int,
        attestationChallenge: ByteArray
    ): ByteArray = derSequence(
        derInteger(200L), // attestationVersion
        derEnumerated(attestationSecurityLevel), // attestationSecurityLevel
        derInteger(200L), // keyMintVersion
        derEnumerated(keyMintSecurityLevel), // keyMintSecurityLevel
        derOctetString(attestationChallenge), // attestationChallenge
        derOctetString(ByteArray(0)), // uniqueId
        derSequence(), // softwareEnforced
        derSequence() // hardwareEnforced
    )

    private fun buildX509V3CertificateDer(
        serial: Long,
        issuerCn: String,
        subjectCn: String,
        subjectPublicKey: PublicKey,
        issuerPrivateKey: PrivateKey,
        notBefore: Date,
        notAfter: Date,
        isCa: Boolean,
        keyDescriptionDer: ByteArray?
    ): ByteArray {
        val useSha384 = (issuerPrivateKey as? java.security.interfaces.ECPrivateKey)
            ?.params?.order?.bitLength() == 384
        val sigAlgId = derSequence(derTlv(0x06, if (useSha384) OID_ECDSA_WITH_SHA384 else OID_ECDSA_WITH_SHA256))
        val extensionsList = mutableListOf<ByteArray>()
        val basicConstraintsVal = if (isCa) {
            derSequence(derTlv(0x01, byteArrayOf(0xFF.toByte())))
        } else {
            derSequence()
        }
        extensionsList += derSequence(
            derTlv(0x06, OID_BASIC_CONSTRAINTS),
            derTlv(0x01, byteArrayOf(0xFF.toByte())),
            derOctetString(basicConstraintsVal)
        )
        if (keyDescriptionDer != null) {
            extensionsList += derSequence(
                derTlv(0x06, OID_ANDROID_KEY_ATTESTATION),
                derOctetString(keyDescriptionDer)
            )
        }
        val extensionsExplicit = derTlv(0xA3, derSequence(*extensionsList.toTypedArray()))

        val tbs = derSequence(
            derTlv(0xA0, derInteger(2L)), // v3
            derInteger(serial),
            sigAlgId,
            derDistinguishedName(issuerCn),
            derSequence(derGeneralizedTime(notBefore), derGeneralizedTime(notAfter)),
            derDistinguishedName(subjectCn),
            subjectPublicKey.encoded,
            extensionsExplicit
        )

        val sigBytes = Signature.getInstance(if (useSha384) "SHA384withECDSA" else "SHA256withECDSA").run {
            initSign(issuerPrivateKey)
            update(tbs)
            sign()
        }
        val bitStringBody = ByteArray(1 + sigBytes.size)
        bitStringBody[0] = 0x00
        System.arraycopy(sigBytes, 0, bitStringBody, 1, sigBytes.size)

        return derSequence(
            tbs,
            sigAlgId,
            derTlv(0x03, bitStringBody)
        )
    }

    private fun derDistinguishedName(cn: String): ByteArray =
        derSequence(
            derTlv(
                0x31, // SET
                derSequence(
                    derTlv(0x06, OID_COMMON_NAME),
                    derTlv(0x0C, cn.toByteArray(StandardCharsets.UTF_8)) // UTF8String
                )
            )
        )

    private fun derGeneralizedTime(date: Date): ByteArray {
        val fmt = SimpleDateFormat("yyyyMMddHHmmss'Z'", Locale.US).apply {
            timeZone = TimeZone.getTimeZone("UTC")
        }
        return derTlv(0x18, fmt.format(date).toByteArray(StandardCharsets.US_ASCII))
    }

    private fun derInteger(v: Long): ByteArray =
        derTlv(0x02, BigInteger.valueOf(v).toByteArray())

    private fun derEnumerated(v: Int): ByteArray =
        derTlv(0x0A, BigInteger.valueOf(v.toLong()).toByteArray())

    private fun derOctetString(bytes: ByteArray): ByteArray =
        derTlv(0x04, bytes)

    private fun derSequence(vararg elements: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        for (el in elements) out.write(el)
        return derTlv(0x30, out.toByteArray())
    }

    private fun derTlv(tag: Int, content: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(tag)
        val len = content.size
        when {
            len < 0x80 -> out.write(len)
            len <= 0xFF -> {
                out.write(0x81)
                out.write(len)
            }
            len <= 0xFFFF -> {
                out.write(0x82)
                out.write((len shr 8) and 0xFF)
                out.write(len and 0xFF)
            }
            else -> {
                out.write(0x83)
                out.write((len shr 16) and 0xFF)
                out.write((len shr 8) and 0xFF)
                out.write(len and 0xFF)
            }
        }
        out.write(content)
        return out.toByteArray()
    }
}
