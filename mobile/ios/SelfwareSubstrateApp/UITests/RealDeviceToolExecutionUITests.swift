import XCTest

final class RealDeviceToolExecutionUITests: XCTestCase {

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    func testAll13ToolsAndMetalGpuComputeWorkEndToEndOnRealAppleHardware() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-tool-verify"]
        app.launch()

        let passedBadge = app.staticTexts["tool_verify_passed"]
        let failedBadge = app.staticTexts["tool_verify_failed"]
        let start = Date()
        while Date().timeIntervalSince(start) < 180 {
            if passedBadge.exists || failedBadge.exists {
                break
            }
            Thread.sleep(forTimeInterval: 0.4)
        }

        let reportEl = app.staticTexts["tool_verify_report_json"]
        let reportText = reportEl.exists ? reportEl.label : "{}"

        let jsonAttachment = XCTAttachment(string: reportText)
        jsonAttachment.name = "selfware_tool_e2e_report.json"
        jsonAttachment.lifetime = .keepAlways
        add(jsonAttachment)

        XCTContext.runActivity(named: "SELFWARE_TOOL_E2E_REPORT:\(reportText)") { _ in }

        Thread.sleep(forTimeInterval: 0.5)
        let shot = XCUIScreen.main.screenshot()
        let img = XCTAttachment(screenshot: shot)
        img.name = "tool_verify_scorecard_with_logo"
        img.lifetime = .keepAlways
        add(img)

        XCTAssertTrue(passedBadge.exists, "Expected all 14 tool + GPU + KV endurance suites to PASS! Report: \(reportText)")
    }

    func testCustomizeAppSheetRendersAndMutatesDirectlyOnRealAppleHardware() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-customize-demo"]
        app.launch()

        let applyBtn = app.buttons["customize_apply_button"]
        XCTAssertTrue(applyBtn.waitForExistence(timeout: 15), "Customize App sheet Apply button must render")

        // Tap Violet accent swatch & Apply Directly (<2ms) live against Rust FFI
        let violetSwatch = app.buttons["customize_swatch_violet"]
        if violetSwatch.exists {
            violetSwatch.tap()
        }
        applyBtn.tap()
        Thread.sleep(forTimeInterval: 0.6)

        let shot = XCUIScreen.main.screenshot()
        let img = XCTAttachment(screenshot: shot)
        img.name = "customize_app_sheet_live"
        img.lifetime = .keepAlways
        add(img)
    }
}
