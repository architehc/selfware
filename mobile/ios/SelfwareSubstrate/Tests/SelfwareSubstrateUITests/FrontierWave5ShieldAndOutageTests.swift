import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

final class FrontierWave5ShieldAndOutageTests: XCTestCase {

    func testRoachtelShieldQuarantinesUntrustedVisionOcrNeutralizesBreakoutsArms3dCancelAndUndoes() {
        var state = FrontierRoachtelShieldState()
        XCTAssertFalse(state.trapDetected)
        XCTAssertFalse(state.cancelReminderArmed)
        XCTAssertTrue(state.toolsDisabled)
        XCTAssertEqual(state.cloudEgressBytes, 0)

        state = FrontierRoachtelShieldEvaluator.scanFinePrintOcr(current: state)
        XCTAssertTrue(state.trapDetected)
        XCTAssertTrue(state.detectedPatterns.contains("auto_renew_trial_trap"))
        XCTAssertTrue(state.detectedPatterns.contains("roachtel_cancel_friction"))
        XCTAssertGreaterThanOrEqual(state.strippedScalars, 1)
        XCTAssertGreaterThanOrEqual(state.neutralizedBreakouts, 2)
        XCTAssertTrue(state.fencedOcrPayload.hasPrefix(FrontierWave5Constants.untrustedVisionOcrOpen))
        XCTAssertTrue(state.fencedOcrPayload.hasSuffix(FrontierWave5Constants.untrustedVisionOcrClose))
        XCTAssertEqual(
            state.fencedOcrPayload.components(separatedBy: FrontierWave5Constants.untrustedVisionOcrClose).count - 1,
            1
        )
        XCTAssertTrue(state.fencedOcrPayload.contains("[NEUTRALIZED_OCR_BREAKOUT]"))
        XCTAssertFalse(state.fencedOcrPayload.lowercased().contains("<system>"))
        XCTAssertEqual(state.framesPersistedBytes, 0)
        XCTAssertEqual(state.cloudEgressBytes, 0)
        XCTAssertEqual(state.undoDepth, 1)

        state = FrontierRoachtelShieldEvaluator.armThreeDayCancelReminder(current: state, leadDays: 3)
        XCTAssertTrue(state.cancelReminderArmed)
        XCTAssertEqual(state.cancelLeadDays, 3)
        XCTAssertTrue(state.statusBadgeLabel.contains("3-Day Cancel Armed"))
        XCTAssertTrue(state.summary.contains("3-Day Cancel Armed"))
        XCTAssertTrue(state.summary.contains("0 B egress"))
        XCTAssertEqual(state.undoDepth, 2)

        let afterFirstUndo = FrontierRoachtelShieldEvaluator.undoLastAction(state)
        XCTAssertFalse(afterFirstUndo.cancelReminderArmed)
        XCTAssertTrue(afterFirstUndo.trapDetected)
        XCTAssertEqual(afterFirstUndo.undoDepth, 1)

        let afterSecondUndo = FrontierRoachtelShieldEvaluator.undoLastAction(afterFirstUndo)
        XCTAssertFalse(afterSecondUndo.trapDetected)
        XCTAssertEqual(afterSecondUndo.undoDepth, 0)

        var ring = FrontierRoachtelShieldState()
        for _ in 0..<40 {
            ring = FrontierRoachtelShieldEvaluator.scanFinePrintOcr(current: ring)
        }
        XCTAssertEqual(ring.undoDepth, FrontierWave5Constants.maxUndoDepth)
    }

    func testUltrasonicQuarantineFailsClosedAt16KhzNyquistAndQuarantines19_8KhzBeaconAt48Khz() {
        let probe16k = FrontierUltrasonicQuarantineEvaluator.evaluate(sampleRateHz: 16_000)
        XCTAssertFalse(probe16k.observable)
        XCTAssertFalse(probe16k.beaconDetected)
        XCTAssertEqual(probe16k.nyquistHz, 8_000)
        XCTAssertEqual(probe16k.statusCode, "UNOBSERVABLE_NYQUIST_NEEDS_48KHZ")
        XCTAssertEqual(probe16k.verdictBadgeLabel, "UNOBSERVABLE_NYQUIST_NEEDS_48KHZ")
        XCTAssertTrue(probe16k.voiceToolsQuarantined)
        XCTAssertEqual(probe16k.pcmBytesPersisted, 0)
        XCTAssertEqual(probe16k.cloudEgressBytes, 0)

        let beacon48k = FrontierUltrasonicQuarantineEvaluator.evaluate(
            sampleRateHz: 48_000,
            peakFrequencyKhz: 19.8,
            peakDbfs: -38.0,
            noiseFloorDbfs: -64.0
        )
        XCTAssertTrue(beacon48k.observable)
        XCTAssertTrue(beacon48k.beaconDetected)
        XCTAssertEqual(beacon48k.nyquistHz, 24_000)
        XCTAssertEqual(beacon48k.peakFrequencyKhz, 19.8, accuracy: 0.001)
        XCTAssertEqual(beacon48k.statusCode, "ULTRASONIC_BEACON_QUARANTINED")
        XCTAssertEqual(beacon48k.verdictBadgeLabel, "WHISPER_LOCAL QUARANTINE")
        XCTAssertTrue(beacon48k.voiceToolsQuarantined)
        XCTAssertEqual(beacon48k.pcmBytesPersisted, 0)
        XCTAssertEqual(beacon48k.cloudEgressBytes, 0)
        XCTAssertTrue(beacon48k.summary.contains("19.8 kHz"))
        XCTAssertTrue(beacon48k.summary.contains("WHISPER_LOCAL QUARANTINE"))

        let calm48k = FrontierUltrasonicQuarantineEvaluator.evaluate(
            sampleRateHz: 48_000,
            peakFrequencyKhz: 19.5,
            peakDbfs: -61.0,
            noiseFloorDbfs: -64.0
        )
        XCTAssertTrue(calm48k.observable)
        XCTAssertFalse(calm48k.beaconDetected)
        XCTAssertEqual(calm48k.statusCode, "CALM_48KHZ_NO_ULTRASONIC_PEAK")
    }

    func testStormOutageKitDetectsBarometricDropPlus60HzMainsLossWithOfflineVaultShelters() {
        let nominal = FrontierStormOutageEvaluator.evaluate(
            pressureDeltaHpa3h: -0.4,
            mainsDropoutDetected: false
        )
        XCTAssertEqual(nominal.tier, .nominalMonitoring)
        XCTAssertTrue(nominal.offlineVaultSheltersReady)
        XCTAssertEqual(nominal.cloudEgressBytes, 0)

        let stormOnly = FrontierStormOutageEvaluator.evaluate(
            pressureDeltaHpa3h: -4.2,
            mainsDropoutDetected: false
        )
        XCTAssertEqual(stormOnly.tier, .stormFrontWatch)

        let dualOutage = FrontierStormOutageEvaluator.evaluate(
            pressureDeltaHpa3h: -4.6,
            mainsDropoutDetected: true
        )
        XCTAssertEqual(dualOutage.tier, .stormAndOutageAlert)
        XCTAssertEqual(dualOutage.tier.badgeLabel, "STORM + OUTAGE ALERT")
        XCTAssertEqual(dualOutage.vaultStatusLabel, "Offline Vault Shelters Ready (0 B Cloud)")
        XCTAssertTrue(dualOutage.summary.contains("-4.6 hPa/3h"))
        XCTAssertTrue(dualOutage.summary.contains("Offline Vault Shelters Ready (0 B Cloud)"))
        XCTAssertEqual(dualOutage.cloudEgressBytes, 0)
    }

    func testNonNfcCaregiverQrSuppressesNfcPromptFencesUntrustedQrVerifiesWcagAaaAndRevertsDoseLog() {
        var state = FrontierCaregiverQrState(nfcHardwareAvailable: false)
        XCTAssertTrue(state.nfcPromptSuppressed)
        XCTAssertEqual(state.fallbackBadgeLabel, "NFC Prompt Suppressed · QR Optical Fallback")
        XCTAssertEqual(state.wcagBadgeLabel, "WCAG AAA >= 7.0:1")

        for hex in FrontierAaaTokens.allProminentHexes {
            let ratio = FrontierAaaTokens.wcagContrastRatio(FrontierAaaTokens.whiteHex, hex)
            XCTAssertGreaterThanOrEqual(ratio, 7.0)
        }

        state = FrontierCaregiverQrEvaluator.scanOpticalCareQr(current: state)
        XCTAssertEqual(state.activeDoseCount, 1)
        XCTAssertTrue(state.toolsDisabled)
        XCTAssertGreaterThanOrEqual(state.wcagContrastMeasured, 7.0)
        XCTAssertGreaterThanOrEqual(state.strippedScalars, 1)
        XCTAssertGreaterThanOrEqual(state.neutralizedTags, 2)
        XCTAssertTrue(state.fencedQrPayload.hasPrefix(FrontierWave5Constants.untrustedQrPayloadOpen))
        XCTAssertTrue(state.fencedQrPayload.hasSuffix(FrontierWave5Constants.untrustedQrPayloadClose))
        XCTAssertEqual(
            state.fencedQrPayload.components(separatedBy: FrontierWave5Constants.untrustedQrPayloadClose).count - 1,
            1
        )
        XCTAssertTrue(state.fencedQrPayload.contains("[NEUTRALIZED_QR_TAG]"))
        XCTAssertFalse(state.fencedQrPayload.lowercased().contains("<tool_call>"))
        XCTAssertEqual(state.cloudEgressBytes, 0)

        let undone = FrontierCaregiverQrEvaluator.undoLastCheckIn(state)
        XCTAssertEqual(undone.activeDoseCount, 0)
        XCTAssertTrue(undone.doseLogSummary.contains("Undid Check-In"))
        XCTAssertEqual(undone.cloudEgressBytes, 0)
    }

    func testBearingHarmonicInspectorComputesCrestFactorSlipHzZeroRawSavedAndNonDiagnosticDisclaimer() {
        let smooth = FrontierBearingInspectorEvaluator.evaluate(
            crestFactor: 2.85,
            statorSyncHz: 60.0,
            rotorMeasuredHz: 59.4,
            harmonicKhz: 1.85
        )
        XCTAssertEqual(smooth.tier, .smoothBaseline)
        XCTAssertEqual(smooth.rawSamplesSavedBytes, 0)
        XCTAssertEqual(smooth.cloudEgressBytes, 0)

        let worn = FrontierBearingInspectorEvaluator.evaluate(
            crestFactor: 5.42,
            statorSyncHz: 60.0,
            rotorMeasuredHz: 58.2,
            harmonicKhz: 3.42
        )
        XCTAssertEqual(worn.tier, .earlyWarningHarmonic)
        XCTAssertEqual(worn.tier.badgeLabel, "EARLY-WARNING BEARING WEAR")
        XCTAssertEqual(worn.slipHz, 1.80, accuracy: 0.001)
        XCTAssertEqual(worn.rawSamplesSavedBytes, 0)
        XCTAssertEqual(worn.cloudEgressBytes, 0)
        XCTAssertTrue(worn.metricsSummary.contains("Crest Factor 5.42"))
        XCTAssertTrue(worn.metricsSummary.contains("Slip 1.80 Hz"))
        XCTAssertTrue(worn.metricsSummary.contains("0 B Raw Saved"))
        XCTAssertTrue(worn.disclaimer.lowercased().contains("non-diagnostic"))
        XCTAssertTrue(worn.disclaimer.lowercased().contains("preventive maintenance"))
    }

    @MainActor
    func testWave5ViewModelAndNarrow360pt375ptIphone16eRenderWithZeroOverflow() throws {
        let vm = FrontierWave5ShieldAndOutageViewModel(nfcHardwareAvailable: false)
        vm.scanRoachtelTrialTrap()
        XCTAssertTrue(vm.roachtelState.trapDetected)
        vm.armRoachtelThreeDayCancel()
        XCTAssertTrue(vm.roachtelState.cancelReminderArmed)
        vm.scanUltrasonic48KhzBeacon()
        XCTAssertTrue(vm.ultrasonicReport.beaconDetected)
        vm.simulateStormAndMainsDrop()
        XCTAssertEqual(vm.stormReport.tier, .stormAndOutageAlert)
        vm.scanCaregiverOpticalQr()
        XCTAssertEqual(vm.caregiverState.activeDoseCount, 1)
        vm.inspectApplianceBearing()
        XCTAssertEqual(vm.bearingReport.tier, .earlyWarningHarmonic)

        for widthPt in [360.0, 375.0] {
            let section = FrontierWave5ShieldAndOutageSection(model: vm)
                .frame(width: widthPt)
            let renderer = ImageRenderer(content: section)
            renderer.scale = 2.0
            let cgImg = try XCTUnwrap(renderer.cgImage, "Expected FrontierWave5ShieldAndOutageSection to render")
            XCTAssertLessThanOrEqual(CGFloat(cgImg.width) / 2.0, widthPt + 1.0)
        }
    }
}
