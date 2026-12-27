import XCTest

final class SelfwareSubstrateUITests: XCTestCase {
    private let defaultLaunchArgs = [
        "-SELFWARE_UI_TEST_SEED",
        "-SELFWARE_SIMULATE_THERMAL", "fair",
        "-SELFWARE_SIMULATE_NETWORK", "4g",
        "-SELFWARE_SIMULATE_BIOMETRIC", "matched",
        "-SELFWARE_SIMULATE_LOCATION", "37.7749,-122.4194",
        "-SELFWARE_SIMULATE_BATTERY", "82",
    ]

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    @MainActor
    func testAll27WidgetsRenderAndInteract() throws {
        let app = XCUIApplication()
        app.launchArguments = defaultLaunchArgs
        app.launch()

        // 1. Verify seeded 27-widget Micro-App launched directly into the live Canvas.
        let rootVStack = app.descendants(matching: .any)["sw.VStack.root_vstack"]
        XCTAssertTrue(rootVStack.waitForExistence(timeout: 15), "Expected root VStack widget\n\(app.debugDescription)")

        let chipsContainer = app.descendants(matching: .any)["sw.SuggestionChips.chips_next"]
        XCTAssertTrue(chipsContainer.waitForExistence(timeout: 5), "Expected SuggestionChips container to appear")

        let firstChip = app.buttons["sw.suggestionChip.chips_next.0"]
        XCTAssertTrue(firstChip.waitForExistence(timeout: 5), "Expected first SuggestionChip button")
        firstChip.tap()

        // 2. Verify VaultSealRecordsBadge reflects encrypted vault records.
        let vaultBadge = app.descendants(matching: .any)["sw.vaultSealRecordsBadge"]
        XCTAssertTrue(vaultBadge.waitForExistence(timeout: 5), "Expected encrypted vault records badge")

        // 3. Interact with KanbanBoard (move card between lanes).
        let kanbanBoard = app.descendants(matching: .any)["sw.KanbanBoard.kanban_tasks"]
        scrollToElement(kanbanBoard, in: app, maxSwipes: 10)
        XCTAssertTrue(kanbanBoard.exists, "Expected KanbanBoard widget")

        let moveButton = app.buttons.matching(
            NSPredicate(format: "identifier BEGINSWITH %@", "sw.kanbanMove.kanban_tasks.")
        ).firstMatch
        scrollToElement(moveButton, in: app, maxSwipes: 10)
        XCTAssertTrue(moveButton.waitForExistence(timeout: 5), "Expected Kanban move button")
        moveButton.tap()

        // 4. Interact with FlashcardDeck (flip card + FSRS-5 grade 'Good' = 3).
        let flashcardDeck = app.descendants(matching: .any)["sw.FlashcardDeck.deck_cards"]
        scrollToElement(flashcardDeck, in: app, maxSwipes: 10)
        XCTAssertTrue(flashcardDeck.exists, "Expected FlashcardDeck widget")

        let flipButton = app.buttons["sw.flashcard.flip.deck_cards"]
        scrollToElement(flipButton, in: app, maxSwipes: 10)
        XCTAssertTrue(flipButton.waitForExistence(timeout: 5), "Expected Flashcard flip button")
        flipButton.tap()
        let flippedExpectation = XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "label BEGINSWITH %@", "Back:"),
            object: flipButton
        )
        XCTAssertEqual(
            XCTWaiter.wait(for: [flippedExpectation], timeout: 3),
            .completed,
            "Expected card flip button accessibility label to start with 'Back:', got '\(flipButton.label)'"
        )

        let gradeGood = app.buttons["sw.flashcard.grade.deck_cards.3"]
        scrollToElement(gradeGood, in: app, maxSwipes: 10)
        XCTAssertTrue(gradeGood.waitForExistence(timeout: 5), "Expected FSRS-5 Grade 3 (Good) button")
        gradeGood.tap()

        // 5. Verify TabGroup and all 12 Overview-tab widgets render.
        let tabGroup = app.descendants(matching: .any)["sw.TabGroup.tabs_main"]
        scrollToElement(tabGroup, in: app, maxSwipes: 10)
        XCTAssertTrue(tabGroup.waitForExistence(timeout: 5), "Expected TabGroup widget")

        let overviewWidgetIds = [
            "sw.Card.card_kpi",
            "sw.HStack.h_kpi",
            "sw.Text.txt_hdr",
            "sw.Markdown.md_info",
            "sw.Metric.met_streak",
            "sw.ProgressBar.pb_goal",
            "sw.SearchBar.sb_items",
            "sw.Checklist.cl_items",
            "sw.LineChart.lc_trend",
            "sw.BarChart.bc_bars",
            "sw.List.ls_items",
            "sw.Table.tb_items",
        ]
        for widgetId in overviewWidgetIds {
            let el = app.descendants(matching: .any)[widgetId]
            scrollToElement(el, in: app, maxSwipes: 12)
            XCTAssertTrue(el.waitForExistence(timeout: 5), "Expected Overview widget \(widgetId)")
        }

        // 6. Switch TabGroup to 'Controls' tab and verify all 10 interactive control widgets render cleanly.
        let controlsTab = app.buttons["sw.tabGroup.tab.tabs_main.tab_controls"]
        scrollToElement(controlsTab, in: app, maxSwipes: 10)
        XCTAssertTrue(controlsTab.waitForExistence(timeout: 5), "Expected TabGroup 'Controls' tab button")
        controlsTab.tap()

        let controlsWidgetIds = [
            "sw.Form.form_main",
            "sw.TextInput.ti_label",
            "sw.NumberInput.ni_score",
            "sw.Slider.sl_score",
            "sw.SegmentedControl.seg_cat",
            "sw.DatePicker.dp_date",
            "sw.Toggle.tg_done",
            "sw.Button.btn_submit",
            "sw.VoicePromptButton.vpb_voice",
            "sw.Timer.tm_focus",
        ]
        for widgetId in controlsWidgetIds {
            let el = app.descendants(matching: .any)[widgetId]
            scrollToElement(el, in: app, maxSwipes: 12)
            XCTAssertTrue(el.waitForExistence(timeout: 5), "Expected Controls widget \(widgetId)")
        }
    }

    @MainActor
    func testDeviceConditionsAndAirGapInvariance() throws {
        let app = XCUIApplication()
        app.launchArguments = defaultLaunchArgs
        app.launch()

        selectRootTab("Privacy", in: app, timeout: 10)

        let cloudBytes = app.staticTexts["sw.privacy.cloudBytes"]
        XCTAssertTrue(cloudBytes.waitForExistence(timeout: 5), "Expected Cloud Bytes Sent readout")
        XCTAssertEqual(
            cloudBytes.label,
            "CORE GATE 0 B · OS SOCKET UNMEASURED",
            "Expected honest Darwin core-gate 0 B + unmeasured OS socket readout under Air-Gap Hard Lock"
        )

        let privacyBadge = app.descendants(matching: .any)["sw.privacy.airGapBadge"]
        XCTAssertTrue(privacyBadge.waitForExistence(timeout: 5), "Expected Privacy Ledger Air-Gap badge")
        XCTAssertFalse(
            privacyBadge.label.contains("VERIFIED"),
            "Privacy badge must not claim VERIFIED when iOS OS UID TX is unmeasured: \(privacyBadge.label)"
        )
        XCTAssertTrue(
            privacyBadge.label.contains("UNMEASURED"),
            "Expected UNMEASURED status in Privacy badge on iOS, got: \(privacyBadge.label)"
        )

        let uidTxBytes = app.staticTexts["sw.privacy.uidTxBytes"]
        XCTAssertTrue(uidTxBytes.waitForExistence(timeout: 5), "Expected OS UID TX Bytes row")
        XCTAssertEqual(uidTxBytes.label, "UNMEASURED (iOS Sandbox)")

        let airGapSwitch = app.switches["sw.privacy.airGapToggle"]
        XCTAssertTrue(airGapSwitch.waitForExistence(timeout: 5), "Expected Air-Gap Hard Lock toggle")
        XCTAssertEqual(airGapSwitch.value as? String, "1", "Expected Air-Gap Hard Lock ON")

        let deviceCard = app.descendants(matching: .any)["sw.deviceConditionsCard"]
        scrollToElement(deviceCard, in: app)
        XCTAssertTrue(deviceCard.waitForExistence(timeout: 5), "Expected DeviceConditionsCard")

        let biometricsValue = app.staticTexts["sw.deviceCondition.biometrics.value"]
        scrollToElement(biometricsValue, in: app)
        XCTAssertTrue(biometricsValue.exists)
        XCTAssertTrue(
            biometricsValue.label.contains("Simulated (matched)"),
            "Expected honest simulated biometric telemetry, got: \(biometricsValue.label)"
        )
        XCTAssertFalse(
            biometricsValue.label.contains("Face ID"),
            "Simulator biometric telemetry must not claim verified hardware Face ID: \(biometricsValue.label)"
        )

        let locationValue = app.staticTexts["sw.deviceCondition.location.value"]
        scrollToElement(locationValue, in: app)
        XCTAssertTrue(locationValue.exists)
        XCTAssertTrue(locationValue.label.contains("37.7749, -122.4194"), "Expected simulated GPS coords, got: \(locationValue.label)")

        let batteryValue = app.staticTexts["sw.deviceCondition.batteryThermal.value"]
        scrollToElement(batteryValue, in: app)
        XCTAssertTrue(batteryValue.exists)
        XCTAssertTrue(batteryValue.label.contains("82%"), "Expected simulated 82% battery, got: \(batteryValue.label)")
        XCTAssertTrue(batteryValue.label.contains("Fair"), "Expected simulated Fair thermal state, got: \(batteryValue.label)")

        let networkValue = app.staticTexts["sw.deviceCondition.network.value"]
        scrollToElement(networkValue, in: app)
        XCTAssertTrue(networkValue.exists)
        XCTAssertTrue(networkValue.label.contains("4G"), "Expected simulated 4G network profile, got: \(networkValue.label)")

        selectRootTab("Canvas", in: app, timeout: 5)
        let newMorphBtn = app.buttons["sw.newMorphButton"]
        XCTAssertTrue(newMorphBtn.waitForExistence(timeout: 5), "Expected sw.newMorphButton on Canvas tab")
        newMorphBtn.tap()
        let heroBadge = app.descendants(matching: .any)["sw.hero.airGapBadge"]
        XCTAssertTrue(heroBadge.waitForExistence(timeout: 5), "Expected Hero Air-Gap badge")
        XCTAssertFalse(
            heroBadge.label.contains("VERIFIED"),
            "Hero badge must not claim VERIFIED when iOS OS UID TX is unmeasured: \(heroBadge.label)"
        )
        XCTAssertTrue(
            heroBadge.label.contains("UNMEASURED"),
            "Expected UNMEASURED status in Hero badge on iOS, got: \(heroBadge.label)"
        )
    }

    @MainActor
    func testControlPlaneProductionDefaultsAreEmptyAndUnmeasured() throws {
        let app = XCUIApplication()
        app.launchArguments = defaultLaunchArgs
        app.launch()

        selectRootTab("Control", in: app, timeout: 10)

        XCTAssertFalse(
            app.descendants(matching: .any)["sw.control.previewBanner"].exists,
            "Production Control Plane must not enable Preview Sandbox by default"
        )
        let contextReadout = app.staticTexts["sw.control.contextReadout"]
        XCTAssertTrue(contextReadout.waitForExistence(timeout: 5), "Expected Context Window readout")
        XCTAssertEqual(contextReadout.label, "UNMEASURED")

        let budgetReadout = app.staticTexts["sw.control.budgetReadout"]
        XCTAssertTrue(budgetReadout.waitForExistence(timeout: 5), "Expected Compute Budget readout")
        XCTAssertEqual(budgetReadout.label, "UNMEASURED")

        XCTAssertFalse(
            app.buttons["sw.control.approvalCard.appr_preview_01"].exists,
            "Production Control Plane must not render demo preview approval fixtures"
        )
    }

    @MainActor
    func testCaptureAllPassAbcScreenshots() throws {
        let app = XCUIApplication()
        app.launchArguments = defaultLaunchArgs + ["-SELFWARE_CONTROL_PREVIEW"]
        app.launch()

        attachScreenshot(of: app, named: "01-canvas")

        selectRootTab("Control", in: app, timeout: 10)

        let previewBanner = app.descendants(matching: .any)["sw.control.previewBanner"]
        XCTAssertTrue(
            previewBanner.waitForExistence(timeout: 5),
            "Expected PREVIEW SANDBOX — DEMO DATA ONLY banner when -SELFWARE_CONTROL_PREVIEW is passed"
        )
        attachScreenshot(of: app, named: "02-control-preview")

        let previewCard = app.buttons["sw.control.approvalCard.appr_preview_01"]
        scrollToElement(previewCard, in: app)
        XCTAssertTrue(previewCard.waitForExistence(timeout: 5), "Expected preview approval card in Preview Mode")
        previewCard.tap()

        let approveBtn = app.buttons["sw.approvalSheet.approve"]
        XCTAssertTrue(approveBtn.waitForExistence(timeout: 5), "Expected Approve button in preview diff sheet")
        attachScreenshot(of: app, named: "03-approval-sheet-preview")
        approveBtn.tap()

        selectRootTab("Privacy", in: app, timeout: 5)
        attachScreenshot(of: app, named: "04-privacy-ledger")

        selectRootTab("Models", in: app, timeout: 5)
        attachScreenshot(of: app, named: "05-models-nodes")
    }

    @MainActor
    private func selectRootTab(_ title: String, in app: XCUIApplication, timeout: TimeInterval = 10) {
        // iPhone renders bottom UITabBar (`app.tabBars.buttons[title]`);
        // iPadOS 18+/26/27 floating top tab pill / sidebar exposes tab items as buttons/cells.
        let tabBarBtn = app.tabBars.buttons[title]
        if tabBarBtn.waitForExistence(timeout: min(timeout, 3)) {
            tabBarBtn.tap()
            return
        }
        let candidates: [XCUIElement] = [
            app.buttons[title].firstMatch,
            app.navigationBars.buttons[title].firstMatch,
            app.collectionViews.buttons[title].firstMatch,
            app.cells.staticTexts[title].firstMatch,
            app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", title)).firstMatch,
        ]
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if tabBarBtn.exists {
                tabBarBtn.tap()
                return
            }
            for el in candidates where el.exists && el.isHittable {
                el.tap()
                return
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        for el in candidates where el.exists {
            el.tap()
            return
        }
        XCTFail("Expected '\(title)' root tab item (tabBar or iPadOS floating top bar/sidebar)")
    }

    @MainActor
    private func attachScreenshot(of app: XCUIApplication, named name: String) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    @MainActor
    private func scrollToElement(_ element: XCUIElement, in app: XCUIApplication, maxSwipes: Int = 6) {
        var swipes = 0
        while (!element.exists || !element.isHittable) && swipes < maxSwipes {
            app.swipeUp()
            swipes += 1
        }
    }
}
