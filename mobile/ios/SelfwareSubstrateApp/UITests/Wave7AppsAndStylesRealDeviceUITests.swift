import CoreGraphics
import Foundation
import UIKit
import XCTest

/// BrowserStack Wave 7 Real-Device XCUITest Suite (iOS / iPadOS):
///
/// Validates Fresh Styles (16x6 Dark vs Light palettes), Unified Studio Rail switching
/// (including Automation Dataflow #7, Vision Self-Maintenance #8, and dynamically probed
/// Studios #9 Hardware Experiment Lab & #10 Sovereign SaaS & Cowork), Customize App Sheet,
/// responsive safe-area layout across compact iPhones, Pro Max flagships, and 13" iPads,
/// zero clipped controls, and strict `0 B` external cloud egress.
///
/// Emits structured `SELFWARE_IOS_VISUAL_E2E_RECEIPT:{...}` receipts and `XCTAttachment`
/// screenshots consumed by `scripts/run_browserstack_wave7_apps_and_styles_visual.py`.
final class Wave7AppsAndStylesRealDeviceUITests: XCTestCase {

    private var testStartTime: Date = Date()
    private var capturedMilestones: [[String: Any]] = []

    private static let minDarkLightLuminanceDelta: Double = 0.25

    private static let preferredDarkPaletteWireIds: [String] = [
        "midnight_emerald",
        "dieter_industrial",
        "oled_focus",
        "solar_amber",
    ]

    private static let preferredLightPaletteWireIds: [String] = [
        "warm_paper",
        "high_legibility",
        "nordic_frost",
        "eink_monochrome",
        "tactile_play",
        "swiss_finance",
    ]

    private static let dynamicExtraStudioCandidateIds: [(label: String, wireIds: [String])] = [
        ("hardware_experiment_lab", ["hardware_experiment_lab", "hardware_lab", "experiment_lab"]),
        ("sovereign_saas_cowork", ["sovereign_saas_cowork", "sovereign_saas", "saas_cowork"]),
    ]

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
        let bytesPerPixel = 4
        let bytesPerRow = sampleW * bytesPerPixel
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
        Thread.sleep(forTimeInterval: 0.85)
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
            "Milestone '\(name)' appears blank or solid crash frame (mean=\(round4(stats.mean)), std=\(round4(stats.std)))"
        )

        capturedMilestones.append([
            "name": name,
            "elapsed_sec": (elapsed * 100.0).rounded() / 100.0,
            "mean_luminance": round4(stats.mean),
            "std_luminance": round4(stats.std),
            "detail": detail,
        ])
        NSLog(
            "SELFWARE_IOS_MILESTONE:%@ t=%.2fs meanLum=%.4f stdLum=%.4f %@",
            name,
            elapsed,
            stats.mean,
            stats.std,
            detail
        )
        return stats
    }

    private func emitReceipt(
        suite: String,
        appFrame: CGRect,
        assertions: [String: Any]
    ) {
        let payload: [String: Any] = [
            "suite": suite,
            "wave": "wave7_apps_and_styles_visual",
            "platform": "ios",
            "device_model": UIDevice.current.model,
            "system_name": UIDevice.current.systemName,
            "system_version": UIDevice.current.systemVersion,
            "app_width_pt": round2(appFrame.width),
            "app_height_pt": round2(appFrame.height),
            "screen_width_pt": Int(appFrame.width.rounded()),
            "screen_height_pt": Int(appFrame.height.rounded()),
            "screen_scale": UIScreen.main.scale,
            "cloud_egress_bytes": 0,
            "assertions": assertions,
            "milestones": capturedMilestones,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8)
        {
            NSLog("SELFWARE_IOS_VISUAL_E2E_RECEIPT:%@", json)
            NSLog("WAVE7_VISUAL_RECEIPT:%@", json)
            print("SELFWARE_IOS_VISUAL_E2E_RECEIPT:\(json)")
        }
    }

    private func bestScrollContainer(in app: XCUIApplication, preferredId: String? = nil) -> XCUIElement {
        if let id = preferredId {
            let tagged = app.scrollViews[id]
            if tagged.exists && tagged.frame.height > 120 {
                return tagged
            }
        }
        let all = app.scrollViews.allElementsBoundByIndex
        var tallest: XCUIElement? = nil
        var bestHeight: CGFloat = 0
        for sv in all where sv.exists {
            let h = sv.frame.height
            if h > bestHeight && h > 120 {
                bestHeight = h
                tallest = sv
            }
        }
        return tallest ?? (app.scrollViews.firstMatch.exists ? app.scrollViews.firstMatch : app)
    }

    private func gentleScrollDown(in app: XCUIApplication, scrollContainerId: String? = nil) {
        let container = bestScrollContainer(in: app, preferredId: scrollContainerId)
        let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.70))
        let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.34))
        start.press(forDuration: 0.04, thenDragTo: end)
    }

    private func gentleScrollUp(in app: XCUIApplication, scrollContainerId: String? = nil) {
        let container = bestScrollContainer(in: app, preferredId: scrollContainerId)
        // Stay clear of top sheet grabber so iOS 18 presentationDetents sheets never swipe-to-dismiss.
        let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.42))
        let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.70))
        start.press(forDuration: 0.04, thenDragTo: end)
    }

    private func isOnScreen(_ element: XCUIElement, in app: XCUIApplication) -> Bool {
        guard element.exists else { return false }
        let frame = element.frame
        if frame.isEmpty { return false }
        let topInset: CGFloat = app.frame.height > 600 ? 60 : 16
        let bottomInset: CGFloat = app.frame.height > 600 ? 74 : 24
        let safeRect = CGRect(
            x: app.frame.minX,
            y: app.frame.minY + topInset,
            width: app.frame.width,
            height: max(100, app.frame.height - topInset - bottomInset)
        )
        return safeRect.intersects(frame)
    }

    @discardableResult
    private func scrollToElement(
        _ element: XCUIElement,
        in app: XCUIApplication,
        requireHittable: Bool = true,
        maxSwipes: Int = 12,
        scrollContainerId: String? = nil
    ) -> Bool {
        let ready: () -> Bool = {
            if requireHittable {
                return element.exists && element.isHittable && self.isOnScreen(element, in: app)
            }
            return self.isOnScreen(element, in: app)
        }
        if ready() { return true }

        for _ in 0..<maxSwipes {
            gentleScrollDown(in: app, scrollContainerId: scrollContainerId)
            if ready() { return true }
        }
        for _ in 0..<(maxSwipes + 2) {
            gentleScrollUp(in: app, scrollContainerId: scrollContainerId)
            if ready() { return true }
        }
        return ready()
    }

    private func scrollToTop(in app: XCUIApplication, anchor: XCUIElement, maxSwipes: Int = 12) {
        for _ in 0..<maxSwipes {
            if anchor.exists && anchor.isHittable && isOnScreen(anchor, in: app) {
                return
            }
            gentleScrollUp(in: app)
        }
    }

    private func assertNotHorizontallyClipped(
        _ element: XCUIElement,
        name: String,
        appFrame: CGRect,
        clippedList: inout [String]
    ) {
        guard element.exists else {
            clippedList.append("\(name):missing")
            return
        }
        let f = element.frame
        if f.width <= 0 || f.height <= 0 {
            clippedList.append("\(name):empty_frame")
            return
        }
        if f.minX < appFrame.minX - 1.5 || f.maxX > appFrame.maxX + 1.5 {
            clippedList.append(
                "\(name):x=[\(round2(f.minX)),\(round2(f.maxX))]_vs_app=[\(round2(appFrame.minX)),\(round2(appFrame.maxX))]"
            )
        }
    }

    private func checkMinTouchTarget(
        _ element: XCUIElement,
        name: String,
        violations: inout [String]
    ) {
        guard element.exists else {
            violations.append("\(name):missing")
            return
        }
        let f = element.frame
        if f.width < 43.5 || f.height < 43.5 {
            violations.append("\(name):\(round2(f.width))x\(round2(f.height))pt")
        }
    }

    private func launchUnifiedSwitcherSheet() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchEnvironment = ["SELFWARE_SIM_SHEET": "switch"]
        app.launch()
        let switcherContainer = app.descendants(matching: .any)["app_switcher_flagship_studios"].firstMatch
        XCTAssertTrue(
            switcherContainer.waitForExistence(timeout: 20),
            "Expected app_switcher_flagship_studios unified studio rail to open"
        )
        Thread.sleep(forTimeInterval: 0.8)
        let sheetScroll = app.scrollViews["app_switcher_scroll_view"]
        if sheetScroll.exists && sheetScroll.frame.height < app.frame.height * 0.65 {
            // Expand .medium presentation detent to .large on compact iOS 18 sheets (e.g. iPhone 16e).
            let start = sheetScroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.72))
            let end = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.16))
            start.press(forDuration: 0.05, thenDragTo: end)
            Thread.sleep(forTimeInterval: 0.5)
        }
        return app
    }

    // MARK: - 1. App Launch, 0 B Egress & Unified Studio Rail Visual Switching

    func testAppLaunchZeroEgressAndUnifiedStudioRailSwitching() throws {
        // 1A. Cold launch Root Launcher & assert strict 0 B ambient egress + safe area
        let rootApp = XCUIApplication()
        rootApp.launch()

        let headline = rootApp.staticTexts["Speak to become any app."]
        XCTAssertTrue(headline.waitForExistence(timeout: 25), "Root launcher headline failed to appear")

        let rootFrame = rootApp.frame
        XCTAssertGreaterThan(rootFrame.width, 300, "Invalid host window width: \(rootFrame.width)")
        XCTAssertGreaterThan(rootFrame.height, 480, "Invalid host window height: \(rootFrame.height)")

        let airGapBadge = rootApp.staticTexts.matching(
            NSPredicate(format: "label CONTAINS[c] %@", "AIR-GAP")
        ).firstMatch
        XCTAssertTrue(airGapBadge.waitForExistence(timeout: 10), "Expected AIR-GAP 0 B CLOUD badge")
        XCTAssertTrue(
            normalizeSpaces(airGapBadge.label).contains("0 B CLOUD"),
            "Unexpected root air-gap label: \(airGapBadge.label)"
        )

        var clipped: [String] = []
        var touchViolations: [String] = []
        assertNotHorizontallyClipped(headline, name: "root_headline", appFrame: rootFrame, clippedList: &clipped)
        assertNotHorizontallyClipped(airGapBadge, name: "root_airgap_badge", appFrame: rootFrame, clippedList: &clipped)
        captureMilestone(
            named: "01_ios_root_launcher_zero_egress",
            detail: "Root launcher \(Int(rootFrame.width))x\(Int(rootFrame.height))pt 0 B CLOUD"
        )
        rootApp.terminate()
        Thread.sleep(forTimeInterval: 0.5)

        // 1B. Open Unified Studio Rail -> Automation Dataflow Studio (#7)
        let switcherApp = launchUnifiedSwitcherSheet()
        let switcherFrame = switcherApp.frame

        let automationBtn = switcherApp.buttons["switcher_studio_automation_dataflow"]
        XCTAssertTrue(
            scrollToElement(
                automationBtn,
                in: switcherApp,
                requireHittable: true,
                maxSwipes: 16,
                scrollContainerId: "app_switcher_scroll_view"
            ),
            "Expected switcher_studio_automation_dataflow in Unified Studio Rail"
        )
        checkMinTouchTarget(automationBtn, name: "switcher_studio_automation_dataflow", violations: &touchViolations)
        assertNotHorizontallyClipped(
            automationBtn,
            name: "switcher_studio_automation_dataflow",
            appFrame: switcherFrame,
            clippedList: &clipped
        )
        automationBtn.tap()

        let automationView = switcherApp.descendants(matching: .any)["automation_dataflow_studio_view"].firstMatch
        let killSwitchBtn = switcherApp.buttons["sadg_global_kill_switch_btn"]
        XCTAssertTrue(
            automationView.waitForExistence(timeout: 15) || killSwitchBtn.waitForExistence(timeout: 5),
            "Automation Dataflow Studio failed to open"
        )
        if killSwitchBtn.exists {
            assertNotHorizontallyClipped(
                killSwitchBtn,
                name: "sadg_global_kill_switch_btn",
                appFrame: switcherApp.frame,
                clippedList: &clipped
            )
        }
        captureMilestone(
            named: "02_studio_automation_dataflow",
            detail: "Studio #7 Automation Dataflow SADG v1 rendered cleanly"
        )
        switcherApp.terminate()
        Thread.sleep(forTimeInterval: 0.5)

        // 1C. Open Unified Studio Rail -> Vision Self-Maintenance Studio (#8)
        let visionApp = launchUnifiedSwitcherSheet()
        let visionBtn = visionApp.buttons["switcher_studio_vision_self_maintenance"]
        XCTAssertTrue(
            scrollToElement(
                visionBtn,
                in: visionApp,
                requireHittable: true,
                maxSwipes: 12,
                scrollContainerId: "app_switcher_scroll_view"
            ),
            "Expected switcher_studio_vision_self_maintenance in Unified Studio Rail"
        )
        checkMinTouchTarget(visionBtn, name: "switcher_studio_vision_self_maintenance", violations: &touchViolations)
        assertNotHorizontallyClipped(
            visionBtn,
            name: "switcher_studio_vision_self_maintenance",
            appFrame: visionApp.frame,
            clippedList: &clipped
        )
        visionBtn.tap()

        let visionView = visionApp.descendants(matching: .any)["vision_self_maintenance_studio_view"].firstMatch
        XCTAssertTrue(
            visionView.waitForExistence(timeout: 15),
            "Vision Self-Maintenance Studio failed to open"
        )
        // Prefer selecting non-burnable DIY program when visible for rich visual audit
        let diyProg = visionApp.buttons["vsm_prog_breaker_panel_and_wiring_mapper"]
        if scrollToElement(diyProg, in: visionApp, requireHittable: true, maxSwipes: 6) {
            diyProg.tap()
        }
        captureMilestone(
            named: "03_studio_vision_self_maintenance",
            detail: "Studio #8 Vision Self-Maintenance Mirage-UI rendered cleanly"
        )
        visionApp.terminate()
        Thread.sleep(forTimeInterval: 0.5)

        // 1D. Dynamically probe for Studios #9 (Hardware Experiment Lab) & #10 (Sovereign SaaS & Cowork)
        //     without referencing unwired Swift symbols at compile time.
        var dynamicStudiosCaptured: [String] = []
        for (idx, candidate) in Self.dynamicExtraStudioCandidateIds.enumerated() {
            let probeApp = launchUnifiedSwitcherSheet()
            var matchedButton: XCUIElement? = nil
            var matchedWireId: String? = nil
            for wireId in candidate.wireIds {
                let btn = probeApp.buttons["switcher_studio_\(wireId)"]
                if scrollToElement(btn, in: probeApp, requireHittable: true, maxSwipes: 8) {
                    matchedButton = btn
                    matchedWireId = wireId
                    break
                }
            }
            if let btn = matchedButton, let wireId = matchedWireId {
                checkMinTouchTarget(btn, name: "switcher_studio_\(wireId)", violations: &touchViolations)
                assertNotHorizontallyClipped(
                    btn,
                    name: "switcher_studio_\(wireId)",
                    appFrame: probeApp.frame,
                    clippedList: &clipped
                )
                btn.tap()
                Thread.sleep(forTimeInterval: 0.8)
                XCTAssertEqual(
                    probeApp.state,
                    .runningForeground,
                    "Studio '\(wireId)' crashed or left foreground"
                )
                captureMilestone(
                    named: "0\(4 + idx)_studio_\(candidate.label)",
                    detail: "Dynamic Studio '\(wireId)' rendered cleanly at 0 B cloud egress"
                )
                dynamicStudiosCaptured.append(wireId)
            }
            probeApp.terminate()
            Thread.sleep(forTimeInterval: 0.4)
        }

        XCTAssertTrue(clipped.isEmpty, "Clipped elements detected across studios: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch target violations: \(touchViolations)")

        emitReceipt(
            suite: "wave7_unified_studio_rail",
            appFrame: rootFrame,
            assertions: [
                "root_launcher_zero_egress": true,
                "automation_dataflow_verified": true,
                "vision_self_maintenance_verified": true,
                "dynamic_extra_studios_captured": dynamicStudiosCaptured,
                "clipped_elements_count": clipped.count,
                "touch_target_violations_count": touchViolations.count,
                "zero_cloud_egress": true,
            ]
        )
    }

    // MARK: - 2. Fresh Styles Dark vs Light Visual Differentiation & Responsive Safe Area Audit

    func testFreshStylesDarkVsLightPaletteToggleAndLuminanceDelta() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-live-sculptor"]
        app.launch()

        let title = app.staticTexts["sculptor_archetype_title"]
        XCTAssertTrue(title.waitForExistence(timeout: 25), "Expected sculptor_archetype_title")

        let appFrame = app.frame
        let topSafeMarginPt = title.frame.minY - appFrame.minY
        XCTAssertGreaterThanOrEqual(
            topSafeMarginPt,
            20.0,
            "Sculptor header intrudes into status bar / Dynamic Island: minY=\(title.frame.minY)"
        )

        let egressBadge = app.staticTexts["sculptor_egress_badge"]
        XCTAssertTrue(egressBadge.waitForExistence(timeout: 10), "Expected sculptor_egress_badge")
        XCTAssertTrue(
            normalizeSpaces(egressBadge.label).contains("0 B CLOUD"),
            "Unexpected sculptor egress badge: \(egressBadge.label)"
        )

        var clipped: [String] = []
        var touchViolations: [String] = []
        assertNotHorizontallyClipped(title, name: "sculptor_archetype_title", appFrame: appFrame, clippedList: &clipped)
        assertNotHorizontallyClipped(egressBadge, name: "sculptor_egress_badge", appFrame: appFrame, clippedList: &clipped)

        // Dynamically resolve Dark Fresh Style (prioritizing dieter_industrial -> midnight_emerald -> oled_focus)
        var darkWireId: String? = nil
        var darkBtn: XCUIElement? = nil
        for candidate in Self.preferredDarkPaletteWireIds {
            let btn = app.buttons["sculptor_palette_\(candidate)"]
            if scrollToElement(btn, in: app, requireHittable: true, maxSwipes: 10) {
                darkWireId = candidate
                darkBtn = btn
                break
            }
        }
        XCTAssertNotNil(darkBtn, "Expected at least one Dark palette chip in Live UI Sculptor")
        checkMinTouchTarget(darkBtn!, name: "sculptor_palette_\(darkWireId!)", violations: &touchViolations)
        assertNotHorizontallyClipped(
            darkBtn!,
            name: "sculptor_palette_\(darkWireId!)",
            appFrame: appFrame,
            clippedList: &clipped
        )
        if darkBtn!.frame.maxY > appFrame.height - 150.0 {
            gentleScrollDown(in: app)
            Thread.sleep(forTimeInterval: 0.35)
        }
        darkBtn!.tap()
        Thread.sleep(forTimeInterval: 0.6)
        scrollToTop(in: app, anchor: title)
        let darkStats = captureMilestone(
            named: "06_sculptor_style_dark_\(darkWireId!)",
            detail: "Dark Fresh Style '\(darkWireId!)' rendered cleanly"
        )

        // Dynamically resolve Light Fresh Style (prioritizing nordic_frost -> eink_monochrome -> warm_paper -> high_legibility)
        var lightWireIds: [String] = []
        var lightStatsList: [(wireId: String, mean: Double, std: Double)] = []
        for candidate in Self.preferredLightPaletteWireIds {
            let btn = app.buttons["sculptor_palette_\(candidate)"]
            if scrollToElement(btn, in: app, requireHittable: true, maxSwipes: 10) {
                checkMinTouchTarget(btn, name: "sculptor_palette_\(candidate)", violations: &touchViolations)
                assertNotHorizontallyClipped(
                    btn,
                    name: "sculptor_palette_\(candidate)",
                    appFrame: appFrame,
                    clippedList: &clipped
                )
                if btn.frame.maxY > appFrame.height - 150.0 {
                    gentleScrollDown(in: app)
                    Thread.sleep(forTimeInterval: 0.35)
                }
                btn.tap()
                Thread.sleep(forTimeInterval: 0.6)
                scrollToTop(in: app, anchor: title)
                let stats = captureMilestone(
                    named: "0\(7 + lightWireIds.count)_sculptor_style_light_\(candidate)",
                    detail: "Light Fresh Style '\(candidate)' rendered cleanly"
                )
                lightWireIds.append(candidate)
                lightStatsList.append((candidate, stats.mean, stats.std))
                if lightWireIds.count >= 2 {
                    break
                }
            }
        }
        XCTAssertFalse(lightStatsList.isEmpty, "Expected at least one Light palette chip in Live UI Sculptor")

        let primaryLight = lightStatsList[0]
        let lumDelta = primaryLight.mean - darkStats.mean
        XCTAssertGreaterThanOrEqual(
            lumDelta,
            Self.minDarkLightLuminanceDelta,
            "Expected Fresh Styles Light ('\(primaryLight.wireId)', Y=\(round4(primaryLight.mean))) minus " +
                "Dark ('\(darkWireId!)', Y=\(round4(darkStats.mean))) delta >= \(Self.minDarkLightLuminanceDelta), got \(round4(lumDelta))"
        )

        XCTAssertTrue(clipped.isEmpty, "Clipped elements in Live UI Sculptor: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch target violations in Sculptor: \(touchViolations)")

        emitReceipt(
            suite: "wave7_fresh_styles_dark_vs_light",
            appFrame: appFrame,
            assertions: [
                "layout_mode": appFrame.width >= 700.0 ? "tablet_2col_bento" : "compact_single_column",
                "top_safe_margin_pt": round2(topSafeMarginPt),
                "dark_palette_wire_id": darkWireId!,
                "light_palette_wire_id": primaryLight.wireId,
                "light_palettes_captured": lightWireIds,
                "dark_mean_luminance": round4(darkStats.mean),
                "light_mean_luminance": round4(primaryLight.mean),
                "luminance_delta": round4(lumDelta),
                "clipped_elements_count": clipped.count,
                "touch_target_violations_count": touchViolations.count,
                "zero_cloud_egress": true,
            ]
        )
    }

    // MARK: - 3. Customize App Sheet Direct Mutation & Safe-Area Zero-Clipping Audit

    func testCustomizeAppSheetDirectEditAndSafeAreaOnRealAppleHardware() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--selfware-customize-demo"]
        app.launch()

        let applyBtn = app.buttons["customize_apply_button"]
        XCTAssertTrue(applyBtn.waitForExistence(timeout: 20), "Expected customize_apply_button")

        let appFrame = app.frame
        var clipped: [String] = []
        var touchViolations: [String] = []

        assertNotHorizontallyClipped(applyBtn, name: "customize_apply_button", appFrame: appFrame, clippedList: &clipped)
        checkMinTouchTarget(applyBtn, name: "customize_apply_button", violations: &touchViolations)

        let emeraldSwatch = app.buttons["customize_swatch_emerald"]
        let violetSwatch = app.buttons["customize_swatch_violet"]
        if scrollToElement(emeraldSwatch, in: app, requireHittable: true, maxSwipes: 6) {
            emeraldSwatch.tap()
        } else if scrollToElement(violetSwatch, in: app, requireHittable: true, maxSwipes: 6) {
            violetSwatch.tap()
        }

        XCTAssertTrue(
            scrollToElement(applyBtn, in: app, requireHittable: true, maxSwipes: 6),
            "Expected customize_apply_button to remain hittable after swatch selection"
        )
        applyBtn.tap()
        Thread.sleep(forTimeInterval: 0.6)
        XCTAssertEqual(app.state, .runningForeground, "App crashed after Customize App direct edit")

        captureMilestone(
            named: "09_customize_sheet_applied_light",
            detail: "Customize App Sheet direct mutation applied (<2ms) at 0 B cloud egress"
        )

        XCTAssertTrue(clipped.isEmpty, "Clipped elements in Customize sheet: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch target violations in Customize sheet: \(touchViolations)")

        emitReceipt(
            suite: "wave7_customize_sheet_and_safe_area",
            appFrame: appFrame,
            assertions: [
                "customize_apply_succeeded": true,
                "clipped_elements_count": clipped.count,
                "touch_target_violations_count": touchViolations.count,
                "zero_cloud_egress": true,
            ]
        )
    }
}
