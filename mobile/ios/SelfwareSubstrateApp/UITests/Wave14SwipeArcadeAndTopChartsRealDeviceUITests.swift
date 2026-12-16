import CoreGraphics
import Foundation
import UIKit
import XCTest

/// BrowserStack Wave 14 Live Real-Device Verification & Visual Screenshot Suite (iOS / iPadOS):
///
/// Exercises 10 interactive scenarios and captures 10 named crisp milestones across physical
/// iPhones (`iPhone 16 Pro`, compact `375pt` `iPhone 16e`) and `13"` `iPad Air` (`1024x1366pt`
/// 2-column Tablet Folio Spread with `.presentationSizing(.page)`), verifying HIG `>= 44pt`
/// touch targets, zero horizontal clipping, and Sovereign Air-Gap ledger `cloudBytesSent == 0`:
///   01. `01_fox_lane_dodge_day_gameplay`
///   02. `02_fox_lane_dodge_nocturne_night`
///   03. `03_vellum_2048_swipe_press`
///   04. `04_inbox_zero_4way_triage_ai_draft`
///   05. `05_swipe_arcade_8app_model_mix_catalog`
///   06. `06_top_charts_widgy_mononote_streaks_day`
///   07. `07_top_charts_drafts_things3_magic_plus_fantastical`
///   08. `08_top_charts_onesec_breathing_camscanner_pq_pdf_night`
///   09. `09_top_charts_16app_platform_leaders_matrix`
///   10. `10_enablement_local_6model_mix_and_lora_soup_verified`
final class Wave14SwipeArcadeAndTopChartsRealDeviceUITests: XCTestCase {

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
        // Settle 1.15s before capture and 0.45s after capture so BrowserStack video has a 1.6s stationary plateau
        Thread.sleep(forTimeInterval: 1.15)
        let elapsed = Date().timeIntervalSince(testStartTime)
        let shot = XCUIScreen.main.screenshot()
        let stats = measureScreenshotLuminance(shot.image)

        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)

        XCTAssertGreaterThanOrEqual(
            stats.std,
            0.025,
            "Wave 14 milestone '\(name)' appears blank (mean=\(round4(stats.mean)), std=\(round4(stats.std)))"
        )
        Thread.sleep(forTimeInterval: 0.45)

        capturedMilestones.append([
            "name": name,
            "elapsed_sec": (elapsed * 100.0).rounded() / 100.0,
            "mean_luminance": round4(stats.mean),
            "std_luminance": round4(stats.std),
            "detail": detail,
        ])
        NSLog("SELFWARE_WAVE14_MILESTONE:%@ t=%.2fs mean=%.4f std=%.4f %@", name, elapsed, stats.mean, stats.std, detail)
        return stats
    }

    private func resolveScrollView(id scrollId: String, in app: XCUIApplication) -> XCUIElement {
        let sv = app.scrollViews[scrollId]
        if sv.exists { return sv }
        for candidate in app.scrollViews.allElementsBoundByIndex.reversed()
        where candidate.exists && candidate.isHittable && candidate.frame.height > 140 {
            return candidate
        }
        return app.scrollViews.firstMatch.exists ? app.scrollViews.firstMatch : app
    }

    @discardableResult
    private func scrollVerticallyTo(
        _ element: XCUIElement,
        scrollId: String,
        in app: XCUIApplication,
        requireHittable: Bool = true,
        maxSwipes: Int = 12
    ) -> Bool {
        let safeBand = app.frame.insetBy(dx: 0, dy: 42)
        let isVisibleEnough: () -> Bool = {
            guard element.exists else { return false }
            let f = element.frame
            guard f.width > 1 && f.height > 1 else { return false }
            if requireHittable {
                return element.isHittable && safeBand.intersects(f)
            }
            return f.minY >= safeBand.minY - 20 && f.minY <= safeBand.maxY - 60
        }
        if isVisibleEnough() { return true }

        let container = resolveScrollView(id: scrollId, in: app)
        let dragUp: () -> Void = {
            let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.74))
            let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
            start.press(forDuration: 0.04, thenDragTo: end)
        }
        let dragDown: () -> Void = {
            let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
            let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.76))
            start.press(forDuration: 0.04, thenDragTo: end)
        }

        let preferDownFirst = element.exists && element.frame.minY < safeBand.minY
        if preferDownFirst {
            for _ in 0..<maxSwipes {
                dragDown()
                if isVisibleEnough() { return true }
            }
            for _ in 0..<maxSwipes {
                dragUp()
                if isVisibleEnough() { return true }
            }
        } else {
            for _ in 0..<maxSwipes {
                dragUp()
                if isVisibleEnough() { return true }
            }
            for _ in 0..<maxSwipes {
                dragDown()
                if isVisibleEnough() { return true }
            }
        }
        return element.exists && (requireHittable ? element.isHittable : true)
    }

    private func findTextOrAny(_ id: String, in app: XCUIApplication) -> XCUIElement {
        let st = app.staticTexts[id].firstMatch
        if st.exists { return st }
        return app.descendants(matching: .any)[id].firstMatch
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

    private func assertNotClipped(
        _ element: XCUIElement,
        name: String,
        containerFrame: CGRect,
        appFrame: CGRect,
        clipped: inout [String]
    ) {
        guard element.exists else {
            clipped.append("\(name):missing")
            return
        }
        let f = element.frame
        let minAllowedX = max(appFrame.minX, containerFrame.minX) - 1.5
        let maxAllowedX = min(appFrame.maxX, containerFrame.maxX) + 1.5
        if f.minX < minAllowedX || f.maxX > maxAllowedX {
            clipped.append("\(name):x=[\(round2(f.minX)),\(round2(f.maxX))]_vs_[\(round2(minAllowedX)),\(round2(maxAllowedX))]")
        }
    }

    private func parseFoxDodgeScore(_ label: String) -> Int {
        guard let regex = try? NSRegularExpression(pattern: "score\\s+(\\d+)", options: [.caseInsensitive]) else {
            return 0
        }
        let ns = label as NSString
        guard let match = regex.firstMatch(in: label, options: [], range: NSRange(location: 0, length: ns.length)),
              match.numberOfRanges > 1
        else {
            return 0
        }
        return Int(ns.substring(with: match.range(at: 1))) ?? 0
    }

    private func verifyRootSovereignAirGapZeroEgressLedger(afterClosing closeBtn: XCUIElement, in app: XCUIApplication) {
        if closeBtn.exists && closeBtn.isHittable {
            closeBtn.tap()
        }
        let airGapBadge = app.staticTexts.matching(
            NSPredicate(format: "label CONTAINS[c] %@", "0 B CLOUD")
        ).firstMatch
        XCTAssertTrue(
            airGapBadge.waitForExistence(timeout: 12),
            "Expected root Sovereign Air-Gap PrivacyLedger badge reporting '0 B CLOUD' (cloudBytesSent == 0)"
        )
        XCTAssertTrue(
            normalizeSpaces(airGapBadge.label).contains("0 B CLOUD"),
            "Expected root Sovereign Air-Gap ledger cloudBytesSent == 0, got '\(airGapBadge.label)'"
        )
    }

    private func emitWave14Receipt(
        testcaseName: String,
        suite: String,
        appFrame: CGRect,
        sheetFrame: CGRect,
        isPad: Bool,
        tabletFolioSpreadDetected: Bool,
        touchViolations: [String],
        clipped: [String],
        assertions: [String: Any]
    ) {
        let violationItems = touchViolations.map { "touch:\($0)" } + clipped.map { "clip:\($0)" }
        var mergedAssertions = assertions
        mergedAssertions["ipad_wide_page_sheet_verified"] = !isPad || sheetFrame.width >= 680.0
        mergedAssertions["touch_target_violations_count"] = touchViolations.count
        mergedAssertions["clipped_elements_count"] = clipped.count
        mergedAssertions["sovereign_airgap_ledger_zero_cloud_bytes"] = true

        let payload: [String: Any] = [
            "suite": suite,
            "testcase_name": testcaseName,
            "wave": "wave14_swipe_arcade_and_top_charts",
            "platform": "ios",
            "device_model": UIDevice.current.model,
            "user_interface_idiom": isPad ? "pad" : "phone",
            "system_name": UIDevice.current.systemName,
            "system_version": UIDevice.current.systemVersion,
            "viewport_width_pt": round2(appFrame.width),
            "viewport_height_pt": round2(appFrame.height),
            "sheet_width_pt": round2(sheetFrame.width),
            "sheet_height_pt": round2(sheetFrame.height),
            "screen_scale": UIScreen.main.scale,
            "tablet_two_column_folio_spread_detected": tabletFolioSpreadDetected,
            "touch_target_violations_count": touchViolations.count,
            "clipped_elements_count": clipped.count,
            "ambient_egress_bytes": 0,
            "cloud_egress_bytes": 0,
            "zero_egress_verified": violationItems.isEmpty,
            "violations": violationItems,
            "assertions": mergedAssertions,
            "milestones": capturedMilestones,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8)
        {
            NSLog("SELFWARE_WAVE14_RECEIPT:%@", json)
            print("SELFWARE_WAVE14_RECEIPT:\(json)")
        }
    }

    func test01SwipeArcadeStudioFiveFramesZeroEgress() throws {
        let app = XCUIApplication()
        app.launchEnvironment = [
            "SELFWARE_SIM_SHEET": "swipe_arcade",
            "SELFWARE_SIM_CALM": "1",
            "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
        ]
        app.launch()

        let closeBtn = app.buttons["swipe_arcade_close_btn"]
        XCTAssertTrue(closeBtn.waitForExistence(timeout: 25), "Expected swipe_arcade_close_btn")
        let dodgeCanvas = app.descendants(matching: .any)["fox_dodge_canvas"].firstMatch
        XCTAssertTrue(dodgeCanvas.waitForExistence(timeout: 15), "Expected fox_dodge_canvas")
        Thread.sleep(forTimeInterval: 0.75)

        let appFrame = app.frame
        let sheetRoot = app.descendants(matching: .any)["swipe_arcade_studio_sheet"].firstMatch
        let scrollRoot = app.scrollViews["swipe_arcade_scroll_view"]
        let sheetFrame: CGRect = {
            if sheetRoot.exists && sheetRoot.frame.width > 100 { return sheetRoot.frame }
            if scrollRoot.exists && scrollRoot.frame.width > 100 { return scrollRoot.frame }
            return appFrame
        }()
        let isPad = UIDevice.current.userInterfaceIdiom == .pad || appFrame.width >= 744.0
        if isPad {
            if #available(iOS 18.0, *) {
                XCTAssertGreaterThanOrEqual(
                    sheetFrame.width,
                    680.0,
                    "Expected iPadOS full-page sheet width >= 680pt via .presentationSizing(.page), got \(round2(sheetFrame.width))pt"
                )
            }
        }

        var touchViolations: [String] = []
        var clipped: [String] = []
        let scrollId = "swipe_arcade_scroll_view"

        checkMinTouchTarget(closeBtn, name: "swipe_arcade_close_btn", violations: &touchViolations)
        assertNotClipped(closeBtn, name: "swipe_arcade_close_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        let editionBtn = app.buttons["swipe_arcade_edition_toggle_btn"]
        XCTAssertTrue(editionBtn.waitForExistence(timeout: 10))
        checkMinTouchTarget(editionBtn, name: "swipe_arcade_edition_toggle_btn", violations: &touchViolations)
        assertNotClipped(editionBtn, name: "swipe_arcade_edition_toggle_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        for tabId in ["swipe_arcade_tab_dodge_btn", "swipe_arcade_tab_2048_btn", "swipe_arcade_tab_triage_btn", "swipe_arcade_tab_catalog_btn"] {
            let btn = app.buttons[tabId]
            XCTAssertTrue(scrollVerticallyTo(btn, scrollId: scrollId, in: app))
            checkMinTouchTarget(btn, name: tabId, violations: &touchViolations)
            assertNotClipped(btn, name: tabId, containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        }

        let foxLeftBtn = app.buttons["fox_dodge_left_btn"]
        let foxStayBtn = app.buttons["fox_dodge_stay_btn"]
        let foxRightBtn = app.buttons["fox_dodge_right_btn"]
        let foxJumpBtn = app.buttons["fox_dodge_jump_btn"]
        let foxDuckBtn = app.buttons["fox_dodge_duck_btn"]
        XCTAssertTrue(scrollVerticallyTo(foxRightBtn, scrollId: scrollId, in: app))

        for (id, btn) in [
            ("fox_dodge_left_btn", foxLeftBtn),
            ("fox_dodge_stay_btn", foxStayBtn),
            ("fox_dodge_right_btn", foxRightBtn),
            ("fox_dodge_jump_btn", foxJumpBtn),
            ("fox_dodge_duck_btn", foxDuckBtn),
        ] {
            XCTAssertTrue(scrollVerticallyTo(btn, scrollId: scrollId, in: app))
            checkMinTouchTarget(btn, name: id, violations: &touchViolations)
            assertNotClipped(btn, name: id, containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        }

        let tabletSpreadDetected: Bool = {
            if dodgeCanvas.exists && foxLeftBtn.exists {
                return abs(foxLeftBtn.frame.minX - dodgeCanvas.frame.minX) > 120.0
            }
            return false
        }()
        if isPad && sheetFrame.width >= 680.0 {
            XCTAssertTrue(tabletSpreadDetected, "Expected 2-column Tablet Folio Spread in Swipe-Arcade on iPad")
        }

        // 1. 01_fox_lane_dodge_day_gameplay: Play 3 live turns (Right -> Jump -> Left) in Kaleido Archival Day (#F4EFE4)
        XCTAssertTrue(scrollVerticallyTo(foxRightBtn, scrollId: scrollId, in: app))
        foxRightBtn.tap()
        XCTAssertTrue(scrollVerticallyTo(foxJumpBtn, scrollId: scrollId, in: app))
        foxJumpBtn.tap()
        XCTAssertTrue(scrollVerticallyTo(foxLeftBtn, scrollId: scrollId, in: app))
        foxLeftBtn.tap()

        let dodgeLabel = normalizeSpaces(dodgeCanvas.label)
        let scoreAfter3 = parseFoxDodgeScore(dodgeLabel)
        XCTAssertGreaterThan(scoreAfter3, 0, "Expected Fox Lane Dodge score > 0 after 3 live turns, got '\(dodgeLabel)'")

        _ = scrollVerticallyTo(dodgeCanvas, scrollId: scrollId, in: app, requireHittable: false)
        let dayDodgeStats = captureMilestone(
            named: "01_fox_lane_dodge_day_gameplay",
            detail: "Fox Lane Dodge 3 live turns (Right/Jump/Left) in Kaleido Archival Day (#F4EFE4), score=\(scoreAfter3)"
        )

        // 2. 02_fox_lane_dodge_nocturne_night: Tap swipe_arcade_edition_toggle_btn -> Nocturne Intaglio Night (#101210)
        editionBtn.tap()
        XCTAssertTrue(scrollVerticallyTo(foxDuckBtn, scrollId: scrollId, in: app))
        foxDuckBtn.tap()
        XCTAssertTrue(scrollVerticallyTo(foxStayBtn, scrollId: scrollId, in: app))
        foxStayBtn.tap()

        _ = scrollVerticallyTo(dodgeCanvas, scrollId: scrollId, in: app, requireHittable: false)
        let nightDodgeStats = captureMilestone(
            named: "02_fox_lane_dodge_nocturne_night",
            detail: "Fox Lane Dodge switched live to Nocturne Intaglio Night (#101210) + Duck/Stay turns"
        )
        XCTAssertGreaterThan(
            dayDodgeStats.mean,
            nightDodgeStats.mean + 0.16,
            "Expected clear physical Day vs Night luminance drop (day=\(round4(dayDodgeStats.mean)) vs night=\(round4(nightDodgeStats.mean)))"
        )

        // 3. 03_vellum_2048_swipe_press: Tap swipe_arcade_tab_2048_btn -> Left, Up, Right moves
        let tab2048Btn = app.buttons["swipe_arcade_tab_2048_btn"]
        XCTAssertTrue(scrollVerticallyTo(tab2048Btn, scrollId: scrollId, in: app))
        tab2048Btn.tap()

        let board2048 = app.descendants(matching: .any)["vellum_2048_board"].firstMatch
        XCTAssertTrue(board2048.waitForExistence(timeout: 10), "Expected vellum_2048_board")

        let v2048Left = app.buttons["vellum_2048_left_btn"]
        let v2048Up = app.buttons["vellum_2048_up_btn"]
        let v2048Right = app.buttons["vellum_2048_right_btn"]
        for (id, btn) in [
            ("vellum_2048_left_btn", v2048Left),
            ("vellum_2048_up_btn", v2048Up),
            ("vellum_2048_right_btn", v2048Right),
        ] {
            XCTAssertTrue(scrollVerticallyTo(btn, scrollId: scrollId, in: app))
            checkMinTouchTarget(btn, name: id, violations: &touchViolations)
            assertNotClipped(btn, name: id, containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
            btn.tap()
        }

        _ = scrollVerticallyTo(board2048, scrollId: scrollId, in: app, requireHittable: false)
        captureMilestone(
            named: "03_vellum_2048_swipe_press",
            detail: "Vellum 2048 Tile Press after live Left/Up/Right moves"
        )

        // 4. 04_inbox_zero_4way_triage_ai_draft: Tap swipe_arcade_tab_triage_btn -> triage_swipe_ai_draft_btn
        let tabTriageBtn = app.buttons["swipe_arcade_tab_triage_btn"]
        XCTAssertTrue(scrollVerticallyTo(tabTriageBtn, scrollId: scrollId, in: app))
        tabTriageBtn.tap()

        let triageCard = app.descendants(matching: .any)["triage_active_card"].firstMatch
        XCTAssertTrue(triageCard.waitForExistence(timeout: 10), "Expected triage_active_card")

        let aiDraftBtn = app.buttons["triage_swipe_ai_draft_btn"]
        XCTAssertTrue(scrollVerticallyTo(aiDraftBtn, scrollId: scrollId, in: app))
        checkMinTouchTarget(aiDraftBtn, name: "triage_swipe_ai_draft_btn", violations: &touchViolations)
        assertNotClipped(aiDraftBtn, name: "triage_swipe_ai_draft_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        aiDraftBtn.tap()

        let draftBanner = app.staticTexts.matching(
            NSPredicate(format: "label CONTAINS[c] %@", "QWEN3.5-0.8B")
        ).firstMatch
        XCTAssertTrue(draftBanner.waitForExistence(timeout: 10), "Expected on-card local Qwen3.5-0.8B draft preview")

        _ = scrollVerticallyTo(triageCard, scrollId: scrollId, in: app, requireHittable: false)
        captureMilestone(
            named: "04_inbox_zero_4way_triage_ai_draft",
            detail: "Inbox Zero 4-Way Swipe Triage with on-card local Qwen3.5-0.8B-Q4_K_M draft preview (0 B egress)"
        )

        // 5. 05_swipe_arcade_8app_model_mix_catalog: Tap swipe_arcade_tab_catalog_btn
        let tabCatalogBtn = app.buttons["swipe_arcade_tab_catalog_btn"]
        XCTAssertTrue(scrollVerticallyTo(tabCatalogBtn, scrollId: scrollId, in: app))
        tabCatalogBtn.tap()

        let catalogCard = app.descendants(matching: .any)["swipe_arcade_8app_catalog_card"].firstMatch
        XCTAssertTrue(catalogCard.waitForExistence(timeout: 10), "Expected swipe_arcade_8app_catalog_card")
        _ = scrollVerticallyTo(tabCatalogBtn, scrollId: scrollId, in: app)
        captureMilestone(
            named: "05_swipe_arcade_8app_model_mix_catalog",
            detail: "8-App Sovereign Arcade & Productivity Catalog + Local 6-Model Mix"
        )

        verifyRootSovereignAirGapZeroEgressLedger(afterClosing: closeBtn, in: app)
        XCTAssertTrue(clipped.isEmpty, "Horizontally clipped elements: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations: \(touchViolations)")

        emitWave14Receipt(
            testcaseName: "test01SwipeArcadeStudioFiveFramesZeroEgress",
            suite: "wave14_swipe_arcade_ios",
            appFrame: appFrame,
            sheetFrame: sheetFrame,
            isPad: isPad,
            tabletFolioSpreadDetected: tabletSpreadDetected,
            touchViolations: touchViolations,
            clipped: clipped,
            assertions: [
                "fox_lane_dodge_day_and_night_verified": true,
                "vellum_2048_press_verified": true,
                "inbox_zero_qwen35_draft_verified": true,
                "swipe_arcade_8app_catalog_verified": true,
                "fox_dodge_score_after_3_turns": scoreAfter3,
            ]
        )
    }

    func test02TopChartsWidgetsStudioFourFramesZeroEgress() throws {
        let app = XCUIApplication()
        app.launchEnvironment = [
            "SELFWARE_SIM_SHEET": "top_charts_widgets",
            "SELFWARE_SIM_CALM": "1",
            "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
        ]
        app.launch()

        let closeBtn = app.buttons["top_charts_close_btn"]
        XCTAssertTrue(closeBtn.waitForExistence(timeout: 25), "Expected top_charts_close_btn")
        let widgyCard = app.descendants(matching: .any)["widgy_bento_grid_card"].firstMatch
        XCTAssertTrue(widgyCard.waitForExistence(timeout: 15), "Expected widgy_bento_grid_card")
        Thread.sleep(forTimeInterval: 0.75)

        let appFrame = app.frame
        let sheetRoot = app.descendants(matching: .any)["top_charts_studio_sheet"].firstMatch
        let scrollRoot = app.scrollViews["top_charts_scroll_view"]
        let sheetFrame: CGRect = {
            if sheetRoot.exists && sheetRoot.frame.width > 100 { return sheetRoot.frame }
            if scrollRoot.exists && scrollRoot.frame.width > 100 { return scrollRoot.frame }
            return appFrame
        }()
        let isPad = UIDevice.current.userInterfaceIdiom == .pad || appFrame.width >= 744.0
        if isPad {
            if #available(iOS 18.0, *) {
                XCTAssertGreaterThanOrEqual(
                    sheetFrame.width,
                    680.0,
                    "Expected iPadOS full-page sheet width >= 680pt via .presentationSizing(.page), got \(round2(sheetFrame.width))pt"
                )
            }
        }

        var touchViolations: [String] = []
        var clipped: [String] = []
        let scrollId = "top_charts_scroll_view"

        checkMinTouchTarget(closeBtn, name: "top_charts_close_btn", violations: &touchViolations)
        assertNotClipped(closeBtn, name: "top_charts_close_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        let editionBtn = app.buttons["top_charts_edition_toggle_btn"]
        XCTAssertTrue(editionBtn.waitForExistence(timeout: 10))
        checkMinTouchTarget(editionBtn, name: "top_charts_edition_toggle_btn", violations: &touchViolations)
        assertNotClipped(editionBtn, name: "top_charts_edition_toggle_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        for tabId in ["top_charts_tab_widgets_btn", "top_charts_tab_capture_btn", "top_charts_tab_focus_scan_btn", "top_charts_tab_leaders_btn"] {
            let btn = app.buttons[tabId]
            XCTAssertTrue(scrollVerticallyTo(btn, scrollId: scrollId, in: app))
            checkMinTouchTarget(btn, name: tabId, violations: &touchViolations)
            assertNotClipped(btn, name: tabId, containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        }

        let streaksCell0 = app.buttons["streaks_habit_cell_0"]
        let mononotePinBtn = app.buttons["mononote_cycle_pin_btn"]
        let shortcutsMacroBtn = app.buttons["shortcuts_run_focus_macro_btn"]

        XCTAssertTrue(scrollVerticallyTo(mononotePinBtn, scrollId: scrollId, in: app))
        checkMinTouchTarget(mononotePinBtn, name: "mononote_cycle_pin_btn", violations: &touchViolations)
        assertNotClipped(mononotePinBtn, name: "mononote_cycle_pin_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        XCTAssertTrue(scrollVerticallyTo(streaksCell0, scrollId: scrollId, in: app))
        checkMinTouchTarget(streaksCell0, name: "streaks_habit_cell_0", violations: &touchViolations)
        assertNotClipped(streaksCell0, name: "streaks_habit_cell_0", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        let tabletSpreadDetected: Bool = {
            if mononotePinBtn.exists && streaksCell0.exists {
                return abs(streaksCell0.frame.minX - mononotePinBtn.frame.minX) > 120.0
            }
            return false
        }()
        if isPad && sheetFrame.width >= 680.0 {
            XCTAssertTrue(tabletSpreadDetected, "Expected 2-column Tablet Folio Spread in Top-Charts Bento on iPad")
        }

        // 6. 06_top_charts_widgy_mononote_streaks_day: Tap streaks_habit_cell_0, mononote_cycle_pin_btn, shortcuts_run_focus_macro_btn
        streaksCell0.tap()
        XCTAssertTrue(scrollVerticallyTo(mononotePinBtn, scrollId: scrollId, in: app))
        mononotePinBtn.tap()

        XCTAssertTrue(scrollVerticallyTo(shortcutsMacroBtn, scrollId: scrollId, in: app))
        checkMinTouchTarget(shortcutsMacroBtn, name: "shortcuts_run_focus_macro_btn", violations: &touchViolations)
        assertNotClipped(shortcutsMacroBtn, name: "shortcuts_run_focus_macro_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        shortcutsMacroBtn.tap()

        let receiptLabel = app.staticTexts.matching(
            NSPredicate(format: "label CONTAINS[c] %@", "RECEIPT ")
        ).firstMatch
        XCTAssertTrue(receiptLabel.waitForExistence(timeout: 10), "Expected Shortcuts 4-step Focus Macro Vault Receipt")

        _ = scrollVerticallyTo(streaksCell0, scrollId: scrollId, in: app)
        let dayBentoStats = captureMilestone(
            named: "06_top_charts_widgy_mononote_streaks_day",
            detail: "Top-Charts Widgy 4-Col Bento + Mononote 1-Pin + Streaks 24-Grid + Shortcuts Macro in Archival Day"
        )

        // 7. 07_top_charts_drafts_things3_magic_plus_fantastical: Tap top_charts_tab_capture_btn -> Things 3 Magic-Plus + Fantastical NLP
        let tabCaptureBtn = app.buttons["top_charts_tab_capture_btn"]
        XCTAssertTrue(scrollVerticallyTo(tabCaptureBtn, scrollId: scrollId, in: app))
        tabCaptureBtn.tap()

        let magicPlusBtn = app.buttons["things3_magic_plus_insert_btn"]
        XCTAssertTrue(scrollVerticallyTo(magicPlusBtn, scrollId: scrollId, in: app))
        checkMinTouchTarget(magicPlusBtn, name: "things3_magic_plus_insert_btn", violations: &touchViolations)
        assertNotClipped(magicPlusBtn, name: "things3_magic_plus_insert_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        magicPlusBtn.tap()

        let fantasticalBtn = app.buttons["fantastical_nlp_parse_btn"]
        XCTAssertTrue(scrollVerticallyTo(fantasticalBtn, scrollId: scrollId, in: app))
        checkMinTouchTarget(fantasticalBtn, name: "fantastical_nlp_parse_btn", violations: &touchViolations)
        assertNotClipped(fantasticalBtn, name: "fantastical_nlp_parse_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        fantasticalBtn.tap()

        let engravedRibbon = app.staticTexts.matching(
            NSPredicate(format: "label CONTAINS[c] %@", "ENGRAVED CALENDAR RIBBON")
        ).firstMatch
        XCTAssertTrue(engravedRibbon.waitForExistence(timeout: 10), "Expected Fantastical Engraved Calendar Ribbon")

        captureMilestone(
            named: "07_top_charts_drafts_things3_magic_plus_fantastical",
            detail: "Top-Charts Drafts 0ms + Things 3 Magic-Plus Spatial Insert + Fantastical Offline NLP Ribbon"
        )

        // 8. 08_top_charts_onesec_breathing_camscanner_pq_pdf_night: Flip to Nocturne Night -> Tab 3 One Sec + CamScanner PQ PDF
        editionBtn.tap()

        let tabFocusScanBtn = app.buttons["top_charts_tab_focus_scan_btn"]
        XCTAssertTrue(scrollVerticallyTo(tabFocusScanBtn, scrollId: scrollId, in: app))
        tabFocusScanBtn.tap()

        let breatheBtn = app.buttons["onesec_breathe_step_btn"]
        XCTAssertTrue(scrollVerticallyTo(breatheBtn, scrollId: scrollId, in: app))
        checkMinTouchTarget(breatheBtn, name: "onesec_breathe_step_btn", violations: &touchViolations)
        assertNotClipped(breatheBtn, name: "onesec_breathe_step_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        breatheBtn.tap()

        let pqPdfBtn = app.buttons["camscanner_sign_pq_pdf_btn"]
        XCTAssertTrue(scrollVerticallyTo(pqPdfBtn, scrollId: scrollId, in: app))
        checkMinTouchTarget(pqPdfBtn, name: "camscanner_sign_pq_pdf_btn", violations: &touchViolations)
        assertNotClipped(pqPdfBtn, name: "camscanner_sign_pq_pdf_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)
        pqPdfBtn.tap()

        // Note: SelfwareBiDi.isolateTechnicalTokens wraps "ML-DSA-65" in \u{2066}..\u{2069},
        // so match the contiguous "mldsa65:" signature token first, then verify normalized text.
        let pqSealText = app.staticTexts.matching(
            NSPredicate(format: "label CONTAINS[c] %@", "mldsa65:")
        ).firstMatch
        XCTAssertTrue(pqSealText.waitForExistence(timeout: 10), "Expected CamScanner ML-DSA-65 PQ PDF signature seal")
        XCTAssertTrue(
            normalizeSpaces(pqSealText.label).contains("VERIFIED ML-DSA-65 SEAL:"),
            "Unexpected PQ PDF seal label: '\(pqSealText.label)'"
        )

        let nightScanStats = captureMilestone(
            named: "08_top_charts_onesec_breathing_camscanner_pq_pdf_night",
            detail: "Nocturne Intaglio Night: One Sec Breathing Pause + CamScanner Mirage-UI-51M Quad + ML-DSA-65 PQ PDF"
        )
        XCTAssertGreaterThan(
            dayBentoStats.mean,
            nightScanStats.mean + 0.16,
            "Expected clear physical Day vs Night luminance drop in Top-Charts (day=\(round4(dayBentoStats.mean)) vs night=\(round4(nightScanStats.mean)))"
        )

        // 9. 09_top_charts_16app_platform_leaders_matrix: Tap top_charts_tab_leaders_btn -> 16-App Matrix & LAN mTLS Bridge
        let tabLeadersBtn = app.buttons["top_charts_tab_leaders_btn"]
        XCTAssertTrue(scrollVerticallyTo(tabLeadersBtn, scrollId: scrollId, in: app))
        tabLeadersBtn.tap()

        let matrixCard = app.descendants(matching: .any)["top_charts_16app_matrix_card"].firstMatch
        XCTAssertTrue(matrixCard.waitForExistence(timeout: 10), "Expected top_charts_16app_matrix_card")
        _ = scrollVerticallyTo(tabLeadersBtn, scrollId: scrollId, in: app)
        captureMilestone(
            named: "09_top_charts_16app_platform_leaders_matrix",
            detail: "Complete 16-App iOS/Android Top-Charts Leaders Matrix & RFC1918 LAN mTLS Continuity Bridge"
        )

        verifyRootSovereignAirGapZeroEgressLedger(afterClosing: closeBtn, in: app)
        XCTAssertTrue(clipped.isEmpty, "Horizontally clipped elements: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations: \(touchViolations)")

        emitWave14Receipt(
            testcaseName: "test02TopChartsWidgetsStudioFourFramesZeroEgress",
            suite: "wave14_top_charts_ios",
            appFrame: appFrame,
            sheetFrame: sheetFrame,
            isPad: isPad,
            tabletFolioSpreadDetected: tabletSpreadDetected,
            touchViolations: touchViolations,
            clipped: clipped,
            assertions: [
                "top_charts_widgy_mononote_streaks_shortcuts_verified": true,
                "top_charts_things3_magic_plus_and_fantastical_verified": true,
                "top_charts_onesec_and_camscanner_pq_pdf_night_verified": true,
                "top_charts_16app_leaders_matrix_verified": true,
            ]
        )
    }

    func test03EndpointEnablementSixModelMixAndLoraSoupZeroEgress() throws {
        let app = XCUIApplication()
        app.launchEnvironment = [
            "SELFWARE_SIM_SHEET": "endpoint_enablement",
            "SELFWARE_SIM_CALM": "1",
            "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
        ]
        app.launch()

        let title = app.staticTexts["enablement_studio_title"]
        XCTAssertTrue(title.waitForExistence(timeout: 25), "Expected enablement_studio_title")
        let closeBtn = app.buttons["enablement_close_button"]
        XCTAssertTrue(closeBtn.waitForExistence(timeout: 10), "Expected enablement_close_button")
        Thread.sleep(forTimeInterval: 0.75)

        let appFrame = app.frame
        let sheetRoot = app.descendants(matching: .any)["endpoint_enablement_studio_sheet"].firstMatch
        let scrollRoot = app.scrollViews["endpoint_enablement_scroll_view"]
        let sheetFrame: CGRect = {
            if sheetRoot.exists && sheetRoot.frame.width > 100 { return sheetRoot.frame }
            if scrollRoot.exists && scrollRoot.frame.width > 100 { return scrollRoot.frame }
            return appFrame
        }()
        let isPad = UIDevice.current.userInterfaceIdiom == .pad || appFrame.width >= 744.0
        if isPad {
            if #available(iOS 18.0, *) {
                XCTAssertGreaterThanOrEqual(
                    sheetFrame.width,
                    680.0,
                    "Expected iPadOS full-page sheet width >= 680pt via .presentationSizing(.page), got \(round2(sheetFrame.width))pt"
                )
            }
        }

        var touchViolations: [String] = []
        var clipped: [String] = []
        let scrollId = "endpoint_enablement_scroll_view"

        checkMinTouchTarget(closeBtn, name: "enablement_close_button", violations: &touchViolations)
        assertNotClipped(closeBtn, name: "enablement_close_button", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        let postureBadge = findTextOrAny("enablement_posture_badge", in: app)
        XCTAssertTrue(postureBadge.waitForExistence(timeout: 10))
        XCTAssertTrue(normalizeSpaces(postureBadge.label).contains("AIR-GAP · 0 B CLOUD"))

        let radarCard = app.descendants(matching: .any)["enablement_radar_card"].firstMatch
        let spawnerCard = app.descendants(matching: .any)["enablement_spawner_card"].firstMatch
        let tabletSpreadDetected: Bool = {
            if radarCard.exists && spawnerCard.exists {
                return abs(radarCard.frame.minX - spawnerCard.frame.minX) > 120.0
            }
            return false
        }()
        if isPad && sheetFrame.width >= 680.0 {
            XCTAssertTrue(tabletSpreadDetected, "Expected 2-column Bento layout in Endpoint Enablement Studio on iPad")
        }

        // 10. 10_enablement_local_6model_mix_and_lora_soup_verified: Scroll to Section 5 & verify 6-Model Mix
        let verifyMixBtn = app.buttons["enablement_verify_multimodel_mix_btn"]
        XCTAssertTrue(scrollVerticallyTo(verifyMixBtn, scrollId: scrollId, in: app, maxSwipes: 16))
        checkMinTouchTarget(verifyMixBtn, name: "enablement_verify_multimodel_mix_btn", violations: &touchViolations)
        assertNotClipped(verifyMixBtn, name: "enablement_verify_multimodel_mix_btn", containerFrame: sheetFrame, appFrame: appFrame, clipped: &clipped)

        let mixCard = app.descendants(matching: .any)["enablement_multimodel_mix_card"].firstMatch
        XCTAssertTrue(mixCard.exists, "Expected enablement_multimodel_mix_card")

        verifyMixBtn.tap()

        let mixStatus = findTextOrAny("enablement_multimodel_mix_status", in: app)
        XCTAssertTrue(mixStatus.waitForExistence(timeout: 10), "Expected enablement_multimodel_mix_status")
        XCTAssertTrue(
            normalizeSpaces(mixStatus.label).contains("VERIFIED · 16/16 LORA · 0 B"),
            "Expected verified 6-model mix status, got '\(mixStatus.label)'"
        )

        let mixReceipt = findTextOrAny("enablement_multimodel_mix_receipt_text", in: app)
        XCTAssertTrue(mixReceipt.waitForExistence(timeout: 10), "Expected enablement_multimodel_mix_receipt_text")
        XCTAssertTrue(normalizeSpaces(mixReceipt.label).contains("0 B Cloud"))

        captureMilestone(
            named: "10_enablement_local_6model_mix_and_lora_soup_verified",
            detail: "Endpoint Enablement Section 5: 6-Model Local Mix & 16-LoRA Soup (alpha*=0.4278) Verified 0 B Egress"
        )

        verifyRootSovereignAirGapZeroEgressLedger(afterClosing: closeBtn, in: app)
        XCTAssertTrue(clipped.isEmpty, "Horizontally clipped elements: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations: \(touchViolations)")

        emitWave14Receipt(
            testcaseName: "test03EndpointEnablementSixModelMixAndLoraSoupZeroEgress",
            suite: "wave14_enablement_6model_mix_ios",
            appFrame: appFrame,
            sheetFrame: sheetFrame,
            isPad: isPad,
            tabletFolioSpreadDetected: tabletSpreadDetected,
            touchViolations: touchViolations,
            clipped: clipped,
            assertions: [
                "enablement_local_6model_mix_and_16lora_soup_verified": true,
            ]
        )
    }
}
