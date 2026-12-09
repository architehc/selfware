import XCTest

final class DeviceLibraryAndEndpointProbeUITests: XCTestCase {

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    func testRealDeviceLibrariesFrameworksAndEndpointsProbe() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-device-probe"]
        app.launch()

        let doneBadge = app.staticTexts["probe_status_done"]
        XCTAssertTrue(doneBadge.waitForExistence(timeout: 35), "Expected probe_status_done on real Apple device")

        let payloadEl = app.staticTexts["probe_json_payload"]
        XCTAssertTrue(payloadEl.waitForExistence(timeout: 10), "Expected probe_json_payload element")
        let payload = payloadEl.label
        XCTAssertTrue(payload.count > 200, "Expected full probe JSON payload, got \(payload.count) chars")

        // Attach the full JSON cleanly and also log chunked lines into XCTest activity stream
        let jsonAttachment = XCTAttachment(string: payload)
        jsonAttachment.name = "selfware_device_probe.json"
        jsonAttachment.lifetime = .keepAlways
        add(jsonAttachment)

        let chunkSize = 800
        let chars = Array(payload)
        let total = max(1, (chars.count + chunkSize - 1) / chunkSize)
        XCTContext.runActivity(named: "SELFWARE_DEVICE_PROBE_BEGIN:chunks=\(total):bytes=\(chars.count)") { _ in
            for idx in 0..<total {
                let start = idx * chunkSize
                let end = min(start + chunkSize, chars.count)
                let piece = String(chars[start..<end])
                XCTContext.runActivity(named: "SELFWARE_PROBE_CHUNK:\(idx)/\(total):\(piece)") { _ in }
            }
        }

        // Capture a real-device screenshot showing the new fox wax-seal logo + probe summary
        Thread.sleep(forTimeInterval: 0.6)
        let shot = XCUIScreen.main.screenshot()
        let imgAttachment = XCTAttachment(screenshot: shot)
        imgAttachment.name = "device_probe_summary_with_logo"
        imgAttachment.lifetime = .keepAlways
        add(imgAttachment)
    }
}
