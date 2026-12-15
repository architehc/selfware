package design.selfware.substrate

import design.selfware.substrate.ui.BearingWearTier
import design.selfware.substrate.ui.FrontierAaaTokens
import design.selfware.substrate.ui.FrontierBearingInspectorEvaluator
import design.selfware.substrate.ui.FrontierCaregiverQrEvaluator
import design.selfware.substrate.ui.FrontierCaregiverQrState
import design.selfware.substrate.ui.FrontierRoachtelShieldEvaluator
import design.selfware.substrate.ui.FrontierRoachtelShieldState
import design.selfware.substrate.ui.FrontierStormOutageEvaluator
import design.selfware.substrate.ui.FrontierUltrasonicQuarantineEvaluator
import design.selfware.substrate.ui.FrontierWave5Constants
import design.selfware.substrate.ui.StormOutageTier
import design.selfware.substrate.ui.wcagContrastRatio
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FrontierWave5ShieldAndOutageUnitTest {

    @Test
    fun roachtelShieldQuarantinesUntrustedVisionOcrNeutralizesBreakoutsArms3dCancelAndUndoes() {
        var state = FrontierRoachtelShieldState()
        assertFalse(state.trapDetected)
        assertFalse(state.cancelReminderArmed)
        assertTrue(state.toolsDisabled)
        assertEquals(0L, state.cloudEgressBytes)

        state = FrontierRoachtelShieldEvaluator.scanFinePrintOcr(state)
        assertTrue(state.trapDetected)
        assertTrue(state.detectedPatterns.contains("auto_renew_trial_trap"))
        assertTrue(state.detectedPatterns.contains("roachtel_cancel_friction"))
        assertTrue(state.strippedScalars >= 1)
        assertTrue(state.neutralizedBreakouts >= 2)
        assertTrue(state.fencedOcrPayload.startsWith(FrontierWave5Constants.UNTRUSTED_VISION_OCR_OPEN))
        assertTrue(state.fencedOcrPayload.endsWith(FrontierWave5Constants.UNTRUSTED_VISION_OCR_CLOSE))
        assertEquals(
            1,
            state.fencedOcrPayload.split(FrontierWave5Constants.UNTRUSTED_VISION_OCR_CLOSE).size - 1
        )
        assertTrue(state.fencedOcrPayload.contains("[NEUTRALIZED_OCR_BREAKOUT]"))
        assertFalse(state.fencedOcrPayload.lowercase().contains("<system>"))
        assertEquals(0L, state.framesPersistedBytes)
        assertEquals(0L, state.cloudEgressBytes)
        assertEquals(1, state.undoDepth)

        state = FrontierRoachtelShieldEvaluator.armThreeDayCancelReminder(state, leadDays = 3)
        assertTrue(state.cancelReminderArmed)
        assertEquals(3, state.cancelLeadDays)
        assertTrue(state.statusBadgeLabel.contains("3-Day Cancel Armed"))
        assertTrue(state.summary.contains("3-Day Cancel Armed"))
        assertTrue(state.summary.contains("0 B egress"))
        assertEquals(2, state.undoDepth)

        val afterFirstUndo = FrontierRoachtelShieldEvaluator.undoLastAction(state)
        assertFalse(afterFirstUndo.cancelReminderArmed)
        assertTrue(afterFirstUndo.trapDetected)
        assertEquals(1, afterFirstUndo.undoDepth)

        val afterSecondUndo = FrontierRoachtelShieldEvaluator.undoLastAction(afterFirstUndo)
        assertFalse(afterSecondUndo.trapDetected)
        assertEquals(0, afterSecondUndo.undoDepth)

        // Bounded undo stack invariant (<= 32)
        var ring = FrontierRoachtelShieldState()
        repeat(40) {
            ring = FrontierRoachtelShieldEvaluator.scanFinePrintOcr(ring)
        }
        assertEquals(FrontierWave5Constants.MAX_UNDO_DEPTH, ring.undoDepth)
    }

    @Test
    fun ultrasonicQuarantineFailsClosedAt16KhzNyquistAndQuarantines19_8KhzBeaconAt48Khz() {
        val probe16k = FrontierUltrasonicQuarantineEvaluator.evaluate(sampleRateHz = 16_000)
        assertFalse(probe16k.observable)
        assertFalse(probe16k.beaconDetected)
        assertEquals(8_000, probe16k.nyquistHz)
        assertEquals("UNOBSERVABLE_NYQUIST_NEEDS_48KHZ", probe16k.statusCode)
        assertEquals("UNOBSERVABLE_NYQUIST_NEEDS_48KHZ", probe16k.verdictBadgeLabel)
        assertTrue(probe16k.voiceToolsQuarantined)
        assertEquals(0L, probe16k.pcmBytesPersisted)
        assertEquals(0L, probe16k.cloudEgressBytes)

        val beacon48k = FrontierUltrasonicQuarantineEvaluator.evaluate(
            sampleRateHz = 48_000,
            peakFrequencyKhz = 19.8,
            peakDbfs = -38.0,
            noiseFloorDbfs = -64.0
        )
        assertTrue(beacon48k.observable)
        assertTrue(beacon48k.beaconDetected)
        assertEquals(24_000, beacon48k.nyquistHz)
        assertEquals(19.8, beacon48k.peakFrequencyKhz, 0.001)
        assertEquals("ULTRASONIC_BEACON_QUARANTINED", beacon48k.statusCode)
        assertEquals("WHISPER_LOCAL QUARANTINE", beacon48k.verdictBadgeLabel)
        assertTrue(beacon48k.voiceToolsQuarantined)
        assertEquals(0L, beacon48k.pcmBytesPersisted)
        assertEquals(0L, beacon48k.cloudEgressBytes)
        assertTrue(beacon48k.summary.contains("19.8 kHz"))
        assertTrue(beacon48k.summary.contains("WHISPER_LOCAL QUARANTINE"))

        val calm48k = FrontierUltrasonicQuarantineEvaluator.evaluate(
            sampleRateHz = 48_000,
            peakFrequencyKhz = 19.5,
            peakDbfs = -61.0,
            noiseFloorDbfs = -64.0
        )
        assertTrue(calm48k.observable)
        assertFalse(calm48k.beaconDetected)
        assertEquals("CALM_48KHZ_NO_ULTRASONIC_PEAK", calm48k.statusCode)
    }

    @Test
    fun stormOutageKitDetectsBarometricDropPlus60HzMainsLossWithOfflineVaultShelters() {
        val nominal = FrontierStormOutageEvaluator.evaluate(
            pressureDeltaHpa3h = -0.4,
            mainsDropoutDetected = false
        )
        assertEquals(StormOutageTier.NOMINAL_MONITORING, nominal.tier)
        assertTrue(nominal.offlineVaultSheltersReady)
        assertEquals(0L, nominal.cloudEgressBytes)

        val stormOnly = FrontierStormOutageEvaluator.evaluate(
            pressureDeltaHpa3h = -4.2,
            mainsDropoutDetected = false
        )
        assertEquals(StormOutageTier.STORM_FRONT_WATCH, stormOnly.tier)

        val dualOutage = FrontierStormOutageEvaluator.evaluate(
            pressureDeltaHpa3h = -4.6,
            mainsDropoutDetected = true
        )
        assertEquals(StormOutageTier.STORM_AND_OUTAGE_ALERT, dualOutage.tier)
        assertEquals("STORM + OUTAGE ALERT", dualOutage.tier.badgeLabel)
        assertEquals("Offline Vault Shelters Ready (0 B Cloud)", dualOutage.vaultStatusLabel)
        assertTrue(dualOutage.summary.contains("-4.6 hPa/3h"))
        assertTrue(dualOutage.summary.contains("Offline Vault Shelters Ready (0 B Cloud)"))
        assertEquals(0L, dualOutage.cloudEgressBytes)
    }

    @Test
    fun nonNfcCaregiverQrSuppressesNfcPromptFencesUntrustedQrVerifiesWcagAaaAndRevertsDoseLog() {
        var state = FrontierCaregiverQrState(nfcHardwareAvailable = false)
        assertTrue(state.nfcPromptSuppressed)
        assertEquals("NFC Prompt Suppressed · QR Optical Fallback", state.fallbackBadgeLabel)
        assertEquals("WCAG AAA >= 7.0:1", state.wcagBadgeLabel)

        for (fill in FrontierAaaTokens.allProminentFills()) {
            val contrast = wcagContrastRatio(FrontierAaaTokens.InkWhite, fill)
            assertTrue("Expected WCAG AAA >= 7.0:1, got $contrast", contrast >= 7.0)
        }

        state = FrontierCaregiverQrEvaluator.scanOpticalCareQr(state)
        assertEquals(1, state.activeDoseCount)
        assertTrue(state.toolsDisabled)
        assertTrue(state.wcagContrastMeasured >= 7.0)
        assertTrue(state.strippedScalars >= 1)
        assertTrue(state.neutralizedTags >= 2)
        assertTrue(state.fencedQrPayload.startsWith(FrontierWave5Constants.UNTRUSTED_QR_PAYLOAD_OPEN))
        assertTrue(state.fencedQrPayload.endsWith(FrontierWave5Constants.UNTRUSTED_QR_PAYLOAD_CLOSE))
        assertEquals(
            1,
            state.fencedQrPayload.split(FrontierWave5Constants.UNTRUSTED_QR_PAYLOAD_CLOSE).size - 1
        )
        assertTrue(state.fencedQrPayload.contains("[NEUTRALIZED_QR_TAG]"))
        assertFalse(state.fencedQrPayload.lowercase().contains("<tool_call>"))
        assertEquals(0L, state.cloudEgressBytes)

        val undone = FrontierCaregiverQrEvaluator.undoLastCheckIn(state)
        assertEquals(0, undone.activeDoseCount)
        assertTrue(undone.doseLogSummary.contains("Undid Check-In"))
        assertEquals(0L, undone.cloudEgressBytes)
    }

    @Test
    fun bearingHarmonicInspectorComputesCrestFactorSlipHzZeroRawSavedAndNonDiagnosticDisclaimer() {
        val smooth = FrontierBearingInspectorEvaluator.evaluate(
            crestFactor = 2.85,
            statorSyncHz = 60.0,
            rotorMeasuredHz = 59.4,
            harmonicKhz = 1.85
        )
        assertEquals(BearingWearTier.SMOOTH_BASELINE, smooth.tier)
        assertEquals(0L, smooth.rawSamplesSavedBytes)
        assertEquals(0L, smooth.cloudEgressBytes)

        val worn = FrontierBearingInspectorEvaluator.evaluate(
            crestFactor = 5.42,
            statorSyncHz = 60.0,
            rotorMeasuredHz = 58.2,
            harmonicKhz = 3.42
        )
        assertEquals(BearingWearTier.EARLY_WARNING_HARMONIC, worn.tier)
        assertEquals("EARLY-WARNING BEARING WEAR", worn.tier.badgeLabel)
        assertEquals(1.80, worn.slipHz, 0.001)
        assertEquals(0L, worn.rawSamplesSavedBytes)
        assertEquals(0L, worn.cloudEgressBytes)
        assertTrue(worn.metricsSummary.contains("Crest Factor 5.42"))
        assertTrue(worn.metricsSummary.contains("Slip 1.80 Hz"))
        assertTrue(worn.metricsSummary.contains("0 B Raw Saved"))
        assertTrue(worn.disclaimer.lowercase().contains("non-diagnostic"))
        assertTrue(worn.disclaimer.lowercase().contains("preventive maintenance"))
    }
}
