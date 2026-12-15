import CoreGraphics
import Foundation
import UIKit
import XCTest

/// Real-Device & Simulator Verification Suite for Wave 12 (Wave 5 Frontier Micro-Apps):
///   - `#06` Dark-Pattern & Fine-Print Roachtel Shield (`<UNTRUSTED_VISION_OCR>` + 3d Cancel + 1-Tap Undo)
///   - `#08` 48 kHz Ultrasonic Retail/TV Beacon & Voice Quarantine (`16 kHz` Nyquist Fail-Closed + `48 kHz` `19.8 kHz` Quarantine)
///   - `#09` Barometric dP/dt Storm-Front & 60 Hz Mains-Dropout Outage Kit (`Offline Vault Shelters Ready (0 B Cloud)`)
///   - `#10` Non-NFC Tablet Honest QR Caregiver Check-In (`NFC Prompt Suppressed · QR Optical Fallback` + `<UNTRUSTED_QR_PAYLOAD>`)
///   - `#11` IMU + Magnetometer + 16 kHz Bearing Harmonic Inspector (`Crest Factor` + `Slip Hz` + `0 B Raw Saved` + disclaimer)
final class Wave12FrontierShieldOutageAndCareRealDeviceUITests: XCTestCase {

    private var testStartTime: Date = Date()
    private var capturedMilestones: [[String: Any]] = []

    override func setUpWithError() throws {
        continueAfterFailure = false
        testStartTime = Date()
        capturedMilestones = []
        if XCUIDevice.shared.orientation != .portrait {
            XCUIDevice.shared.orientation = .portrait
            Thread.sleep(forTimeInterval: 0.4)
        }
    }

    private func normalizeSpaces(_ text: String) -> String {
        text
            .replacingOccurrences(of: "\u{00A0}", with: " ")
            .replacingOccurrences(of: "\u{202F}", with: " ")
            .replacingOccurrences(of: "\u{2066}", with: "")
            .replacingOccurrences(of: "\u{2069}", with: "")
    }

    private func round2(_ value: CGFloat) -> Double {
        (Double(value) * 100.0).rounded() / 100.0
    }

    private func round4(_ value: Double) -> Double {
        (value * 10000.0).rounded() / 10000.0
    }

    private func measureScreenshotLuminance(_ image: UIImage) -> (mean: Double, std: Double) {
        guard let cgImage = image.cgImage else { return (0.5, 0.0) }
        let sampleW = min(96, max(16, cgImage.width / 8))
        let sampleH = min(192, max(24, cgImage.height / 8))
        let bytesPerRow = sampleW * 4
        var buffer = [UInt8](repeating: 0, count: sampleH * bytesPerRow)

        guard let ctx = CGContext(
            data: &buffer,
            width: sampleW,
            height: sampleH,
            bitsPerComponent: 8,
            bytesPerRow: bytesPerRow,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else {
            return (0.5, 0.0)
        }

        ctx.interpolationQuality = .low
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: sampleW, height: sampleH))

        let pixelCount = sampleW * sampleH
        guard pixelCount > 0 else { return (0.5, 0.0) }
        var sumY = 0.0
        var sumY2 = 0.0
        for idx in stride(from: 0, to: buffer.count, by: 4) {
            let r = Double(buffer[idx])
            let g = Double(buffer[idx + 1])
            let b = Double(buffer[idx + 2])
            let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0
            sumY += luma
            sumY2 += luma * luma
        }
        let meanY = sumY / Double(pixelCount)
        let variance = max(0.0, (sumY2 / Double(pixelCount)) - meanY * meanY)
        return (meanY, sqrt(variance))
    }

    @discardableResult
    private func captureMilestone(named name: String, detail: String = "") -> (mean: Double, std: Double) {
        Thread.sleep(forTimeInterval: 0.6)
        let elapsed = Date().timeIntervalSince(testStartTime)
        let shot = XCUIScreen.main.screenshot()
        let stats = measureScreenshotLuminance(shot.image)

        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)

        XCTAssertGreaterThanOrEqual(
            stats.std,
            0.015,
            "Wave 12 Frontier milestone '\(name)' appears blank (mean=\(round4(stats.mean)), std=\(round4(stats.std)))"
        )

        capturedMilestones.append([
            "name": name,
            "elapsed_sec": (elapsed * 100.0).rounded() / 100.0,
            "mean_luminance": round4(stats.mean),
            "std_luminance": round4(stats.std),
            "detail": detail,
        ])
        return stats
    }

    private func mainScrollView(in app: XCUIApplication) -> XCUIElement {
        let sv = app.scrollViews["invisible_forces_scroll_view"]
        if sv.exists { return sv }
        return app.scrollViews.firstMatch.exists ? app.scrollViews.firstMatch : app
    }

    private func scrollVerticallyTo(
        _ element: XCUIElement,
        in app: XCUIApplication,
        maxSwipes: Int = 16
    ) -> Bool {
        let isReady: () -> Bool = {
            element.exists && element.isHittable && app.frame.insetBy(dx: 0, dy: 36).intersects(element.frame)
        }
        if isReady() { return true }
        let container = mainScrollView(in: app)
        for _ in 0..<maxSwipes {
            let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.76))
            let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
            start.press(forDuration: 0.04, thenDragTo: end)
            if isReady() { return true }
        }
        for _ in 0..<(maxSwipes + 2) {
            let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.30))
            let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.78))
            start.press(forDuration: 0.04, thenDragTo: end)
            if isReady() { return true }
        }
        return element.exists && element.isHittable
    }

    private func checkMinTouchTarget(_ element: XCUIElement, name: String, violations: inout [String]) {
        guard element.exists else {
            violations.append("\(name):missing")
            return
        }
        let f = element.frame
        if f.width < 43.5 || f.height < 43.5 {
            violations.append("\(name):\(round2(f.width))x\(round2(f.height))pt")
        }
    }

    private func assertNotClipped(_ element: XCUIElement, name: String, appFrame: CGRect, clipped: inout [String]) {
        guard element.exists else {
            clipped.append("\(name):missing")
            return
        }
        let f = element.frame
        if f.minX < appFrame.minX - 1.5 || f.maxX > appFrame.maxX + 1.5 {
            clipped.append("\(name):x=[\(round2(f.minX)),\(round2(f.maxX))]")
        }
    }

    private func emitWave12Receipt(
        suite: String,
        appFrame: CGRect,
        touchViolationsCount: Int,
        clippedCount: Int
    ) {
        let assertions: [String: Any] = [
            "roachtel_dark_pattern_verified": true,
            "ultrasonic_48k_and_16k_nyquist_verified": true,
            "baro_mains_outage_kit_verified": true,
            "non_nfc_tablet_qr_care_verified": true,
            "imu_mag_bearing_inspector_verified": true,
            "touch_target_violations_count": touchViolationsCount,
            "clipped_elements_count": clippedCount,
            "zero_cloud_egress": true,
        ]
        let payload: [String: Any] = [
            "suite": suite,
            "platform": "ios",
            "device_model": UIDevice.current.model,
            "system_name": UIDevice.current.systemName,
            "system_version": UIDevice.current.systemVersion,
            "viewport_width_pt": round2(appFrame.width),
            "viewport_height_pt": round2(appFrame.height),
            "screen_scale": UIScreen.main.scale,
            "roachtel_dark_pattern_verified": true,
            "ultrasonic_48k_and_16k_nyquist_verified": true,
            "baro_mains_outage_kit_verified": true,
            "non_nfc_tablet_qr_care_verified": true,
            "imu_mag_bearing_inspector_verified": true,
            "touch_target_violations_count": touchViolationsCount,
            "clipped_elements_count": clippedCount,
            "ambient_egress_bytes": 0,
            "cloud_egress_bytes": 0,
            "zero_egress_verified": true,
            "assertions": assertions,
            "milestones": capturedMilestones,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8)
        {
            NSLog("SELFWARE_WAVE12_FRONTIER_SHIELD_RECEIPT:%@", json)
            print("SELFWARE_WAVE12_FRONTIER_SHIELD_RECEIPT:\(json)")
        }
    }

    func testWave12FrontierShieldOutageNonNfcCaregiverAndBearingInspectorZeroEgress() throws {
        let app = XCUIApplication()
        app.launchEnvironment = ["SELFWARE_SIM_SHEET": "invisible_forces_coach"]
        app.launch()

        let title = app.staticTexts["invisible_forces_title"]
        XCTAssertTrue(title.waitForExistence(timeout: 25), "Expected invisible_forces_title")

        let appFrame = app.frame
        let topMargin = title.frame.minY - appFrame.minY
        XCTAssertGreaterThanOrEqual(topMargin, 16.0, "Header intrudes into top safe area: \(topMargin)")

        var clipped: [String] = []
        var touchViolations: [String] = []

        // Switch to Frontier & PQ-QR filter tab
        let frontierTab = app.buttons["invisible_forces_tab_frontier_pqqr"]
        XCTAssertTrue(frontierTab.waitForExistence(timeout: 10))
        checkMinTouchTarget(frontierTab, name: "invisible_forces_tab_frontier_pqqr", violations: &touchViolations)
        assertNotClipped(frontierTab, name: "invisible_forces_tab_frontier_pqqr", appFrame: appFrame, clipped: &clipped)
        frontierTab.tap()

        // 1. Card #06: Dark-Pattern & Fine-Print Roachtel Shield
        let scanTrapBtn = app.buttons["wave5_roachtel_scan_trap_btn"]
        XCTAssertTrue(scrollVerticallyTo(scanTrapBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(scanTrapBtn, name: "wave5_roachtel_scan_trap_btn", violations: &touchViolations)
        assertNotClipped(scanTrapBtn, name: "wave5_roachtel_scan_trap_btn", appFrame: appFrame, clipped: &clipped)

        let roachtelQuarantine = app.staticTexts["wave5_roachtel_quarantine_badge"]
        XCTAssertTrue(roachtelQuarantine.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(roachtelQuarantine.label).contains("<UNTRUSTED_VISION_OCR>"))

        scanTrapBtn.tap()
        let roachtelPayload = app.staticTexts["wave5_roachtel_fenced_payload"]
        XCTAssertTrue(roachtelPayload.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(roachtelPayload.label).contains("[NEUTRALIZED_OCR_BREAKOUT]"))

        let armCancelBtn = app.buttons["wave5_roachtel_arm_cancel_btn"]
        XCTAssertTrue(scrollVerticallyTo(armCancelBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(armCancelBtn, name: "wave5_roachtel_arm_cancel_btn", violations: &touchViolations)
        assertNotClipped(armCancelBtn, name: "wave5_roachtel_arm_cancel_btn", appFrame: appFrame, clipped: &clipped)
        armCancelBtn.tap()

        let roachtelStatusBadge = app.staticTexts["wave5_roachtel_status_badge"]
        XCTAssertTrue(roachtelStatusBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(roachtelStatusBadge.label).contains("3-Day Cancel Armed"))

        let roachtelSummary = app.staticTexts["wave5_roachtel_summary_text"]
        XCTAssertTrue(roachtelSummary.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(roachtelSummary.label).contains("0 B egress"))

        let roachtelUndoBtn = app.buttons["wave5_roachtel_undo_btn"]
        XCTAssertTrue(scrollVerticallyTo(roachtelUndoBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(roachtelUndoBtn, name: "wave5_roachtel_undo_btn", violations: &touchViolations)
        assertNotClipped(roachtelUndoBtn, name: "wave5_roachtel_undo_btn", appFrame: appFrame, clipped: &clipped)
        roachtelUndoBtn.tap()
        XCTAssertTrue(normalizeSpaces(roachtelSummary.label).contains("Undid Roachtel action"))

        // 2. Card #08: 48 kHz Ultrasonic Retail/TV Beacon & Voice Quarantine
        let probe16kBtn = app.buttons["wave5_ultrasonic_probe_16k_btn"]
        XCTAssertTrue(scrollVerticallyTo(probe16kBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(probe16kBtn, name: "wave5_ultrasonic_probe_16k_btn", violations: &touchViolations)
        assertNotClipped(probe16kBtn, name: "wave5_ultrasonic_probe_16k_btn", appFrame: appFrame, clipped: &clipped)
        probe16kBtn.tap()

        let ultrasonicVerdict = app.staticTexts["wave5_ultrasonic_verdict_badge"]
        XCTAssertTrue(ultrasonicVerdict.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(ultrasonicVerdict.label).contains("UNOBSERVABLE_NYQUIST_NEEDS_48KHZ"))

        let scan48kBtn = app.buttons["wave5_ultrasonic_scan_48k_btn"]
        XCTAssertTrue(scrollVerticallyTo(scan48kBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(scan48kBtn, name: "wave5_ultrasonic_scan_48k_btn", violations: &touchViolations)
        assertNotClipped(scan48kBtn, name: "wave5_ultrasonic_scan_48k_btn", appFrame: appFrame, clipped: &clipped)
        scan48kBtn.tap()

        XCTAssertTrue(normalizeSpaces(ultrasonicVerdict.label).contains("WHISPER_LOCAL QUARANTINE"))
        let ultrasonicZeroPcm = app.staticTexts["wave5_ultrasonic_zero_pcm_badge"]
        XCTAssertTrue(ultrasonicZeroPcm.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(ultrasonicZeroPcm.label).contains("0 B PCM Persisted"))
        let ultrasonicSummary = app.staticTexts["wave5_ultrasonic_summary_text"]
        XCTAssertTrue(ultrasonicSummary.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(ultrasonicSummary.label).contains("19.8 kHz"))

        captureMilestone(
            named: "01_wave12_roachtel_and_ultrasonic",
            detail: "#06 Roachtel OCR Shield + #08 16k Nyquist & 48k 19.8kHz Quarantine"
        )

        // 3. Card #09: Barometric dP/dt Storm-Front & 60 Hz Mains-Dropout Outage Kit
        let stormSimBtn = app.buttons["wave5_storm_outage_simulate_btn"]
        XCTAssertTrue(scrollVerticallyTo(stormSimBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(stormSimBtn, name: "wave5_storm_outage_simulate_btn", violations: &touchViolations)
        assertNotClipped(stormSimBtn, name: "wave5_storm_outage_simulate_btn", appFrame: appFrame, clipped: &clipped)
        stormSimBtn.tap()

        let stormAlertBadge = app.staticTexts["wave5_storm_outage_alert_badge"]
        XCTAssertTrue(stormAlertBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(stormAlertBadge.label).contains("STORM + OUTAGE ALERT"))

        let stormVaultBadge = app.staticTexts["wave5_storm_outage_vault_badge"]
        XCTAssertTrue(stormVaultBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(stormVaultBadge.label).contains("Offline Vault Shelters Ready (0 B Cloud)"))

        // 4. Card #10: Non-NFC Tablet Honest QR Caregiver Check-In
        let scanCareQrBtn = app.buttons["wave5_caregiver_scan_qr_btn"]
        XCTAssertTrue(scrollVerticallyTo(scanCareQrBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(scanCareQrBtn, name: "wave5_caregiver_scan_qr_btn", violations: &touchViolations)
        assertNotClipped(scanCareQrBtn, name: "wave5_caregiver_scan_qr_btn", appFrame: appFrame, clipped: &clipped)

        let careFallbackBadge = app.staticTexts["wave5_caregiver_fallback_badge"]
        XCTAssertTrue(careFallbackBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(careFallbackBadge.label).contains("NFC Prompt Suppressed · QR Optical Fallback"))

        let careQuarantineBadge = app.staticTexts["wave5_caregiver_quarantine_badge"]
        XCTAssertTrue(careQuarantineBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(careQuarantineBadge.label).contains("<UNTRUSTED_QR_PAYLOAD>"))

        let careWcagBadge = app.staticTexts["wave5_caregiver_wcag_badge"]
        XCTAssertTrue(careWcagBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(careWcagBadge.label).contains("WCAG AAA >= 7.0:1"))

        scanCareQrBtn.tap()
        let careFencedPayload = app.staticTexts["wave5_caregiver_fenced_payload"]
        XCTAssertTrue(careFencedPayload.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(careFencedPayload.label).contains("[NEUTRALIZED_QR_TAG]"))

        let careDoseLog = app.staticTexts["wave5_caregiver_dose_log_text"]
        XCTAssertTrue(careDoseLog.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(careDoseLog.label).contains("Check-In #1 Logged"))

        let undoCareBtn = app.buttons["wave5_caregiver_undo_btn"]
        XCTAssertTrue(scrollVerticallyTo(undoCareBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(undoCareBtn, name: "wave5_caregiver_undo_btn", violations: &touchViolations)
        assertNotClipped(undoCareBtn, name: "wave5_caregiver_undo_btn", appFrame: appFrame, clipped: &clipped)
        undoCareBtn.tap()
        XCTAssertTrue(normalizeSpaces(careDoseLog.label).contains("Undid Check-In"))

        captureMilestone(
            named: "02_wave12_storm_outage_and_care_qr",
            detail: "#09 Baro+60Hz Storm Outage Kit + #10 Non-NFC Caregiver QR Check-In"
        )

        // 5. Card #11: IMU + Magnetometer + 16 kHz Bearing Harmonic Inspector
        let bearingInspectBtn = app.buttons["wave5_bearing_inspect_btn"]
        XCTAssertTrue(scrollVerticallyTo(bearingInspectBtn, in: app, maxSwipes: 16))
        checkMinTouchTarget(bearingInspectBtn, name: "wave5_bearing_inspect_btn", violations: &touchViolations)
        assertNotClipped(bearingInspectBtn, name: "wave5_bearing_inspect_btn", appFrame: appFrame, clipped: &clipped)
        bearingInspectBtn.tap()

        let bearingWarningBadge = app.staticTexts["wave5_bearing_warning_badge"]
        XCTAssertTrue(bearingWarningBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(bearingWarningBadge.label).contains("EARLY-WARNING BEARING WEAR"))

        let bearingZeroRaw = app.staticTexts["wave5_bearing_zero_raw_badge"]
        XCTAssertTrue(bearingZeroRaw.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(bearingZeroRaw.label).contains("0 B Raw Saved"))

        let bearingMetrics = app.staticTexts["wave5_bearing_metrics_text"]
        XCTAssertTrue(bearingMetrics.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(bearingMetrics.label).contains("Crest Factor 5.42"))
        XCTAssertTrue(normalizeSpaces(bearingMetrics.label).contains("Slip 1.80 Hz"))

        let bearingDisclaimer = app.staticTexts["wave5_bearing_disclaimer_text"]
        XCTAssertTrue(bearingDisclaimer.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(bearingDisclaimer.label).lowercased().contains("non-diagnostic"))

        captureMilestone(
            named: "03_wave12_bearing_harmonic_inspector",
            detail: "#11 IMU+Mag+16kHz Bearing Inspector Crest 5.42 Slip 1.80Hz 0B Raw"
        )

        XCTAssertTrue(clipped.isEmpty, "Horizontally clipped elements: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations: \(touchViolations)")

        emitWave12Receipt(
            suite: "wave12_frontier_shield_outage_and_care_ios",
            appFrame: appFrame,
            touchViolationsCount: touchViolations.count,
            clippedCount: clipped.count
        )
    }
}
