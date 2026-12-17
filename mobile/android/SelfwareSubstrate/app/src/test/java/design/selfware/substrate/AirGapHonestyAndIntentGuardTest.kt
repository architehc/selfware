package design.selfware.substrate

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.TrafficStats
import android.os.Build
import android.security.keystore.KeyProperties
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.DeviceConditionSnapshot
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MapIntentExtrasReader
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.StrongBoxKeystoreManager.KeystoreSecurityLevel
import design.selfware.substrate.ui.AndroidModelCatalogEntry
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.ModelDownloadState
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.formatBytes
import design.selfware.substrate.ui.formatJepaLatencyBadgeLabel
import design.selfware.substrate.ui.isExpectedSha256Matched
import design.selfware.substrate.ui.isInstalledModelVerified
import design.selfware.substrate.ui.resolveDeviceConditionsAirGapBadge
import design.selfware.substrate.ui.resolveHeroAirGapBadge
import design.selfware.substrate.ui.resolveKeystoreSecurityBadge
import design.selfware.substrate.ui.resolvePrivacyLedgerBadge
import design.selfware.substrate.ui.resolveThermalValueColor
import design.selfware.substrate.ui.verifyAndInstallDownloadedPartFile
import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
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
        activeModels = emptyList()
    )

    @Test
    fun heroAndLedgerVerifiedOnlyWhenMeasuredZeroAcrossRustAndTrafficStats() {
        val hero = resolveHeroAirGapBadge(
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            uidTxBytes = 0L,
            ledgerMeasured = true
        )
        assertEquals("AIR-GAP · 0 B CLOUD", hero.label)
        assertEquals(HonestStatusLevel.VERIFIED, hero.level)

        val ledgerBadge = resolvePrivacyLedgerBadge(
            ledger = sampleLedger(),
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 0L,
            ledgerMeasured = true
        )
        assertEquals("AIR-GAP VERIFIED", ledgerBadge.label)
        assertEquals(HonestStatusLevel.VERIFIED, ledgerBadge.level)

        val cardBadge = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 0L,
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            ledgerMeasured = true
        )
        assertEquals("AIR-GAP 0 B OK", cardBadge.label)
        assertEquals(HonestStatusLevel.VERIFIED, cardBadge.level)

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
            ledgerMeasured = true
        )
        assertEquals("OS EGRESS · 256 B", osEgressHero.label)
        assertEquals(HonestStatusLevel.BLOCKED, osEgressHero.level)

        val osEgressLedger = resolvePrivacyLedgerBadge(
            ledger = sampleLedger(),
            airGapHardLock = true,
            sovereignLanPairingEnabled = false,
            uidTxBytes = 256L,
            ledgerMeasured = true
        )
        assertEquals("OS EGRESS OBSERVED", osEgressLedger.label)
        assertEquals(HonestStatusLevel.BLOCKED, osEgressLedger.level)

        val osEgressCard = resolveDeviceConditionsAirGapBadge(
            uidTxBytes = 256L,
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            ledgerMeasured = true
        )
        assertEquals("EGRESS OBSERVED", osEgressCard.label)
        assertEquals(HonestStatusLevel.BLOCKED, osEgressCard.level)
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

        val unexpectedLanHero = resolveHeroAirGapBadge(
            airGapHardLock = true,
            cloudBytesSent = 0L,
            lanBytesSent = 128L,
            uidTxBytes = 0L,
            ledgerMeasured = true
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
            ledgerMeasured = true
        )
        assertEquals(HonestStatusLevel.PARTIAL, lanEgress.level)
        assertEquals("LAN EGRESS OBSERVED", lanEgress.label)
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
            sharedText = "Buy groceries https://example.com/list?utm_source=msg&fbclid=abc123 contact bob@example.com GPS 37.7749, -122.4194",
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

        val drainerReport = SelfwareCoreJni.seekerTxPreflight(
            """{"instructions":[{"program_id":"TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA","instruction_kind":"Approve","amount":999999999999999}]}"""
        )
        assertEquals("block", drainerReport.verdict)
        assertTrue(drainerReport.requiresExplicitBlock)
        assertEquals("warning_double", drainerReport.hapticTrigger?.pattern)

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
}
