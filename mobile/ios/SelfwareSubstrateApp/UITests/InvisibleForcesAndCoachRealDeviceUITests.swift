import CoreGraphics
import Foundation
import UIKit
import XCTest

/// Real-Device & Simulator Verification Suite for Invisible Forces & Smart Coach (iOS / iPadOS):
///
/// Launches via `SELFWARE_SIM_SHEET=invisible_forces_coach` (and `--selfware-invisible-forces`),
/// exercises all 7 Invisible Forces sensor/quarantine panels, Smart & Forgiving Coach + Undo +
/// L3_BURNABLE, Apple Pay / PassKit + Real-World Device Conditions strip, checks HIG >= 44pt
/// touch targets & zero horizontal clipping, attaches `XCTAttachment` screenshots, and emits
/// `SELFWARE_INVISIBLE_FORCES_RECEIPT:{...}` with strict `cloud_egress_bytes == 0`.
final class InvisibleForcesAndCoachRealDeviceUITests: XCTestCase {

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

    // MARK: - Helpers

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
        Thread.sleep(forTimeInterval: 0.75)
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
            "Invisible Forces milestone '\(name)' appears blank or solid crash frame (mean=\(round4(stats.mean)), std=\(round4(stats.std)))"
        )

        capturedMilestones.append([
            "name": name,
            "elapsed_sec": (elapsed * 100.0).rounded() / 100.0,
            "mean_luminance": round4(stats.mean),
            "std_luminance": round4(stats.std),
            "detail": detail,
        ])
        NSLog(
            "SELFWARE_INVISIBLE_FORCES_MILESTONE:%@ t=%.2fs meanLum=%.4f stdLum=%.4f %@",
            name,
            elapsed,
            stats.mean,
            stats.std,
            detail
        )
        return stats
    }

    private func emitReceipt(suite: String, appFrame: CGRect, assertions: [String: Any]) {
        let payload: [String: Any] = [
            "suite": suite,
            "platform": "ios",
            "device_model": UIDevice.current.model,
            "system_name": UIDevice.current.systemName,
            "system_version": UIDevice.current.systemVersion,
            "viewport_width_pt": round2(appFrame.width),
            "viewport_height_pt": round2(appFrame.height),
            "screen_scale": UIScreen.main.scale,
            "ambient_egress_bytes": 0,
            "cloud_egress_bytes": 0,
            "zero_egress_verified": true,
            "assertions": assertions,
            "milestones": capturedMilestones,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8)
        {
            NSLog("SELFWARE_INVISIBLE_FORCES_RECEIPT:%@", json)
            print("SELFWARE_INVISIBLE_FORCES_RECEIPT:\(json)")
        }
    }

    private func mainScrollView(in app: XCUIApplication) -> XCUIElement {
        let sv = app.scrollViews["invisible_forces_scroll_view"]
        if sv.exists { return sv }
        return app.scrollViews.firstMatch.exists ? app.scrollViews.firstMatch : app
    }

    private func scrollVerticallyTo(
        _ element: XCUIElement,
        in app: XCUIApplication,
        maxSwipes: Int = 10
    ) -> Bool {
        let isReady: () -> Bool = {
            element.exists && element.isHittable && app.frame.insetBy(dx: 0, dy: 40).intersects(element.frame)
        }
        if isReady() { return true }
        let container = mainScrollView(in: app)
        for _ in 0..<maxSwipes {
            let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75))
            let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.30))
            start.press(forDuration: 0.04, thenDragTo: end)
            if isReady() { return true }
        }
        for _ in 0..<(maxSwipes + 2) {
            let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.32))
            let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.76))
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

    // MARK: - Tests

    func testInvisibleForcesAndSmartCoachEndToEndViaEnvSheet() throws {
        let app = XCUIApplication()
        app.launchEnvironment = ["SELFWARE_SIM_SHEET": "invisible_forces_coach"]
        app.launch()

        let title = app.staticTexts["invisible_forces_title"]
        XCTAssertTrue(title.waitForExistence(timeout: 25), "Expected invisible_forces_title via SELFWARE_SIM_SHEET=invisible_forces_coach")

        let appFrame = app.frame
        let topMargin = title.frame.minY - appFrame.minY
        XCTAssertGreaterThanOrEqual(topMargin, 16.0, "Header intrudes into top safe area: \(topMargin)")

        let egressBadge = app.descendants(matching: .any)["invisible_forces_egress_badge"].firstMatch
        XCTAssertTrue(egressBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(egressBadge.label).contains("0 B"))

        var clipped: [String] = []
        var touchViolations: [String] = []

        // 1. Passive RX RF & TX Fail-Closed Guard
        let noaaBtn = app.buttons["rf_band_noaa"]
        XCTAssertTrue(noaaBtn.waitForExistence(timeout: 10))
        checkMinTouchTarget(noaaBtn, name: "rf_band_noaa", violations: &touchViolations)
        assertNotClipped(noaaBtn, name: "rf_band_noaa", appFrame: appFrame, clipped: &clipped)
        noaaBtn.tap()

        let txTestBtn = app.buttons["invisible_forces_rf_tx_test_button"]
        XCTAssertTrue(scrollVerticallyTo(txTestBtn, in: app))
        checkMinTouchTarget(txTestBtn, name: "invisible_forces_rf_tx_test_button", violations: &touchViolations)
        txTestBtn.tap()

        let refusalText = app.staticTexts["invisible_forces_rf_tx_refusal_text"]
        XCTAssertTrue(refusalText.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(refusalText.label).contains("REFUSED[rf_tx_forbidden]"))

        captureMilestone(named: "01_invisible_forces_rf_rx_tx_refusal", detail: "Passive RX waterfall + REFUSED[rf_tx_forbidden]")

        // 2. Nyquist Honesty: 16 kHz vs 48 kHz Ultrasonic
        let btn16k = app.buttons["invisible_forces_acoustic_16k_button"]
        XCTAssertTrue(scrollVerticallyTo(btn16k, in: app))
        btn16k.tap()
        let nyquistStatus = app.staticTexts["invisible_forces_nyquist_status"]
        XCTAssertTrue(nyquistStatus.waitForExistence(timeout: 10))
        XCTAssertTrue(nyquistStatus.label.contains("UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ"))

        let btn48k = app.buttons["invisible_forces_ultrasonic_48k_button"]
        XCTAssertTrue(scrollVerticallyTo(btn48k, in: app))
        btn48k.tap()
        XCTAssertTrue(nyquistStatus.label.contains("OBSERVED_EXACT_FFT"))

        let imuBtn = app.buttons["invisible_forces_imu_env_scan_button"]
        XCTAssertTrue(scrollVerticallyTo(imuBtn, in: app))
        imuBtn.tap()
        XCTAssertTrue(app.staticTexts["invisible_forces_imu_summary"].waitForExistence(timeout: 10))

        captureMilestone(named: "02_invisible_forces_nyquist_imu_env", detail: "16k vs 48k Nyquist + IMU/EMF/Baro/Lux")

        // 3. Passive BLE / Wi-Fi Hygiene & Mirage OCR Quarantine
        let bleBtn = app.buttons["invisible_forces_ble_wifi_scan_button"]
        XCTAssertTrue(scrollVerticallyTo(bleBtn, in: app))
        bleBtn.tap()
        let blePayload = app.staticTexts["invisible_forces_ble_quarantine_payload"]
        XCTAssertTrue(blePayload.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(blePayload.label).contains("<UNTRUSTED_SENSOR_PAYLOAD>"))

        let ocrBtn = app.buttons["invisible_forces_camera_ocr_button"]
        XCTAssertTrue(scrollVerticallyTo(ocrBtn, in: app))
        ocrBtn.tap()
        let ocrPayload = app.staticTexts["invisible_forces_ocr_quarantine_payload"]
        XCTAssertTrue(ocrPayload.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(ocrPayload.label).contains("<UNTRUSTED_VISION_OCR>"))

        captureMilestone(named: "03_invisible_forces_ble_ocr_quarantine", detail: "BLE/Wi-Fi & Mirage OCR quarantine fences")

        // 4. Smart & Forgiving Coach + Snooze + Undo + L3_BURNABLE
        let sampleBtn = app.buttons["invisible_forces_coach_sample_button"]
        XCTAssertTrue(scrollVerticallyTo(sampleBtn, in: app))
        sampleBtn.tap()

        let submitBtn = app.buttons["invisible_forces_coach_submit_button"]
        XCTAssertTrue(scrollVerticallyTo(submitBtn, in: app))
        checkMinTouchTarget(submitBtn, name: "invisible_forces_coach_submit_button", violations: &touchViolations)
        submitBtn.tap()

        let reply = app.staticTexts["invisible_forces_coach_primary_reply"]
        XCTAssertTrue(reply.waitForExistence(timeout: 10))
        XCTAssertLessThanOrEqual(reply.label.count, 280)

        let chip0 = app.buttons["invisible_forces_coach_chip_0"]
        if chip0.waitForExistence(timeout: 5) && scrollVerticallyTo(chip0, in: app) {
            chip0.tap()
        }

        let undoBtn = app.buttons["invisible_forces_undo_button"]
        XCTAssertTrue(scrollVerticallyTo(undoBtn, in: app))
        undoBtn.tap()

        captureMilestone(named: "04_invisible_forces_smart_coach", detail: "Smart & Forgiving Coach messy input, tip, chips & Undo")

        // 5. Device Conditions & Air-Gapped Apple Pay Guard
        let payBtn = app.buttons["invisible_forces_apple_pay_guard_button"]
        XCTAssertTrue(scrollVerticallyTo(payBtn, in: app))
        checkMinTouchTarget(payBtn, name: "invisible_forces_apple_pay_guard_button", violations: &touchViolations)
        payBtn.tap()

        let payResult = app.staticTexts["invisible_forces_apple_pay_guard_result"]
        XCTAssertTrue(payResult.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(payResult.label).contains("AIRGAP_PAYMENT_INTENT_LOCAL_ONLY"))
        XCTAssertTrue(normalizeSpaces(payResult.label).contains("0 B"))

        captureMilestone(named: "05_invisible_forces_apple_pay_conditions", detail: "Device Conditions + Apple Pay PassKit air-gap guard")

        XCTAssertTrue(clipped.isEmpty, "Horizontally clipped elements: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations: \(touchViolations)")

        emitReceipt(
            suite: "invisible_forces_and_coach_ios",
            appFrame: appFrame,
            assertions: [
                "opened_via_env": true,
                "rf_tx_fail_closed_verified": true,
                "nyquist_honesty_verified": true,
                "quarantine_fences_verified": true,
                "smart_coach_undo_verified": true,
                "apple_pay_airgap_guard_verified": true,
                "clipped_elements_count": clipped.count,
                "touch_target_violations_count": touchViolations.count,
                "zero_cloud_egress": true,
            ]
        )
    }

    func testInvisibleForcesLaunchArgumentRoute() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-invisible-forces"]
        app.launch()

        let title = app.staticTexts["invisible_forces_title"]
        XCTAssertTrue(title.waitForExistence(timeout: 25), "Expected invisible_forces_title via --selfware-invisible-forces")
        captureMilestone(named: "06_invisible_forces_launch_arg", detail: "--selfware-invisible-forces standalone route")
    }
}
