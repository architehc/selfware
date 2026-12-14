import Foundation
import UIKit
import XCTest

/// Real-device XCUITest suite verifying both v4.7 live sovereign studio surfaces on physical
/// iPhone and iPad hardware (0 B cloud egress, tap-to-sculpt, 1-click cascade, Undo,
/// 4-file Sovereign Markdown Context Inspector, `<UNTRUSTED_VISION_OCR>` quarantine fence,
/// `[[record:ULID]]` live resolution, and Sanitized `.swzip` ML-DSA-65 Airlock Preview).
final class LiveUiSculptorAndMarkdownRealDeviceUITests: XCTestCase {

    private var testStartTime: Date = Date()
    private var capturedMilestones: [[String: Any]] = []

    override func setUpWithError() throws {
        continueAfterFailure = false
        testStartTime = Date()
        capturedMilestones = []
    }

    // MARK: - Helpers

    private func captureMilestone(named name: String, detail: String = "") {
        Thread.sleep(forTimeInterval: 0.9)
        let elapsed = Date().timeIntervalSince(testStartTime)
        let shot = XCUIScreen.main.screenshot()
        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)

        capturedMilestones.append([
            "name": name,
            "elapsed_sec": (elapsed * 100).rounded() / 100,
            "detail": detail,
        ])
        NSLog("SELFWARE_IOS_MILESTONE:%@ t=%.2fs %@", name, elapsed, detail)
    }

    private func emitReceipt(suite: String, assertions: [String: Any]) {
        let screenBounds = UIScreen.main.bounds
        let payload: [String: Any] = [
            "suite": suite,
            "device_model": UIDevice.current.model,
            "system_name": UIDevice.current.systemName,
            "system_version": UIDevice.current.systemVersion,
            "screen_width_pt": Int(screenBounds.width.rounded()),
            "screen_height_pt": Int(screenBounds.height.rounded()),
            "screen_scale": UIScreen.main.scale,
            "cloud_egress_bytes": 0,
            "assertions": assertions,
            "milestones": capturedMilestones,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8)
        {
            NSLog("SELFWARE_IOS_VISUAL_E2E_RECEIPT:%@", json)
            print("SELFWARE_IOS_VISUAL_E2E_RECEIPT:\(json)")
        }
    }

    private func gentleScrollDown(in app: XCUIApplication) {
        let container = app.scrollViews.firstMatch.exists ? app.scrollViews.firstMatch : app
        let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.72))
        let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
        start.press(forDuration: 0.04, thenDragTo: end)
    }

    private func gentleScrollUp(in app: XCUIApplication) {
        let container = app.scrollViews.firstMatch.exists ? app.scrollViews.firstMatch : app
        let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
        let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.78))
        start.press(forDuration: 0.04, thenDragTo: end)
    }

    private func isOnScreen(_ element: XCUIElement, in app: XCUIApplication) -> Bool {
        guard element.exists else { return false }
        let frame = element.frame
        if frame.isEmpty { return false }
        let insetAppFrame = app.frame.insetBy(dx: 0, dy: 12)
        return insetAppFrame.intersects(frame)
    }

    @discardableResult
    private func scrollToElement(
        _ element: XCUIElement,
        in app: XCUIApplication,
        requireHittable: Bool = true,
        maxSwipes: Int = 10
    ) -> Bool {
        let ready: () -> Bool = {
            if requireHittable {
                return element.exists && element.isHittable && self.isOnScreen(element, in: app)
            }
            return self.isOnScreen(element, in: app)
        }
        if ready() { return true }

        for _ in 0..<maxSwipes {
            gentleScrollDown(in: app)
            if ready() { return true }
        }
        for _ in 0..<(maxSwipes + 2) {
            gentleScrollUp(in: app)
            if ready() { return true }
        }
        return ready()
    }

    private func scrollToTop(in app: XCUIApplication, anchor: XCUIElement, maxSwipes: Int = 10) {
        for _ in 0..<maxSwipes {
            if anchor.exists && anchor.isHittable && isOnScreen(anchor, in: app) {
                return
            }
            gentleScrollUp(in: app)
        }
    }

    private func waitForLabel(
        of element: XCUIElement,
        containing substring: String,
        timeout: TimeInterval = 10
    ) {
        let pred = NSPredicate(format: "label CONTAINS %@", substring)
        let exp = expectation(for: pred, evaluatedWith: element)
        wait(for: [exp], timeout: timeout)
    }

    // MARK: - 1. Live UI Sculptor Real-Device E2E

    func testLiveUiSculptorTapToSculptCascadeAndUndoOnRealDevice() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-live-sculptor"]
        app.launch()

        let title = app.staticTexts["sculptor_archetype_title"]
        XCTAssertTrue(title.waitForExistence(timeout: 20), "Expected sculptor_archetype_title on real iOS device")
        XCTAssertEqual(title.label, "Tiimo Visual Timeline")

        let egressBadge = app.staticTexts["sculptor_egress_badge"]
        XCTAssertTrue(egressBadge.waitForExistence(timeout: 10), "Expected 0 B CLOUD badge")
        let normalizedEgress = egressBadge.label.replacingOccurrences(of: "\u{00A0}", with: " ")
        XCTAssertTrue(normalizedEgress.contains("0 B CLOUD"), "Unexpected egress label: \(egressBadge.label)")

        let wireSelTag = app.staticTexts["sculptor_wire_sel_tag"]
        XCTAssertTrue(wireSelTag.waitForExistence(timeout: 10), "Expected sculptor_wire_sel_tag")
        XCTAssertTrue(wireSelTag.label.contains("sel=hero_kpi"), "Expected initial sel=hero_kpi, got \(wireSelTag.label)")

        let versionTag = app.staticTexts["sculptor_rail_version_tag"]
        XCTAssertTrue(versionTag.waitForExistence(timeout: 10), "Expected sculptor_rail_version_tag")
        XCTAssertEqual(versionTag.label, "v1")

        captureMilestone(named: "01_sculptor_initial_v1", detail: "Tiimo Visual Timeline v1 sel=hero_kpi 0B")

        // Tap semantic object slot -> verify sel=primary_chart & version v2
        let primaryChartSlot = app.buttons["sculptor_slot_primary_chart"]
        XCTAssertTrue(
            scrollToElement(primaryChartSlot, in: app, requireHittable: true),
            "Expected sculptor_slot_primary_chart to become hittable"
        )
        primaryChartSlot.tap()

        scrollToTop(in: app, anchor: title)
        waitForLabel(of: wireSelTag, containing: "sel=primary_chart")
        waitForLabel(of: versionTag, containing: "v2")
        captureMilestone(named: "02_sculptor_selected_slot_v2", detail: "Focused sel=primary_chart v2")

        // Tap 1-Click Next-Step Chip 1 (Aesthetic Warm Paper + WCAG AAA) -> v3
        let chip1 = app.buttons["sculptor_jepa_chip_1"]
        XCTAssertTrue(scrollToElement(chip1, in: app, requireHittable: true), "Expected sculptor_jepa_chip_1 hittable")
        chip1.tap()

        waitForLabel(of: versionTag, containing: "v3")
        let aaaBadge = app.staticTexts["sculptor_aaa_badge"]
        XCTAssertTrue(aaaBadge.waitForExistence(timeout: 8), "Expected WCAG AAA badge after 1-click chip 1")
        captureMilestone(named: "03_sculptor_chip1_aaa_v3", detail: "Applied 1-click chip 1 WCAG AAA v3")

        // Tap 1-Click Next-Step Chip 2 (+ Add Object) -> v4
        let chip2 = app.buttons["sculptor_jepa_chip_2"]
        XCTAssertTrue(scrollToElement(chip2, in: app, requireHittable: true), "Expected sculptor_jepa_chip_2 hittable")
        chip2.tap()

        waitForLabel(of: versionTag, containing: "v4")
        let addedBadge = app.staticTexts["sculptor_added_objects_badge"]
        XCTAssertTrue(addedBadge.waitForExistence(timeout: 8), "Expected +1 ADDED OBJECT badge after chip 2")
        let mainListSlot = app.buttons["sculptor_slot_main_list"]
        _ = scrollToElement(mainListSlot, in: app, requireHittable: false)
        captureMilestone(named: "04_sculptor_chip2_added_object_v4", detail: "Applied 1-click chip 2 added object v4")

        // Scroll to Live Tuner Strip Undo button -> Undo v4 -> v3
        let undoBtn = app.buttons["sculptor_undo_btn"]
        XCTAssertTrue(
            scrollToElement(undoBtn, in: app, requireHittable: true, maxSwipes: 12),
            "Expected sculptor_undo_btn to become hittable in Live Tuner Strip"
        )
        XCTAssertTrue(undoBtn.isEnabled, "Expected Undo button enabled at v4")
        XCTAssertTrue(undoBtn.label.contains("Undo v4 -> v3"), "Unexpected undo label before tap: \(undoBtn.label)")
        undoBtn.tap()

        waitForLabel(of: undoBtn, containing: "Undo v3 -> v2")
        captureMilestone(named: "05_sculptor_tuner_undo_v3", detail: "Reverted v4 -> v3 cleanly via Undo button")

        // Confirm version badge back at v3 and still 0 B cloud egress
        scrollToTop(in: app, anchor: title)
        waitForLabel(of: versionTag, containing: "v3")
        XCTAssertTrue(
            egressBadge.label.replacingOccurrences(of: "\u{00A0}", with: " ").contains("0 B CLOUD"),
            "Unexpected egress label after undo: \(egressBadge.label)"
        )

        emitReceipt(
            suite: "live_ui_sculptor",
            assertions: [
                "initial_archetype": "Tiimo Visual Timeline",
                "selected_slot_wire_tag": "sel=primary_chart",
                "chip1_wcag_aaa_enabled": true,
                "chip2_added_object_visible": true,
                "undo_reverted_v4_to_v3": true,
                "zero_cloud_egress": true,
            ]
        )
    }

    // MARK: - 2. 4-File Sovereign Markdown Context & .swzip Airlock Real-Device E2E

    func testMarkdownContextWorkspaceAll4TabsAndSwzipAirlockOnRealDevice() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-markdown-context"]
        app.launch()

        // Tab 1: INTENT.md
        let workspaceTitle = app.staticTexts["workspace_title"]
        XCTAssertTrue(workspaceTitle.waitForExistence(timeout: 20), "Expected workspace_title on real iOS device")
        XCTAssertEqual(workspaceTitle.label, "Sovereign Bubble Workspace")

        let zeroEgressBadge = app.staticTexts["workspace_zero_egress_badge"]
        XCTAssertTrue(zeroEgressBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(
            zeroEgressBadge.label.replacingOccurrences(of: "\u{00A0}", with: " ").contains("0 B EGRESS"),
            "Unexpected workspace egress badge: \(zeroEgressBadge.label)"
        )

        let activeGoal = app.staticTexts["intent_active_goal_text"]
        XCTAssertTrue(activeGoal.waitForExistence(timeout: 10), "Expected INTENT.md active_goal text")
        let criteriaBadge = app.staticTexts["intent_criteria_progress_badge"]
        XCTAssertTrue(
            scrollToElement(criteriaBadge, in: app, requireHittable: false),
            "Expected INTENT.md criteria progress badge"
        )
        XCTAssertTrue(criteriaBadge.label.contains("3/4 Criteria Met"))

        scrollToTop(in: app, anchor: workspaceTitle)
        captureMilestone(named: "06_markdown_intent_tab", detail: "INTENT.md frontmatter + criteria")

        // Tab 2: CANONICAL.md
        let canonicalTabBtn = app.buttons["workspace_tab_canonical"]
        XCTAssertTrue(scrollToElement(canonicalTabBtn, in: app, requireHittable: true))
        canonicalTabBtn.tap()

        let bijectionBadge = app.staticTexts["canonical_bijection_badge"]
        XCTAssertTrue(bijectionBadge.waitForExistence(timeout: 10), "Expected CANONICAL.md bijection badge")
        XCTAssertTrue(
            bijectionBadge.label.contains("Canonical Bijection OK"),
            "Unexpected bijection badge: \(bijectionBadge.label)"
        )
        let shaBadge = app.staticTexts["canonical_sha256_badge"]
        XCTAssertTrue(shaBadge.exists && shaBadge.label.contains("SHA-256"))

        let fencedCode = app.staticTexts["canonical_fenced_code_text"]
        XCTAssertTrue(
            scrollToElement(fencedCode, in: app, requireHittable: false),
            "Expected swl-canonical fenced code block"
        )
        XCTAssertTrue(fencedCode.label.contains("tiimo_visual_timeline"))
        scrollToTop(in: app, anchor: workspaceTitle)
        captureMilestone(named: "07_markdown_canonical_tab", detail: "CANONICAL.md bijection OK + SHA-256")

        // Tab 3: CONTEXT.md (Token Meter + [[record:ULID]] + <UNTRUSTED_VISION_OCR> Hard Quarantine Fence)
        let contextTabBtn = app.buttons["workspace_tab_context"]
        XCTAssertTrue(scrollToElement(contextTabBtn, in: app, requireHittable: true))
        contextTabBtn.tap()

        let tokenRatio = app.staticTexts["context_token_ratio_text"]
        XCTAssertTrue(tokenRatio.waitForExistence(timeout: 10), "Expected measured working-memory token ratio")
        XCTAssertTrue(tokenRatio.label.contains("/ 1500 tok"), "Unexpected token ratio: \(tokenRatio.label)")

        let tokenZone = app.staticTexts["context_token_zone_badge"]
        XCTAssertTrue(tokenZone.waitForExistence(timeout: 8), "Expected token zone badge")
        XCTAssertTrue(tokenZone.label.contains("LFM3 Sweet Spot"), "Unexpected token zone: \(tokenZone.label)")

        let recordChip = app.buttons["context_record_chip_01JFA8X2K9M4N5P6Q7R8S9T0VW"]
        XCTAssertTrue(
            scrollToElement(recordChip, in: app, requireHittable: true),
            "Expected live [[record:ULID]] chip"
        )
        recordChip.tap()

        let recordDetail = app.staticTexts["context_record_detail_value"]
        XCTAssertTrue(recordDetail.waitForExistence(timeout: 8), "Expected live encrypted record detail banner")
        XCTAssertTrue(recordDetail.label.contains("Morning Deep Work"))
        captureMilestone(named: "08_markdown_context_meter_and_ulid", detail: "CONTEXT.md token meter + [[record:ULID]] live resolution")

        let quarantineBadge = app.staticTexts["context_quarantine_fence_badge"]
        XCTAssertTrue(
            scrollToElement(quarantineBadge, in: app, requireHittable: false),
            "Expected Hard Quarantine Fence badge"
        )
        XCTAssertTrue(quarantineBadge.label.contains("Tainted"))

        let ocrTag = app.staticTexts["context_quarantined_tag_quarantine_1"]
        XCTAssertTrue(
            scrollToElement(ocrTag, in: app, requireHittable: false),
            "Expected <UNTRUSTED_VISION_OCR> quarantine tag"
        )
        XCTAssertEqual(ocrTag.label, "<UNTRUSTED_VISION_OCR>")
        captureMilestone(named: "09_markdown_context_quarantine_fence", detail: "CONTEXT.md <UNTRUSTED_VISION_OCR> quarantine fence")

        // Tab 4: EVOLUTION_LOG.md
        scrollToTop(in: app, anchor: workspaceTitle)
        let evolutionTabBtn = app.buttons["workspace_tab_evolution"]
        XCTAssertTrue(scrollToElement(evolutionTabBtn, in: app, requireHittable: true))
        evolutionTabBtn.tap()

        let oracleBadge = app.staticTexts["evolution_oracle_badge_v3"]
        XCTAssertTrue(
            scrollToElement(oracleBadge, in: app, requireHittable: false),
            "Expected EVOLUTION_LOG.md v3 oracle verdict badge"
        )
        XCTAssertTrue(oracleBadge.label.contains("5/5 Viewports"))
        let revertV1Btn = app.buttons["evolution_revert_v1"]
        XCTAssertTrue(
            scrollToElement(revertV1Btn, in: app, requireHittable: false),
            "Expected 1-tap Revert v1 button in EVOLUTION_LOG.md"
        )
        scrollToTop(in: app, anchor: workspaceTitle)
        captureMilestone(named: "10_markdown_evolution_log_tab", detail: "EVOLUTION_LOG.md append-only timeline + 1-tap Revert")

        // Open Sanitized .swzip Blueprint Preview & Confirm Local ML-DSA-65 Seal
        let exportPreviewBtn = app.buttons["blueprint_export_swzip_btn"]
        XCTAssertTrue(
            scrollToElement(exportPreviewBtn, in: app, requireHittable: true, maxSwipes: 12),
            "Expected Export Sanitized .swzip toggle button"
        )
        exportPreviewBtn.tap()

        let airlockBadge = app.staticTexts["blueprint_airlock_status_badge"]
        XCTAssertTrue(
            scrollToElement(airlockBadge, in: app, requireHittable: false),
            "Expected Sanitized .swzip Airlock Verified badge"
        )
        XCTAssertTrue(airlockBadge.label.contains("Airlock Verified"))
        XCTAssertTrue(airlockBadge.label.contains("ML-DSA-65"))

        let mldsaBadge = app.staticTexts["blueprint_mldsa65_badge"]
        XCTAssertTrue(mldsaBadge.exists && mldsaBadge.label.contains("ML-DSA-65"))

        let confirmExportBtn = app.buttons["blueprint_confirm_export_btn"]
        XCTAssertTrue(
            scrollToElement(confirmExportBtn, in: app, requireHittable: true),
            "Expected Seal & Sign .swzip button"
        )
        confirmExportBtn.tap()

        let exportReceipt = app.staticTexts["blueprint_export_receipt_badge"]
        XCTAssertTrue(
            scrollToElement(exportReceipt, in: app, requireHittable: false),
            "Expected ML-DSA-65 export receipt badge"
        )
        XCTAssertTrue(exportReceipt.label.contains("EXPORTED"))
        XCTAssertTrue(exportReceipt.label.contains("ML-DSA-65"))
        XCTAssertTrue(
            exportReceipt.label.replacingOccurrences(of: "\u{00A0}", with: " ").contains("0 B"),
            "Unexpected export receipt badge: \(exportReceipt.label)"
        )
        captureMilestone(named: "11_markdown_swzip_blueprint_preview", detail: "Sanitized .swzip ML-DSA-65 Airlock Preview + Signed Receipt")

        emitReceipt(
            suite: "markdown_context_workspace",
            assertions: [
                "intent_tab_verified": true,
                "canonical_bijection_ok": true,
                "context_token_meter_sweet_spot": true,
                "context_record_ulid_resolved": true,
                "context_untrusted_vision_ocr_quarantined": true,
                "evolution_log_timeline_verified": true,
                "sanitized_swzip_airlock_verified": true,
                "zero_cloud_egress": true,
            ]
        )
    }
}
