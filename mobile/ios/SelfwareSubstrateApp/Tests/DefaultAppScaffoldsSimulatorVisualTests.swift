import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
import XCTest

@MainActor
final class DefaultAppScaffoldsSimulatorVisualTests: XCTestCase {

    private func makeSandboxClient(label: String) throws -> (
        client: SelfwareSubstrateClient,
        rootDir: URL
    ) {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent(
            "selfware-default-sim-\(label)-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.default-sim.\(UUID().uuidString)",
            account: "default-sim-key"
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
            try? fm.removeItem(at: root)
        }
        return (client, root)
    }

    #if canImport(UIKit)
    private func renderHostedPng<V: View>(
        _ view: V,
        width: CGFloat = 402,
        height: CGFloat = 874
    ) -> UIImage {
        let controller = UIHostingController(rootView: view)
        controller.overrideUserInterfaceStyle = .light

        let activeScene = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .first
        let window: UIWindow
        if let scene = activeScene {
            window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: width, height: height)
        } else {
            window = UIWindow(frame: CGRect(x: 0, y: 0, width: width, height: height))
        }
        window.overrideUserInterfaceStyle = .light
        window.rootViewController = controller
        window.makeKeyAndVisible()
        controller.view.frame = CGRect(x: 0, y: 0, width: width, height: height)
        controller.view.backgroundColor = UIColor(red: 0.965, green: 0.969, blue: 0.976, alpha: 1.0)
        controller.view.setNeedsLayout()
        controller.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.85))

        let bounds = CGRect(x: 0, y: 0, width: width, height: height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 2.0
        format.opaque = true
        let renderer = UIGraphicsImageRenderer(bounds: bounds, format: format)
        let img = renderer.image { ctx in
            let drew = controller.view.drawHierarchy(in: bounds, afterScreenUpdates: true)
            if !drew {
                controller.view.layer.render(in: ctx.cgContext)
            }
        }
        window.isHidden = true
        window.rootViewController = nil
        window.windowScene = nil
        return img
    }

    private func assertVisuallyRich(_ image: UIImage, label: String) {
        guard let cg = image.cgImage else {
            XCTFail("\(label): missing CGImage")
            return
        }
        XCTAssertGreaterThanOrEqual(cg.width, 700, "\(label): width too small")
        XCTAssertGreaterThanOrEqual(cg.height, 1400, "\(label): height too small")
        let width = cg.width
        let height = cg.height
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
            XCTFail("\(label): bitmap context failed")
            return
        }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: width, height: height))

        var buckets = Set<Int>()
        var minLum = 255
        var maxLum = 0
        let step = max(1, (width * height) / 4000)
        for idx in stride(from: 0, to: width * height, by: step) {
            let off = idx * 4
            let lum = (Int(pixels[off]) * 299 + Int(pixels[off + 1]) * 587 + Int(pixels[off + 2]) * 114) / 1000
            minLum = min(minLum, lum)
            maxLum = max(maxLum, lum)
            buckets.insert(lum / 16)
        }
        XCTAssertGreaterThanOrEqual(buckets.count, 4, "\(label): rendered frame appears blank (buckets=\(buckets.count))")
        XCTAssertGreaterThanOrEqual(maxLum - minLum, 40, "\(label): insufficient contrast (range=\(maxLum - minLum))")
    }

    private func saveSimulatorCapture(_ image: UIImage, filename: String) throws {
        guard let data = image.pngData() else {
            XCTFail("Failed to encode PNG for \(filename)")
            return
        }
        let docs = try FileManager.default.url(
            for: .documentDirectory,
            in: .userDomainMask,
            appropriateFor: nil,
            create: true
        )
        let dir = docs.appendingPathComponent("selfware_ios_visual_captures", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let outUrl = dir.appendingPathComponent(filename)
        try data.write(to: outUrl, options: .atomic)
        XCTAssertTrue(FileManager.default.fileExists(atPath: outUrl.path))
    }
    #endif

    func testSimulatorAll10DefaultAppScaffoldsE2EAndVisualCapture() throws {
        let (client, _) = try makeSandboxClient(label: "all10")
        let catalog = try client.listDefaultAppScaffolds()
        XCTAssertTrue(catalog.ok)
        XCTAssertEqual(catalog.scaffoldCount, 10)
        XCTAssertEqual(catalog.pathwayCount, 30)
        XCTAssertEqual(catalog.cloudEgressBytes, 0)

        let iphone17ProViewport = ViewportMetrics(
            width: 402,
            height: 874,
            safeArea: SafeAreaInsets(top: 16, bottom: 20, leading: 0, trailing: 0)
        )

        for spec in catalog.scaffolds {
            XCTAssertEqual(spec.pathways.count, 3)
            let v1 = try client.installDefaultAppScaffold(spec.scaffoldId, seedDemoData: true)
            XCTAssertEqual(v1.bundle.version, 1)
            XCTAssertEqual(v1.cloudEgressBytes, 0)

            #if canImport(UIKit)
            var v1State: [String: String] = [:]
            let v1Img = renderHostedPng(
                SubstrateRendererView(
                    bundle: v1.bundle,
                    renderedState: v1.renderedState,
                    inferenceMode: .neuralLive,
                    computeBackend: "Metal (FunctionGemma 270M ONNX-GQA)",
                    thermalThrottled: false,
                    viewportOverride: iphone17ProViewport,
                    appState: Binding(get: { v1State }, set: { v1State = $0 }),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                )
                .environment(\.colorScheme, .light)
            )
            assertVisuallyRich(v1Img, label: "iOS Sim \(spec.scaffoldId) v1")
            try saveSimulatorCapture(v1Img, filename: "\(spec.scaffoldId)_v1_scaffold.png")
            #endif

            var latestBundle = v1.bundle
            var latestState = v1.renderedState
            for (idx, pw) in spec.pathways.enumerated() {
                let evolved = try client.evolveDefaultAppPathway(
                    scaffoldId: spec.scaffoldId,
                    pathwayId: pw.pathwayId
                )
                XCTAssertTrue(evolved.ok)
                XCTAssertEqual(evolved.newVersion, UInt64(idx + 2))
                XCTAssertEqual(evolved.cloudEgressBytes, 0)
                latestBundle = evolved.bundle
                latestState = evolved.renderedState
            }

            #if canImport(UIKit)
            var v4State: [String: String] = [:]
            let v4Img = renderHostedPng(
                SubstrateRendererView(
                    bundle: latestBundle,
                    renderedState: latestState,
                    inferenceMode: .neuralLive,
                    computeBackend: "Metal (FunctionGemma 270M ONNX-GQA)",
                    thermalThrottled: false,
                    viewportOverride: iphone17ProViewport,
                    appState: Binding(get: { v4State }, set: { v4State = $0 }),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                )
                .environment(\.colorScheme, .light),
                width: 402,
                height: 874
            )
            assertVisuallyRich(v4Img, label: "iOS Sim \(spec.scaffoldId) v4")
            try saveSimulatorCapture(v4Img, filename: "\(spec.scaffoldId)_v4_evolved.png")
            #endif

            // Atomic rollback from v4 -> v3
            let rolled = try client.rollbackMicroApp(appId: spec.scaffoldId)
            XCTAssertEqual(rolled.version, 3)
        }

        // Guardrail + Live Dispatch + Local Export verification on real iOS Simulator
        let health = try client.installDefaultAppScaffold("default_health_ble", seedDemoData: true)
        _ = try client.evolveDefaultAppPathway(
            scaffoldId: "default_health_ble",
            pathwayId: health.pathways[2].pathwayId
        )
        XCTAssertThrowsError(
            try client.dispatchAction(
                appId: "default_health_ble",
                actionId: "log_vital",
                inputs: ["day": "Fri", "systolic": 999.0, "heart_rate": 64.0, "temp_c": 36.7]
            )
        )
        let ok = try client.dispatchAction(
            appId: "default_health_ble",
            actionId: "log_vital",
            inputs: ["day": "Fri", "systolic": 116.0, "heart_rate": 61.0, "temp_c": 36.6]
        )
        XCTAssertTrue(ok.ok)
        XCTAssertEqual(ok.renderedState.collections["vitals"]?.count, 5)
        let exp = try client.dispatchAction(
            appId: "default_health_ble",
            actionId: "export_vitals_md",
            inputs: [:]
        )
        XCTAssertTrue(exp.ok)
        XCTAssertNotNil(exp.exportPath)
    }
}
