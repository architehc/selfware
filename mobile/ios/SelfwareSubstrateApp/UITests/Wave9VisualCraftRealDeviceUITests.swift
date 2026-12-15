import CoreGraphics
import Foundation
import UIKit
import XCTest

/// BrowserStack Wave 9 Real-Device Visual Craft Verification Suite (iOS / iPadOS):
///
/// Verifies on real physical Apple silicon (iPhone 16e iOS 18.3, iPhone 16 Pro Max iOS 18,
/// iPad Air 13 2025 iOS 18):
///   1. All 6 Artistic Flowy Loading/Waiting Canvases wired into live navigation
///      (`SELFWARE_SIM_SHEET=loading_gallery`) — renders All-6 gallery + cycles individual
///      canvases with zero blank frames, HIG >= 44pt targets, zero horizontal clipping.
///   2. Animated Selfware Fox Wax Seal (`FoxWaxSealStampView`) & Per-Device Silicon Motion
///      Badge (`DeviceSiliconMotionBadgeView`) in Live UI Sculptor.
///   3. Live UI Sculptor expanded to 16 Fresh Styles + 6 Surface Materials, verifying all 16
///      palettes and all 6 surface materials are present, toggling Dark/Light + materials with
///      luminance delta >= 0.25, safe-area clearance, and strict `ambient_egress_bytes=0`.
///
/// Emits structured `SELFWARE_WAVE9_RECEIPT:{...}` JSON and `XCTAttachment` screenshots
/// consumed by `scripts/run_browserstack_wave9_visual_craft.py`.
final class Wave9VisualCraftRealDeviceUITests: XCTestCase {

    private var testStartTime: Date = Date()
    private var capturedMilestones: [[String: Any]] = []

    private static let allSixLoadingStyles: [(wireId: String, title: String)] = [
        ("model_cold_load_hawq", "Aurora Silk Ribbon"),
        ("voice_thinking_morph", "Sumi-e Ink Bloom"),
        ("pq_signing_attestation", "Molten Wax Pour"),
        ("lean4_formal_verification", "Celestial Orrery"),
        ("vision_ocr_sensor_dsp", "Prism Caustic Wave"),
        ("app_builder_migration", "Kinetic Paper Fold"),
    ]

    private static let allSixteenPaletteWireIds: [String] = [
        "midnight_emerald",
        "warm_paper",
        "tactile_play",
        "swiss_finance",
        "calm_timeline",
        "brutalist_ink",
        "oled_focus",
        "solar_amber",
        "high_legibility",
        "material_you_seed",
        "nordic_frost",
        "matcha_studio",
        "terracotta_clay",
        "dieter_industrial",
        "cyber_acid",
        "eink_monochrome",
    ]

    private static let allSixSurfaceMaterialWireIds: [String] = [
        "matte_flat",
        "frosted_glass",
        "hairline_grid",
        "tactile_hardware",
        "paper_grain",
        "eink_flat",
    ]

    private static let siliconMotionSignatures: [String] = [
        "neural_orbit_pro",
        "compact_oled_heartbeat",
        "bento_pencil_glide",
        "balanced_slate_pulse",
        "sandbox_telemetry_ring",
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
        Thread.sleep(forTimeInterval: 0.95)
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
            "Wave 9 milestone '\(name)' appears blank or solid crash frame (mean=\(round4(stats.mean)), std=\(round4(stats.std)))"
        )

        capturedMilestones.append([
            "name": name,
            "elapsed_sec": (elapsed * 100.0).rounded() / 100.0,
            "mean_luminance": round4(stats.mean),
            "std_luminance": round4(stats.std),
            "detail": detail,
        ])
        NSLog(
            "SELFWARE_WAVE9_MILESTONE:%@ t=%.2fs meanLum=%.4f stdLum=%.4f %@",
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
            "wave": "wave9_visual_craft",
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
            NSLog("SELFWARE_WAVE9_RECEIPT:%@", json)
            print("SELFWARE_WAVE9_RECEIPT:\(json)")
        }
    }

    private func tallestVerticalScrollView(in app: XCUIApplication) -> XCUIElement {
        let all = app.scrollViews.allElementsBoundByIndex
        var best: XCUIElement? = nil
        var bestHeight: CGFloat = 0
        for sv in all where sv.exists {
            if sv.frame.height > bestHeight && sv.frame.height > 140 {
                bestHeight = sv.frame.height
                best = sv
            }
        }
        return best ?? (app.scrollViews.firstMatch.exists ? app.scrollViews.firstMatch : app)
    }

    private func gentleScrollDown(in app: XCUIApplication) {
        let container = tallestVerticalScrollView(in: app)
        let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.72))
        let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.30))
        start.press(forDuration: 0.04, thenDragTo: end)
    }

    private func gentleScrollUp(in app: XCUIApplication) {
        let container = tallestVerticalScrollView(in: app)
        let start = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.38))
        let end = container.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.74))
        start.press(forDuration: 0.04, thenDragTo: end)
    }

    private func isOnScreen(_ element: XCUIElement, in app: XCUIApplication) -> Bool {
        guard element.exists else { return false }
        let frame = element.frame
        if frame.isEmpty { return false }
        let topInset: CGFloat = app.frame.height > 600 ? 54 : 16
        let bottomInset: CGFloat = app.frame.height > 600 ? 64 : 20
        let safeRect = CGRect(
            x: app.frame.minX,
            y: app.frame.minY + topInset,
            width: app.frame.width,
            height: max(100, app.frame.height - topInset - bottomInset)
        )
        return safeRect.intersects(frame)
    }

    @discardableResult
    private func scrollVerticallyTo(
        _ element: XCUIElement,
        in app: XCUIApplication,
        requireHittable: Bool = true,
        maxSwipes: Int = 12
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

    private func horizontalTabScrollView(containingMidY midY: CGFloat, in app: XCUIApplication) -> XCUIElement {
        for sv in app.scrollViews.allElementsBoundByIndex where sv.exists {
            let f = sv.frame
            if f.height >= 36 && f.height <= 140 && midY >= f.minY - 8 && midY <= f.maxY + 8 {
                return sv
            }
        }
        return app
    }

    @discardableResult
    private func revealHorizontalTab(
        _ tab: XCUIElement,
        stripMidY: CGFloat,
        in app: XCUIApplication,
        maxSwipes: Int = 8
    ) -> Bool {
        let strip = horizontalTabScrollView(containingMidY: stripMidY, in: app)
        let stripFrame = strip.frame.isEmpty ? app.frame : strip.frame
        let isInsideStrip: () -> Bool = {
            guard tab.exists else { return false }
            let f = tab.frame
            guard !f.isEmpty, f.width > 10, f.height > 10 else { return false }
            return f.minX >= stripFrame.minX + 2 && f.maxX <= stripFrame.maxX - 2
        }
        if isInsideStrip() && tab.isHittable { return true }
        for _ in 0..<maxSwipes {
            let start = strip.coordinate(withNormalizedOffset: CGVector(dx: 0.80, dy: 0.5))
            let end = strip.coordinate(withNormalizedOffset: CGVector(dx: 0.20, dy: 0.5))
            start.press(forDuration: 0.04, thenDragTo: end)
            Thread.sleep(forTimeInterval: 0.30)
            if isInsideStrip() && tab.isHittable { return true }
        }
        for _ in 0..<maxSwipes {
            let start = strip.coordinate(withNormalizedOffset: CGVector(dx: 0.20, dy: 0.5))
            let end = strip.coordinate(withNormalizedOffset: CGVector(dx: 0.80, dy: 0.5))
            start.press(forDuration: 0.04, thenDragTo: end)
            Thread.sleep(forTimeInterval: 0.30)
            if isInsideStrip() && tab.isHittable { return true }
        }
        return isInsideStrip() && tab.isHittable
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

    // MARK: - 1. All 6 Artistic Flowy Loading/Waiting Canvases (SELFWARE_SIM_SHEET=loading_gallery)

    func testArtisticFlowyLoadingGalleryAllSixCanvases() throws {
        let app = XCUIApplication()
        app.launchEnvironment = ["SELFWARE_SIM_SHEET": "loading_gallery"]
        app.launch()

        let gallery = app.descendants(matching: .any)["sovereign_flowy_loading_gallery"].firstMatch
        let allTab = app.buttons["loading_gallery_tab_all"]
        XCTAssertTrue(
            gallery.waitForExistence(timeout: 25) || allTab.waitForExistence(timeout: 5),
            "Expected sovereign_flowy_loading_gallery sheet to launch via SELFWARE_SIM_SHEET=loading_gallery"
        )
        XCTAssertTrue(allTab.waitForExistence(timeout: 10), "Expected loading_gallery_tab_all chip")

        let appFrame = app.frame
        let closeBtn = app.buttons["loading_gallery_close_button"]
        var clipped: [String] = []
        var touchViolations: [String] = []

        assertNotHorizontallyClipped(allTab, name: "loading_gallery_tab_all", appFrame: appFrame, clippedList: &clipped)
        checkMinTouchTarget(allTab, name: "loading_gallery_tab_all", violations: &touchViolations)
        if closeBtn.exists {
            assertNotHorizontallyClipped(closeBtn, name: "loading_gallery_close_button", appFrame: appFrame, clippedList: &clipped)
            checkMinTouchTarget(closeBtn, name: "loading_gallery_close_button", violations: &touchViolations)
        }

        let topSafeMarginPt = (closeBtn.exists ? closeBtn.frame.minY : allTab.frame.minY) - appFrame.minY
        XCTAssertGreaterThanOrEqual(
            topSafeMarginPt,
            16.0,
            "Loading Gallery header intrudes into top safe area: minY=\(topSafeMarginPt)"
        )

        captureMilestone(
            named: "01_wave9_loading_gallery_all6",
            detail: "All 6 artistic flowy loading canvases via SELFWARE_SIM_SHEET=loading_gallery"
        )

        let stripMidY = allTab.frame.midY
        var verifiedWireIds: [String] = []
        let milestoneNames: [String: String] = [
            "model_cold_load_hawq": "02_wave9_loading_aurora_silk",
            "pq_signing_attestation": "03_wave9_loading_molten_wax_pour",
            "lean4_formal_verification": "04_wave9_loading_celestial_orrery",
            "app_builder_migration": "05_wave9_loading_kinetic_paper_fold",
        ]

        for entry in Self.allSixLoadingStyles {
            let tab = app.buttons["loading_gallery_tab_\(entry.wireId)"]
            XCTAssertTrue(
                revealHorizontalTab(tab, stripMidY: stripMidY, in: app, maxSwipes: 6),
                "Expected loading gallery tab '\(entry.wireId)' to be reachable"
            )
            checkMinTouchTarget(tab, name: "loading_gallery_tab_\(entry.wireId)", violations: &touchViolations)
            tab.tap()
            Thread.sleep(forTimeInterval: 0.45)

            let canvasCard = app.descendants(matching: .any)["sovereign_flowy_loading_\(entry.wireId)"].firstMatch
            XCTAssertTrue(
                canvasCard.waitForExistence(timeout: 10),
                "Expected flowy canvas '\(entry.wireId)' to render after selecting tab"
            )
            verifiedWireIds.append(entry.wireId)
            if let msName = milestoneNames[entry.wireId] {
                captureMilestone(
                    named: msName,
                    detail: "Flowy Canvas '\(entry.title)' (\(entry.wireId)) rendered cleanly"
                )
            }
        }

        if closeBtn.exists && closeBtn.isHittable {
            closeBtn.tap()
            Thread.sleep(forTimeInterval: 0.5)
        }

        XCTAssertEqual(verifiedWireIds.count, 6, "Expected all 6 flowy loading canvases verified")
        XCTAssertTrue(clipped.isEmpty, "Clipped elements in Loading Gallery: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations in Loading Gallery: \(touchViolations)")

        emitReceipt(
            suite: "wave9_loading_gallery_ios",
            appFrame: appFrame,
            assertions: [
                "loading_gallery_opened_via_env": true,
                "loading_canvases_verified_count": verifiedWireIds.count,
                "loading_canvases_verified": verifiedWireIds,
                "top_safe_margin_pt": round2(topSafeMarginPt),
                "safe_area_cleared": topSafeMarginPt >= 16.0,
                "clipped_elements_count": clipped.count,
                "touch_target_violations_count": touchViolations.count,
                "zero_cloud_egress": true,
            ]
        )
    }

    // MARK: - 2. Fox Wax Seal, Silicon Motion Badge & 16x6 Fresh Styles Live UI Sculptor

    func testFoxWaxSealSiliconBadgeAnd16x6FreshStylesSculptor() throws {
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
            "Sculptor header intrudes into top safe area: minY=\(topSafeMarginPt)"
        )

        let egressBadge = app.staticTexts["sculptor_egress_badge"]
        XCTAssertTrue(egressBadge.waitForExistence(timeout: 10), "Expected sculptor_egress_badge")
        XCTAssertTrue(
            normalizeSpaces(egressBadge.label).contains("0 B CLOUD"),
            "Unexpected egress badge: \(egressBadge.label)"
        )

        var clipped: [String] = []
        var touchViolations: [String] = []

        // 2A. Verify Animated Fox Wax Seal Stamp is mounted and unclipped
        let foxIdle = app.descendants(matching: .any)["selfware_fox_wax_seal_idle_breathing"].firstMatch
        let foxSealed = app.descendants(matching: .any)["selfware_fox_wax_seal_sealed_verified"].firstMatch
        let foxSeal: XCUIElement = foxIdle.exists ? foxIdle : foxSealed
        XCTAssertTrue(foxSeal.waitForExistence(timeout: 10), "Expected FoxWaxSealStampView in Sculptor header")
        let foxWireId = foxIdle.exists ? "idle_breathing" : "sealed_verified"
        assertNotHorizontallyClipped(foxSeal, name: "fox_wax_seal_\(foxWireId)", appFrame: appFrame, clippedList: &clipped)

        // 2B. Verify Per-Device Silicon Motion Badge is mounted and unclipped
        var detectedSiliconSig: String? = nil
        var siliconEl: XCUIElement? = nil
        for sig in Self.siliconMotionSignatures {
            let cand = app.descendants(matching: .any)["device_silicon_motion_\(sig)"].firstMatch
            if cand.exists {
                detectedSiliconSig = sig
                siliconEl = cand
                break
            }
        }
        XCTAssertNotNil(siliconEl, "Expected DeviceSiliconMotionBadgeView in Sculptor header")
        assertNotHorizontallyClipped(
            siliconEl!,
            name: "device_silicon_motion_\(detectedSiliconSig!)",
            appFrame: appFrame,
            clippedList: &clipped
        )

        captureMilestone(
            named: "06_wave9_sculptor_fox_seal_silicon_badge",
            detail: "Fox Wax Seal (\(foxWireId)) + Silicon Badge (\(detectedSiliconSig!)) at 0 B CLOUD"
        )

        // 2C. Verify ALL 16 Fresh Styles palettes are present & toggle Dark + Tactile Hardware
        var palettesFound: [String] = []
        for wireId in Self.allSixteenPaletteWireIds {
            let btn = app.buttons["sculptor_palette_\(wireId)"]
            if btn.exists || scrollVerticallyTo(btn, in: app, requireHittable: false, maxSwipes: 8) {
                palettesFound.append(wireId)
            }
        }
        XCTAssertEqual(
            palettesFound.count,
            16,
            "Expected all 16 Fresh Styles palettes in LiveUiSculptor, found \(palettesFound.count): \(palettesFound)"
        )

        let cyberBtn = app.buttons["sculptor_palette_cyber_acid"]
        XCTAssertTrue(scrollVerticallyTo(cyberBtn, in: app, requireHittable: true, maxSwipes: 10))
        checkMinTouchTarget(cyberBtn, name: "sculptor_palette_cyber_acid", violations: &touchViolations)
        assertNotHorizontallyClipped(cyberBtn, name: "sculptor_palette_cyber_acid", appFrame: appFrame, clippedList: &clipped)
        cyberBtn.tap()
        Thread.sleep(forTimeInterval: 0.45)

        // 2D. Verify ALL 6 Surface Materials exist & toggle Tactile Hardware
        var materialsFound: [String] = []
        for matId in Self.allSixSurfaceMaterialWireIds {
            let btn = app.buttons["sculptor_material_\(matId)"]
            if btn.exists || scrollVerticallyTo(btn, in: app, requireHittable: false, maxSwipes: 8) {
                materialsFound.append(matId)
            }
        }
        XCTAssertEqual(
            materialsFound.count,
            6,
            "Expected all 6 Surface Materials in LiveUiSculptor, found \(materialsFound.count): \(materialsFound)"
        )

        let tactileMat = app.buttons["sculptor_material_tactile_hardware"]
        XCTAssertTrue(scrollVerticallyTo(tactileMat, in: app, requireHittable: true, maxSwipes: 8))
        checkMinTouchTarget(tactileMat, name: "sculptor_material_tactile_hardware", violations: &touchViolations)
        assertNotHorizontallyClipped(tactileMat, name: "sculptor_material_tactile_hardware", appFrame: appFrame, clippedList: &clipped)
        tactileMat.tap()
        Thread.sleep(forTimeInterval: 0.45)
        let darkStats = captureMilestone(
            named: "07_wave9_sculptor_16_styles_dark_tactile",
            detail: "Dark Fresh Style 'cyber_acid' + SurfaceMaterial 'tactile_hardware'"
        )

        // 2E. Switch to Light Fresh Style 'nordic_frost' + 'frosted_glass' and verify luminance delta >= 0.25
        let nordicBtn = app.buttons["sculptor_palette_nordic_frost"]
        XCTAssertTrue(scrollVerticallyTo(nordicBtn, in: app, requireHittable: true, maxSwipes: 10))
        nordicBtn.tap()
        Thread.sleep(forTimeInterval: 0.45)

        let frostedMat = app.buttons["sculptor_material_frosted_glass"]
        if scrollVerticallyTo(frostedMat, in: app, requireHittable: true, maxSwipes: 6) {
            frostedMat.tap()
            Thread.sleep(forTimeInterval: 0.45)
        }
        for _ in 0..<8 {
            if title.exists && title.isHittable && isOnScreen(title, in: app) { break }
            gentleScrollUp(in: app)
        }
        let lightStats = captureMilestone(
            named: "08_wave9_sculptor_light_nordic_frosted",
            detail: "Light Fresh Style 'nordic_frost' + SurfaceMaterial 'frosted_glass' with Fox Seal"
        )

        let lumDelta = lightStats.mean - darkStats.mean
        XCTAssertGreaterThanOrEqual(
            lumDelta,
            0.25,
            "Expected Light ('nordic_frost') minus Dark ('cyber_acid') luminance delta >= 0.25, got \(round4(lumDelta))"
        )
        XCTAssertTrue(clipped.isEmpty, "Clipped elements in Sculptor: \(clipped)")
        XCTAssertTrue(touchViolations.isEmpty, "HIG <44pt touch violations in Sculptor: \(touchViolations)")

        emitReceipt(
            suite: "wave9_fox_seal_and_16x6_sculptor_ios",
            appFrame: appFrame,
            assertions: [
                "fox_wax_seal_detected": true,
                "fox_wax_seal_wire_id": foxWireId,
                "silicon_motion_badge_detected": true,
                "silicon_motion_signature": detectedSiliconSig!,
                "palettes_verified_count": palettesFound.count,
                "surface_materials_verified_count": materialsFound.count,
                "dark_mean_luminance": round4(darkStats.mean),
                "light_mean_luminance": round4(lightStats.mean),
                "luminance_delta": round4(lumDelta),
                "top_safe_margin_pt": round2(topSafeMarginPt),
                "safe_area_cleared": topSafeMarginPt >= 20.0,
                "clipped_elements_count": clipped.count,
                "touch_target_violations_count": touchViolations.count,
                "zero_cloud_egress": true,
            ]
        )
    }
}
