import XCTest

final class DefaultAppScaffoldsRealDeviceUITests: XCTestCase {

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    private func captureAttachment(named name: String) {
        let shot = XCUIScreen.main.screenshot()
        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    func testRealDeviceAll10DefaultAppScaffoldsEvolveAndRollbackWalkthrough() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-default-apps-showcase"]
        app.launch()

        let versionBadge = app.staticTexts["showcase_version_badge"]
        XCTAssertTrue(versionBadge.waitForExistence(timeout: 20), "Expected showcase_version_badge on real iPhone")

        let egressLabel = app.staticTexts["showcase_egress_label"]
        XCTAssertTrue(egressLabel.exists)
        XCTAssertEqual(egressLabel.label, "Cloud: 0 B")

        let evolveBtn = app.buttons["showcase_evolve_all_btn"]
        let undoBtn = app.buttons["showcase_rollback_btn"]
        let nextBtn = app.buttons["showcase_next_app_btn"]

        let appSlugs = [
            "default_clock_routines",
            "default_notes_vault",
            "default_reminders_nfc",
            "default_calendar_dossier",
            "default_camera_scanner",
            "default_health_ble",
            "default_comms_airlock",
            "default_field_instrument",
            "default_vault_dlp",
            "default_privacy_console",
        ]

        for (idx, slug) in appSlugs.enumerated() {
            let expectedV1 = "\(idx + 1)/10 · v1"
            let v1Pred = NSPredicate(format: "label == %@", expectedV1)
            let v1Exp = expectation(for: v1Pred, evaluatedWith: versionBadge)
            wait(for: [v1Exp], timeout: 10)
            XCTAssertEqual(egressLabel.label, "Cloud: 0 B")

            // Pause briefly for real Apple Silicon Metal frame settle, then capture v1 scaffold
            Thread.sleep(forTimeInterval: 0.75)
            captureAttachment(named: "\(String(format: "%02d", idx * 2 + 1))_\(slug)_v1_scaffold")

            // Tap Evolve All 3 (v1 -> v2 -> v3 -> v4) on real physical iPhone hardware
            XCTAssertTrue(evolveBtn.isHittable)
            evolveBtn.tap()

            let expectedV4 = "\(idx + 1)/10 · v4"
            let v4Pred = NSPredicate(format: "label == %@", expectedV4)
            let v4Exp = expectation(for: v4Pred, evaluatedWith: versionBadge)
            wait(for: [v4Exp], timeout: 10)
            XCTAssertEqual(egressLabel.label, "Cloud: 0 B")

            Thread.sleep(forTimeInterval: 0.75)
            captureAttachment(named: "\(String(format: "%02d", idx * 2 + 2))_\(slug)_v4_evolved")

            // Verify real atomic rollback v4 -> v3 on first and last apps
            if idx == 0 || idx == appSlugs.count - 1 {
                undoBtn.tap()
                let expectedV3 = "\(idx + 1)/10 · v3"
                let v3Pred = NSPredicate(format: "label == %@", expectedV3)
                let v3Exp = expectation(for: v3Pred, evaluatedWith: versionBadge)
                wait(for: [v3Exp], timeout: 10)
            }

            if idx + 1 < appSlugs.count {
                nextBtn.tap()
            }
        }
    }
}
