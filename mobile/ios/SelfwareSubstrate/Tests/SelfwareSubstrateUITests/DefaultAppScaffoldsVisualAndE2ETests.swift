import CoreGraphics
import Foundation
import ImageIO
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import UniformTypeIdentifiers
import XCTest

final class DefaultAppScaffoldsVisualAndE2ETests: XCTestCase {

    private func makeLiveSandbox(label: String) throws -> (
        client: SelfwareSubstrateClient,
        rootDir: URL
    ) {
        let fm = FileManager.default
        let rootDir = fm.temporaryDirectory.appendingPathComponent(
            "selfware-default-apps-\(label)-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = rootDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = rootDir.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.default-apps.\(UUID().uuidString)",
            account: "default-apps-aes256-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q8_0
        )
        addTeardownBlock {
            client.destroy()
            try? fm.removeItem(at: rootDir)
        }
        return (client, rootDir)
    }

    private func writePngIfRequested(_ cgImage: CGImage, filename: String) {
        let envDir = ProcessInfo.processInfo.environment["SELFWARE_CAPTURE_VISUAL_DIR"]
        guard let dirPath = envDir, !dirPath.isEmpty else { return }
        let dirUrl = URL(fileURLWithPath: dirPath, isDirectory: true)
        try? FileManager.default.createDirectory(at: dirUrl, withIntermediateDirectories: true)
        let fileUrl = dirUrl.appendingPathComponent(filename)
        guard let dest = CGImageDestinationCreateWithURL(
            fileUrl as CFURL,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else { return }
        CGImageDestinationAddImage(dest, cgImage, nil)
        CGImageDestinationFinalize(dest)
    }

    /// Verify a rendered SwiftUI CGImage is non-empty and has expected retina dimensions.
    /// On UIKit (iOS Simulator / device), also verify rich pixel luminance variety; macOS headless
    /// `ImageRenderer` omits `NSScrollView` contents, so full pixel-contrast verification runs in
    /// `DefaultAppScaffoldsSimulatorVisualTests` via `UIHostingController` + `drawHierarchy`.
    private func assertVisuallyRichImage(_ cgImage: CGImage, label: String) {
        XCTAssertGreaterThanOrEqual(cgImage.width, 600, "\(label): width too small (\(cgImage.width))")
        XCTAssertGreaterThanOrEqual(cgImage.height, 1200, "\(label): height too small (\(cgImage.height))")

        #if canImport(UIKit)
        let width = cgImage.width
        let height = cgImage.height
        let bytesPerRow = width * 4
        var pixels = [UInt8](repeating: 0, count: height * bytesPerRow)
        guard let ctx = CGContext(
            data: &pixels,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: bytesPerRow,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else {
            XCTFail("\(label): could not build RGBA bitmap context")
            return
        }
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))

        var buckets = Set<Int>()
        var minLum = 255
        var maxLum = 0
        let strideStep = max(1, (width * height) / 4000)
        for sampleIdx in stride(from: 0, to: width * height, by: strideStep) {
            let offset = sampleIdx * 4
            let r = Int(pixels[offset])
            let g = Int(pixels[offset + 1])
            let b = Int(pixels[offset + 2])
            let lum = (r * 299 + g * 587 + b * 114) / 1000
            minLum = min(minLum, lum)
            maxLum = max(maxLum, lum)
            buckets.insert(lum / 16)
        }
        XCTAssertGreaterThanOrEqual(
            buckets.count,
            4,
            "\(label): rendered image appears blank/flat (only \(buckets.count) luminance buckets)"
        )
        XCTAssertGreaterThanOrEqual(
            maxLum - minLum,
            40,
            "\(label): insufficient visual contrast (range \(maxLum - minLum))"
        )
        #endif
    }

    func testAll10DefaultAppScaffoldsAnd30EvolutionPathwaysE2E() throws {
        let (client, _) = try makeLiveSandbox(label: "e2e-all10")
        let catalog = try client.listDefaultAppScaffolds()
        XCTAssertTrue(catalog.ok)
        XCTAssertEqual(catalog.scaffoldCount, 10)
        XCTAssertEqual(catalog.pathwayCount, 30)
        XCTAssertEqual(catalog.cloudEgressBytes, 0)
        XCTAssertEqual(catalog.scaffolds.count, 10)

        for spec in catalog.scaffolds {
            XCTAssertEqual(spec.pathways.count, 3, "\(spec.scaffoldId) must expose 3 evolution pathways")

            // 1. Install v1 scaffold with seeded offline demo data
            let installed = try client.installDefaultAppScaffold(spec.scaffoldId, seedDemoData: true)
            XCTAssertTrue(installed.ok)
            XCTAssertEqual(installed.cloudEgressBytes, 0)
            XCTAssertEqual(installed.bundle.appId, spec.scaffoldId)
            XCTAssertEqual(installed.bundle.version, 1)
            XCTAssertTrue(installed.activePathways.isEmpty)

            let baselineCollections = installed.renderedState.collections

            // 2. Composable evolution: v1 -> Pathway A (v2) -> Pathway B (v3) -> Pathway C (v4)
            var expectedPathways: [String] = []
            for (idx, pw) in spec.pathways.enumerated() {
                let evolved = try client.evolveDefaultAppPathway(
                    scaffoldId: spec.scaffoldId,
                    pathwayId: pw.pathwayId
                )
                XCTAssertTrue(evolved.ok)
                XCTAssertEqual(evolved.cloudEgressBytes, 0)
                XCTAssertEqual(evolved.previousVersion, UInt64(idx + 1))
                XCTAssertEqual(evolved.newVersion, UInt64(idx + 2))
                expectedPathways.append(pw.pathwayId)
                XCTAssertEqual(evolved.activePathways, expectedPathways)
                XCTAssertEqual(
                    evolved.renderedState.collections,
                    baselineCollections,
                    "\(spec.scaffoldId) evolution \(pw.pathwayId) must preserve encrypted user records"
                )
            }

            // 3. Atomic rollback steps back one version cleanly while keeping user data intact
            let rolled = try client.rollbackMicroApp(appId: spec.scaffoldId)
            XCTAssertEqual(rolled.version, 3, "\(spec.scaffoldId) rollback from v4 should land at v3")
        }

        // 4. Live SWL action dispatch + guardrail enforcement + local Markdown export on evolved Health app
        let healthInstall = try client.installDefaultAppScaffold("default_health_ble", seedDemoData: true)
        let _ = try client.evolveDefaultAppPathway(
            scaffoldId: "default_health_ble",
            pathwayId: healthInstall.pathways[2].pathwayId
        )

        // Invalid BP=999 must be rejected by NumericRange guardrail
        XCTAssertThrowsError(
            try client.dispatchAction(
                appId: "default_health_ble",
                actionId: "log_vital",
                inputs: ["day": "Fri", "systolic": 999.0, "heart_rate": 64.0, "temp_c": 36.7]
            ),
            "BP=999 must fail NumericRange guardrail"
        )

        // Valid BP=116 appends cleanly and updates rendered collections
        let validLog = try client.dispatchAction(
            appId: "default_health_ble",
            actionId: "log_vital",
            inputs: ["day": "Fri", "systolic": 116.0, "heart_rate": 61.0, "temp_c": 36.6]
        )
        XCTAssertTrue(validLog.ok)
        XCTAssertEqual(validLog.renderedState.collections["vitals"]?.count, 5)

        // Offline clinician Markdown export produces a sandboxed local file path
        let exp = try client.dispatchAction(
            appId: "default_health_ble",
            actionId: "export_vitals_md",
            inputs: [:]
        )
        XCTAssertTrue(exp.ok)
        XCTAssertNotNil(exp.exportPath)
    }

    @MainActor
    func testVisualRenderAll10DefaultAppScaffoldsAndEvolvedPathways() throws {
        let (client, _) = try makeLiveSandbox(label: "visual-all10")
        let catalog = try client.listDefaultAppScaffolds()
        XCTAssertEqual(catalog.scaffolds.count, 10)

        let flagshipViewport = ViewportMetrics(
            width: 393,
            height: 852,
            safeArea: SafeAreaInsets(top: 12, bottom: 16, leading: 0, trailing: 0)
        )

        for spec in catalog.scaffolds {
            // Render v1 Scaffold
            let v1 = try client.installDefaultAppScaffold(spec.scaffoldId, seedDemoData: true)
            var v1State: [String: String] = [:]
            let v1Binding = Binding<[String: String]>(
                get: { v1State },
                set: { v1State = $0 }
            )
            let v1View = SubstrateRendererView(
                bundle: v1.bundle,
                renderedState: v1.renderedState,
                inferenceMode: .neuralLive,
                computeBackend: "Metal (FunctionGemma 270M ONNX-GQA)",
                thermalThrottled: false,
                viewportOverride: flagshipViewport,
                appState: v1Binding,
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            )
            .frame(width: 393, height: 852, alignment: .top)
            .background(Color(red: 0.965, green: 0.969, blue: 0.976))
            .environment(\.colorScheme, .light)

            let v1Renderer = ImageRenderer(content: v1View)
            v1Renderer.scale = 2.0
            let v1Image = try XCTUnwrap(
                v1Renderer.cgImage,
                "\(spec.scaffoldId) v1 scaffold failed SwiftUI ImageRenderer"
            )
            assertVisuallyRichImage(v1Image, label: "\(spec.scaffoldId) v1 scaffold")
            writePngIfRequested(v1Image, filename: "\(spec.scaffoldId)_v1_scaffold.png")

            // Evolve across all 3 pathways (v1 -> v2 -> v3 -> v4) and render evolved state
            var latestBundle = v1.bundle
            var latestRendered = v1.renderedState
            for pw in spec.pathways {
                let evolved = try client.evolveDefaultAppPathway(
                    scaffoldId: spec.scaffoldId,
                    pathwayId: pw.pathwayId
                )
                latestBundle = evolved.bundle
                latestRendered = evolved.renderedState
            }

            var v4State: [String: String] = [:]
            let v4Binding = Binding<[String: String]>(
                get: { v4State },
                set: { v4State = $0 }
            )
            let v4View = SubstrateRendererView(
                bundle: latestBundle,
                renderedState: latestRendered,
                inferenceMode: .neuralLive,
                computeBackend: "Metal (FunctionGemma 270M ONNX-GQA)",
                thermalThrottled: false,
                viewportOverride: flagshipViewport,
                appState: v4Binding,
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            )
            .frame(width: 393, height: 1120, alignment: .top)
            .background(Color(red: 0.965, green: 0.969, blue: 0.976))
            .environment(\.colorScheme, .light)

            let v4Renderer = ImageRenderer(content: v4View)
            v4Renderer.scale = 2.0
            let v4Image = try XCTUnwrap(
                v4Renderer.cgImage,
                "\(spec.scaffoldId) v4 evolved failed SwiftUI ImageRenderer"
            )
            assertVisuallyRichImage(v4Image, label: "\(spec.scaffoldId) v4 evolved")
            writePngIfRequested(v4Image, filename: "\(spec.scaffoldId)_v4_evolved.png")
        }
    }

    func testRealDeviceToolExecutionAll13SuitesAndMetalGpuCompute() throws {
        let outcome = RealDeviceToolExecutionView.runAll13ToolSuites()
        XCTAssertEqual(outcome.rows.count, 15, "Expected 15 suites (incl. selfware-device-probe-v2), got \(outcome.rows.count): \(outcome.json)")
        XCTAssertTrue(outcome.allPassed, "Expected all 15 Apple tool + Metal GPU + KV endurance + probe_v2 suites to pass: \(outcome.json)")
    }

    func testCustomizeAppSheetDraftEncodingAndDirectEditRoundtrip() throws {
        XCTAssertEqual(CustomizeAccentSwatch.curated12.count, 12)
        XCTAssertTrue(DirectAppEditPatchDraft.isLayoutLocked(appId: "elder_eob_scam_shield"))
        XCTAssertFalse(DirectAppEditPatchDraft.isLayoutLocked(appId: "default_reminders_nfc"))

        let draft = DirectAppEditPatchDraft(
            title: "My Kitchen Hub",
            description: "Fast 1-tap customized reminders",
            accentHex: "#7C3AED",
            layoutTemplate: .masterDetailSplit,
            compactColumns: 1,
            tabletColumns: 4,
            includeQuickCard: true,
            quickCardKind: .timer,
            quickCardTitle: "Espresso Timer",
            quickCardBody: "28s shot",
            quickCardDurationSeconds: 28
        )
        let patchJson = try draft.toPatchJson()
        XCTAssertTrue(patchJson.contains("\"accent_hex\":\"#7C3AED\""))
        XCTAssertTrue(patchJson.contains("\"layout_template\":\"master_detail_split\""))
        XCTAssertTrue(patchJson.contains("\"tablet_columns\":4"))
        XCTAssertTrue(patchJson.contains("\"duration_seconds\":28"))

        // Verify live Rust FFI roundtrip + layout_lock rejection
        let tmp = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw_customize_test_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: tmp.appendingPathComponent("models"),
            vaultDirectory: tmp.appendingPathComponent("vault"),
            privacyMode: .sovereignDeviceOnly
        )
        _ = try client.installDefaultAppScaffold("default_reminders_nfc", seedDemoData: true)
        let editResp = try client.editMicroAppDirectJson(appId: "default_reminders_nfc", patchJson: patchJson)
        XCTAssertTrue(editResp.contains("My Kitchen Hub"))
        XCTAssertTrue(editResp.contains("user_card_espresso_timer"))
        let rolled = try client.rollbackMicroApp(appId: "default_reminders_nfc")
        XCTAssertNotEqual(rolled.name, "My Kitchen Hub")
    }
}
