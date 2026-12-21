package design.selfware.substrate

import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.ui.FreshStylesMaterialKit
import design.selfware.substrate.ui.SovereignFlowyMath
import design.selfware.substrate.ui.SovereignFlowyPoint
import design.selfware.substrate.ui.SovereignLoadingCanvasStyle
import design.selfware.substrate.ui.SovereignLoadingRouter
import design.selfware.substrate.ui.SovereignRuntimeWaitingPhase
import design.selfware.substrate.ui.SovereignWaitingContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import kotlin.io.path.createTempDirectory

class SovereignFlowyLoadingUnitTest {
    @Test
    fun allSixCanvasStylesExposeDistinctWireIdsAndHonestPresets() {
        assertEquals(6, SovereignLoadingCanvasStyle.entries.size)
        val wireIds = SovereignLoadingCanvasStyle.entries.map { it.wireId }.toSet()
        assertEquals(
            setOf(
                "model_cold_load_hawq",
                "voice_thinking_morph",
                "pq_signing_attestation",
                "lean4_formal_verification",
                "vision_ocr_sensor_dsp",
                "app_builder_migration"
            ),
            wireIds
        )
        for (style in SovereignLoadingCanvasStyle.entries) {
            assertTrue(style.displayName.isNotBlank())
            assertTrue(style.defaultPhaseTitle.isNotBlank())
            assertTrue(style.defaultSubtitle.isNotBlank())
            assertTrue(style.telemetryTag.isNotBlank())
            assertTrue(style.cycleDurationMs >= 1000)
        }
    }

    @Test
    fun allSixEvaluatorsAreDeterministicAndStrictlyBoundedInUnitSquare() {
        val phases = listOf(0.0, 0.13, 0.25, 0.5, 0.77, 0.99)
        for (style in SovereignLoadingCanvasStyle.entries) {
            for (phase in phases) {
                val first = SovereignFlowyMath.samplePrimaryPath(style, phase, reduceMotion = false)
                val second = SovereignFlowyMath.samplePrimaryPath(style, phase, reduceMotion = false)
                assertEquals("Non-deterministic output for ${style.wireId} at $phase", first, second)
                assertTrue("Too few points for ${style.wireId}", first.size >= 16)
                for (pt in first) {
                    assertTrue("x out of bounds for ${style.wireId}: ${pt.x}", pt.x in 0.0..1.0)
                    assertTrue("y out of bounds for ${style.wireId}: ${pt.y}", pt.y in 0.0..1.0)
                }
            }
        }
    }

    @Test
    fun reduceMotionFreezesAllSixStylesWithZeroOscillation() {
        for (style in SovereignLoadingCanvasStyle.entries) {
            val p0 = SovereignFlowyMath.samplePrimaryPath(style, 0.0, reduceMotion = true)
            val p1 = SovereignFlowyMath.samplePrimaryPath(style, 0.37, reduceMotion = true)
            val p2 = SovereignFlowyMath.samplePrimaryPath(style, 0.89, reduceMotion = true)
            val pNan = SovereignFlowyMath.samplePrimaryPath(style, Double.NaN, reduceMotion = true)
            assertEquals("Reduce motion leaked for ${style.wireId}", p0, p1)
            assertEquals("Reduce motion leaked for ${style.wireId}", p1, p2)
            assertEquals("Reduce motion NaN fallback failed for ${style.wireId}", p0, pNan)
        }
    }

    @Test
    fun activeMotionAdvancesSmoothlyAndAllSixStylesAreGeometricallyDistinct() {
        val signatures = mutableSetOf<List<SovereignFlowyPoint>>()
        for (style in SovereignLoadingCanvasStyle.entries) {
            val t0 = SovereignFlowyMath.samplePrimaryPath(style, 0.0, reduceMotion = false)
            val t1 = SovereignFlowyMath.samplePrimaryPath(style, 0.37, reduceMotion = false)
            assertNotEquals("Expected live motion progression for ${style.wireId}", t0, t1)
            signatures.add(t0)
        }
        assertEquals(6, signatures.size)

        for (orbit in 0 until 3) {
            val node = SovereignFlowyMath.celestialOrreryNode(orbit, 0.42)
            assertTrue(node.x in 0.0..1.0)
            assertTrue(node.y in 0.0..1.0)
        }
    }

    @Test
    fun honestWaitingContextNeverFabricatesProgressOrZeroEgress() {
        val indeterminate = SovereignWaitingContext.preset(SovereignLoadingCanvasStyle.INK_SUMI_BLOOM)
        assertFalse(indeterminate.hasMeasuredByteProgress)
        assertNull(indeterminate.clampedProgressFraction)
        assertTrue(indeterminate.honestProgressSummary.contains("indeterminate"))
        assertFalse(indeterminate.zeroEgressVerified)
        assertTrue(indeterminate.egressBadgeText.contains("Unmeasured"))
        assertFalse(indeterminate.egressBadgeText.contains("0 B"))

        // P2 #1: 5-condition witness gate — zeroEgressVerified=true alone without measured_zero + measured + !ledgerDegraded + isNativeLedgerBacked MUST fail closed!
        val unbackedZeroClaim = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.INK_SUMI_BLOOM,
            zeroEgressVerified = true
        )
        assertFalse(unbackedZeroClaim.zeroEgressVerified)
        assertFalse(unbackedZeroClaim.isStrictlyMeasuredZeroEgress)
        assertEquals("Unmeasured · Unverified", unbackedZeroClaim.egressBadgeText)

        val degradedZeroClaim = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.INK_SUMI_BLOOM,
            zeroEgressVerified = true,
            osSocketPosture = "measured_zero",
            txAccountingBasis = "measured",
            ledgerDegraded = true,
            isNativeLedgerBacked = true
        )
        assertFalse(degradedZeroClaim.zeroEgressVerified)
        assertEquals("Unmeasured · Unverified", degradedZeroClaim.egressBadgeText)

        val measuredZero = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.INK_SUMI_BLOOM,
            zeroEgressVerified = true,
            osSocketPosture = "measured_zero",
            txAccountingBasis = "measured",
            ledgerDegraded = false,
            isNativeLedgerBacked = true
        )
        assertTrue(measuredZero.zeroEgressVerified)
        assertTrue(measuredZero.isStrictlyMeasuredZeroEgress)
        assertEquals("Measured 0 B · Local", measuredZero.egressBadgeText)

        val withElapsed = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.CELESTIAL_ORRERY,
            elapsedSeconds = 2.3
        )
        assertFalse(withElapsed.hasMeasuredByteProgress)
        assertTrue(withElapsed.honestProgressSummary.contains("2.3s"))
        assertTrue(withElapsed.honestProgressSummary.contains("indeterminate"))

        val invalidTotal = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON,
            loadedMiB = 100.0,
            totalMiB = 0.0
        )
        assertFalse(invalidTotal.hasMeasuredByteProgress)
        assertNull(invalidTotal.clampedProgressFraction)

        val measured = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON,
            loadedMiB = 390.0,
            totalMiB = 780.0
        )
        assertTrue(measured.hasMeasuredByteProgress)
        assertEquals(0.5, measured.clampedProgressFraction ?: -1.0, 1e-9)
        assertEquals("390 / 780 MiB (50%)", measured.honestProgressSummary)

        val overByte = SovereignWaitingContext.preset(
            SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON,
            loadedMiB = 900.0,
            totalMiB = 780.0
        )
        assertEquals(1.0, overByte.clampedProgressFraction ?: -1.0, 1e-9)

        val unverified = SovereignWaitingContext(
            style = SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR,
            zeroEgressVerified = false
        )
        assertFalse(unverified.egressBadgeText.contains("0 B"))
        assertTrue(unverified.egressBadgeText.contains("Unverified"))
    }

    @Test
    fun allSixCanvasPalettesMeetWcagAaAndAaaContrast() {
        for (style in SovereignLoadingCanvasStyle.entries) {
            val inkRatio = FreshStylesMaterialKit.wcagContrastRatio(style.inkHex, style.surfaceHex)
            assertTrue(
                "Primary text contrast for '${style.wireId}' must clear >= 7.0:1 (got $inkRatio)",
                inkRatio >= 7.0
            )
            val mutedRatio = FreshStylesMaterialKit.wcagContrastRatio(style.mutedHex, style.surfaceHex)
            assertTrue(
                "Subtitle contrast for '${style.wireId}' must clear >= 4.5:1 (got $mutedRatio)",
                mutedRatio >= 4.5
            )
            val accentRatio = FreshStylesMaterialKit.wcagContrastRatio(style.primaryAccentHex, style.surfaceHex)
            assertTrue(
                "Primary accent contrast for '${style.wireId}' must clear >= 3.0:1 (got $accentRatio)",
                accentRatio >= 3.0
            )
        }
    }

    @Test
    fun sovereignLoadingRouterMapsAllSixRuntimePhasesBijectivelyWithHonestTelemetry() {
        assertEquals(6, SovereignRuntimeWaitingPhase.entries.size)
        assertEquals(
            SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON,
            SovereignLoadingRouter.styleFor(SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ)
        )
        assertEquals(
            SovereignLoadingCanvasStyle.INK_SUMI_BLOOM,
            SovereignLoadingRouter.styleFor(SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH)
        )
        assertEquals(
            SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR,
            SovereignLoadingRouter.styleFor(SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION)
        )
        assertEquals(
            SovereignLoadingCanvasStyle.CELESTIAL_ORRERY,
            SovereignLoadingRouter.styleFor(SovereignRuntimeWaitingPhase.LEAN4_PRIVACY_AIRLOCK)
        )
        assertEquals(
            SovereignLoadingCanvasStyle.PRISM_CAUSTIC_WAVE,
            SovereignLoadingRouter.styleFor(SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE)
        )
        assertEquals(
            SovereignLoadingCanvasStyle.KINETIC_PAPER_FOLD,
            SovereignLoadingRouter.styleFor(SovereignRuntimeWaitingPhase.APP_BUILDER_MIGRATION)
        )

        val seenStyles = mutableSetOf<SovereignLoadingCanvasStyle>()
        for (phase in SovereignRuntimeWaitingPhase.entries) {
            val style = SovereignLoadingRouter.styleFor(phase)
            seenStyles.add(style)
            assertEquals(phase, SovereignLoadingRouter.phaseFor(style))
            assertEquals(style, SovereignLoadingCanvasStyle.fromWireId(style.wireId))
            assertEquals(style, SovereignLoadingCanvasStyle.fromWireId("  ${style.wireId.uppercase()}  "))
        }
        assertEquals(6, seenStyles.size)
        assertNull(SovereignLoadingCanvasStyle.fromWireId(null))
        assertNull(SovereignLoadingCanvasStyle.fromWireId("   "))
        assertNull(SovereignLoadingCanvasStyle.fromWireId("unknown_style"))

        // Idle resolves cleanly to null
        assertNull(SovereignLoadingRouter.resolveActiveContext())

        // 1. Model cold-load / QAT-HAWQ hydration -> AURORA_SILK_RIBBON (measured vs indeterminate)
        val coldIndeterminate = SovereignLoadingRouter.resolveActiveContext(isHydratingModels = true)
        assertNotNull(coldIndeterminate)
        assertEquals(SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON, coldIndeterminate!!.style)
        assertFalse(coldIndeterminate.hasMeasuredByteProgress)
        assertNull(coldIndeterminate.clampedProgressFraction)

        val coldMeasured = SovereignLoadingRouter.resolveActiveContext(
            isHydratingModels = true,
            loadedMiB = 260.0,
            totalMiB = 780.0
        )
        assertNotNull(coldMeasured)
        assertEquals(SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON, coldMeasured!!.style)
        assertTrue(coldMeasured.hasMeasuredByteProgress)
        assertEquals(260.0 / 780.0, coldMeasured.clampedProgressFraction ?: -1.0, 1e-6)

        // Invalid byte metrics degrade honestly to indeterminate
        val coldNan = SovereignLoadingRouter.resolveActiveContext(
            isHydratingModels = true,
            loadedMiB = Double.NaN,
            totalMiB = 780.0
        )
        assertNotNull(coldNan)
        assertEquals(SovereignLoadingCanvasStyle.AURORA_SILK_RIBBON, coldNan!!.style)
        assertFalse(coldNan.hasMeasuredByteProgress)

        // 2. Voice command thinking / micro-app morphing -> INK_SUMI_BLOOM
        val voiceCtx = SovereignLoadingRouter.resolveActiveContext(
            isVoiceCommandRunning = true,
            activePrompt = "Become a Pomodoro focus timer",
            isCancellable = true
        )
        assertNotNull(voiceCtx)
        assertEquals(SovereignLoadingCanvasStyle.INK_SUMI_BLOOM, voiceCtx!!.style)
        assertTrue(voiceCtx.subtitle.contains("Pomodoro"))
        assertFalse(voiceCtx.hasMeasuredByteProgress)
        assertTrue(voiceCtx.isCancellable)

        // 3. PQ ML-DSA-65 signing / vault export sealing -> MOLTEN_WAX_POUR (Unmeasured until receipt passed)
        val pqUnprobedCtx = SovereignLoadingRouter.resolveActiveContext(isPqSigningOrExporting = true)
        assertNotNull(pqUnprobedCtx)
        assertEquals(SovereignLoadingCanvasStyle.MOLTEN_WAX_POUR, pqUnprobedCtx!!.style)
        assertFalse(pqUnprobedCtx.zeroEgressVerified)
        assertEquals("Unmeasured · Unverified", pqUnprobedCtx.egressBadgeText)

        // Partial flag without 5-condition native witness gate MUST fail closed (`P2 #1`)
        val pqPartialCtx = SovereignLoadingRouter.resolveActiveContext(
            isPqSigningOrExporting = true,
            zeroEgressVerified = true
        )
        assertNotNull(pqPartialCtx)
        assertFalse(pqPartialCtx!!.zeroEgressVerified)
        assertEquals("Unmeasured · Unverified", pqPartialCtx.egressBadgeText)

        // Full 5-condition witness gate earns `"Measured 0 B · Local"` (`P2 #1`)
        val pqMeasuredCtx = SovereignLoadingRouter.resolveActiveContext(
            isPqSigningOrExporting = true,
            zeroEgressVerified = true,
            osSocketPosture = "measured_zero",
            txAccountingBasis = "measured",
            ledgerDegraded = false,
            isNativeLedgerBacked = true
        )
        assertNotNull(pqMeasuredCtx)
        assertTrue(pqMeasuredCtx!!.zeroEgressVerified)
        assertEquals("Measured 0 B · Local", pqMeasuredCtx.egressBadgeText)

        // 4. Lean 4 formal / privacy airlock check -> CELESTIAL_ORRERY
        val airlockCtx = SovereignLoadingRouter.resolveActiveContext(
            isVerifyingFormalAirlock = true,
            zeroEgressVerified = false
        )
        assertNotNull(airlockCtx)
        assertEquals(SovereignLoadingCanvasStyle.CELESTIAL_ORRERY, airlockCtx!!.style)
        assertFalse(airlockCtx.zeroEgressVerified)
        assertTrue(airlockCtx.egressBadgeText.contains("Unverified"))

        // 5. Vision OCR / hardware sensor capture -> PRISM_CAUSTIC_WAVE
        val visionCtx = SovereignLoadingRouter.resolveActiveContext(isVisionOrSensorCapturing = true)
        assertNotNull(visionCtx)
        assertEquals(SovereignLoadingCanvasStyle.PRISM_CAUSTIC_WAVE, visionCtx!!.style)

        // 6. App builder / migration transition -> KINETIC_PAPER_FOLD
        val migrationCtx = SovereignLoadingRouter.resolveActiveContext(isAppBuildingOrMigrating = true)
        assertNotNull(migrationCtx)
        assertEquals(SovereignLoadingCanvasStyle.KINETIC_PAPER_FOLD, migrationCtx!!.style)
    }

    @Test
    fun sovereignLoadingRouterIntentClassifierGalleryAndMainActivityIntentExtras() {
        assertEquals(
            SovereignRuntimeWaitingPhase.MODEL_COLD_LOAD_HAWQ,
            SovereignLoadingRouter.classifyPhase("Hydrate QAT-HAWQ GGUF weights")
        )
        assertEquals(
            SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH,
            SovereignLoadingRouter.classifyPhase("Become a private migraine tracker")
        )
        assertEquals(
            SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION,
            SovereignLoadingRouter.classifyPhase("Sign ML-DSA-65 vault export")
        )
        assertEquals(
            SovereignRuntimeWaitingPhase.LEAN4_PRIVACY_AIRLOCK,
            SovereignLoadingRouter.classifyPhase("Verify Lean 4 privacy airlock")
        )
        assertEquals(
            SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE,
            SovereignLoadingRouter.classifyPhase("Run Vision OCR receipt scan")
        )
        assertEquals(
            SovereignRuntimeWaitingPhase.APP_BUILDER_MIGRATION,
            SovereignLoadingRouter.classifyPhase("Rollback workspace migration snapshot")
        )

        val gallery = SovereignLoadingRouter.galleryContexts()
        assertEquals(6, gallery.size)
        assertEquals(SovereignLoadingCanvasStyle.entries.toSet(), gallery.map { it.style }.toSet())
        for (item in gallery) {
            assertFalse("Gallery defaults must remain honestly indeterminate", item.hasMeasuredByteProgress)
            assertFalse("Unprobed gallery defaults must remain Unmeasured", item.zeroEgressVerified)
            assertEquals("Unmeasured · Unverified", item.egressBadgeText)
        }
        for (item in SovereignLoadingRouter.galleryContexts(zeroEgressVerified = true)) {
            assertFalse("Partial witness flag without 5-condition gate must stay unmeasured", item.zeroEgressVerified)
            assertEquals("Unmeasured · Unverified", item.egressBadgeText)
        }
        for (item in SovereignLoadingRouter.galleryContexts(
            zeroEgressVerified = true,
            osSocketPosture = "measured_zero",
            txAccountingBasis = "measured",
            ledgerDegraded = false,
            isNativeLedgerBacked = true
        )) {
            assertTrue(item.zeroEgressVerified)
            assertEquals("Measured 0 B · Local", item.egressBadgeText)
        }

        // MainActivity intent-extra preview route verification
        assertEquals("open_loading_gallery", MainActivity.EXTRA_OPEN_LOADING_GALLERY)
        assertEquals("preview_loading_style", MainActivity.EXTRA_PREVIEW_LOADING_STYLE)
        assertEquals("loading_gallery", MainActivity.ROUTE_LOADING_GALLERY)
        assertTrue(MainActivity.shouldOpenLoadingGalleryFromIntentExtras(true, null, null))
        assertTrue(MainActivity.shouldOpenLoadingGalleryFromIntentExtras(false, "loading_gallery", null))
        assertTrue(MainActivity.shouldOpenLoadingGalleryFromIntentExtras(false, "  LOADING_GALLERY ", null))
        assertTrue(MainActivity.shouldOpenLoadingGalleryFromIntentExtras(false, null, "pq_signing_attestation"))
        assertFalse(MainActivity.shouldOpenLoadingGalleryFromIntentExtras(false, null, null))
        assertFalse(MainActivity.shouldOpenLoadingGalleryFromIntentExtras(false, "live_ui_sculptor", "invalid"))

        // Honest payload detection helper
        val tmpDir = createTempDirectory("selfware-models-check").toFile()
        try {
            assertFalse(MainActivity.hasHydratableModelPayloads(tmpDir))
            File(tmpDir, "notes.txt").writeText("not a model")
            assertFalse(MainActivity.hasHydratableModelPayloads(tmpDir))
            File(tmpDir, "functiongemma-270m-it-bundled.gguf").writeBytes(byteArrayOf(1, 2, 3, 4))
            assertTrue(MainActivity.hasHydratableModelPayloads(tmpDir))
        } finally {
            tmpDir.deleteRecursively()
        }
    }

    @Test
    fun an1PairingTransportPolicyAndMeasuredZeroVsUnmeasuredBadges() {
        val unmeasuredDefaultLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            kvCacheBytes = 0L,
            kvCompressionRatio = 3.56,
            vaultEncrypted = true,
            activeModels = emptyList()
        )
        assertFalse(unmeasuredDefaultLedger.cloudBytesMeasured)
        assertEquals("unmeasured", unmeasuredDefaultLedger.txAccountingBasis)
        assertEquals("unmeasured", unmeasuredDefaultLedger.osSocketPosture)

        // Unprobed or unmeasured ledger must NEVER report Measured 0 B
        assertFalse(
            MainActivity.isMeasuredZeroCloudEgress(
                airGapHardLock = true,
                ledgerMeasuredFromCore = false,
                ledger = unmeasuredDefaultLedger
            )
        )
        assertFalse(
            MainActivity.isMeasuredZeroCloudEgress(
                airGapHardLock = true,
                ledgerMeasuredFromCore = true,
                ledger = unmeasuredDefaultLedger
            )
        )

        val measuredCleanLedger = unmeasuredDefaultLedger.copy(
            cloudBytesMeasured = true,
            lanBytesMeasured = true,
            securityStatus = design.selfware.substrate.bridge.LedgerSecurityStatus.MEASURED,
            txAccountingBasis = "measured",
            osSocketPosture = "measured_zero"
        )
        // Active native ledger receipt measured at 0 B reports Measured 0 B
        assertTrue(
            MainActivity.isMeasuredZeroCloudEgress(
                airGapHardLock = true,
                ledgerMeasuredFromCore = true,
                ledger = measuredCleanLedger
            )
        )
        // Non-zero cloud bytes must fail closed
        assertFalse(
            MainActivity.isMeasuredZeroCloudEgress(
                airGapHardLock = true,
                ledgerMeasuredFromCore = true,
                ledger = measuredCleanLedger.copy(cloudBytesSent = 1L)
            )
        )

        // AN-1: https:// LAN & strict loopback (127.0.0.1, localhost, ::1) permitted; plain http:// 10.0.2.2 & LAN rejected
        assertEquals(
            "https://192.168.1.42:8443",
            DeviceMeshHubClient.validateAndroidPairingEndpointTransportOrThrow("https://192.168.1.42:8443")
        )
        assertEquals(
            "http://127.0.0.1:7777",
            DeviceMeshHubClient.validateAndroidPairingEndpointTransportOrThrow("http://127.0.0.1:7777")
        )
        assertEquals(
            "http://localhost:7777",
            DeviceMeshHubClient.validateAndroidPairingEndpointTransportOrThrow("http://localhost:7777")
        )
        assertEquals(
            "http://[::1]:7777",
            DeviceMeshHubClient.validateAndroidPairingEndpointTransportOrThrow("http://[::1]:7777")
        )
        val emulatorCleartextErr = runCatching {
            DeviceMeshHubClient.validateAndroidPairingEndpointTransportOrThrow("http://10.0.2.2:7777")
        }.exceptionOrNull()
        assertNotNull("Plain http://10.0.2.2 pairing must fail closed under strict loopback AN-1", emulatorCleartextErr)
        assertTrue(emulatorCleartextErr!!.message.orEmpty().contains("https://"))

        val lanHttpErr = runCatching {
            DeviceMeshHubClient.validateAndroidPairingEndpointTransportOrThrow("http://192.168.1.42:7777")
        }.exceptionOrNull()
        assertNotNull("Plain http:// LAN pairing must fail closed under AN-1", lanHttpErr)
        assertTrue(lanHttpErr!!.message.orEmpty().contains("https://"))
    }
}
