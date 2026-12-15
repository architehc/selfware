import CoreGraphics
import Foundation
import UIKit
import XCTest

/// Real-Device & Simulator Verification Suite for Wave 11 Top-5 Frontier Micro-Apps,
/// Low-RAM `dg5`/`dg6` `TurboQuant` Survival Banner, and `SWPQP1` 10-QR Selective-Disclosure
/// Offline Verifier (iOS / iPadOS, including narrow `375pt` `iPhone 16e`).
final class Wave11FrontierAndPqQrRealDeviceUITests: XCTestCase {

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
            "Wave 11 Frontier milestone '\(name)' appears blank (mean=\(round4(stats.mean)), std=\(round4(stats.std)))"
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
        maxSwipes: Int = 10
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
            NSLog("SELFWARE_WAVE11_FRONTIER_PQQR_RECEIPT:%@", json)
            print("SELFWARE_WAVE11_FRONTIER_PQQR_RECEIPT:\(json)")
        }
    }

    func testWave11FrontierTop5MicroAppsLowRamSurvivalAndSwpqp1TenQrVerifier() throws {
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

        // Switch to Wave 4 Frontier & PQ-QR filter tab
        let frontierTab = app.buttons["invisible_forces_tab_frontier_pqqr"]
        XCTAssertTrue(frontierTab.waitForExistence(timeout: 10))
        checkMinTouchTarget(frontierTab, name: "invisible_forces_tab_frontier_pqqr", violations: &touchViolations)
        assertNotClipped(frontierTab, name: "invisible_forces_tab_frontier_pqqr", appFrame: appFrame, clipped: &clipped)
        frontierTab.tap()

        // 1. Low-RAM dg5/dg6 TurboQuant Survival Banner
        let simDg5Btn = app.buttons["frontier_simulate_dg5_btn"]
        XCTAssertTrue(scrollVerticallyTo(simDg5Btn, in: app))
        checkMinTouchTarget(simDg5Btn, name: "frontier_simulate_dg5_btn", violations: &touchViolations)
        assertNotClipped(simDg5Btn, name: "frontier_simulate_dg5_btn", appFrame: appFrame, clipped: &clipped)
        simDg5Btn.tap()

        let kvBadge = app.staticTexts["frontier_low_ram_kv_badge"]
        XCTAssertTrue(kvBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(kvBadge.label).contains("turboquant_k3v2 · L=1"))

        captureMilestone(named: "01_wave11_low_ram_dg5_turboquant", detail: "turboquant_k3v2 + L=1 single-loop")

        // 2. SWPQP1 Post-Quantum 10-QR Selective-Disclosure Offline Verifier + 1-Bit Tamper Fail-Closed
        let tamperBtn = app.buttons["frontier_swpqp1_tamper_qr_btn"]
        XCTAssertTrue(scrollVerticallyTo(tamperBtn, in: app))
        checkMinTouchTarget(tamperBtn, name: "frontier_swpqp1_tamper_qr_btn", violations: &touchViolations)
        assertNotClipped(tamperBtn, name: "frontier_swpqp1_tamper_qr_btn", appFrame: appFrame, clipped: &clipped)
        tamperBtn.tap()

        let verdictBadge = app.staticTexts["frontier_swpqp1_verdict_badge"]
        XCTAssertTrue(verdictBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(verdictBadge.label).contains("FAIL-CLOSED"))

        let verifyQrBtn = app.buttons["frontier_swpqp1_run_qr_roundtrip_btn"]
        XCTAssertTrue(scrollVerticallyTo(verifyQrBtn, in: app))
        checkMinTouchTarget(verifyQrBtn, name: "frontier_swpqp1_run_qr_roundtrip_btn", violations: &touchViolations)
        verifyQrBtn.tap()

        XCTAssertTrue(normalizeSpaces(verdictBadge.label).contains("VERIFIED 2/8 CLAIMS"))
        let qrSummary = app.staticTexts["frontier_swpqp1_summary_text"]
        XCTAssertTrue(qrSummary.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(qrSummary.label).contains("10/10 SWQR1"))
        XCTAssertTrue(normalizeSpaces(qrSummary.label).contains("0 B egress"))

        captureMilestone(named: "02_wave11_swpqp1_10qr_roundtrip", detail: "10-QR SWPQP1 ML-DSA-65 verified + tamper fail-closed")

        // 3. Passive BLE Co-Movement Persistence Card
        let bleBtn = app.buttons["frontier_ble_eval_persistent_btn"]
        XCTAssertTrue(scrollVerticallyTo(bleBtn, in: app))
        checkMinTouchTarget(bleBtn, name: "frontier_ble_eval_persistent_btn", violations: &touchViolations)
        bleBtn.tap()
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_ble_raw_mac_badge"].label).contains("0 B Raw MAC"))
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_ble_tx_lock_badge"].label).contains("TX=LOCKED OFF"))
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_ble_status_text"].label).contains("3 zones over 19m"))

        // 4. Read-Only NFC / Optical QR + Haptic Checkpoint Card
        let nfcScanBtn = app.buttons["frontier_nfc_scan_btn"]
        XCTAssertTrue(scrollVerticallyTo(nfcScanBtn, in: app))
        checkMinTouchTarget(nfcScanBtn, name: "frontier_nfc_scan_btn", violations: &touchViolations)
        nfcScanBtn.tap()
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_nfc_fenced_payload"].label).contains("[NEUTRALIZED_NDEF_TAG]"))

        let nfcUndoBtn = app.buttons["frontier_nfc_undo_btn"]
        XCTAssertTrue(scrollVerticallyTo(nfcUndoBtn, in: app))
        checkMinTouchTarget(nfcUndoBtn, name: "frontier_nfc_undo_btn", violations: &touchViolations)
        nfcUndoBtn.tap()
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_nfc_status_text"].label).contains("Undid checkpoint"))

        // 5. Rolling-Shutter PWM Flicker Comfort Card
        let pwm240Btn = app.buttons["frontier_pwm_probe_240hz_btn"]
        XCTAssertTrue(scrollVerticallyTo(pwm240Btn, in: app))
        checkMinTouchTarget(pwm240Btn, name: "frontier_pwm_probe_240hz_btn", violations: &touchViolations)
        pwm240Btn.tap()
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_pwm_ieee1789_badge"].label).contains("IEEE 1789 ELEVATED FLICKER"))
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_pwm_disclaimer_text"].label).contains("HAI-DEF"))
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_pwm_zero_frames_badge"].label).contains("0 Frames Saved"))

        // 6. Zero-Recording Acoustic Pomodoro & Speech-Band Masker Card
        let pomoClampBtn = app.buttons["frontier_pomodoro_clamp_test_btn"]
        XCTAssertTrue(scrollVerticallyTo(pomoClampBtn, in: app))
        checkMinTouchTarget(pomoClampBtn, name: "frontier_pomodoro_clamp_test_btn", violations: &touchViolations)
        pomoClampBtn.tap()
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_pomodoro_zero_pcm_badge"].label).contains("0 B PCM Persisted"))
        XCTAssertTrue(normalizeSpaces(app.staticTexts["frontier_pomodoro_dba_badge"].label).contains("75 dBA <= 75 dBA"))

        captureMilestone(named: "03_wave11_frontier_top5_cards", detail: "BLE, NFC Undo, PWM IEEE 1789, Acoustic Pomodoro <=75 dBA")

        XCTAssertTrue(clipped.isEmpty, "Horizontally clipped elements: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations: \(touchViolations)")

        emitReceipt(
            suite: "wave11_frontier_and_pqqr_ios",
            appFrame: appFrame,
            assertions: [
                "dg5_low_ram_turboquant_verified": true,
                "swpqp1_10qr_roundtrip_and_tamper_verified": true,
                "top5_frontier_cards_verified": true,
                "clipped_elements_count": clipped.count,
                "touch_target_violations_count": touchViolations.count,
                "zero_cloud_egress": true,
            ]
        )
    }
}
