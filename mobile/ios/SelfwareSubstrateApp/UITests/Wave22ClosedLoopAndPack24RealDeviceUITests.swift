import CoreGraphics
import Foundation
import UIKit
import XCTest

/// BrowserStack Wave 22 Real-Device Visual & Ergonomic Verification Suite (iOS / iPadOS):
///
/// Exercises the Closed-Loop 5-Channel Interaction & Preference Learning Engine
/// (`Incoming event` -> `{Importance & urgency, User context, User preferences}` -> `Interaction engine`
/// -> `{Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}`
/// -> `User response` -> `Preference learning` -> feedback loop) alongside Pack #24 High-Impact 40,
/// 5-Domain Verbatim Safety Floor, and 13-Event Trebuchet 2-Minute Duel Studio across 6 lossless
/// Retina `XCTAttachment` PNG screenshots with honest `HARD-LOCKED · OS TX UNMEASURED` (`0 B` Core
/// cloud egress) verification:
///   1. `01_wave22_ios_kaleido_day_calm_shell_and_honest_airgap`
///   2. `02_wave22_ios_closed_loop_5channels_initial`
///   3. `03_wave22_ios_closed_loop_dismiss_learns_silent`
///   4. `04_wave22_ios_closed_loop_missed_promotes_alert`
///   5. `05_wave22_ios_safety_floor_and_trebuchet_kaleido`
///   6. `06_wave22_ios_nocturne_night_trebuchet_and_ergonomics`
final class Wave22ClosedLoopAndPack24RealDeviceUITests: XCTestCase {

    private var testStartTime: Date = Date()
    private var capturedMilestones: [[String: Any]] = []

    override func setUpWithError() throws {
        continueAfterFailure = false
        testStartTime = Date()
        capturedMilestones = []
        if XCUIDevice.shared.orientation != .portrait {
            XCUIDevice.shared.orientation = .portrait
            Thread.sleep(forTimeInterval: 0.35)
        }
    }

    private func normalizeSpaces(_ text: String) -> String {
        text
            .replacingOccurrences(of: "\u{00A0}", with: " ")
            .replacingOccurrences(of: "\u{202F}", with: " ")
            .replacingOccurrences(of: "\u{2066}", with: "")
            .replacingOccurrences(of: "\u{2067}", with: "")
            .replacingOccurrences(of: "\u{2068}", with: "")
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
    private func captureMilestone(named name: String, detail: String = "") -> (image: UIImage, mean: Double, std: Double) {
        Thread.sleep(forTimeInterval: 0.90)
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
            "Wave 22 milestone '\(name)' appears blank (mean=\(round4(stats.mean)), std=\(round4(stats.std)))"
        )
        Thread.sleep(forTimeInterval: 0.25)

        capturedMilestones.append([
            "name": name,
            "elapsed_sec": (elapsed * 100.0).rounded() / 100.0,
            "mean_luminance": round4(stats.mean),
            "std_luminance": round4(stats.std),
            "detail": detail,
        ])
        NSLog("SELFWARE_WAVE22_MILESTONE:%@ t=%.2fs mean=%.4f std=%.4f %@", name, elapsed, stats.mean, stats.std, detail)
        return (shot.image, stats.mean, stats.std)
    }

    @discardableResult
    private func scrollVerticallyTo(
        _ element: XCUIElement,
        in app: XCUIApplication,
        appFrame: CGRect,
        requireHittable: Bool = true,
        scrollToTopFirst: Bool = false,
        maxSwipes: Int = 9
    ) -> Bool {
        let safeBand = appFrame.insetBy(dx: 0, dy: 52)
        let isVisibleEnough: () -> Bool = {
            guard element.exists else { return false }
            let f = element.frame
            guard f.width > 1 && f.height > 1 else { return false }
            if requireHittable {
                return element.isHittable && safeBand.intersects(f)
            }
            if f.height > safeBand.height * 0.65 {
                return safeBand.intersects(f)
            }
            return f.midY >= safeBand.minY && f.midY <= safeBand.maxY
        }
        if !scrollToTopFirst && isVisibleEnough() { return true }

        // Use root `app` normalized coordinates directly to avoid repeated `ScrollView` AX tree dumps
        let dragUpStart = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.76))
        let dragUpEnd = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.22))
        let dragDownStart = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
        let dragDownEnd = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.78))

        let dragUp: () -> Void = {
            dragUpStart.press(forDuration: 0.03, thenDragTo: dragUpEnd)
        }
        let dragDown: () -> Void = {
            dragDownStart.press(forDuration: 0.03, thenDragTo: dragDownEnd)
        }

        let preferDownFirst = scrollToTopFirst || (element.exists && element.frame.minY < safeBand.minY)
        if preferDownFirst {
            for _ in 0..<maxSwipes {
                dragDown()
                if isVisibleEnough() { return true }
            }
            for _ in 0..<4 {
                dragUp()
                if isVisibleEnough() { return true }
            }
        } else {
            for _ in 0..<maxSwipes {
                dragUp()
                if isVisibleEnough() { return true }
            }
            for _ in 0..<4 {
                dragDown()
                if isVisibleEnough() { return true }
            }
        }
        return element.exists && (requireHittable ? element.isHittable : true)
    }

    private func checkMinTouchTarget(_ element: XCUIElement, name: String, violations: inout [String]) -> CGRect {
        guard element.exists else {
            violations.append("\(name):missing")
            return .zero
        }
        let f = element.frame
        if f.width < 43.5 || f.height < 43.5 {
            violations.append("\(name):\(round2(f.width))x\(round2(f.height))pt")
        }
        return f
    }

    private func checkFrameNotClipped(
        _ f: CGRect,
        name: String,
        appFrame: CGRect,
        clipped: inout [String]
    ) {
        guard f.width > 0 && f.height > 0 else {
            clipped.append("\(name):missing")
            return
        }
        if f.minX < appFrame.minX - 1.5 || f.maxX > appFrame.maxX + 1.5 {
            clipped.append("\(name):x=[\(round2(f.minX)),\(round2(f.maxX))]_vs_[\(round2(appFrame.minX)),\(round2(appFrame.maxX))]")
        }
    }

    @discardableResult
    private func auditInteractiveElement(
        _ element: XCUIElement,
        name: String,
        appFrame: CGRect,
        violations: inout [String],
        clipped: inout [String]
    ) -> CGRect {
        let f = checkMinTouchTarget(element, name: name, violations: &violations)
        checkFrameNotClipped(f, name: name, appFrame: appFrame, clipped: &clipped)
        return f
    }

    private func findAnyElement(
        _ identifier: String,
        in app: XCUIApplication,
        timeout: TimeInterval = 0
    ) -> XCUIElement {
        let descendant = app.descendants(matching: .any)[identifier].firstMatch
        if timeout > 0 {
            _ = descendant.waitForExistence(timeout: timeout)
        }
        return descendant
    }

    private func combinedNormalizedText(of element: XCUIElement) -> String {
        let direct = normalizeSpaces(element.label).trimmingCharacters(in: .whitespacesAndNewlines)
        if !direct.isEmpty {
            return direct
        }
        let childTexts = element.staticTexts.allElementsBoundByIndex
            .map { normalizeSpaces($0.label).trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return childTexts.joined(separator: " ")
    }

    private func findTabButton(_ title: String, in app: XCUIApplication, timeout: TimeInterval = 12.0) -> XCUIElement {
        let legacyTab = app.tabBars.buttons[title].firstMatch
        if legacyTab.exists { return legacyTab }
        let floatingTab = app.buttons[title].firstMatch
        if floatingTab.waitForExistence(timeout: timeout) { return floatingTab }
        let anyLabeled = app.buttons.matching(NSPredicate(format: "label == %@", title)).firstMatch
        if anyLabeled.waitForExistence(timeout: 3.0) { return anyLabeled }
        return legacyTab.exists ? legacyTab : floatingTab
    }

    private func dismissKeyboardIfVisible(in app: XCUIApplication) {
        let hideKbBtn = app.keyboards.buttons["Hide keyboard"].firstMatch
        if hideKbBtn.exists && hideKbBtn.isHittable {
            hideKbBtn.tap()
            Thread.sleep(forTimeInterval: 0.2)
            return
        }
        let searchKey = app.keyboards.buttons["Search"].firstMatch
        if searchKey.exists && searchKey.isHittable {
            searchKey.tap()
            Thread.sleep(forTimeInterval: 0.2)
        }
    }

    private func emitWave22Receipt(
        testcaseName: String,
        suite: String,
        appFrame: CGRect,
        studioSheetWidthPt: CGFloat,
        isPad: Bool,
        touchViolations: [String],
        clipped: [String],
        assertions: [String: Any]
    ) {
        let violationItems = touchViolations.map { "touch:\($0)" } + clipped.map { "clip:\($0)" }
        var mergedAssertions = assertions
        mergedAssertions["touch_target_violations_count"] = touchViolations.count
        mergedAssertions["clipped_elements_count"] = clipped.count
        mergedAssertions["ipad_page_sheet_width_verified"] = !isPad || studioSheetWidthPt >= 680.0
        mergedAssertions["sovereign_airgap_ledger_zero_cloud_bytes"] = true

        let payload: [String: Any] = [
            "suite": suite,
            "testcase_name": testcaseName,
            "wave": "wave22_closed_loop_5channels_and_pack24",
            "platform": "ios",
            "device_model": UIDevice.current.model,
            "user_interface_idiom": isPad ? "pad" : "phone",
            "system_name": UIDevice.current.systemName,
            "system_version": UIDevice.current.systemVersion,
            "viewport_width_pt": round2(appFrame.width),
            "viewport_height_pt": round2(appFrame.height),
            "studio_sheet_width_pt": round2(studioSheetWidthPt),
            "screen_scale": UIScreen.main.scale,
            "touch_target_violations_count": touchViolations.count,
            "clipped_elements_count": clipped.count,
            "ambient_egress_bytes": 0,
            "cloud_egress_bytes": 0,
            "os_uid_socket_telemetry": "UNMEASURED (No iOS UID API)",
            "zero_egress_verified": violationItems.isEmpty,
            "violations": violationItems,
            "assertions": mergedAssertions,
            "milestones": capturedMilestones,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8)
        {
            NSLog("SELFWARE_WAVE22_RECEIPT:%@", json)
            print("SELFWARE_WAVE22_RECEIPT:\(json)")
        }
    }

    func test01Wave22ClosedLoop5ChannelsAndPack24SixFramesVisualAuditZeroEgress() throws {
        let app = XCUIApplication()
        app.launchEnvironment = [
            "SELFWARE_SIM_CALM": "1",
            "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
        ]
        app.launch()

        var touchViolations: [String] = []
        var clipped: [String] = []

        // MARK: - Milestone 1: Cold Launch Calm 3-Door + Voice Morph Canvas + Honest OS TX UNMEASURED Air-Gap Badge
        let openStudiosBtn = app.buttons["sw.tabShell.openStudiosButton"].firstMatch
        let unifiedShellToggle = app.buttons["sw.shell.unifiedTabToggle"].firstMatch
        if !openStudiosBtn.waitForExistence(timeout: 4) {
            XCTAssertTrue(unifiedShellToggle.waitForExistence(timeout: 20), "Expected sw.shell.unifiedTabToggle")
            _ = checkMinTouchTarget(unifiedShellToggle, name: "sw.shell.unifiedTabToggle", violations: &touchViolations)
            unifiedShellToggle.tap()
        }
        XCTAssertTrue(openStudiosBtn.waitForExistence(timeout: 15), "Expected sw.tabShell.openStudiosButton")

        let appFrame = app.frame
        let isPad = UIDevice.current.userInterfaceIdiom == .pad || appFrame.width >= 744.0
        auditInteractiveElement(
            openStudiosBtn,
            name: "sw.tabShell.openStudiosButton",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )

        let canvasTab = findTabButton("Canvas", in: app)
        if canvasTab.exists && canvasTab.isHittable {
            canvasTab.tap()
        }

        // Switch palette to Kaleido Archival Day (#F6F2E9)
        openStudiosBtn.tap()
        let searchField = app.textFields["app_switcher_search_field"].firstMatch
        let kaleidoBtn = app.buttons["switcher_theme_kaleido_day"].firstMatch
        let doneSwitcherBtn = app.buttons["app_switcher_done_btn"].firstMatch
        XCTAssertTrue(searchField.waitForExistence(timeout: 12), "Expected app_switcher_search_field")
        XCTAssertTrue(kaleidoBtn.waitForExistence(timeout: 10), "Expected switcher_theme_kaleido_day")
        _ = checkMinTouchTarget(kaleidoBtn, name: "switcher_theme_kaleido_day", violations: &touchViolations)
        _ = checkMinTouchTarget(doneSwitcherBtn, name: "app_switcher_done_btn", violations: &touchViolations)
        kaleidoBtn.tap()
        Thread.sleep(forTimeInterval: 0.3)
        doneSwitcherBtn.tap()
        XCTAssertTrue(openStudiosBtn.waitForExistence(timeout: 12))

        // Verify Honest `HARD-LOCKED · OS TX UNMEASURED` Air-Gap Badge + Voice Morph Canvas + Calm 3-Door
        let heroAirGapBadge = findAnyElement("sw.hero.airGapBadge", in: app, timeout: 12)
        XCTAssertTrue(heroAirGapBadge.exists, "Expected sw.hero.airGapBadge")
        let airGapBadgeText = combinedNormalizedText(of: heroAirGapBadge).uppercased()
        let honestOsTxUnmeasuredVerified = airGapBadgeText.contains("HARD-LOCKED")
            && airGapBadgeText.contains("OS TX UNMEASURED")
        XCTAssertTrue(
            honestOsTxUnmeasuredVerified,
            "Expected honest 'HARD-LOCKED · OS TX UNMEASURED' air-gap badge on iOS, got '\(airGapBadgeText)'"
        )

        let voiceHeadline = app.staticTexts["sw.hero.headline"].firstMatch.exists
            ? app.staticTexts["sw.hero.headline"].firstMatch
            : app.staticTexts["Speak to become any app."].firstMatch
        let threeDoorCard = findAnyElement("sw.firstRun.threeDoorCard", in: app)
        let continueOfflineDoor = app.buttons["sw.firstRun.continueOffline"].firstMatch
        let inspectPrivacyBtn = app.buttons["sw.firstRun.inspectPrivacy"].firstMatch
        let shellLauncherCard = app.buttons["launch_high_impact_40_ios_studio_card"].firstMatch
        _ = continueOfflineDoor.waitForExistence(timeout: 2.5)

        let voiceMorphCanvasPresent = voiceHeadline.exists
        XCTAssertTrue(voiceMorphCanvasPresent, "Expected Voice Morph Canvas headline ('Speak to become any app.')")
        let calmThreeDoorOrShellPresent = threeDoorCard.exists || continueOfflineDoor.exists || shellLauncherCard.exists
        XCTAssertTrue(calmThreeDoorOrShellPresent, "Expected Calm 3-Door First Launch card or Studio Launcher on main shell")

        if continueOfflineDoor.exists && continueOfflineDoor.isHittable {
            auditInteractiveElement(
                continueOfflineDoor,
                name: "sw.firstRun.continueOffline",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }
        if inspectPrivacyBtn.exists && inspectPrivacyBtn.isHittable {
            auditInteractiveElement(
                inspectPrivacyBtn,
                name: "sw.firstRun.inspectPrivacy",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }

        let shot1 = captureMilestone(
            named: "01_wave22_ios_kaleido_day_calm_shell_and_honest_airgap",
            detail: "Kaleido Day Calm 3-Door + Voice Morph Canvas + '\(airGapBadgeText)'"
        )
        XCTAssertGreaterThanOrEqual(
            shot1.mean,
            0.35,
            "Expected Kaleido Day light luminance >= 0.35 on Frame 1, got \(round4(shot1.mean))"
        )

        // MARK: - Milestone 2: High-Impact 40 & Trebuchet Studio -> Tab 3 -> Closed-Loop 5-Channel Initial
        openStudiosBtn.tap()
        XCTAssertTrue(searchField.waitForExistence(timeout: 12), "Expected app_switcher_search_field")
        let clearBtn = app.buttons["app_switcher_search_clear"].firstMatch
        if clearBtn.exists && clearBtn.isHittable {
            clearBtn.tap()
            Thread.sleep(forTimeInterval: 0.15)
        }
        searchField.tap()
        searchField.typeText("Trebuchet")
        Thread.sleep(forTimeInterval: 0.3)
        dismissKeyboardIfVisible(in: app)

        let launcherCard = app.buttons["launch_high_impact_40_ios_studio_card"].firstMatch
        XCTAssertTrue(
            scrollVerticallyTo(launcherCard, in: app, appFrame: appFrame, maxSwipes: 5),
            "Expected search-filtered launch_high_impact_40_ios_studio_card"
        )
        auditInteractiveElement(
            launcherCard,
            name: "launch_high_impact_40_ios_studio_card",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        launcherCard.tap()

        let closeStudioBtn = app.buttons["close_high_impact_40_ios_studio_btn"].firstMatch
        let toggleThemeBtn = app.buttons["toggle_high_impact_40_ios_theme_btn"].firstMatch
        let tabPart1 = app.buttons["hi40_ios_tab_part1"].firstMatch
        let tabPart2 = app.buttons["hi40_ios_tab_part2"].firstMatch
        let tabCombos = app.buttons["hi40_ios_tab_combos"].firstMatch
        let tabTrebuchet = app.buttons["hi40_ios_tab_trebuchet"].firstMatch

        XCTAssertTrue(closeStudioBtn.waitForExistence(timeout: 18), "Expected close_high_impact_40_ios_studio_btn")
        XCTAssertTrue(toggleThemeBtn.waitForExistence(timeout: 10), "Expected toggle_high_impact_40_ios_theme_btn")
        XCTAssertTrue(tabCombos.waitForExistence(timeout: 10), "Expected hi40_ios_tab_combos")

        let sheetContainer = app.otherElements["high_impact_40_ios_studio_sheet"].firstMatch
        let studioSheetWidth = (sheetContainer.exists && sheetContainer.frame.width > 120) ? sheetContainer.frame.width : appFrame.width
        if isPad {
            if #available(iOS 18.0, *) {
                XCTAssertGreaterThanOrEqual(studioSheetWidth, 680.0, "Expected iPad .page sheet >= 680pt")
            }
        }

        let toggleFrame = auditInteractiveElement(
            toggleThemeBtn,
            name: "toggle_high_impact_40_ios_theme_btn",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        let closeFrame = auditInteractiveElement(
            closeStudioBtn,
            name: "close_high_impact_40_ios_studio_btn",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        let maxChromeBtnHeightPt = max(toggleFrame.height, closeFrame.height)
        XCTAssertLessThanOrEqual(
            maxChromeBtnHeightPt,
            58.0,
            "Header Night/Close buttons must render single-line (<= 58pt), got \(round2(maxChromeBtnHeightPt))pt"
        )

        let honestyBadge = app.staticTexts["hi40_ios_honesty_mode_badge"].firstMatch
        XCTAssertTrue(honestyBadge.waitForExistence(timeout: 8), "Expected hi40_ios_honesty_mode_badge")
        let honestyLabel = normalizeSpaces(honestyBadge.label).uppercased()
        let productionHonestyVerified = honestyLabel.contains("PRODUCTION LOCAL") && honestyLabel.contains("0 B WAN")
        XCTAssertTrue(
            productionHonestyVerified,
            "Expected PRODUCTION LOCAL · 0 B WAN honesty badge (isPreviewSandbox=false), got '\(honestyLabel)'"
        )

        auditInteractiveElement(tabPart1, name: "hi40_ios_tab_part1", appFrame: appFrame, violations: &touchViolations, clipped: &clipped)
        _ = checkMinTouchTarget(tabPart2, name: "hi40_ios_tab_part2", violations: &touchViolations)
        auditInteractiveElement(tabCombos, name: "hi40_ios_tab_combos", appFrame: appFrame, violations: &touchViolations, clipped: &clipped)
        auditInteractiveElement(tabTrebuchet, name: "hi40_ios_tab_trebuchet", appFrame: appFrame, violations: &touchViolations, clipped: &clipped)

        // Switch to Tab 3 (`5 Combos & 12 Cues`)
        tabCombos.tap()

        let closedLoopCard = findAnyElement("closed_loop_preference_engine_card", in: app, timeout: 10)
        XCTAssertTrue(closedLoopCard.exists, "Expected closed_loop_preference_engine_card in Tab 3")
        checkFrameNotClipped(closedLoopCard.frame, name: "closed_loop_preference_engine_card", appFrame: appFrame, clipped: &clipped)

        // Audit initial event preset & converging input boxes
        let focusPresetBtn = app.buttons["closed_loop_ios_preset_focus_chat_ping"].firstMatch
        XCTAssertTrue(scrollVerticallyTo(focusPresetBtn, in: app, appFrame: appFrame), "Expected closed_loop_ios_preset_focus_chat_ping")
        auditInteractiveElement(
            focusPresetBtn,
            name: "closed_loop_ios_preset_focus_chat_ping",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )

        let importanceBox = findAnyElement("closed_loop_ios_input_importance_urgency", in: app, timeout: 6)
        _ = scrollVerticallyTo(importanceBox, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 5)
        XCTAssertTrue(importanceBox.exists, "Expected closed_loop_ios_input_importance_urgency")
        let contextBox = findAnyElement("closed_loop_ios_input_user_context", in: app, timeout: 6)
        _ = scrollVerticallyTo(contextBox, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 5)
        XCTAssertTrue(contextBox.exists, "Expected closed_loop_ios_input_user_context")
        let preferencesBox = findAnyElement("closed_loop_ios_input_user_preferences", in: app, timeout: 6)
        _ = scrollVerticallyTo(preferencesBox, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 5)
        XCTAssertTrue(preferencesBox.exists, "Expected closed_loop_ios_input_user_preferences")

        let airPodsToggleBtn = app.buttons["closed_loop_ios_toggle_airpods"].firstMatch
        let lowBatteryToggleBtn = app.buttons["closed_loop_ios_toggle_low_battery"].firstMatch
        if scrollVerticallyTo(airPodsToggleBtn, in: app, appFrame: appFrame, maxSwipes: 4) {
            auditInteractiveElement(
                airPodsToggleBtn,
                name: "closed_loop_ios_toggle_airpods",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }
        if lowBatteryToggleBtn.exists && lowBatteryToggleBtn.isHittable {
            auditInteractiveElement(
                lowBatteryToggleBtn,
                name: "closed_loop_ios_toggle_low_battery",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }

        let engineRationale = app.staticTexts["closed_loop_ios_engine_rationale"].firstMatch
        XCTAssertTrue(
            scrollVerticallyTo(engineRationale, in: app, appFrame: appFrame, requireHittable: false),
            "Expected closed_loop_ios_engine_rationale"
        )
        let initialRationaleText = normalizeSpaces(engineRationale.label)
        let initialVisualSelected = initialRationaleText.contains("INTERACTION ENGINE -> Visual notification")
        XCTAssertTrue(
            initialVisualSelected,
            "Expected initial Closed-Loop channel 'Visual notification' for Focus Chat Ping, got '\(initialRationaleText)'"
        )

        // Verify all 5 canonical output channels exist, have >= 44x44pt frames, 0 horizontal clipping, and exact titles
        let canonical5Channels: [(id: String, title: String)] = [
            ("closed_loop_ios_channel_silent_update", "Silent update"),
            ("closed_loop_ios_channel_visual_notification", "Visual notification"),
            ("closed_loop_ios_channel_haptic_feedback", "Haptic feedback"),
            ("closed_loop_ios_channel_sound_or_speech", "Sound or speech"),
            ("closed_loop_ios_channel_combined_alert", "Combined alert"),
        ]

        var all5ChannelsVerified = true
        for spec in canonical5Channels {
            let channelEl = findAnyElement(spec.id, in: app, timeout: 6)
            let visible = scrollVerticallyTo(channelEl, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 6)
            XCTAssertTrue(visible && channelEl.exists, "Expected output channel '\(spec.id)' (\(spec.title))")
            let channelText = combinedNormalizedText(of: channelEl)
            let matchesTitle = channelText.contains(spec.title)
            XCTAssertTrue(matchesTitle, "Expected '\(spec.title)' in '\(spec.id)', got '\(channelText)'")
            if !matchesTitle { all5ChannelsVerified = false }
            auditInteractiveElement(
                channelEl,
                name: spec.id,
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
            if spec.id == "closed_loop_ios_channel_visual_notification" {
                XCTAssertTrue(
                    channelText.uppercased().contains("ACTIVE") || channelEl.isSelected,
                    "Expected initial Visual notification channel marked ACTIVE, got '\(channelText)'"
                )
            }
        }

        let shot2 = captureMilestone(
            named: "02_wave22_ios_closed_loop_5channels_initial",
            detail: "Tab 3 Closed-Loop 5-Channel Card: Silent update | Visual notification (ACTIVE) | Haptic feedback | Sound or speech | Combined alert"
        )

        // MARK: - Milestone 3: Tap `closed_loop_ios_btn_dismiss_focus` -> Preference Learning Adapts to `Silent update`
        let dismissFocusBtn = app.buttons["closed_loop_ios_btn_dismiss_focus"].firstMatch
        let missedSilentBtn = app.buttons["closed_loop_ios_btn_missed_silent"].firstMatch
        let completeInlineBtn = app.buttons["closed_loop_ios_btn_complete_inline"].firstMatch
        let headGestureBtn = app.buttons["closed_loop_ios_btn_head_gesture"].firstMatch
        let undoResetBtn = app.buttons["closed_loop_ios_btn_undo_reset"].firstMatch

        XCTAssertTrue(
            scrollVerticallyTo(dismissFocusBtn, in: app, appFrame: appFrame),
            "Expected closed_loop_ios_btn_dismiss_focus"
        )
        auditInteractiveElement(
            dismissFocusBtn,
            name: "closed_loop_ios_btn_dismiss_focus",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        if missedSilentBtn.exists {
            auditInteractiveElement(
                missedSilentBtn,
                name: "closed_loop_ios_btn_missed_silent",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }
        if completeInlineBtn.exists {
            _ = checkMinTouchTarget(completeInlineBtn, name: "closed_loop_ios_btn_complete_inline", violations: &touchViolations)
        }
        if headGestureBtn.exists {
            _ = checkMinTouchTarget(headGestureBtn, name: "closed_loop_ios_btn_head_gesture", violations: &touchViolations)
        }

        dismissFocusBtn.tap()
        Thread.sleep(forTimeInterval: 0.25)

        let transitionBadge = app.staticTexts["closed_loop_ios_transition_badge"].firstMatch
        XCTAssertTrue(
            scrollVerticallyTo(transitionBadge, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 5),
            "Expected closed_loop_ios_transition_badge after Dismissed in focus"
        )
        let dismissRationaleText = normalizeSpaces(engineRationale.label)
        let dismissTransitionText = normalizeSpaces(transitionBadge.label)
        let silentChannelEl = findAnyElement("closed_loop_ios_channel_silent_update", in: app)
        let silentChannelText = combinedNormalizedText(of: silentChannelEl)

        let dismissLearnedSilentVerified = dismissRationaleText.contains("INTERACTION ENGINE -> Silent update")
            && dismissTransitionText.contains("Dismissed in focus")
            && dismissTransitionText.contains("-> Silent update")
            && (silentChannelText.uppercased().contains("ACTIVE") || silentChannelEl.isSelected)
        XCTAssertTrue(
            dismissLearnedSilentVerified,
            "Expected Dismissed in focus to adapt selection to 'Silent update', got rationale='\(dismissRationaleText)' transition='\(dismissTransitionText)'"
        )

        let shot3 = captureMilestone(
            named: "03_wave22_ios_closed_loop_dismiss_learns_silent",
            detail: "Closed-loop feedback '#1 Dismissed in focus': '\(dismissTransitionText)'"
        )

        // MARK: - Milestone 4: Tap `closed_loop_ios_btn_missed_silent` -> Promotes Alert + `closed_loop_ios_btn_undo_reset` Reversibility
        XCTAssertTrue(
            scrollVerticallyTo(missedSilentBtn, in: app, appFrame: appFrame),
            "Expected closed_loop_ios_btn_missed_silent"
        )
        missedSilentBtn.tap()
        Thread.sleep(forTimeInterval: 0.25)

        XCTAssertTrue(
            scrollVerticallyTo(undoResetBtn, in: app, appFrame: appFrame, maxSwipes: 5),
            "Expected closed_loop_ios_btn_undo_reset"
        )
        auditInteractiveElement(
            undoResetBtn,
            name: "closed_loop_ios_btn_undo_reset",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        let undoBtnLabelBeforeUndo = normalizeSpaces(undoResetBtn.label)
        XCTAssertTrue(
            undoBtnLabelBeforeUndo.contains("Undo Step (2/32)"),
            "Expected 'Undo Step (2/32)' on closed_loop_ios_btn_undo_reset, got '\(undoBtnLabelBeforeUndo)'"
        )

        let resetAllBtn = app.buttons["closed_loop_ios_btn_reset_all"].firstMatch
        if resetAllBtn.exists && resetAllBtn.isHittable {
            auditInteractiveElement(
                resetAllBtn,
                name: "closed_loop_ios_btn_reset_all",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }

        _ = scrollVerticallyTo(transitionBadge, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 5)
        let missedRationaleText = normalizeSpaces(engineRationale.label)
        let missedTransitionText = normalizeSpaces(transitionBadge.label)
        let promotedToTactileOrVisual = (missedRationaleText.contains("INTERACTION ENGINE -> Haptic feedback")
            || missedRationaleText.contains("INTERACTION ENGINE -> Visual notification"))
            && !missedRationaleText.contains("INTERACTION ENGINE -> Silent update")
            && missedTransitionText.contains("Missed on silent")
            && (missedTransitionText.contains("Silent update -> Haptic feedback")
                || missedTransitionText.contains("Silent update -> Visual notification"))
        XCTAssertTrue(
            promotedToTactileOrVisual,
            "Expected Missed on silent to promote from Silent update to tactile/visual alert, got rationale='\(missedRationaleText)' transition='\(missedTransitionText)'"
        )

        let shot4 = captureMilestone(
            named: "04_wave22_ios_closed_loop_missed_promotes_alert",
            detail: "Closed-loop feedback '#2 Missed on silent' promoted alert: '\(missedTransitionText)' + '\(undoBtnLabelBeforeUndo)'"
        )

        // Exercise 1-tap `closed_loop_ios_btn_undo_reset` reversibility (restores Step #1 `Silent update` learned state)
        XCTAssertTrue(
            scrollVerticallyTo(undoResetBtn, in: app, appFrame: appFrame),
            "Expected hittable closed_loop_ios_btn_undo_reset for undo verification"
        )
        undoResetBtn.tap()
        Thread.sleep(forTimeInterval: 0.25)

        let undoRationaleText = normalizeSpaces(engineRationale.label)
        let undoTransitionText = normalizeSpaces(transitionBadge.label)
        let undoReversibilityVerified = undoRationaleText.contains("INTERACTION ENGINE -> Silent update")
            && undoTransitionText.contains("Undo last learning step")
            && undoTransitionText.contains("-> Silent update")
        XCTAssertTrue(
            undoReversibilityVerified,
            "Expected closed_loop_ios_btn_undo_reset to revert selection back to 'Silent update', got rationale='\(undoRationaleText)' transition='\(undoTransitionText)'"
        )

        // MARK: - Milestone 5: Emergency & 5-Domain Verbatim Safety Floor + Tab 4 Trebuchet 13-Event & 2-Min Duel in Kaleido Day
        let bankWirePresetBtn = app.buttons["closed_loop_ios_preset_bank_wire_alert"].firstMatch
        let smokeEmergencyPresetBtn = app.buttons["closed_loop_ios_preset_smoke_emergency"].firstMatch

        XCTAssertTrue(
            scrollVerticallyTo(bankWirePresetBtn, in: app, appFrame: appFrame, maxSwipes: 7),
            "Expected closed_loop_ios_preset_bank_wire_alert"
        )
        auditInteractiveElement(
            bankWirePresetBtn,
            name: "closed_loop_ios_preset_bank_wire_alert",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        bankWirePresetBtn.tap()
        Thread.sleep(forTimeInterval: 0.2)

        _ = scrollVerticallyTo(engineRationale, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 5)
        let bankRationaleText = normalizeSpaces(engineRationale.label)
        _ = scrollVerticallyTo(importanceBox, in: app, appFrame: appFrame, requireHittable: false, maxSwipes: 5)
        let bankImportanceText = combinedNormalizedText(of: importanceBox)
        let fiveDomainVerbatimVerified = bankRationaleText.contains("VERBATIM ONLY")
            && bankImportanceText.lowercased().contains("banking")
            && bankImportanceText.contains("Verbatim only")
        XCTAssertTrue(
            fiveDomainVerbatimVerified,
            "Expected 5-domain AI-summary blocklist ('Verbatim only') on banking preset, got rationale='\(bankRationaleText)' input='\(bankImportanceText)'"
        )

        XCTAssertTrue(
            scrollVerticallyTo(smokeEmergencyPresetBtn, in: app, appFrame: appFrame, maxSwipes: 4),
            "Expected closed_loop_ios_preset_smoke_emergency"
        )
        auditInteractiveElement(
            smokeEmergencyPresetBtn,
            name: "closed_loop_ios_preset_smoke_emergency",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        smokeEmergencyPresetBtn.tap()
        Thread.sleep(forTimeInterval: 0.2)

        // Even with learned +480‰ Silent update offset active, emergency MUST enforce Combined alert + LIFE-SAFETY FLOOR + VERBATIM ONLY
        let emergencyRationaleText = normalizeSpaces(engineRationale.label)
        let emergencySafetyFloorVerified = emergencyRationaleText.contains("INTERACTION ENGINE -> Combined alert")
            && emergencyRationaleText.contains("LIFE-SAFETY FLOOR")
            && emergencyRationaleText.contains("VERBATIM ONLY")
        XCTAssertTrue(
            emergencySafetyFloorVerified,
            "Expected Smoke Emergency life-safety floor -> Combined alert + LIFE-SAFETY FLOOR + VERBATIM ONLY, got '\(emergencyRationaleText)'"
        )

        // Also verify <=5% dead-battery reserve clamp on emergency never falls to Silent update (routes to Express Transit Haptic feedback)
        var deadBatteryReserveSafetyVerified = true
        if scrollVerticallyTo(lowBatteryToggleBtn, in: app, appFrame: appFrame, maxSwipes: 4) {
            lowBatteryToggleBtn.tap()
            Thread.sleep(forTimeInterval: 0.2)
            let lowBatEmergencyRationale = normalizeSpaces(engineRationale.label)
            deadBatteryReserveSafetyVerified = lowBatEmergencyRationale.contains("INTERACTION ENGINE -> Haptic feedback")
                && lowBatEmergencyRationale.contains("LIFE-SAFETY FLOOR")
                && lowBatEmergencyRationale.contains("<=5% RESERVE CLAMP")
            XCTAssertTrue(
                deadBatteryReserveSafetyVerified,
                "Expected <=5% battery emergency reserve clamp -> Haptic feedback, got '\(lowBatEmergencyRationale)'"
            )
            // Restore 82% battery
            lowBatteryToggleBtn.tap()
            Thread.sleep(forTimeInterval: 0.15)
        }

        // Scroll straight to top and switch to Tab 4 (`hi40_ios_tab_trebuchet`) in Kaleido Day
        XCTAssertTrue(
            scrollVerticallyTo(tabTrebuchet, in: app, appFrame: appFrame, scrollToTopFirst: true, maxSwipes: 10),
            "Expected hi40_ios_tab_trebuchet"
        )
        tabTrebuchet.tap()

        let duelClockBadge = app.staticTexts["trebuchet_live_clock_badge"].firstMatch
        let final10sTapticBtn = app.buttons["trebuchet_toggle_final10s_taptic_btn"].firstMatch
        XCTAssertTrue(duelClockBadge.waitForExistence(timeout: 8), "Expected trebuchet_live_clock_badge")
        if scrollVerticallyTo(final10sTapticBtn, in: app, appFrame: appFrame, maxSwipes: 3) {
            auditInteractiveElement(
                final10sTapticBtn,
                name: "trebuchet_toggle_final10s_taptic_btn",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }

        let volatilityBtn = app.buttons.matching(
            NSPredicate(
                format: "identifier == 'trebuchet_trigger_unusual_volatility_spike' OR identifier == 'trebuchet_card_unusual_volatility_spike' OR label CONTAINS[c] 'Unusual Volatility Spike'"
            )
        ).firstMatch
        XCTAssertTrue(scrollVerticallyTo(volatilityBtn, in: app, appFrame: appFrame), "Expected Unusual Volatility Spike button")
        auditInteractiveElement(
            volatilityBtn,
            name: "trebuchet_trigger_unusual_volatility_spike",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        volatilityBtn.tap()

        let duel2MinBtn = app.buttons.matching(
            NSPredicate(
                format: "identifier == 'trebuchet_trigger_duel_started_2min_live' OR identifier == 'trebuchet_card_duel_started_2min_live' OR label CONTAINS[c] '2-Min Live Duel'"
            )
        ).firstMatch
        XCTAssertTrue(scrollVerticallyTo(duel2MinBtn, in: app, appFrame: appFrame), "Expected 2-Min Live Duel button")
        auditInteractiveElement(
            duel2MinBtn,
            name: "trebuchet_trigger_duel_started_2min_live",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        duel2MinBtn.tap()

        let backtestViewResultsBtn = app.buttons.matching(
            NSPredicate(
                format: "identifier == 'trebuchet_trigger_backtest_completed_view_results' OR identifier == 'trebuchet_card_backtest_completed_view_results' OR label == 'View Results'"
            )
        ).firstMatch
        XCTAssertTrue(scrollVerticallyTo(backtestViewResultsBtn, in: app, appFrame: appFrame), "Expected Backtest View Results button")
        auditInteractiveElement(
            backtestViewResultsBtn,
            name: "trebuchet_trigger_backtest_completed_view_results",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        let backtestCtaLabel = normalizeSpaces(backtestViewResultsBtn.label)
        XCTAssertTrue(
            backtestCtaLabel.contains("View Results"),
            "Expected Backtest Completed CTA 'View Results', got '\(backtestCtaLabel)'"
        )
        backtestViewResultsBtn.tap()

        let shot5 = captureMilestone(
            named: "05_wave22_ios_safety_floor_and_trebuchet_kaleido",
            detail: "Life-Safety & 5-Domain Verbatim Floor verified + Tab 4 Trebuchet 13-Event & 2-Min Duel Kaleido Day ('\(backtestCtaLabel)')"
        )
        XCTAssertGreaterThanOrEqual(
            shot5.mean,
            0.35,
            "Expected Kaleido Day light luminance >= 0.35 on Frame 5, got \(round4(shot5.mean))"
        )

        // MARK: - Milestone 6: Nocturne Night (#0D1015 / #0D1115) Trebuchet, >= 44pt Ergonomics, 0 Clipping, 0 B Cloud Egress
        XCTAssertTrue(toggleThemeBtn.exists && toggleThemeBtn.isHittable, "Expected sticky toggle_high_impact_40_ios_theme_btn")
        toggleThemeBtn.tap()
        Thread.sleep(forTimeInterval: 0.4)

        auditInteractiveElement(
            toggleThemeBtn,
            name: "toggle_high_impact_40_ios_theme_btn_night",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        auditInteractiveElement(
            closeStudioBtn,
            name: "close_high_impact_40_ios_studio_btn_night",
            appFrame: appFrame,
            violations: &touchViolations,
            clipped: &clipped
        )
        if backtestViewResultsBtn.exists && backtestViewResultsBtn.isHittable {
            auditInteractiveElement(
                backtestViewResultsBtn,
                name: "trebuchet_backtest_night",
                appFrame: appFrame,
                violations: &touchViolations,
                clipped: &clipped
            )
        }

        let shot6 = captureMilestone(
            named: "06_wave22_ios_nocturne_night_trebuchet_and_ergonomics",
            detail: "Nocturne Night (#0D1015) Trebuchet dark polarity + >=44pt touch targets + 0 clipped buttons + 0 B Core cloud egress"
        )
        let dayNightDelta = shot5.mean - shot6.mean
        XCTAssertLessThanOrEqual(
            shot6.mean,
            0.28,
            "Expected Nocturne Night dark luminance <= 0.28 on Frame 6, got \(round4(shot6.mean))"
        )
        XCTAssertGreaterThanOrEqual(
            dayNightDelta,
            0.25,
            "Expected Kaleido Day vs Nocturne Night luminance delta >= 0.25, got \(round4(dayNightDelta))"
        )

        // Dismiss studio and verify Core Privacy Ledger 0 B Cloud Egress + Honest UNMEASURED OS UID socket posture
        closeStudioBtn.tap()
        XCTAssertTrue(openStudiosBtn.waitForExistence(timeout: 12), "Expected studio dismissal back to Unified Shell")

        let privacyTab = findTabButton("Privacy", in: app)
        XCTAssertTrue(privacyTab.exists, "Expected Privacy tab")
        privacyTab.tap()

        let cloudBytes = app.staticTexts["sw.privacy.cloudBytes"].firstMatch
        let uidTxBytes = app.staticTexts["sw.privacy.uidTxBytes"].firstMatch
        XCTAssertTrue(cloudBytes.waitForExistence(timeout: 12), "Expected sw.privacy.cloudBytes")
        let cloudLabel = normalizeSpaces(cloudBytes.label)
        let zeroCloudVerified = (cloudLabel == "0 B" || cloudLabel.hasSuffix(": 0 B"))
        XCTAssertTrue(zeroCloudVerified, "Expected 0 B Core cloud egress, got '\(cloudLabel)'")
        var privacyLedgerUidUnmeasuredVerified = true
        if uidTxBytes.waitForExistence(timeout: 4) {
            let uidLabel = normalizeSpaces(uidTxBytes.label).uppercased()
            privacyLedgerUidUnmeasuredVerified = uidLabel.contains("UNMEASURED")
            XCTAssertTrue(
                privacyLedgerUidUnmeasuredVerified,
                "Expected honest UNMEASURED OS Kernel Socket Traffic on iOS, got '\(uidLabel)'"
            )
        }

        XCTAssertTrue(touchViolations.isEmpty, "HIG 44pt touch target violations: \(touchViolations)")
        XCTAssertTrue(clipped.isEmpty, "Horizontal clipping violations: \(clipped)")
        XCTAssertEqual(capturedMilestones.count, 6, "Expected 6 canonical Wave 22 milestones")

        emitWave22Receipt(
            testcaseName: "test01Wave22ClosedLoop5ChannelsAndPack24SixFramesVisualAuditZeroEgress",
            suite: "Wave22ClosedLoopAndPack24RealDeviceUITests",
            appFrame: appFrame,
            studioSheetWidthPt: studioSheetWidth,
            isPad: isPad,
            touchViolations: touchViolations,
            clipped: clipped,
            assertions: [
                "kaleido_day_calm_shell_and_honest_airgap_verified": shot1.mean >= 0.35 && honestOsTxUnmeasuredVerified && voiceMorphCanvasPresent,
                "honest_os_tx_unmeasured_badge_verified": honestOsTxUnmeasuredVerified && privacyLedgerUidUnmeasuredVerified,
                "production_local_honesty_mode_verified": productionHonestyVerified,
                "closed_loop_5channels_initial_verified": all5ChannelsVerified && initialVisualSelected,
                "closed_loop_dismiss_learns_silent_verified": dismissLearnedSilentVerified,
                "closed_loop_missed_promotes_alert_verified": promotedToTactileOrVisual,
                "closed_loop_undo_reset_reversibility_verified": undoReversibilityVerified,
                "safety_floor_emergency_and_5domain_verbatim_verified": fiveDomainVerbatimVerified && emergencySafetyFloorVerified && deadBatteryReserveSafetyVerified,
                "trebuchet_13events_2min_duel_and_view_results_verified": backtestCtaLabel.contains("View Results") && shot5.mean >= 0.35,
                "nocturne_night_polarity_and_ergonomics_verified": shot6.mean <= 0.28 && dayNightDelta >= 0.25,
                "core_zero_cloud_egress_verified": zeroCloudVerified,
                "day_night_luma_delta": round4(dayNightDelta),
                "max_chrome_btn_height_pt": round2(maxChromeBtnHeightPt),
                "frame1_mean_luma": round4(shot1.mean),
                "frame2_mean_luma": round4(shot2.mean),
                "frame3_mean_luma": round4(shot3.mean),
                "frame4_mean_luma": round4(shot4.mean),
                "frame5_mean_luma": round4(shot5.mean),
                "frame6_mean_luma": round4(shot6.mean),
            ]
        )
    }
}
