import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
import XCTest

#if canImport(UIKit)
/// Milestone E2E-2 (`File I`): iOS Simulator (`iPhone 17 Pro`) Hosted Opaque-Box E2E Suite.
///
/// Hosts live `SelfwareSubstrateRootView`, `SubstrateRendererView`, `FloatingPhiOrbView`,
/// `PrivacyLedgerView`, and `ModelManagerView` inside `UIWindow` + container `UIViewController`
/// (`additionalSafeAreaInsets`) + `UIHostingController`, backed by live `SelfwareCoreClient`
/// encrypted AES-256-GCM vaults and `SubstrateAppCoordinator`.
@MainActor
final class SelfwareSubstrateE2ETests: XCTestCase {
    // MARK: - Hosted Window & Hierarchy Inspection Helpers

    @MainActor
    private final class HostedWindowSession {
        private var _window: UIWindow?
        private var _container: UIViewController?
        private var _host: UIViewController?
        private var _hostView: UIView?
        private var didTeardown = false

        var window: UIWindow { _window! }
        var container: UIViewController { _container! }
        var hostView: UIView { _hostView! }

        init(window: UIWindow, container: UIViewController, host: UIViewController, hostView: UIView) {
            self._window = window
            self._container = container
            self._host = host
            self._hostView = hostView
        }

        @MainActor
        func teardown() {
            guard !didTeardown else { return }
            didTeardown = true
            autoreleasepool {
                if let container = _container {
                    if container.presentedViewController != nil {
                        container.dismiss(animated: false)
                        let dismissDeadline = Date().addingTimeInterval(0.5)
                        while container.presentedViewController != nil && Date() < dismissDeadline {
                            RunLoop.current.run(until: Date().addingTimeInterval(0.02))
                        }
                    }
                    if let host = _host {
                        host.willMove(toParent: nil)
                        host.view.removeFromSuperview()
                        host.removeFromParent()
                    }
                }
                if let window = _window {
                    window.isHidden = true
                    window.rootViewController = nil
                    window.windowScene = nil
                }
                _hostView = nil
                _host = nil
                _container = nil
                _window = nil
            }
            autoreleasepool {
                RunLoop.current.run(until: Date().addingTimeInterval(0.01))
            }
        }
    }

    private struct RenderedRgbaSnapshot {
        let width: Int
        let height: Int
        let bytes: [UInt8]
        let pngSize: Int

        func hexAt(x: Int, y: Int) -> String {
            let cx = min(max(x, 0), width - 1)
            let cy = min(max(y, 0), height - 1)
            let offset = (cy * width + cx) * 4
            return String(format: "#%02X%02X%02X", bytes[offset], bytes[offset + 1], bytes[offset + 2])
        }

        func rgbAt(x: Int, y: Int) -> (r: Int, g: Int, b: Int) {
            let cx = min(max(x, 0), width - 1)
            let cy = min(max(y, 0), height - 1)
            let offset = (cy * width + cx) * 4
            return (Int(bytes[offset]), Int(bytes[offset + 1]), Int(bytes[offset + 2]))
        }
    }

    private func makeSandboxClient(label: String) throws -> (client: SelfwareCoreClient, modelsDir: URL, vaultDir: URL, rootDir: URL) {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-e2e-\(label)-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: root)
        }
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.e2e.\(label).\(UUID().uuidString)",
            account: "e2e-aes256-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        return (client, modelsDir, vaultDir, root)
    }

    private func hostView<V: View>(
        _ rootView: V,
        width: CGFloat,
        height: CGFloat,
        safeArea: UIEdgeInsets = .zero,
        interfaceStyle: UIUserInterfaceStyle = .dark,
        settleSeconds: TimeInterval = 0.08
    ) -> HostedWindowSession {
        let container = UIViewController()
        container.overrideUserInterfaceStyle = interfaceStyle
        container.additionalSafeAreaInsets = safeArea

        let host = UIHostingController(rootView: rootView)
        host.overrideUserInterfaceStyle = interfaceStyle
        container.addChild(host)
        container.view.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.view.frame = container.view.bounds
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        container.view.addSubview(host.view)
        host.didMove(toParent: container)

        let window: UIWindow
        if let activeScene = UIApplication.shared.connectedScenes
            .compactMap({ $0 as? UIWindowScene })
            .first(where: { $0.activationState == .foregroundActive })
            ?? UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first
        {
            window = UIWindow(windowScene: activeScene)
            window.frame = CGRect(x: 0, y: 0, width: width, height: height)
        } else {
            window = UIWindow(frame: CGRect(x: 0, y: 0, width: width, height: height))
        }
        window.overrideUserInterfaceStyle = interfaceStyle
        window.rootViewController = container
        window.makeKeyAndVisible()
        container.view.setNeedsLayout()
        container.view.layoutIfNeeded()
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(settleSeconds))

        return HostedWindowSession(window: window, container: container, host: host, hostView: host.view)
    }

    private func pumpRunLoopUntil(
        timeout: TimeInterval = 3.0,
        step: TimeInterval = 0.02,
        condition: () -> Bool
    ) {
        let deadline = Date().addingTimeInterval(timeout)
        while !condition() && Date() < deadline {
            RunLoop.current.run(until: Date().addingTimeInterval(step))
        }
        RunLoop.current.run(until: Date().addingTimeInterval(step))
    }

    private func collectViews<T: UIView>(ofType type: T.Type, in root: UIView) -> [T] {
        var found: [T] = []
        if let match = root as? T {
            found.append(match)
        }
        for sub in root.subviews {
            found.append(contentsOf: collectViews(ofType: type, in: sub))
        }
        return found
    }

    private func collectAllSubviews(in root: UIView) -> [UIView] {
        var all: [UIView] = [root]
        for sub in root.subviews {
            all.append(contentsOf: collectAllSubviews(in: sub))
        }
        return all
    }

    private func renderSrgbRgbaSnapshot(of view: UIView) -> RenderedRgbaSnapshot {
        view.setNeedsLayout()
        view.layoutIfNeeded()
        let bounds = view.bounds
        let w = max(1, Int(bounds.width.rounded()))
        let h = max(1, Int(bounds.height.rounded()))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1.0
        format.opaque = true
        format.preferredRange = .standard
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: w, height: h), format: format)
        let img = renderer.image { _ in
            view.drawHierarchy(in: CGRect(x: 0, y: 0, width: w, height: h), afterScreenUpdates: true)
        }
        let pngSize = img.pngData()?.count ?? 0
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        if let cgImage = img.cgImage,
           let cs = CGColorSpace(name: CGColorSpace.sRGB),
           let ctx = CGContext(
               data: &bytes,
               width: w,
               height: h,
               bitsPerComponent: 8,
               bytesPerRow: w * 4,
               space: cs,
               bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
           )
        {
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
        return RenderedRgbaSnapshot(width: w, height: h, bytes: bytes, pngSize: pngSize)
    }

    private func assertZeroChrome(
        in session: HostedWindowSession,
        label: String,
        allowTextFields: Bool = false,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        XCTAssertTrue(collectViews(ofType: UITabBar.self, in: session.hostView).isEmpty, "Unexpected UITabBar on \(label)", file: file, line: line)
        XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: session.hostView).isEmpty, "Unexpected UINavigationBar on \(label)", file: file, line: line)
        XCTAssertTrue(collectViews(ofType: UITabBar.self, in: session.window).isEmpty, "Unexpected window UITabBar on \(label)", file: file, line: line)
        XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: session.window).isEmpty, "Unexpected window UINavigationBar on \(label)", file: file, line: line)
        if !allowTextFields {
            XCTAssertTrue(
                collectViews(ofType: UITextField.self, in: session.window).isEmpty,
                "Unexpected docked UITextField composer chrome on \(label)",
                file: file,
                line: line
            )
        }
    }

    @discardableResult
    private func assertFramesInsideSafeAreaAndNonOverlapping(
        _ views: [UIView],
        window: UIWindow,
        safeRect: CGRect,
        label: String,
        file: StaticString = #filePath,
        line: UInt = #line
    ) -> [CGRect] {
        XCTAssertFalse(views.isEmpty, "Expected rendered UIKit-backed controls on \(label)", file: file, line: line)
        let frames = views.map { $0.convert($0.bounds, to: window) }.sorted { a, b in
            let rowA = Int((a.minY / 8.0).rounded())
            let rowB = Int((b.minY / 8.0).rounded())
            if rowA != rowB { return rowA < rowB }
            return a.minX < b.minX
        }
        for (i, frame) in frames.enumerated() {
            XCTAssertGreaterThan(frame.width, 0.0, "Zero-width control[\(i)] on \(label)", file: file, line: line)
            XCTAssertGreaterThan(frame.height, 0.0, "Zero-height control[\(i)] on \(label)", file: file, line: line)
            XCTAssertGreaterThanOrEqual(frame.minX, safeRect.minX - 1.0, "Control[\(i)] clipped left on \(label): \(frame)", file: file, line: line)
            XCTAssertLessThanOrEqual(frame.maxX, safeRect.maxX + 1.0, "Control[\(i)] clipped right on \(label): \(frame)", file: file, line: line)
            XCTAssertGreaterThanOrEqual(frame.minY, safeRect.minY - 1.0, "Control[\(i)] clipped top on \(label): \(frame)", file: file, line: line)
            XCTAssertLessThanOrEqual(frame.maxY, safeRect.maxY + 1.0, "Control[\(i)] clipped bottom on \(label): \(frame)", file: file, line: line)
            for j in (i + 1)..<frames.count {
                let inter = frame.intersection(frames[j])
                let overlaps = !inter.isNull && inter.width > 1.0 && inter.height > 1.0
                XCTAssertFalse(overlaps, "Controls \(i) and \(j) overlap on \(label): \(frame) vs \(frames[j])", file: file, line: line)
            }
        }
        return frames
    }

    private func assertOrbAndRingInsideSafeBounds(
        controller: FloatingPhiOrbController,
        viewport: ViewportMetrics,
        label: String,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        let sa = viewport.safeArea.sanitized()
        let orbR = controller.orbDiameter * 0.5
        XCTAssertGreaterThanOrEqual(controller.position.x - orbR, sa.leading, "Orb clipped left on \(label)", file: file, line: line)
        XCTAssertLessThanOrEqual(controller.position.x + orbR, viewport.width - sa.trailing, "Orb clipped right on \(label)", file: file, line: line)
        XCTAssertGreaterThanOrEqual(controller.position.y - orbR, sa.top, "Orb inside top cutout on \(label)", file: file, line: line)
        XCTAssertLessThanOrEqual(controller.position.y + orbR, viewport.height - sa.bottom, "Orb inside gesture bar on \(label)", file: file, line: line)

        let targets = controller.radialTargets()
        XCTAssertEqual(targets.count, 6, "Expected 6 radial targets on \(label)", file: file, line: line)
        for (i, target) in targets.enumerated() {
            XCTAssertGreaterThanOrEqual(target.diameter, 44.0, "Radial target < 44pt on \(label)", file: file, line: line)
            let tr = target.diameter * 0.5
            XCTAssertGreaterThanOrEqual(target.x - tr, sa.leading, "Target \(target.action.wireId) clipped left on \(label)", file: file, line: line)
            XCTAssertLessThanOrEqual(target.x + tr, viewport.width - sa.trailing, "Target \(target.action.wireId) clipped right on \(label)", file: file, line: line)
            XCTAssertGreaterThanOrEqual(target.y - tr, sa.top, "Target \(target.action.wireId) clipped top on \(label)", file: file, line: line)
            XCTAssertLessThanOrEqual(target.y + tr, viewport.height - sa.bottom, "Target \(target.action.wireId) clipped bottom on \(label)", file: file, line: line)

            let orbDist = hypot(target.x - controller.position.x, target.y - controller.position.y)
            XCTAssertGreaterThanOrEqual(orbDist, orbR + tr - 0.5, "Target \(target.action.wireId) overlaps orb on \(label)", file: file, line: line)

            for j in (i + 1)..<targets.count {
                let other = targets[j]
                let pairDist = hypot(other.x - target.x, other.y - target.y)
                let minRequiredDist = (target.diameter + other.diameter) * 0.5
                XCTAssertGreaterThanOrEqual(
                    pairDist,
                    minRequiredDist - 0.5,
                    "Radial targets \(target.action.wireId) and \(other.action.wireId) overlap on \(label) (dist=\(pairDist), min=\(minRequiredDist))",
                    file: file,
                    line: line
                )
            }
        }
    }

    private func makeBundle(
        id: String,
        name: String,
        template: AppLayoutTemplate? = nil,
        accentHex: String? = "#2563EB",
        ui: UiNode,
        renderedState: RenderedAppState? = nil
    ) -> MicroAppBundle {
        MicroAppBundle(
            appId: id,
            name: name,
            version: 1,
            summary: "E2E test micro-app",
            ui: ui,
            accentHex: accentHex,
            layoutTemplate: template,
            renderedState: renderedState
        )
    }

    // MARK: - F-01: Fullscreen Zero-Chrome Shell (`T1-F01-01,03,05`, `T2-F01-01..05`)

    func testT1F0101_03_05ZeroChromeLaunchEmptyVaultActiveAppAndHeroA11y() throws {
        let env = try makeSandboxClient(label: "t1-f01")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        XCTAssertTrue(coordinator.apps.isEmpty)
        XCTAssertNil(coordinator.activeApp)
        XCTAssertEqual(SubstrateAppCoordinator.voiceExampleChips.count, 4)
        XCTAssertFalse(coordinator.currentPersonaCopy(screen: .launcher).caption.isEmpty)

        // Sentinel orbController with 100x100 / .zero safe area proves live GeometryReader syncs real viewport + safe insets
        let vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let orbController = FloatingPhiOrbController(
            viewport: ViewportMetrics(width: 100, height: 100, safeArea: .zero),
            enableAutomaticIdleTimers: false
        )

        // T1-F01-01 & T1-F01-05: Hero canvas with empty vault, zero UIKit chrome & zero docked UITextField
        let heroSession = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0),
            settleSeconds: 0.1
        )
        defer { heroSession.teardown() }

        XCTAssertEqual(heroSession.hostView.bounds, CGRect(x: 0, y: 0, width: 402, height: 874))
        XCTAssertEqual(orbController.viewport.width, 402.0, accuracy: 1.0)
        XCTAssertEqual(orbController.viewport.height, 874.0, accuracy: 1.0)
        XCTAssertGreaterThanOrEqual(orbController.viewport.safeArea.top, 59.0)
        XCTAssertGreaterThanOrEqual(orbController.viewport.safeArea.bottom, 34.0)

        assertZeroChrome(in: heroSession, label: "T1-F01-01 hero", allowTextFields: false)
        let heroScrolls = collectViews(ofType: UIScrollView.self, in: heroSession.hostView)
        XCTAssertFalse(heroScrolls.isEmpty, "Hero canvas should host scrollable content")
        let heroScroll = try XCTUnwrap(heroScrolls.first)
        heroScroll.layoutIfNeeded()
        XCTAssertGreaterThan(heroScroll.contentSize.height, 100.0, "Hero UIScrollView must have positive contentSize")

        let idleSnap = renderSrgbRgbaSnapshot(of: heroSession.hostView)
        XCTAssertGreaterThan(idleSnap.pngSize, 4096, "Hero canvas rendered empty image")
        orbController.openRing()
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        let ringSnap = renderSrgbRgbaSnapshot(of: heroSession.hostView)
        XCTAssertGreaterThan(ringSnap.pngSize, 4096)
        XCTAssertNotEqual(ringSnap.bytes, idleSnap.bytes, "Opening Radial Command Ring must visibly update hosted pixels")
        orbController.closeRing()
        heroSession.teardown()

        // T1-F01-03: Active MicroAppBundle occupies fullscreen shell without fixed chrome
        let activeBundle = makeBundle(
            id: "e2e_active_app",
            name: "Active Vitals",
            template: .dashboardGrid,
            ui: UiNode(
                id: "g_root",
                kind: .grid,
                children: [
                    UiNode(id: "m1", kind: .metric, title: "Cloud Bytes", value: "0 B"),
                    UiNode(id: "b1", kind: .button, title: "Record", action: "record"),
                ],
                gridColumns: .default
            )
        )
        coordinator.apps = [activeBundle]
        coordinator.selectApp(activeBundle)

        let activeSession = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        defer { activeSession.teardown() }
        XCTAssertEqual(activeSession.hostView.bounds, CGRect(x: 0, y: 0, width: 402, height: 874))
        assertZeroChrome(in: activeSession, label: "T1-F01-03 active app", allowTextFields: false)
        assertOrbAndRingInsideSafeBounds(controller: orbController, viewport: vp, label: "T1-F01-03")
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: activeSession.hostView).pngSize, 4096)
    }

    func testT2F0101To05OversizedTitleRapidToggleSmallViewportComposerAndCorruptVault() throws {
        let env = try makeSandboxClient(label: "t2-f01")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )

        // T2-F01-01: Oversized micro-app title (> 120 chars)
        let longTitle = String(repeating: "Sovereign Encrypted Studio Workspace ", count: 5)
        XCTAssertGreaterThan(longTitle.count, 120)
        let longBundle = makeBundle(
            id: "long_title_app",
            name: longTitle,
            template: .trackerLog,
            ui: UiNode(
                id: "v_long",
                kind: .vStack,
                children: [
                    UiNode(id: "ti_focus", kind: .textInput, title: "Note", placeholder: "Type locally", stateKey: "note"),
                    UiNode(id: "bt_go", kind: .button, title: "Save", action: "save"),
                ]
            )
        )
        coordinator.apps = [longBundle]
        coordinator.selectApp(longBundle)

        let longSession = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator),
            width: 375,
            height: 812,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        assertZeroChrome(in: longSession, label: "T2-F01-01 oversized title", allowTextFields: true)
        for sub in collectAllSubviews(in: longSession.hostView) {
            let frameInWin = sub.convert(sub.bounds, to: longSession.window)
            XCTAssertGreaterThanOrEqual(frameInWin.minX, -0.5, "Subview overflowed leading edge on oversized title")
            XCTAssertLessThanOrEqual(frameInWin.maxX, 375.5, "Subview overflowed horizontally on oversized title")
        }
        longSession.teardown()

        // T2-F01-02: Rapidly toggle active app -> empty state -> new app 10 times
        let altBundle = makeBundle(
            id: "alt_app",
            name: "Alt App",
            template: .focusStage,
            ui: UiNode(id: "tm1", kind: .timer, title: "Focus", durationSeconds: 300)
        )
        coordinator.apps = [longBundle, altBundle]
        let orbCtrl = FloatingPhiOrbController(
            viewport: ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34)),
            enableAutomaticIdleTimers: false
        )
        let toggleSession = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbCtrl),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        for i in 0..<11 {
            if i % 3 == 0 {
                coordinator.selectApp(longBundle)
            } else if i % 3 == 1 {
                coordinator.showVoiceMorphCanvas()
            } else {
                coordinator.selectApp(altBundle)
            }
            toggleSession.hostView.setNeedsLayout()
            toggleSession.hostView.layoutIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.02))
        }
        toggleSession.hostView.setNeedsLayout()
        toggleSession.hostView.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        toggleSession.hostView.setNeedsLayout()
        toggleSession.hostView.layoutIfNeeded()
        assertZeroChrome(in: toggleSession, label: "T2-F01-02 rapid toggle", allowTextFields: false)
        toggleSession.teardown()

        // T2-F01-03: Very small height viewport (320x480)
        let smallVp = ViewportMetrics(width: 320, height: 480, safeArea: SafeAreaInsets(top: 20, bottom: 0))
        let smallOrb = FloatingPhiOrbController(viewport: smallVp, enableAutomaticIdleTimers: false)
        let smallSession = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: smallOrb),
            width: 320,
            height: 480,
            safeArea: UIEdgeInsets(top: 20, left: 0, bottom: 0, right: 0)
        )
        assertZeroChrome(in: smallSession, label: "T2-F01-03 320x480")
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: smallSession.hostView).isEmpty)
        assertOrbAndRingInsideSafeBounds(controller: smallOrb, viewport: smallVp, label: "T2-F01-03 320x480")
        smallSession.teardown()

        // T2-F01-04: Morph/Type composer focus & TextInput hosting
        coordinator.selectApp(longBundle)
        coordinator.voiceEngine.shouldFocusComposer = true
        let focusSession = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0),
            settleSeconds: 0.12
        )
        let textFields = collectViews(ofType: UITextField.self, in: focusSession.window)
        XCTAssertFalse(textFields.isEmpty, "Expected focusable UITextField for TextInput/Morph composer")
        focusSession.container.dismiss(animated: false)
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        focusSession.teardown()

        // T2-F01-05: Corrupt vault app JSON on launch degrades honestly to Hero canvas without crashing
        let corruptDir = env.vaultDir.appendingPathComponent("apps/corrupt_app", isDirectory: true)
        try FileManager.default.createDirectory(at: corruptDir, withIntermediateDirectories: true)
        try Data("NOT_VALID_ENCRYPTED_BUNDLE{{{".utf8).write(to: corruptDir.appendingPathComponent("bundle.enc"))

        let corruptCoordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        XCTAssertNil(corruptCoordinator.activeApp)
        let corruptSession = hostView(
            SelfwareSubstrateRootView(coordinator: corruptCoordinator),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        assertZeroChrome(in: corruptSession, label: "T2-F01-05 corrupt vault")
        corruptSession.teardown()
    }

    // MARK: - F-02: Safe-Area Dynamic Island & Home Indicator (`T1-F02-03`, `T2-F02-05`)

    func testT1F0203AndT2F0205DynamicIslandAndHomeIndicatorBoundsInspection() throws {
        let env = try makeSandboxClient(label: "t1-f02-03")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        let bundle = makeBundle(
            id: "safe_area_app",
            name: "Safe Area App",
            template: .dashboardGrid,
            ui: UiNode(
                id: "v_safe",
                kind: .vStack,
                children: [
                    UiNode(id: "top_btn", kind: .button, title: "Top Control", action: "top"),
                    UiNode(id: "ti_mid", kind: .textInput, title: "Input", stateKey: "txt"),
                    UiNode(id: "bot_btn", kind: .button, title: "Bottom Control", action: "bot"),
                ]
            )
        )
        coordinator.apps = [bundle]
        coordinator.selectApp(bundle)

        let vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let orbController = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
        let session = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        defer { session.teardown() }

        // Edge-to-edge canvas covers full (0, 0, 402, 874)
        XCTAssertEqual(session.hostView.convert(session.hostView.bounds, to: session.window), CGRect(x: 0, y: 0, width: 402, height: 874))

        // Interactive UIScrollView / UITextField controls stay inside top=59, bottom=34 safe bounds
        let safeLayout = session.hostView.safeAreaLayoutGuide.layoutFrame
        XCTAssertGreaterThanOrEqual(safeLayout.minY, 59.0 - 1.0)
        XCTAssertLessThanOrEqual(safeLayout.maxY, 874.0 - 34.0 + 1.0)

        for tf in collectViews(ofType: UITextField.self, in: session.hostView) {
            let rect = tf.convert(tf.bounds, to: session.window)
            XCTAssertGreaterThanOrEqual(rect.minY, 59.0 - 1.0, "TextField entered Dynamic Island region")
            XCTAssertLessThanOrEqual(rect.maxY, 874.0 - 34.0 + 1.0, "TextField entered home indicator region")
        }

        // Orb & ring strictly clear of top=59 and bottom=34
        orbController.openRing()
        assertOrbAndRingInsideSafeBounds(controller: orbController, viewport: vp, label: "T2-F02-05")
    }

    // MARK: - F-03 & F-04: Orb Wake/Drag/Snap & Radial Command Ring (`T1-F03-04,05`, `T2-F03-03,05`, `T1-F04-01..05`, `T2-F04-01..05`)

    func testT1F0304_05AndT2F0303_05OrbWakeDragMagneticSnapAndRingDismiss() throws {
        let vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let controller = FloatingPhiOrbController(
            viewport: vp,
            initialEdge: .trailing,
            enableAutomaticIdleTimers: false
        )

        // T1-F03-04: Wake from AutoDimmed & EdgeTucked
        controller.triggerIdleDim()
        XCTAssertEqual(controller.activityState, .autoDimmed)
        XCTAssertLessThan(controller.displayedOpacity, 0.8)
        controller.wake()
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.displayedOpacity, 1.0, accuracy: 1e-6)

        controller.triggerIdleTuck()
        XCTAssertEqual(controller.activityState, .edgeTucked)
        let tuckedX = controller.displayedCenter().x
        controller.wake()
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertLessThan(controller.displayedCenter().x, tuckedX)

        // T1-F03-05: Drag across screen from trailing to leading edge -> magnetic snap
        controller.beginDrag()
        controller.updateDrag(to: CGPoint(x: 240, y: 420))
        controller.updateDrag(to: CGPoint(x: 90, y: 420))
        controller.endDrag(at: CGPoint(x: 90, y: 420))
        XCTAssertEqual(controller.position.edge, .leading)
        XCTAssertEqual(controller.position.x, controller.edgeMargin + controller.orbDiameter * 0.5, accuracy: 1e-4)

        // T2-F03-03: All 4 corner drag releases clamp inside [safeTop+r+m, h-safeBottom-r-m]
        let corners: [(CGPoint, OrbEdge)] = [
            (CGPoint(x: 0, y: 0), .leading),
            (CGPoint(x: 402, y: 0), .trailing),
            (CGPoint(x: 0, y: 874), .leading),
            (CGPoint(x: 402, y: 874), .trailing),
        ]
        let r = controller.orbDiameter * 0.5
        let m = controller.edgeMargin
        for (pt, expectedEdge) in corners {
            controller.endDrag(at: pt)
            XCTAssertEqual(controller.position.edge, expectedEdge)
            XCTAssertGreaterThanOrEqual(controller.position.y, 59.0 + r + m - 1e-4)
            XCTAssertLessThanOrEqual(controller.position.y, 874.0 - 34.0 - r - m + 1e-4)
        }

        // T2-F03-05: Drag dismisses RingOpen cleanly in live FloatingPhiOrbView & SelfwareSubstrateRootView
        controller.openRing()
        XCTAssertEqual(controller.activityState, .ringOpen)
        assertOrbAndRingInsideSafeBounds(controller: controller, viewport: vp, label: "T2-F03-05 openRing")
        let openSession = hostView(
            FloatingPhiOrbView(
                controller: controller,
                phiMood: .idle,
                viseme: .rest,
                isListening: false,
                isSpeaking: false,
                audioLevel: 0,
                audioBands: [],
                streamingTokenCount: 0,
                thermalThrottled: false,
                canUndo: true,
                onSelectAction: { _ in }
            ),
            width: 402,
            height: 874
        )
        let imgOpen = renderSrgbRgbaSnapshot(of: openSession.hostView)
        XCTAssertGreaterThan(imgOpen.pngSize, 1024, "Expected non-empty render of FloatingPhiOrbView with ringOpen")

        controller.beginDrag()
        controller.updateDrag(to: CGPoint(x: 120, y: 300))
        controller.endDrag(at: CGPoint(x: 120, y: 300))
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        XCTAssertEqual(controller.activityState, .active)
        XCTAssertEqual(controller.position.edge, .leading)
        let imgClosed = renderSrgbRgbaSnapshot(of: openSession.hostView)
        XCTAssertGreaterThan(imgClosed.pngSize, 1024)
        XCTAssertNotEqual(imgOpen.bytes, imgClosed.bytes, "Dragging open ring must collapse radial ring visuals")
        openSession.teardown()

        // Also verify selectAction collapses ring in SelfwareSubstrateRootView
        let rootEnv = try makeSandboxClient(label: "t2-f03-05-root")
        defer { rootEnv.client.destroy() }
        let rootCoord = SubstrateAppCoordinator(
            client: rootEnv.client,
            modelsDirectory: rootEnv.modelsDir,
            vaultDirectory: rootEnv.vaultDir
        )
        let rootOrb = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
        rootOrb.openRing()
        let rootSession = hostView(
            SelfwareSubstrateRootView(coordinator: rootCoord, orbController: rootOrb),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        let rootOpenSnap = renderSrgbRgbaSnapshot(of: rootSession.hostView)
        rootOrb.selectAction(.privacyPeripherals)
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        XCTAssertEqual(rootOrb.activityState, .active)
        let rootClosedSnap = renderSrgbRgbaSnapshot(of: rootSession.hostView)
        XCTAssertNotEqual(rootOpenSnap.bytes, rootClosedSnap.bytes, "selectAction must collapse radial ring overlay in RootView")
        rootSession.teardown()
    }

    func testT1F0401To05AndT2F0401To05RadialRingActionsSheetsAndV1Undo() throws {
        let env = try makeSandboxClient(label: "t1-f04")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )

        // T1-F04-01 & T2-F04-01..04: All 4 corners & 4 mid-edges across 402x874 (top=59, bottom=34)
        let vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let orbCtrl = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
        let probes: [(String, CGPoint)] = [
            ("top_leading", CGPoint(x: 0, y: 0)),
            ("top_trailing", CGPoint(x: 402, y: 0)),
            ("bottom_leading", CGPoint(x: 0, y: 874)),
            ("bottom_trailing", CGPoint(x: 402, y: 874)),
            ("mid_top", CGPoint(x: 201, y: 0)),
            ("mid_bottom", CGPoint(x: 201, y: 874)),
            ("mid_leading", CGPoint(x: 0, y: 437)),
            ("mid_trailing", CGPoint(x: 402, y: 437)),
        ]
        for (name, pt) in probes {
            orbCtrl.endDrag(at: pt)
            orbCtrl.openRing()
            assertOrbAndRingInsideSafeBounds(controller: orbCtrl, viewport: vp, label: "T2-F04 \(name)")
            XCTAssertEqual(
                orbCtrl.radialTargets().map(\.action.label),
                ["Voice", "Morph / Type", "Undo", "Switch App", "Privacy & Peripherals", "Models"]
            )
        }

        // T1-F04-02: Morph / Type creates v1 migraine tracker via live Rust core
        let createExpectation = expectation(description: "Create v1 migraine tracker")
        coordinator.handleUserInstruction("Become a private migraine tracker")
        Task { @MainActor in
            for _ in 0..<400 {
                if !coordinator.isMorphing && coordinator.activeApp != nil {
                    createExpectation.fulfill()
                    return
                }
                try? await Task.sleep(for: .milliseconds(25))
            }
        }
        wait(for: [createExpectation], timeout: 12.0)
        let v1App = try XCTUnwrap(coordinator.activeApp)
        XCTAssertEqual(v1App.version, 1)
        XCTAssertFalse(v1App.canRollback)

        // T2-F04-05: Undo when bundle is at v1 fails honestly & non-destructively
        coordinator.rollbackApp(appId: v1App.appId)
        XCTAssertNotNil(coordinator.lastOperationError)
        XCTAssertEqual(coordinator.activeApp?.appId, v1App.appId)
        XCTAssertEqual(coordinator.activeApp?.version, 1)

        // Morph v1 -> v2, then exercise T1-F04-05 Undo (v2 -> v1)
        let editExpectation = expectation(description: "Upgrade v1 -> v2")
        coordinator.handleUserInstruction("Add a timer and change accent to #7C3AED")
        Task { @MainActor in
            for _ in 0..<400 {
                if !coordinator.isMorphing && (coordinator.activeApp?.version ?? 0) >= 2 {
                    editExpectation.fulfill()
                    return
                }
                try? await Task.sleep(for: .milliseconds(25))
            }
        }
        wait(for: [editExpectation], timeout: 12.0)
        XCTAssertEqual(coordinator.activeApp?.version, 2)
        XCTAssertTrue(coordinator.activeApp?.canRollback == true)

        coordinator.rollbackApp(appId: v1App.appId)
        XCTAssertEqual(coordinator.activeApp?.version, 1)
        XCTAssertNil(coordinator.lastOperationError)

        // T1-F04-03: Create second app and verify Switch App transitions active bundle
        let secondExpectation = expectation(description: "Create second app")
        coordinator.showVoiceMorphCanvas()
        coordinator.handleUserInstruction("Become an encrypted expense log")
        Task { @MainActor in
            for _ in 0..<400 {
                if !coordinator.isMorphing && coordinator.activeApp != nil && coordinator.activeApp?.appId != v1App.appId {
                    secondExpectation.fulfill()
                    return
                }
                try? await Task.sleep(for: .milliseconds(25))
            }
        }
        wait(for: [secondExpectation], timeout: 12.0)
        let app2 = try XCTUnwrap(coordinator.activeApp)
        XCTAssertGreaterThanOrEqual(coordinator.apps.count, 2)
        coordinator.selectApp(v1App)
        XCTAssertEqual(coordinator.activeAppId, v1App.appId)
        coordinator.selectApp(app2)
        XCTAssertEqual(coordinator.activeAppId, app2.appId)

        // T1-F04-04: Host Privacy & Peripherals sheet and Models sheet
        coordinator.refreshPeripheralAudit()
        XCTAssertEqual(coordinator.ledger.cloudBytesSent, 0)
        XCTAssertEqual(coordinator.peripheralInterfacesCount, 12)
        XCTAssertNotNil(coordinator.peripheralAuditSummary)

        let privacySession = hostView(
            PrivacyLedgerView(
                ledger: coordinator.ledger,
                airGapHardLock: .constant(true),
                sovereignLanPairingEnabled: .constant(false),
                peripheralInterfacesCount: coordinator.peripheralInterfacesCount,
                peripheralAuditSummary: coordinator.peripheralAuditSummary,
                onRefresh: {},
                onPrivacyModeChanged: { _ in },
                onClose: {}
            ),
            width: 402,
            height: 760
        )
        assertZeroChrome(in: privacySession, label: "PrivacyLedgerView", allowTextFields: false)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: privacySession.hostView).isEmpty)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: privacySession.hostView).pngSize, 4096)
        privacySession.teardown()

        let modelsSession = hostView(
            ModelManagerView(
                installer: coordinator.modelInstaller,
                airGapHardLock: true,
                onReloadModels: {},
                onClose: {}
            ),
            width: 402,
            height: 760
        )
        assertZeroChrome(in: modelsSession, label: "ModelManagerView", allowTextFields: false)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: modelsSession.hostView).isEmpty)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: modelsSession.hostView).pngSize, 4096)
        modelsSession.teardown()

        // T1-F04-05: Simulator-safe non-idle VoiceGuideEngine transitions -> cancel() resets cleanly to .idle
        coordinator.voiceEngine.cancel()
        coordinator.recentSuccessActive = false
        coordinator.lastOperationError = nil
        XCTAssertEqual(coordinator.derivedPhiMood(), .idle)
        let pcmSamples = (0..<512).map { idx in
            Float(sin(2.0 * Double.pi * 440.0 * Double(idx) / 16_000.0) * 0.85)
        }
        coordinator.voiceEngine.ingestPcmSamplesForTesting(pcmSamples, sampleRate: 16_000)
        XCTAssertEqual(coordinator.voiceEngine.capturedPcm16kHz.count, 512)
        XCTAssertGreaterThan(coordinator.voiceEngine.audioLevel, 0.3)
        XCTAssertTrue(coordinator.voiceEngine.audioBands.contains { $0 > 0.05 })

        coordinator.voiceEngine.reportBuildingProgress(
            instruction: "Become a focus timer",
            streamedTokens: "{\"id\":\"timer_v1\""
        )
        XCTAssertNotEqual(coordinator.voiceEngine.state, .idle)
        XCTAssertEqual(coordinator.derivedPhiMood(), .flow)

        coordinator.voiceEngine.speakLocalReply("Synthesizing timer locally.")
        if case .speaking = coordinator.voiceEngine.state {
            // expected non-idle speaking state
        } else {
            XCTFail("Expected VoiceGuideEngine.state == .speaking, got \(coordinator.voiceEngine.state)")
        }

        coordinator.voiceEngine.cancel()
        XCTAssertEqual(coordinator.voiceEngine.state, .idle)
        XCTAssertEqual(coordinator.voiceEngine.audioLevel, 0.0, accuracy: 1e-6)
        XCTAssertTrue(coordinator.voiceEngine.audioBands.allSatisfy { $0 == 0.0 })
        XCTAssertTrue(coordinator.voiceEngine.capturedPcm16kHz.isEmpty)
        XCTAssertEqual(coordinator.derivedPhiMood(), .idle)

        let chipEngine = VoiceGuideEngine()
        var finalizedInstruction: String?
        chipEngine.onTranscriptFinalized = { finalizedInstruction = $0 }
        chipEngine.selectQuickVoiceChip(QuickVoiceMorphChip(label: "Habit", instruction: "Become a daily habit checklist"))
        XCTAssertEqual(chipEngine.state, .routingIntent(transcript: "Become a daily habit checklist"))
        XCTAssertEqual(finalizedInstruction, "Become a daily habit checklist")
        chipEngine.cancel()
        XCTAssertEqual(chipEngine.state, .idle)
    }

    // MARK: - F-05..F-09: Multi-Viewport Resize, Grid, Adaptive HStack, 6 Templates, 25 Widgets

    func testT1F0505AndT1F0603_05AndT2F0602_03_05MultiViewportGridAndResize() throws {
        let env = try makeSandboxClient(label: "t1-f06")
        defer { env.client.destroy() }

        let gridNode = UiNode(
            id: "main_grid",
            kind: .grid,
            spacing: 12,
            children: [
                UiNode(id: "hero_chart", kind: .lineChart, title: "Hero Trend", points: [
                    UiChartPoint(label: "D1", value: 10),
                    UiChartPoint(label: "D2", value: 14),
                ]),
                UiNode(id: "s1", kind: .slider, title: "Metric A", stateKey: "s1", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "s2", kind: .slider, title: "Metric B", stateKey: "s2", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "s3", kind: .slider, title: "Metric C", stateKey: "s3", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "s4", kind: .slider, title: "Metric D", stateKey: "s4", minValue: 0, maxValue: 10, stepValue: 1),
            ],
            gridColumns: ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4),
            spans: [
                ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 2),
                ResponsiveSpan.fixed(1),
                ResponsiveSpan.fixed(1),
                ResponsiveSpan.fixed(1),
                ResponsiveSpan.fixed(1),
            ]
        )
        let bundle = makeBundle(id: "grid_e2e", name: "Grid E2E", template: .dashboardGrid, ui: gridNode)

        // T1-F05-05, T1-F06-03, T1-F06-05 across 375, 402, 680, 1024 with rendered UISlider cell frame checks
        let cases: [(CGFloat, CGFloat, ViewportClass, Int, Int)] = [
            (375, 812, .compact, 1, 1),
            (402, 874, .flagship, 2, 2),
            (680, 820, .foldable, 3, 2),
            (1024, 1366, .tablet, 4, 2),
        ]
        for (w, h, expClass, expCols, expHeroSpan) in cases {
            let vp = ViewportMetrics(width: Double(w), height: Double(h))
            XCTAssertEqual(vp.viewportClass, expClass)
            let cols = ResponsiveLayoutResolver.resolveGridColumns(for: gridNode, viewport: vp)
            XCTAssertEqual(cols, expCols)
            XCTAssertEqual(
                ResponsiveLayoutResolver.resolveChildSpan(gridNode: gridNode, childIndex: 0, viewportClass: expClass, resolvedColumns: cols),
                expHeroSpan
            )

            let session = hostView(
                SubstrateRendererView(
                    bundle: bundle,
                    thermalThrottled: true,
                    viewportOverride: vp,
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                ),
                width: w,
                height: h
            )
            assertZeroChrome(in: session, label: "Grid \(Int(w))", allowTextFields: false)
            XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: session.hostView).pngSize, 4096)

            let sliders = collectViews(ofType: UISlider.self, in: session.hostView)
            let frames = assertFramesInsideSafeAreaAndNonOverlapping(
                sliders,
                window: session.window,
                safeRect: CGRect(x: 0, y: 0, width: w, height: 4000),
                label: "Grid sliders \(Int(w))"
            )
            XCTAssertEqual(frames.count, 4)
            if expCols == 1 {
                for idx in 1..<frames.count {
                    XCTAssertGreaterThan(frames[idx].minY, frames[idx - 1].maxY - 1.0, "1-col Grid must stack vertically")
                    XCTAssertEqual(frames[idx].minX, frames[0].minX, accuracy: 2.0)
                }
            } else if expCols == 2 {
                XCTAssertEqual(frames[0].minY, frames[1].minY, accuracy: 4.0)
                XCTAssertGreaterThan(frames[1].minX, frames[0].maxX)
                XCTAssertGreaterThan(frames[2].minY, frames[0].maxY)
                XCTAssertEqual(frames[2].minY, frames[3].minY, accuracy: 4.0)
                XCTAssertGreaterThan(frames[3].minX, frames[2].maxX)
            } else if expCols == 3 {
                // Foldable (3 cols): hero_chart (span 2) + s1 fill row 0; s2, s3, s4 fill row 1 side by side
                XCTAssertGreaterThan(frames[1].minY, frames[0].maxY)
                XCTAssertEqual(frames[1].minY, frames[2].minY, accuracy: 4.0)
                XCTAssertEqual(frames[2].minY, frames[3].minY, accuracy: 4.0)
                XCTAssertGreaterThan(frames[2].minX, frames[1].maxX)
                XCTAssertGreaterThan(frames[3].minX, frames[2].maxX)
            } else {
                // Tablet (4 cols): hero_chart (span 2) + s1, s2 fill row 0; s3, s4 fill row 1
                XCTAssertEqual(frames[0].minY, frames[1].minY, accuracy: 4.0)
                XCTAssertGreaterThan(frames[1].minX, frames[0].maxX)
                XCTAssertGreaterThan(frames[2].minY, frames[0].maxY)
                XCTAssertEqual(frames[2].minY, frames[3].minY, accuracy: 4.0)
                XCTAssertGreaterThan(frames[3].minX, frames[2].maxX)
            }
            session.teardown()
        }

        // T2-F06-02: Empty Grid
        let emptyBundle = makeBundle(
            id: "empty_grid",
            name: "Empty Grid",
            ui: UiNode(id: "g_empty", kind: .grid, children: [])
        )
        let emptySession = hostView(
            SubstrateRendererView(
                bundle: emptyBundle,
                viewportOverride: ViewportMetrics(width: 375, height: 812),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 375,
            height: 812
        )
        assertZeroChrome(in: emptySession, label: "T2-F06-02 empty grid")
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: emptySession.hostView).pngSize, 2048)
        emptySession.teardown()

        // T2-F06-03: Nested Grid inside Grid and Grid inside TabGroup / Card
        let nestedBundle = makeBundle(
            id: "nested_grid",
            name: "Nested Grid",
            ui: UiNode(
                id: "outer_grid",
                kind: .grid,
                children: [
                    UiNode(
                        id: "inner_grid",
                        kind: .grid,
                        children: [
                            UiNode(id: "im1", kind: .toggle, title: "A", stateKey: "a"),
                            UiNode(id: "im2", kind: .toggle, title: "B", stateKey: "b"),
                        ],
                        gridColumns: .fixed(2)
                    ),
                    UiNode(
                        id: "tg_grid",
                        kind: .tabGroup,
                        tabs: [
                            TabItem(
                                id: "t1",
                                title: "Grid Tab",
                                content: UiNode(
                                    id: "tab_card",
                                    kind: .card,
                                    title: "Card Grid",
                                    children: [
                                        UiNode(
                                            id: "card_inner_grid",
                                            kind: .grid,
                                            children: [UiNode(id: "tx_ok", kind: .slider, title: "Nested", stateKey: "nk", minValue: 0, maxValue: 5, stepValue: 1)],
                                            gridColumns: .default
                                        ),
                                    ]
                                )
                            ),
                        ],
                        activeTabId: "t1"
                    ),
                ],
                gridColumns: ResponsiveColumns(compact: 1, flagship: 2, foldable: 2, tablet: 2)
            )
        )
        let nestedSession = hostView(
            SubstrateRendererView(
                bundle: nestedBundle,
                viewportOverride: ViewportMetrics(width: 402, height: 874),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 402,
            height: 874
        )
        assertZeroChrome(in: nestedSession, label: "T2-F06-03 nested grid")
        let nestedControls = collectViews(ofType: UISwitch.self, in: nestedSession.hostView) + collectViews(ofType: UISlider.self, in: nestedSession.hostView)
        let nestedFrames = assertFramesInsideSafeAreaAndNonOverlapping(nestedControls, window: nestedSession.window, safeRect: CGRect(x: 0, y: 0, width: 402, height: 874), label: "T2-F06-03 nested")
        XCTAssertEqual(nestedFrames.count, 3)
        nestedSession.teardown()

        // T2-F06-05: Negative spacing/minItemWidth renders cleanly in UIHostingController
        let negGridBundle = makeBundle(
            id: "neg_grid",
            name: "Negative Params Grid",
            ui: UiNode(
                id: "g_neg",
                kind: .grid,
                spacing: -8.0,
                children: [UiNode(id: "t_neg", kind: .toggle, title: "Safe", stateKey: "safe_neg")],
                gridColumns: .default,
                minItemWidth: -100.0
            )
        )
        let negSession = hostView(
            SubstrateRendererView(
                bundle: negGridBundle,
                viewportOverride: ViewportMetrics(width: 375, height: 812),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 375,
            height: 812
        )
        assertZeroChrome(in: negSession, label: "T2-F06-05 negative params grid")
        _ = assertFramesInsideSafeAreaAndNonOverlapping(
            collectViews(ofType: UISwitch.self, in: negSession.hostView),
            window: negSession.window,
            safeRect: CGRect(x: 0, y: 0, width: 375, height: 812),
            label: "T2-F06-05 neg switch"
        )
        negSession.teardown()
    }

    func testT1F0702To04AndT2F0701To05AdaptiveHStackAcrossBoundaries() {
        let vp375 = ViewportMetrics(width: 375, height: 812)
        let vp389_9 = ViewportMetrics(width: 389.9, height: 812)
        let vp390_0 = ViewportMetrics(width: 390.0, height: 812)
        let vp402 = ViewportMetrics(width: 402, height: 874)
        let vp680 = ViewportMetrics(width: 680, height: 820)
        let vp1024 = ViewportMetrics(width: 1024, height: 1366)

        // T1-F07-02 & T1-F07-03: wrapOnCompact: true wraps vertically on 375, renders horizontally on 680/1024
        let threeChildren = UiNode(
            id: "hs_3",
            kind: .hStack,
            children: [
                UiNode(id: "s1", kind: .slider, title: "HR", stateKey: "hr", minValue: 40, maxValue: 200, stepValue: 1),
                UiNode(id: "s2", kind: .slider, title: "SpO2", stateKey: "spo2", minValue: 80, maxValue: 100, stepValue: 1),
                UiNode(id: "s3", kind: .slider, title: "Load", stateKey: "load", minValue: 0, maxValue: 10, stepValue: 1),
            ],
            wrapOnCompact: true
        )
        XCTAssertTrue(ResponsiveLayoutResolver.shouldWrapHStack(threeChildren, viewport: vp375))
        XCTAssertFalse(ResponsiveLayoutResolver.shouldWrapHStack(threeChildren, viewport: vp680))
        XCTAssertFalse(ResponsiveLayoutResolver.shouldWrapHStack(threeChildren, viewport: vp1024))

        let wrap375Session = hostView(
            SubstrateRendererView(
                bundle: makeBundle(id: "hs_wrap_375", name: "HStack Wrap 375", ui: threeChildren),
                viewportOverride: vp375,
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 375,
            height: 812
        )
        assertZeroChrome(in: wrap375Session, label: "T1-F07-02 375pt")
        let wrappedFrames = assertFramesInsideSafeAreaAndNonOverlapping(
            collectViews(ofType: UISlider.self, in: wrap375Session.hostView),
            window: wrap375Session.window,
            safeRect: CGRect(x: 0, y: 0, width: 375, height: 812),
            label: "T1-F07-02 wrapped sliders"
        )
        XCTAssertEqual(wrappedFrames.count, 3)
        XCTAssertGreaterThan(wrappedFrames[1].minY, wrappedFrames[0].maxY)
        XCTAssertGreaterThan(wrappedFrames[2].minY, wrappedFrames[1].maxY)
        XCTAssertEqual(wrappedFrames[1].minX, wrappedFrames[0].minX, accuracy: 2.0)
        wrap375Session.teardown()

        for widerVp in [vp680, vp1024] {
            let widerSession = hostView(
                SubstrateRendererView(
                    bundle: makeBundle(id: "hs_wide_\(Int(widerVp.width))", name: "HStack Wide", ui: threeChildren),
                    viewportOverride: widerVp,
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                ),
                width: CGFloat(widerVp.width),
                height: CGFloat(widerVp.height)
            )
            assertZeroChrome(in: widerSession, label: "T1-F07-03 \(Int(widerVp.width))pt")
            let horizFrames = assertFramesInsideSafeAreaAndNonOverlapping(
                collectViews(ofType: UISlider.self, in: widerSession.hostView),
                window: widerSession.window,
                safeRect: CGRect(x: 0, y: 0, width: CGFloat(widerVp.width), height: CGFloat(widerVp.height)),
                label: "T1-F07-03 horizontal sliders"
            )
            XCTAssertEqual(horizFrames.count, 3)
            XCTAssertEqual(horizFrames[0].minY, horizFrames[1].minY, accuracy: 4.0)
            XCTAssertEqual(horizFrames[1].minY, horizFrames[2].minY, accuracy: 4.0)
            XCTAssertGreaterThan(horizFrames[1].minX, horizFrames[0].maxX)
            XCTAssertGreaterThan(horizFrames[2].minX, horizFrames[1].maxX)
            widerSession.teardown()
        }

        // T1-F07-04: wrapOnCompact: false stays horizontal on 402pt
        let twoFixed = UiNode(
            id: "hs_fixed",
            kind: .hStack,
            children: [
                UiNode(id: "fx1", kind: .slider, title: "A", stateKey: "a", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "fx2", kind: .slider, title: "B", stateKey: "b", minValue: 0, maxValue: 10, stepValue: 1),
            ],
            wrapOnCompact: false
        )
        XCTAssertFalse(ResponsiveLayoutResolver.shouldWrapHStack(twoFixed, viewport: vp402))
        let fixed402Session = hostView(
            SubstrateRendererView(
                bundle: makeBundle(id: "hs_fixed_402", name: "HStack Fixed 402", ui: twoFixed),
                viewportOverride: vp402,
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 402,
            height: 874
        )
        let fixedFrames = assertFramesInsideSafeAreaAndNonOverlapping(
            collectViews(ofType: UISlider.self, in: fixed402Session.hostView),
            window: fixed402Session.window,
            safeRect: CGRect(x: 0, y: 0, width: 402, height: 874),
            label: "T1-F07-04 fixed horizontal"
        )
        XCTAssertEqual(fixedFrames.count, 2)
        XCTAssertEqual(fixedFrames[0].minY, fixedFrames[1].minY, accuracy: 4.0)
        XCTAssertGreaterThan(fixedFrames[1].minX, fixedFrames[0].maxX)
        fixed402Session.teardown()

        // T2-F07-04: Exact threshold 389.9 vs 390.0
        XCTAssertTrue(ResponsiveLayoutResolver.shouldWrapHStack(threeChildren, viewport: vp389_9))
        XCTAssertFalse(ResponsiveLayoutResolver.shouldWrapHStack(threeChildren, viewport: vp390_0))

        // T2-F07-01..05 hosted UIHostingController cases
        let hStackCases: [(String, UiNode, ViewportMetrics, Bool)] = [
            ("T2-F07-01 empty", UiNode(id: "hs_0", kind: .hStack, children: [], wrapOnCompact: true), vp375, false),
            ("T2-F07-02 single", UiNode(id: "hs_1", kind: .hStack, children: [UiNode(id: "s1", kind: .text, text: "Single")], wrapOnCompact: true), vp375, false),
            ("T2-F07-02 eight", UiNode(
                id: "hs_8",
                kind: .hStack,
                children: (0..<8).map { UiNode(id: "c_\($0)", kind: .button, title: "Btn \($0)", action: "a\($0)") },
                wrapOnCompact: true
            ), vp375, false),
            ("T2-F07-03 hetero", UiNode(
                id: "hs_het",
                kind: .hStack,
                children: [
                    UiNode(id: "ht_ti", kind: .textInput, title: "Query", stateKey: "q"),
                    UiNode(id: "ht_bt", kind: .button, title: "Go", action: "go"),
                    UiNode(id: "ht_tg", kind: .toggle, title: "On", stateKey: "on"),
                    UiNode(id: "ht_ni", kind: .numberInput, title: "Count", stateKey: "cnt"),
                ],
                wrapOnCompact: true
            ), vp375, true),
            ("T2-F07-05 legacy nil wrap", UiNode(
                id: "hs_leg",
                kind: .hStack,
                children: (0..<4).map { UiNode(id: "lb_\($0)", kind: .button, title: "Wide Action \($0)", action: "w\($0)") },
                wrapOnCompact: nil
            ), vp375, false),
        ]

        for (label, node, vp, hasTextFields) in hStackCases {
            let b = makeBundle(id: "hs_\(label)", name: label, ui: node)
            let session = hostView(
                SubstrateRendererView(
                    bundle: b,
                    viewportOverride: vp,
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                ),
                width: CGFloat(vp.width),
                height: CGFloat(vp.height)
            )
            assertZeroChrome(in: session, label: label, allowTextFields: hasTextFields)
            XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: session.hostView).pngSize, 2048)
            XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: session.hostView).isEmpty)
            if hasTextFields {
                let heteroControls = collectViews(ofType: UITextField.self, in: session.hostView) + collectViews(ofType: UISwitch.self, in: session.hostView)
                let hetFrames = assertFramesInsideSafeAreaAndNonOverlapping(
                    heteroControls,
                    window: session.window,
                    safeRect: CGRect(x: 0, y: 0, width: CGFloat(vp.width), height: CGFloat(vp.height)),
                    label: label
                )
                XCTAssertEqual(hetFrames.count, 3)
            }
            session.teardown()
        }
    }

    func testT1F0802To05AndT2F0802_03_05AllSixTemplatesAndEdgeCases() {
        // T1-F08-02..05 + T2-F08-03 (12 KPI cards across 375, 402, 680, 1366)
        let kpiCards = (0..<12).map { i in
            i % 3 == 0
                ? UiNode(id: "kpi_\(i)", kind: .toggle, title: "KPI \(i)", stateKey: "k_\(i)")
                : UiNode(id: "kpi_\(i)", kind: .metric, title: "KPI \(i)", value: "\(i * 10)", unit: "%")
        }
        let dash12 = makeBundle(
            id: "dash_12",
            name: "12 KPI Dashboard",
            template: .dashboardGrid,
            ui: UiNode(id: "g_12", kind: .grid, children: kpiCards, gridColumns: .default)
        )
        for (w, h) in [(375.0, 812.0), (402.0, 874.0), (680.0, 820.0), (1366.0, 1024.0)] {
            let vp = ViewportMetrics(width: w, height: h)
            let session = hostView(
                SubstrateRendererView(
                    bundle: dash12,
                    viewportOverride: vp,
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                ),
                width: CGFloat(w),
                height: CGFloat(h)
            )
            assertZeroChrome(in: session, label: "dash_12 \(Int(w))")
            XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: session.hostView).pngSize, 4096)
            _ = assertFramesInsideSafeAreaAndNonOverlapping(
                collectViews(ofType: UISwitch.self, in: session.hostView),
                window: session.window,
                safeRect: CGRect(x: 0, y: 0, width: CGFloat(w), height: 4000),
                label: "dash_12 switches \(Int(w))"
            )
            session.teardown()
        }

        // T1-F08-03: master_detail_split on 375 (stacked vertically) vs 1024 (horizontal side-by-side)
        let splitTree = UiNode(
            id: "split_root",
            kind: .vStack,
            children: [
                UiNode(id: "master_search", kind: .searchBar, placeholder: "Devices...", collection: "rows"),
                UiNode(id: "detail_slider", kind: .slider, title: "Threshold", stateKey: "th", minValue: 0, maxValue: 100, stepValue: 1),
                UiNode(id: "detail_chart", kind: .lineChart, title: "Curve", points: [UiChartPoint(label: "T1", value: 36.8)]),
            ]
        )
        let compactSpec = ResponsiveLayoutResolver.resolveTemplateSpec(template: .masterDetailSplit, viewport: ViewportMetrics(width: 375, height: 812))
        XCTAssertNil(ResponsiveLayoutResolver.splitMasterDetailChildren(root: splitTree, spec: compactSpec))

        let tabletSpec = ResponsiveLayoutResolver.resolveTemplateSpec(template: .masterDetailSplit, viewport: ViewportMetrics(width: 1024, height: 1366))
        let splitResult = ResponsiveLayoutResolver.splitMasterDetailChildren(root: splitTree, spec: tabletSpec)
        XCTAssertNotNil(splitResult)
        XCTAssertEqual(splitResult?.master.count, 1)
        XCTAssertEqual(splitResult?.detail.count, 2)

        let splitBundle = makeBundle(id: "t1_f08_03_split", name: "Master Detail Split", template: .masterDetailSplit, ui: splitTree)
        let compactSplitSession = hostView(
            SubstrateRendererView(
                bundle: splitBundle,
                viewportOverride: ViewportMetrics(width: 375, height: 812),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 375,
            height: 812
        )
        assertZeroChrome(in: compactSplitSession, label: "T1-F08-03 375pt", allowTextFields: true)
        let compactSearch = collectViews(ofType: UITextField.self, in: compactSplitSession.hostView).first!
        let compactSlider = collectViews(ofType: UISlider.self, in: compactSplitSession.hostView).first!
        let cSearchRect = compactSearch.convert(compactSearch.bounds, to: compactSplitSession.window)
        let cSliderRect = compactSlider.convert(compactSlider.bounds, to: compactSplitSession.window)
        XCTAssertGreaterThan(cSliderRect.minY, cSearchRect.maxY, "375pt compact split must stack detail below master")
        compactSplitSession.teardown()

        let tabletSplitSession = hostView(
            SubstrateRendererView(
                bundle: splitBundle,
                viewportOverride: ViewportMetrics(width: 1024, height: 1366),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 1024,
            height: 1366
        )
        assertZeroChrome(in: tabletSplitSession, label: "T1-F08-03 1024pt", allowTextFields: true)
        let tSearch = collectViews(ofType: UITextField.self, in: tabletSplitSession.hostView).first!
        let tSlider = collectViews(ofType: UISlider.self, in: tabletSplitSession.hostView).first!
        let tSearchRect = tSearch.convert(tSearch.bounds, to: tabletSplitSession.window)
        let tSliderRect = tSlider.convert(tSlider.bounds, to: tabletSplitSession.window)
        XCTAssertGreaterThan(tSliderRect.minX, tSearchRect.maxX, "1024pt tablet split must place detail pane right of master pane")
        XCTAssertEqual(tSliderRect.minY, tSearchRect.minY, accuracy: 60.0)
        tabletSplitSession.teardown()

        // T2-F08-02: master_detail_split with only 1 child node falls back cleanly without blank split
        let singleChildRoot = UiNode(
            id: "single_root",
            kind: .vStack,
            children: [UiNode(id: "only_one", kind: .card, title: "Solo", children: [UiNode(id: "s_t", kind: .toggle, title: "Solo", stateKey: "solo")])]
        )
        XCTAssertNil(ResponsiveLayoutResolver.splitMasterDetailChildren(root: singleChildRoot, spec: tabletSpec))

        let singleSplitBundle = makeBundle(id: "single_split", name: "Single Split", template: .masterDetailSplit, ui: singleChildRoot)
        let singleSession = hostView(
            SubstrateRendererView(
                bundle: singleSplitBundle,
                viewportOverride: ViewportMetrics(width: 1024, height: 1366),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 1024,
            height: 1366
        )
        assertZeroChrome(in: singleSession, label: "T2-F08-02 single child split")
        XCTAssertEqual(collectViews(ofType: UISwitch.self, in: singleSession.hostView).count, 1)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: singleSession.hostView).pngSize, 4096)
        singleSession.teardown()

        // T1-F08-04, T1-F08-05, T2-F08-05: focus_stage (with 720pt tablet readability), tracker_log, feed_journal, hardware_console
        let templateBundles: [(AppLayoutTemplate, MicroAppBundle, ViewportMetrics, Bool)] = [
            (
                .focusStage,
                makeBundle(
                    id: "tpl_focus",
                    name: "Focus Pacer",
                    template: .focusStage,
                    ui: UiNode(id: "fs_v", kind: .vStack, children: [
                        UiNode(id: "tm_f", kind: .timer, title: "25m Focus", durationSeconds: 1500),
                        UiNode(id: "sl_f", kind: .slider, title: "Pace", stateKey: "pace", minValue: 1, maxValue: 10, stepValue: 1),
                    ])
                ),
                ViewportMetrics(width: 1024, height: 1366),
                false
            ),
            (
                .trackerLog,
                makeBundle(
                    id: "tpl_tracker",
                    name: "Tracker Log",
                    template: .trackerLog,
                    ui: UiNode(id: "fm_t", kind: .form, title: "Log", action: "add", children: [
                        UiNode(id: "sl_t", kind: .slider, title: "Score", stateKey: "s", minValue: 1, maxValue: 10, stepValue: 1),
                    ])
                ),
                ViewportMetrics(width: 375, height: 812),
                false
            ),
            (
                .feedJournal,
                makeBundle(
                    id: "tpl_feed",
                    name: "Feed Journal",
                    template: .feedJournal,
                    ui: UiNode(id: "v_f", kind: .vStack, children: [
                        UiNode(id: "sb_f", kind: .searchBar, placeholder: "Filter...", collection: "entries"),
                        UiNode(id: "ls_f", kind: .list, title: "Entries", collection: "entries"),
                    ])
                ),
                ViewportMetrics(width: 680, height: 820),
                true
            ),
            (
                .hardwareConsole,
                makeBundle(
                    id: "tpl_hw_empty",
                    name: "Hardware Console",
                    template: .hardwareConsole,
                    ui: UiNode(id: "g_hw", kind: .grid, children: [
                        UiNode(id: "tbl_hw", kind: .table, title: "Frames", collection: "frames", columns: ["TS", "HEX"]),
                        UiNode(id: "lc_hw", kind: .lineChart, title: "RSSI", collection: "frames", xField: "ts", yField: "rssi"),
                    ], gridColumns: .default),
                    renderedState: RenderedAppState(appId: "tpl_hw_empty", version: 1, layoutTemplate: .hardwareConsole, collections: ["frames": []])
                ),
                ViewportMetrics(width: 375, height: 812),
                false
            ),
        ]

        for (tpl, b, vp, hasTextFields) in templateBundles {
            let s = hostView(
                SubstrateRendererView(
                    bundle: b,
                    viewportOverride: vp,
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                ),
                width: CGFloat(vp.width),
                height: CGFloat(vp.height)
            )
            assertZeroChrome(in: s, label: "Template \(tpl.wireName)", allowTextFields: hasTextFields)
            XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: s.hostView).isEmpty)
            XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s.hostView).pngSize, 4096)
            if tpl == .focusStage {
                let focusSliders = collectViews(ofType: UISlider.self, in: s.hostView)
                let sliderFrames = assertFramesInsideSafeAreaAndNonOverlapping(
                    focusSliders,
                    window: s.window,
                    safeRect: CGRect(x: 0, y: 0, width: CGFloat(vp.width), height: CGFloat(vp.height)),
                    label: "FocusStage 1024"
                )
                XCTAssertLessThanOrEqual(sliderFrames[0].width, 720.0, "FocusStage readable container must stay <= 720pt on tablet")
                XCTAssertGreaterThanOrEqual(sliderFrames[0].minX, 130.0, "FocusStage readable container must be centered on 1024pt")
            }
            s.teardown()
        }
    }

    func testT1F0903All25WidgetsRenderInsideGridContainerWithoutFallbackError() {
        let all25Bundle = makeBundle(
            id: "all_25_grid",
            name: "All 25 Widgets Inside Grid",
            template: .dashboardGrid,
            ui: UiNode(
                id: "root_25_grid",
                kind: .grid,
                spacing: 10,
                children: [
                    UiNode(id: "w_vs", kind: .vStack, children: [UiNode(id: "w_tx", kind: .text, text: "Text leaf")]),
                    UiNode(id: "w_hs", kind: .hStack, children: [
                        UiNode(id: "w_mt", kind: .metric, title: "Metric", value: "10", unit: "pts"),
                        UiNode(id: "w_pb", kind: .progressBar, title: "Goal", value: "0.5", goal: 100),
                    ], wrapOnCompact: true),
                    UiNode(id: "w_cd", kind: .card, title: "Card", children: [UiNode(id: "w_md", kind: .markdown, text: "**Markdown**")]),
                    UiNode(id: "w_tg", kind: .tabGroup, tabs: [
                        TabItem(id: "t1", title: "Tab 1", content: UiNode(id: "w_lc", kind: .lineChart, title: "Line", points: [UiChartPoint(label: "A", value: 3)])),
                    ], activeTabId: "t1"),
                    UiNode(id: "w_bc", kind: .barChart, title: "Bar", points: [UiChartPoint(label: "B", value: 5)]),
                    UiNode(id: "w_ls", kind: .list, title: "List", items: [UiListItem(title: "Row 1")]),
                    UiNode(id: "w_tb", kind: .table, title: "Table", columns: ["K", "V"], rows: [["1", "2"]]),
                    UiNode(id: "w_cl", kind: .checklist, title: "Checklist", items: [UiListItem(title: "Step 1")]),
                    UiNode(id: "w_fm", kind: .form, title: "Form", action: "save", children: [
                        UiNode(id: "w_ti", kind: .textInput, title: "Note", stateKey: "note"),
                        UiNode(id: "w_to", kind: .toggle, title: "Flag", stateKey: "flag"),
                        UiNode(id: "w_bt", kind: .button, title: "Submit", action: "save"),
                        UiNode(id: "w_sl", kind: .slider, title: "Level", stateKey: "lvl", minValue: 1, maxValue: 10, stepValue: 1),
                        UiNode(id: "w_ni", kind: .numberInput, title: "Dose", stateKey: "dose", minValue: 0, maxValue: 500, stepValue: 10),
                        UiNode(id: "w_sc", kind: .segmentedControl, title: "Mode", stateKey: "mode", options: ["A", "B"], selected: "A"),
                        UiNode(id: "w_dp", kind: .datePicker, title: "Date", stateKey: "dt", includeTime: true),
                    ]),
                    UiNode(id: "w_tm", kind: .timer, title: "Timer", durationSeconds: 60),
                    UiNode(id: "w_vp", kind: .voicePromptButton, title: "Voice", prompt: "Edit"),
                    UiNode(id: "w_sb", kind: .searchBar, placeholder: "Search...", collection: "items"),
                    UiNode(id: "w_chips", kind: .suggestionChips, title: "Chips", action: "save", options: ["Next"]),
                    UiNode(id: "w_kb", kind: .kanbanBoard, title: "Kanban", collection: "items", columns: ["To Do", "Done"]),
                    UiNode(id: "w_fc", kind: .flashcardDeck, title: "Deck", collection: "cards", action: "save"),
                ],
                gridColumns: ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4),
                spans: [
                    .fixed(1), .fixed(1), .fixed(1), .fixed(1),
                    .fixed(1), .fixed(1), .fixed(1), .fixed(1),
                    ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 2),
                    .fixed(1), .fixed(1), .fixed(1),
                    .fixed(1), .fixed(1), .fixed(1),
                ]
            )
        )
        XCTAssertEqual(all25Bundle.ui.distinctKinds(), Set(UiNodeKind.allCases))

        let session = hostView(
            SubstrateRendererView(
                bundle: all25Bundle,
                viewportOverride: ViewportMetrics(width: 402, height: 874),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 402,
            height: 874
        )
        defer { session.teardown() }
        assertZeroChrome(in: session, label: "T1-F09-03 25 widgets", allowTextFields: true)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: session.hostView).pngSize, 4096)

        let textFields = collectViews(ofType: UITextField.self, in: session.hostView)
        let switches = collectViews(ofType: UISwitch.self, in: session.hostView)
        let sliders = collectViews(ofType: UISlider.self, in: session.hostView)
        let segmented = collectViews(ofType: UISegmentedControl.self, in: session.hostView)
        let datePickers = collectViews(ofType: UIDatePicker.self, in: session.hostView)
        XCTAssertGreaterThanOrEqual(textFields.count, 3)
        XCTAssertGreaterThanOrEqual(switches.count, 1)
        XCTAssertGreaterThanOrEqual(sliders.count, 1)
        XCTAssertGreaterThanOrEqual(segmented.count, 1)
        XCTAssertGreaterThanOrEqual(datePickers.count, 1)
        _ = assertFramesInsideSafeAreaAndNonOverlapping(
            textFields + switches + sliders + segmented + datePickers,
            window: session.window,
            safeRect: CGRect(x: 0, y: 0, width: 402, height: 4000),
            label: "T1-F09-03 all 25 widgets UIKit controls"
        )
    }

    // MARK: - Tier 3: Cross-Feature Combinations (`T3-01..07`, `T3-09..13`)

    func testT301AndT302AndT306OrbSwitchAppMorphUndoAndLiveDispatch() throws {
        // T3-01: EdgeTucked -> Active -> RingOpen -> Switch App (hosted sheet) -> 3-col Foldable Grid (680pt)
        let env = try makeSandboxClient(label: "t3-01-02-06")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        let foldableVp = ViewportMetrics(width: 680, height: 820, safeArea: SafeAreaInsets(top: 24, bottom: 20))
        let orb = FloatingPhiOrbController(viewport: foldableVp, initialEdge: .trailing, enableAutomaticIdleTimers: false)
        orb.triggerIdleTuck()
        XCTAssertEqual(orb.activityState, .edgeTucked)
        orb.wake()
        XCTAssertEqual(orb.activityState, .active)
        orb.openRing()
        XCTAssertEqual(orb.activityState, .ringOpen)
        orb.selectAction(.switchApp)
        XCTAssertEqual(orb.activityState, .active)

        let switchSheetSession = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orb, initialSheet: .switchApp),
            width: 680,
            height: 820,
            safeArea: UIEdgeInsets(top: 24, left: 0, bottom: 20, right: 0),
            settleSeconds: 0.12
        )
        assertZeroChrome(in: switchSheetSession, label: "T3-01 Switch App sheet", allowTextFields: true)
        XCTAssertTrue(
            collectViews(ofType: UITextField.self, in: switchSheetSession.hostView).isEmpty,
            "Root canvas beneath Switch App sheet must have zero docked UITextField composer chrome"
        )
        let switcherFields = collectViews(ofType: UITextField.self, in: switchSheetSession.window)
        XCTAssertEqual(switcherFields.count, 1, "Expected exactly 1 studio search UITextField inside Switch App sheet")
        XCTAssertTrue(
            (switcherFields.first?.placeholder ?? "").localizedCaseInsensitiveContains("search"),
            "Switch App sheet UITextField must be the studio search bar, got '\(switcherFields.first?.placeholder ?? "")'"
        )
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: switchSheetSession.hostView).pngSize, 4096)
        switchSheetSession.teardown()

        let dashGridNode = UiNode(
            id: "g_fold",
            kind: .grid,
            children: [
                UiNode(id: "fm1", kind: .slider, title: "A", stateKey: "a", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "fm2", kind: .slider, title: "B", stateKey: "b", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "fm3", kind: .slider, title: "C", stateKey: "c", minValue: 0, maxValue: 10, stepValue: 1),
            ],
            gridColumns: .default
        )
        XCTAssertEqual(ResponsiveLayoutResolver.resolveGridColumns(for: dashGridNode, viewport: foldableVp), 3)
        let foldGridSession = hostView(
            SubstrateRendererView(
                bundle: makeBundle(id: "t3_01_fold", name: "Foldable 3-col", template: .dashboardGrid, ui: dashGridNode),
                viewportOverride: foldableVp,
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 680,
            height: 820
        )
        let foldFrames = assertFramesInsideSafeAreaAndNonOverlapping(
            collectViews(ofType: UISlider.self, in: foldGridSession.hostView),
            window: foldGridSession.window,
            safeRect: CGRect(x: 0, y: 0, width: 680, height: 820),
            label: "T3-01 3-col grid"
        )
        XCTAssertEqual(foldFrames.count, 3)
        XCTAssertEqual(foldFrames[0].minY, foldFrames[1].minY, accuracy: 4.0)
        XCTAssertEqual(foldFrames[1].minY, foldFrames[2].minY, accuracy: 4.0)
        XCTAssertGreaterThan(foldFrames[1].minX, foldFrames[0].maxX)
        XCTAssertGreaterThan(foldFrames[2].minX, foldFrames[1].maxX)
        foldGridSession.teardown()

        // T3-02: Morph/Type v1->v2 -> Undo mutates & restores ui, accentHex, template, records, and rendered pixels
        let v1Built = try env.client.voiceCommand(transcript: "Become an encrypted expense log", activeAppId: nil)
        let expenseBundle = try XCTUnwrap(v1Built.bundle)
        XCTAssertEqual(expenseBundle.layoutTemplate, .dashboardGrid)
        XCTAssertFalse(expenseBundle.ui.distinctKinds().contains(.checklist))
        _ = try env.client.dispatchAction(
            appId: expenseBundle.appId,
            actionId: "append_entry",
            inputs: ["date": "2026-12-05", "merchant": "Market", "category": "Food", "amount": 24.5]
        )
        coordinator.apps = [expenseBundle]
        coordinator.selectApp(expenseBundle)
        let t302Vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let t302Session = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: FloatingPhiOrbController(viewport: t302Vp, enableAutomaticIdleTimers: false)),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        let snapV1 = renderSrgbRgbaSnapshot(of: t302Session.hostView)

        let v2Built = try env.client.voiceCommand(transcript: "Add a checklist and switch the theme to dark violet", activeAppId: expenseBundle.appId)
        let v2Bundle = try XCTUnwrap(v2Built.bundle)
        XCTAssertEqual(v2Bundle.version, 2)
        XCTAssertNotEqual(v2Bundle.ui, expenseBundle.ui)
        XCTAssertTrue(v2Bundle.ui.distinctKinds().contains(.checklist), "v2 morph must add Checklist node")
        XCTAssertEqual(v2Bundle.accentHex, "#7C3AED")
        XCTAssertNotEqual(v2Bundle.accentHex, expenseBundle.accentHex)
        XCTAssertEqual(v2Bundle.layoutTemplate, .dashboardGrid)

        coordinator.apps = [v2Bundle]
        coordinator.selectApp(v2Bundle)
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        let snapV2 = renderSrgbRgbaSnapshot(of: t302Session.hostView)
        XCTAssertNotEqual(snapV2.bytes, snapV1.bytes, "v2 morph must visually update hosted RootView")

        let rolled = try env.client.rollbackMicroApp(appId: expenseBundle.appId)
        XCTAssertEqual(rolled.version, 1)
        XCTAssertEqual(rolled.ui, expenseBundle.ui)
        XCTAssertEqual(rolled.accentHex, expenseBundle.accentHex)
        XCTAssertEqual(rolled.layoutTemplate, .dashboardGrid)
        XCTAssertEqual(rolled.renderedState?.recordCounts["expenses"], 1)

        coordinator.apps = [rolled]
        coordinator.selectApp(rolled)
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        let snapRolled = renderSrgbRgbaSnapshot(of: t302Session.hostView)
        XCTAssertNotEqual(snapRolled.bytes, snapV2.bytes, "Undo rollback must visually revert v2 edits")
        t302Session.teardown()

        // T3-06: Grid + TabGroup + LineChart/BarChart + live dispatchAction
        let t306Expect = expectation(description: "T3-06 live dispatch updates RenderedAppState")
        coordinator.refreshFromCore()
        coordinator.selectApp(rolled)
        coordinator.handleWidgetAction(
            actionId: "append_entry",
            inputs: ["date": "2026-12-06", "merchant": "Bakery", "category": "Food", "amount": 12.0]
        )
        Task { @MainActor in
            for _ in 0..<400 {
                if coordinator.activeRenderedState?.recordCounts["expenses"] == 2 {
                    t306Expect.fulfill()
                    return
                }
                try? await Task.sleep(for: .milliseconds(25))
            }
        }
        wait(for: [t306Expect], timeout: 12.0)
    }

    func testT303ToT305PrivacyHardwareNestedHStackAndCutoutDrag() throws {
        let env = try makeSandboxClient(label: "t3-03-05")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )

        // T3-03: Privacy & Peripherals hosted sheet + hardware_console 1-col (375pt) vs 4-col (1024pt)
        coordinator.refreshPeripheralAudit()
        XCTAssertEqual(coordinator.ledger.cloudBytesSent, 0)
        let t303PrivacySession = hostView(
            PrivacyLedgerView(
                ledger: coordinator.ledger,
                airGapHardLock: .constant(true),
                sovereignLanPairingEnabled: .constant(false),
                peripheralInterfacesCount: coordinator.peripheralInterfacesCount,
                peripheralAuditSummary: coordinator.peripheralAuditSummary,
                onRefresh: {},
                onPrivacyModeChanged: { _ in },
                onClose: {}
            ),
            width: 402,
            height: 760
        )
        assertZeroChrome(in: t303PrivacySession, label: "T3-03 PrivacyLedgerView")
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: t303PrivacySession.hostView).pngSize, 4096)
        t303PrivacySession.teardown()

        let hwGridNode = UiNode(
            id: "hc",
            kind: .grid,
            children: (0..<4).map { i in
                UiNode(id: "hw_s_\(i)", kind: .slider, title: "Ch \(i)", stateKey: "ch_\(i)", minValue: 0, maxValue: 100, stepValue: 1)
            },
            gridColumns: .default
        )
        for (hwW, hwH, expCols) in [(375.0, 812.0, 1), (1024.0, 1366.0, 4)] {
            let hwVp = ViewportMetrics(width: hwW, height: hwH)
            XCTAssertEqual(ResponsiveLayoutResolver.resolveGridColumns(for: hwGridNode, viewport: hwVp), expCols)
            let hwSession = hostView(
                SubstrateRendererView(
                    bundle: makeBundle(id: "t3_03_hw_\(Int(hwW))", name: "HW Console", template: .hardwareConsole, ui: hwGridNode),
                    viewportOverride: hwVp,
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                ),
                width: CGFloat(hwW),
                height: CGFloat(hwH)
            )
            let hwFrames = assertFramesInsideSafeAreaAndNonOverlapping(
                collectViews(ofType: UISlider.self, in: hwSession.hostView),
                window: hwSession.window,
                safeRect: CGRect(x: 0, y: 0, width: CGFloat(hwW), height: CGFloat(hwH)),
                label: "T3-03 hw \(Int(hwW))"
            )
            XCTAssertEqual(hwFrames.count, 4)
            if expCols == 1 {
                XCTAssertGreaterThan(hwFrames[1].minY, hwFrames[0].maxY)
                XCTAssertGreaterThan(hwFrames[2].minY, hwFrames[1].maxY)
                XCTAssertGreaterThan(hwFrames[3].minY, hwFrames[2].maxY)
            } else {
                XCTAssertEqual(hwFrames[0].minY, hwFrames[3].minY, accuracy: 4.0)
                XCTAssertGreaterThan(hwFrames[3].minX, hwFrames[2].maxX)
            }
            hwSession.teardown()
        }

        // T3-04: Adaptive HStack nested inside Grid on 375pt wraps vertically
        let nestedHs = UiNode(
            id: "nested_hs",
            kind: .hStack,
            children: [
                UiNode(id: "nb1", kind: .slider, title: "A", stateKey: "na", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "nb2", kind: .slider, title: "B", stateKey: "nb", minValue: 0, maxValue: 10, stepValue: 1),
                UiNode(id: "nb3", kind: .slider, title: "C", stateKey: "nc", minValue: 0, maxValue: 10, stepValue: 1),
            ],
            wrapOnCompact: true
        )
        let nestedContainer = makeBundle(
            id: "t3_04_app",
            name: "HStack in Grid",
            ui: UiNode(
                id: "outer_g",
                kind: .grid,
                children: [UiNode(id: "card_in_g", kind: .card, title: "Controls", children: [nestedHs])],
                gridColumns: .default
            )
        )
        let vp375 = ViewportMetrics(width: 375, height: 812)
        XCTAssertEqual(ResponsiveLayoutResolver.resolveGridColumns(for: nestedContainer.ui, viewport: vp375), 1)
        XCTAssertTrue(ResponsiveLayoutResolver.shouldWrapHStack(nestedHs, viewport: vp375))
        let s304 = hostView(
            SubstrateRendererView(
                bundle: nestedContainer,
                viewportOverride: vp375,
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 375,
            height: 812
        )
        assertZeroChrome(in: s304, label: "T3-04")
        let s304Frames = assertFramesInsideSafeAreaAndNonOverlapping(
            collectViews(ofType: UISlider.self, in: s304.hostView),
            window: s304.window,
            safeRect: CGRect(x: 0, y: 0, width: 375, height: 812),
            label: "T3-04 nested wrapped HStack"
        )
        XCTAssertEqual(s304Frames.count, 3)
        XCTAssertGreaterThan(s304Frames[1].minY, s304Frames[0].maxY)
        XCTAssertGreaterThan(s304Frames[2].minY, s304Frames[1].maxY)
        s304.teardown()

        // T3-05: Cutout drag Dynamic Island (top=59) -> Gesture bar (bottom=34) + Radial arc clamping on 402x874
        let vp402 = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let orb305 = FloatingPhiOrbController(viewport: vp402, enableAutomaticIdleTimers: false)
        orb305.endDrag(at: CGPoint(x: 395, y: 12))
        XCTAssertEqual(orb305.position.edge, .trailing)
        orb305.openRing()
        assertOrbAndRingInsideSafeBounds(controller: orb305, viewport: vp402, label: "T3-05 top-trailing")
        orb305.beginDrag()
        orb305.endDrag(at: CGPoint(x: 15, y: 865))
        XCTAssertEqual(orb305.position.edge, .leading)
        orb305.openRing()
        assertOrbAndRingInsideSafeBounds(controller: orb305, viewport: vp402, label: "T3-05 bottom-leading")
    }

    func testT307AndT309AndT310MasterDetailMorphWakeAndModelsSheet() throws {
        let env = try makeSandboxClient(label: "t3-07-10")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        let vp402 = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))

        // T3-07: MasterDetailSplit + SearchBar + List across 375pt (stacked) and 1366pt (side-by-side)
        let splitSearchBundle = makeBundle(
            id: "t3_07_split",
            name: "Search Split",
            template: .masterDetailSplit,
            ui: UiNode(
                id: "split_v",
                kind: .vStack,
                children: [
                    UiNode(id: "sb_s", kind: .searchBar, placeholder: "Filter...", collection: "rows"),
                    UiNode(id: "ls_s", kind: .list, title: "Matches", items: [
                        UiListItem(title: "Alpha"),
                        UiListItem(title: "Beta"),
                    ]),
                    UiNode(id: "det_s", kind: .card, title: "Inspector", children: [
                        UiNode(id: "dt_sl", kind: .slider, title: "Gain", stateKey: "gain", minValue: 0, maxValue: 10, stepValue: 1),
                    ]),
                ]
            )
        )
        for (w, h) in [(375.0, 812.0), (1366.0, 1024.0)] {
            let s = hostView(
                SubstrateRendererView(
                    bundle: splitSearchBundle,
                    viewportOverride: ViewportMetrics(width: w, height: h),
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                ),
                width: CGFloat(w),
                height: CGFloat(h)
            )
            assertZeroChrome(in: s, label: "T3-07 \(Int(w))", allowTextFields: true)
            let searchRect = collectViews(ofType: UITextField.self, in: s.hostView).first!.convert(
                collectViews(ofType: UITextField.self, in: s.hostView).first!.bounds,
                to: s.window
            )
            let sliderRect = collectViews(ofType: UISlider.self, in: s.hostView).first!.convert(
                collectViews(ofType: UISlider.self, in: s.hostView).first!.bounds,
                to: s.window
            )
            if w < 600 {
                XCTAssertGreaterThan(sliderRect.minY, searchRect.maxY, "375pt split must stack detail below master")
            } else {
                XCTAssertGreaterThan(sliderRect.minX, searchRect.maxX, "1366pt split must render detail to the right of master")
            }
            XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s.hostView).pngSize, 4096)
            s.teardown()
        }

        // T3-09: EdgeTucked -> dynamic accent_hex morph wake (#8B5CF6) with hosted pixel diff
        let orb309 = FloatingPhiOrbController(viewport: vp402, enableAutomaticIdleTimers: false)
        orb309.triggerIdleTuck()
        XCTAssertEqual(orb309.activityState, .edgeTucked)
        let morphedViolet = makeBundle(
            id: "t3_09_violet",
            name: "Violet Morph",
            template: .focusStage,
            accentHex: "#8B5CF6",
            ui: UiNode(id: "tv", kind: .button, title: "Morphed CTA", action: "act")
        )
        let s309 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orb309),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        let tuckedSnap = renderSrgbRgbaSnapshot(of: s309.hostView)
        coordinator.apps.append(morphedViolet)
        coordinator.selectApp(morphedViolet)
        orb309.wake()
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        XCTAssertEqual(orb309.activityState, .active)
        XCTAssertEqual(coordinator.dynamicAccentHex, "#8B5CF6")
        let wokenSnap = renderSrgbRgbaSnapshot(of: s309.hostView)
        XCTAssertNotEqual(tuckedSnap.bytes, wokenSnap.bytes, "Waking from edgeTucked and applying #8B5CF6 must update pixels")
        s309.teardown()

        // T3-10: Live ModelManagerView presentation & dismissal over FocusStage + Timer preserves FocusStage layout
        let focusBundle = makeBundle(
            id: "t3_10_focus",
            name: "Tactile Focus Pacer",
            template: .focusStage,
            ui: UiNode(id: "tm_310", kind: .timer, title: "4-7-8 Pacer", durationSeconds: 180)
        )
        coordinator.apps.append(focusBundle)
        coordinator.selectApp(focusBundle)
        let orb310 = FloatingPhiOrbController(viewport: vp402, enableAutomaticIdleTimers: false)
        let s310 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orb310),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        XCTAssertEqual(AppLayoutTemplate.focusStage.resolveSpec(for: .flagship).maxContentWidth, 720.0)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: s310.hostView).isEmpty)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s310.hostView).pngSize, 4096)

        var didInvokeClose = false
        var didCompleteDismiss = false
        let modelsVC = UIHostingController(
            rootView: ModelManagerView(
                installer: coordinator.modelInstaller,
                airGapHardLock: coordinator.airGapHardLock,
                onReloadModels: { coordinator.loadLocalModels() },
                onClose: {
                    didInvokeClose = true
                    s310.container.dismiss(animated: false) {
                        didCompleteDismiss = true
                    }
                }
            )
        )
        var didCompletePresent = false
        s310.container.present(modelsVC, animated: false) {
            didCompletePresent = true
        }
        pumpRunLoopUntil(timeout: 3.0) {
            didCompletePresent && s310.container.presentedViewController === modelsVC && !modelsVC.isBeingPresented
        }
        XCTAssertNotNil(s310.container.presentedViewController, "Models sheet must present over FocusStage")
        XCTAssertEqual(coordinator.modelInstaller.states.count, 3)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: modelsVC.view).isEmpty)
        XCTAssertTrue(collectViews(ofType: UITabBar.self, in: modelsVC.view).isEmpty)
        XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: modelsVC.view).isEmpty)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: modelsVC.view).pngSize, 4096)

        modelsVC.rootView.onClose?()
        pumpRunLoopUntil(timeout: 3.0) {
            didCompleteDismiss && s310.container.presentedViewController == nil
        }
        if s310.container.presentedViewController != nil {
            s310.container.dismiss(animated: false)
            pumpRunLoopUntil(timeout: 3.0) {
                s310.container.presentedViewController == nil
            }
        }
        XCTAssertTrue(didInvokeClose)
        XCTAssertNil(s310.container.presentedViewController, "Models sheet must dismiss cleanly")
        XCTAssertEqual(coordinator.activeApp?.appId, focusBundle.appId)
        XCTAssertEqual(coordinator.activeApp?.effectiveLayoutTemplate, .focusStage)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: s310.hostView).isEmpty)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s310.hostView).pngSize, 4096)
        s310.teardown()

        // Also verify initialSheet: .models on SelfwareSubstrateRootView directly
        let s310Sheet = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orb310, initialSheet: .models),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0),
            settleSeconds: 0.12
        )
        assertZeroChrome(in: s310Sheet, label: "T3-10 initialSheet models")
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s310Sheet.hostView).pngSize, 4096)
        s310Sheet.teardown()
    }

    func testT311Depth12BoundaryTreeStress() {
        // T3-11: Boundary tree stress (depth=12, nodes=256) rendered cleanly without stack overflow
        let vp402 = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let innerNode = UiNode(id: "leaf_check", kind: .checklist, title: "Checks", items: [UiListItem(title: "Item 0")])
        var extraLeafs: [UiNode] = [innerNode, UiNode(id: "st_toggle", kind: .toggle, title: "Stress Toggle", stateKey: "st_tg")]
        for i in 0..<243 {
            extraLeafs.append(UiNode(id: "st_txt_\(i)", kind: .text, text: "ok"))
        }
        var chain: UiNode = UiNode(id: "d11_grid", kind: .grid, children: extraLeafs, gridColumns: .default)
        for depth in (1...10).reversed() {
            if depth % 2 == 0 {
                chain = UiNode(id: "d\(depth)_card", kind: .card, title: "L\(depth)", children: [chain])
            } else {
                chain = UiNode(id: "d\(depth)_grid", kind: .grid, children: [chain], gridColumns: .fixed(1))
            }
        }
        XCTAssertEqual(chain.totalNodeCount(), 256)
        let stressBundle = makeBundle(id: "stress_256", name: "Depth 12 Stress", template: .dashboardGrid, ui: chain)
        let stressSession = hostView(
            SubstrateRendererView(
                bundle: stressBundle,
                viewportOverride: vp402,
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 402,
            height: 874
        )
        assertZeroChrome(in: stressSession, label: "T3-11 stress")
        XCTAssertFalse(collectViews(ofType: UISwitch.self, in: stressSession.hostView).isEmpty, "Depth-12 leaf UISwitch must materialize")
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: stressSession.hostView).pngSize, 4096)
        stressSession.teardown()
    }

    func testT312AndT313LongTrackerScrollKeyboardInsetAndParityVectors() throws {
        let env = try makeSandboxClient(label: "t3-12-13")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        let vp402 = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let orb312 = FloatingPhiOrbController(viewport: vp402, enableAutomaticIdleTimers: false)

        // T3-12: Long TrackerLog scroll to bottom + TextInput clearance + simulated keyboard inset orb clamping
        let longFormChildren = (0..<12).map { i in
            UiNode(id: "f_ti_\(i)", kind: .textInput, title: "Field \(i)", stateKey: "f_\(i)")
        } + [UiNode(id: "f_submit", kind: .button, title: "Save Tracker", action: "save")]
        let longTracker = makeBundle(
            id: "long_tracker",
            name: "Long TrackerLog",
            template: .trackerLog,
            ui: UiNode(id: "long_form", kind: .form, title: "Entries", action: "save", children: longFormChildren)
        )
        coordinator.apps.append(longTracker)
        coordinator.selectApp(longTracker)
        let s312 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orb312),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        let s312Scroll = try XCTUnwrap(collectViews(ofType: UIScrollView.self, in: s312.hostView).first)
        s312Scroll.layoutIfNeeded()
        XCTAssertGreaterThan(s312Scroll.contentSize.height, 700.0, "12-field TrackerLog must exceed viewport height")
        let maxOffsetY = max(0, s312Scroll.contentSize.height - s312Scroll.bounds.height + s312Scroll.adjustedContentInset.bottom)
        s312Scroll.setContentOffset(CGPoint(x: 0, y: maxOffsetY), animated: false)
        s312.hostView.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))

        let s312Fields = collectViews(ofType: UITextField.self, in: s312.hostView)
        XCTAssertEqual(s312Fields.count, 12)
        if let bottomField = s312Fields.max(by: { $0.convert($0.bounds, to: s312.window).maxY < $1.convert($1.bounds, to: s312.window).maxY }) {
            let bottomRect = bottomField.convert(bottomField.bounds, to: s312.window)
            XCTAssertGreaterThanOrEqual(bottomRect.minY, 59.0 - 1.0)
            XCTAssertLessThanOrEqual(bottomRect.maxY, 874.0 - 34.0 + 1.0)
        }
        assertOrbAndRingInsideSafeBounds(controller: orb312, viewport: vp402, label: "T3-12")

        // Simulate keyboard/IME bottom inset (336pt) and verify orb & ring clamp strictly above keyboard
        s312.container.additionalSafeAreaInsets = UIEdgeInsets(top: 59, left: 0, bottom: 336, right: 0)
        s312.container.view.setNeedsLayout()
        s312.container.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        XCTAssertGreaterThanOrEqual(orb312.viewport.safeArea.bottom, 336.0)
        orb312.endDrag(at: CGPoint(x: 390, y: 800))
        orb312.openRing()
        let kbdVp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 336))
        assertOrbAndRingInsideSafeBounds(controller: orb312, viewport: kbdVp, label: "T3-12 keyboard-inset")
        s312.teardown()

        // T3-13: Simulator parity check of canonical reference vectors
        let refCols = ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4)
        let refSpan = ResponsiveSpan(compact: 2, flagship: 2, foldable: 2, tablet: 4)
        for (w, cls, c, sp) in [(375.0, ViewportClass.compact, 1, 1), (402.0, .flagship, 2, 2), (680.0, .foldable, 3, 2), (1024.0, .tablet, 4, 4)] {
            let vp = ViewportMetrics(width: w, height: 900)
            XCTAssertEqual(vp.viewportClass, cls)
            let resolvedC = resolveGridColumns(columns: refCols, minItemWidth: nil, spacing: 12, viewport: vp, horizontalPadding: 0)
            XCTAssertEqual(resolvedC, c)
            XCTAssertEqual(resolveNodeSpan(span: refSpan, viewportClass: cls, resolvedColumns: resolvedC), sp)
        }
    }

    // MARK: - Tier 4: Real-World Micro-App Scenarios & Less-Phi Light/Dark Traits (`T4-01..06`)

    func testT401CompactMigraineTrackerLight375pt() throws {
        let env = try makeSandboxClient(label: "t4-01")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )

        // T4-01: Compact 375pt — Private Migraine & Barometric Tracker (tracker_log)
        let t401Res = try env.client.voiceCommand(transcript: "Become a private migraine tracker", activeAppId: nil)
        let t401Bundle = try XCTUnwrap(t401Res.bundle)
        XCTAssertEqual(t401Bundle.layoutTemplate, .trackerLog)
        let t401Dispatch = try env.client.dispatchAction(
            appId: t401Bundle.appId,
            actionId: "append_entry",
            inputs: ["date": "2026-12-05", "severity": 7, "trigger": "barometric drop", "aura": "Visual", "med_relief": true]
        )
        XCTAssertTrue(t401Dispatch.ok)
        let t401Vp = ViewportMetrics(width: 375, height: 812, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        coordinator.apps = [t401Bundle]
        coordinator.selectApp(t401Bundle)
        let s401 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: FloatingPhiOrbController(viewport: t401Vp, enableAutomaticIdleTimers: false)),
            width: 375,
            height: 812,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0),
            interfaceStyle: .light
        )
        assertZeroChrome(in: s401, label: "T4-01 light 375pt", allowTextFields: true)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: s401.hostView).isEmpty)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s401.hostView).pngSize, 4096)
        let t401Controls = collectViews(ofType: UITextField.self, in: s401.hostView) + collectViews(ofType: UISlider.self, in: s401.hostView) + collectViews(ofType: UISwitch.self, in: s401.hostView)
        _ = assertFramesInsideSafeAreaAndNonOverlapping(
            t401Controls,
            window: s401.window,
            safeRect: CGRect(x: 0, y: 59, width: 375, height: 2000),
            label: "T4-01 controls"
        )
        s401.teardown()
    }

    func testT402FlagshipBleRecoveryCoachAndHabitRollback() throws {
        let env = try makeSandboxClient(label: "t4-02")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )

        // T4-02: Flagship 402pt — BLE 0x2A37 + 0x2A19 + BLE allowlist + PercentOfGoal + v1->v2->Undo + 2-col Grid
        let hrJson = try env.client.decodeBleCharacteristic(uuid: "0x2A37", payloadHex: "064A")
        let hrObj = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(hrJson.data(using: .utf8))) as? [String: Any])
        XCTAssertEqual((hrObj["decoded"] as? [String: Any])?["bpm"] as? Int, 74)

        let battJson = try env.client.decodeBleCharacteristic(uuid: "0x2A19", payloadHex: "58")
        let battObj = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(battJson.data(using: .utf8))) as? [String: Any])
        XCTAssertEqual((battObj["decoded"] as? [String: Any])?["battery_percent"] as? Int, 88)

        let bleGrant = #"{"app_id":"ble_hr_recovery_coach","interface":"ble_gatt","scope":{"kind":"foreground_session"},"granted_at_ms":1000,"allowed_ble_services":["180D"],"user_confirmed":true}"#
        _ = try env.client.authorizePeripheralGrant(json: bleGrant)
        let bleAllowCmd = #"{"cmd":"ble_read_characteristic","device_id":"hrm_1","service_uuid":"180D","char_uuid":"0x2A37"}"#
        let bleAllowObj = try XCTUnwrap(
            JSONSerialization.jsonObject(
                with: XCTUnwrap(env.client.authorizePeripheralCommand(appId: "ble_hr_recovery_coach", commandJson: bleAllowCmd, nowMs: 2000, isForeground: true).data(using: .utf8))
            ) as? [String: Any]
        )
        XCTAssertEqual(bleAllowObj["allowed"] as? Bool, true)

        let bleDenyCmd = #"{"cmd":"ble_read_characteristic","device_id":"hrm_1","service_uuid":"180F","char_uuid":"0x2A19"}"#
        let bleDenyObj = try XCTUnwrap(
            JSONSerialization.jsonObject(
                with: XCTUnwrap(env.client.authorizePeripheralCommand(appId: "ble_hr_recovery_coach", commandJson: bleDenyCmd, nowMs: 2100, isForeground: true).data(using: .utf8))
            ) as? [String: Any]
        )
        XCTAssertEqual(bleDenyObj["allowed"] as? Bool, false)
        XCTAssertEqual(bleDenyObj["reason"] as? String, "ble_service_not_allowlisted")

        // Exercise PercentOfGoal + v1 -> v2 -> Undo via live Rust core
        let habitV1Res = try env.client.voiceCommand(transcript: "Become a daily habit checklist", activeAppId: nil)
        let habitV1 = try XCTUnwrap(habitV1Res.bundle)
        let habitGoalRes = try env.client.dispatchAction(
            appId: habitV1.appId,
            actionId: "append_entry",
            inputs: ["label": "Zone 2 HR", "checked": true, "count": 2]
        )
        XCTAssertEqual(habitGoalRes.renderedState.metrics["goal_pct"], "40")
        let habitV2Res = try env.client.voiceCommand(transcript: "Add a timer and switch the theme to cobalt", activeAppId: habitV1.appId)
        let habitV2 = try XCTUnwrap(habitV2Res.bundle)
        XCTAssertEqual(habitV2.version, 2)
        XCTAssertNotEqual(habitV2.ui, habitV1.ui)
        XCTAssertNotEqual(habitV2.accentHex, habitV1.accentHex)
        let habitRolled = try env.client.rollbackMicroApp(appId: habitV1.appId)
        XCTAssertEqual(habitRolled.version, 1)
        XCTAssertEqual(habitRolled.ui, habitV1.ui)
        XCTAssertEqual(habitRolled.accentHex, habitV1.accentHex)
        XCTAssertEqual(habitRolled.renderedState?.metrics["goal_pct"], "40")

        // Host 2-col flagship Grid inside SelfwareSubstrateRootView with FloatingPhiOrbView
        let t402Bundle = makeBundle(
            id: "ble_hr_recovery_coach",
            name: "BLE HR Recovery Coach",
            template: .dashboardGrid,
            ui: UiNode(
                id: "hr_grid",
                kind: .grid,
                children: [
                    UiNode(id: "hr_s1", kind: .slider, title: "HR Target", stateKey: "hr_t", minValue: 50, maxValue: 190, stepValue: 1),
                    UiNode(id: "hr_s2", kind: .slider, title: "Battery Alert", stateKey: "batt_t", minValue: 5, maxValue: 100, stepValue: 5),
                    UiNode(id: "hr_s3", kind: .slider, title: "Zone Floor", stateKey: "zf", minValue: 60, maxValue: 180, stepValue: 1),
                    UiNode(id: "hr_s4", kind: .slider, title: "Zone Ceiling", stateKey: "zc", minValue: 80, maxValue: 200, stepValue: 1),
                ],
                gridColumns: .default
            )
        )
        let t402Vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))
        let t402Orb = FloatingPhiOrbController(viewport: t402Vp, enableAutomaticIdleTimers: false)
        t402Orb.endDrag(at: CGPoint(x: 24, y: 200))
        t402Orb.openRing()
        assertOrbAndRingInsideSafeBounds(controller: t402Orb, viewport: t402Vp, label: "T4-02")
        coordinator.apps = [t402Bundle]
        coordinator.selectApp(t402Bundle)
        let s402 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: t402Orb),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0),
            interfaceStyle: .dark
        )
        assertZeroChrome(in: s402, label: "T4-02 dark 402pt", allowTextFields: false)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s402.hostView).pngSize, 4096)
        let t402Sliders = collectViews(ofType: UISlider.self, in: s402.hostView)
        let t402Frames = assertFramesInsideSafeAreaAndNonOverlapping(
            t402Sliders,
            window: s402.window,
            safeRect: CGRect(x: 0, y: 59, width: 402, height: 874 - 59 - 34),
            label: "T4-02 2-col flagship Grid"
        )
        XCTAssertEqual(t402Frames.count, 4)
        XCTAssertEqual(t402Frames[0].minY, t402Frames[1].minY, accuracy: 4.0)
        XCTAssertGreaterThan(t402Frames[1].minX, t402Frames[0].maxX)
        XCTAssertGreaterThan(t402Frames[2].minY, t402Frames[0].maxY)
        XCTAssertEqual(t402Frames[2].minY, t402Frames[3].minY, accuracy: 4.0)
        XCTAssertGreaterThan(t402Frames[3].minX, t402Frames[2].maxX)
        s402.teardown()
    }

    func testT403FoldableHomeVitalsHubBleUpdateRecordAndPrivacySheet() throws {
        let env = try makeSandboxClient(label: "t4-03")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )

        // T4-03: Foldable 680pt — Home Vitals Hub (master_detail_split) + BLE 0x2A9D/0x2A1C + UpdateRecord + PrivacyLedgerView
        let wtObj = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(env.client.decodeBleCharacteristic(uuid: "0x2A9D", payloadHex: "007837").data(using: .utf8))) as? [String: Any])
        XCTAssertEqual(wtObj["ok"] as? Bool, true)
        let tempObj = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(env.client.decodeBleCharacteristic(uuid: "0x2A1C", payloadHex: "00700100FF").data(using: .utf8))) as? [String: Any])
        let decodedTemp = try XCTUnwrap((tempObj["decoded"] as? [String: Any])?["temperature_c"] as? Double)
        XCTAssertEqual(decodedTemp, 36.8, accuracy: 0.05)

        // Exercise UpdateRecord (`update_entry`) on migraine tracker
        let t403MigraineRes = try env.client.voiceCommand(transcript: "Become a private migraine tracker", activeAppId: nil)
        let t403MigraineBundle = try XCTUnwrap(t403MigraineRes.bundle)
        let t403LogDispatch = try env.client.dispatchAction(
            appId: t403MigraineBundle.appId,
            actionId: "append_entry",
            inputs: ["date": "2026-12-05", "severity": 7, "trigger": "barometric drop", "aura": "Visual", "med_relief": true]
        )
        XCTAssertTrue(t403LogDispatch.ok)
        if let firstLogId = t403LogDispatch.renderedState.collections["daily_logs"]?.first?["id"]?.stringValue {
            let updatedLog = try env.client.dispatchAction(
                appId: t403MigraineBundle.appId,
                actionId: "update_entry",
                inputs: ["id": firstLogId, "severity": 3]
            )
            XCTAssertTrue(updatedLog.ok)
            XCTAssertEqual(updatedLog.renderedState.metrics["avg_severity"], "3")
        } else {
            XCTFail("Expected daily_logs[0].id for UpdateRecord verification")
        }

        let t403Bundle = makeBundle(
            id: "home_vitals_hub",
            name: "Home Vitals Hub",
            template: .masterDetailSplit,
            ui: UiNode(
                id: "vitals_root",
                kind: .vStack,
                children: [
                    UiNode(id: "v_search", kind: .searchBar, placeholder: "Measurements...", collection: "vitals"),
                    UiNode(id: "v_slider", kind: .slider, title: "Target kg", stateKey: "target_kg", minValue: 40, maxValue: 120, stepValue: 1),
                    UiNode(id: "v_chart", kind: .lineChart, title: "Weight Trend", points: [UiChartPoint(label: "Today", value: 71.0)]),
                ]
            )
        )
        let t403Vp = ViewportMetrics(width: 680, height: 820, safeArea: SafeAreaInsets(top: 24, bottom: 20))
        coordinator.apps = [t403Bundle]
        coordinator.selectApp(t403Bundle)
        let s403 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: FloatingPhiOrbController(viewport: t403Vp, enableAutomaticIdleTimers: false)),
            width: 680,
            height: 820,
            safeArea: UIEdgeInsets(top: 24, left: 0, bottom: 20, right: 0)
        )
        assertZeroChrome(in: s403, label: "T4-03 foldable 680pt", allowTextFields: true)
        let s403Search = collectViews(ofType: UITextField.self, in: s403.hostView).first!
        let s403Slider = collectViews(ofType: UISlider.self, in: s403.hostView).first!
        XCTAssertGreaterThan(
            s403Slider.convert(s403Slider.bounds, to: s403.window).minX,
            s403Search.convert(s403Search.bounds, to: s403.window).maxX,
            "Foldable 680pt MasterDetailSplit must place detail pane right of master pane"
        )
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s403.hostView).pngSize, 4096)
        s403.teardown()

        let s403Privacy = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: FloatingPhiOrbController(viewport: t403Vp, enableAutomaticIdleTimers: false), initialSheet: .privacyPeripherals),
            width: 680,
            height: 820,
            settleSeconds: 0.12
        )
        XCTAssertEqual(coordinator.ledger.cloudBytesSent, 0)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s403Privacy.hostView).pngSize, 4096)
        s403Privacy.teardown()
    }

    func testT404TabletPocketEsp32FieldLabUsbKillSwitchAndModelsSheet() throws {
        let env = try makeSandboxClient(label: "t4-04")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )

        // T4-04: Tablet 1024pt — Pocket ESP32 Field Lab (hardware_console) + USB VID 0x303A + panic kill-switch + ModelManagerView
        let usbGrant = #"{"app_id":"pocket_esp32_field_lab","interface":"usb_host","scope":{"kind":"foreground_session"},"granted_at_ms":1000,"allowed_usb_vids":[12346],"user_confirmed":true}"#
        _ = try env.client.authorizePeripheralGrant(json: usbGrant)
        let usbCmd = #"{"cmd":"usb_transfer","device_id":"esp32","endpoint":2,"payload_hex":"aa55","timeout_ms":500}"#
        let allowData = try XCTUnwrap(env.client.authorizePeripheralCommand(appId: "pocket_esp32_field_lab", commandJson: usbCmd, nowMs: 2000, isForeground: true, usbVid: 0x303A).data(using: .utf8))
        let allowObj = try XCTUnwrap(JSONSerialization.jsonObject(with: allowData) as? [String: Any])
        XCTAssertEqual(allowObj["allowed"] as? Bool, true)
        let denyData = try XCTUnwrap(env.client.authorizePeripheralCommand(appId: "pocket_esp32_field_lab", commandJson: usbCmd, nowMs: 2100, isForeground: true, usbVid: 0x1234).data(using: .utf8))
        let denyObj = try XCTUnwrap(JSONSerialization.jsonObject(with: denyData) as? [String: Any])
        XCTAssertEqual(denyObj["allowed"] as? Bool, false)
        XCTAssertEqual(denyObj["reason"] as? String, "usb_vid_not_allowlisted")
        let panicData = try XCTUnwrap(env.client.revokePeripherals(appId: nil).data(using: .utf8))
        let panicObj = try XCTUnwrap(JSONSerialization.jsonObject(with: panicData) as? [String: Any])
        XCTAssertEqual(panicObj["panic_kill_switch"] as? Bool, true)

        let t404Bundle = makeBundle(
            id: "pocket_esp32_field_lab",
            name: "Pocket ESP32 Field Lab",
            template: .hardwareConsole,
            ui: UiNode(
                id: "hw_4col",
                kind: .grid,
                children: [
                    UiNode(id: "hw_s1", kind: .slider, title: "Baud", stateKey: "b1", minValue: 1, maxValue: 10, stepValue: 1),
                    UiNode(id: "hw_s2", kind: .slider, title: "Gain", stateKey: "b2", minValue: 1, maxValue: 10, stepValue: 1),
                    UiNode(id: "hw_s3", kind: .slider, title: "Freq", stateKey: "b3", minValue: 1, maxValue: 10, stepValue: 1),
                    UiNode(id: "hw_s4", kind: .slider, title: "Power", stateKey: "b4", minValue: 1, maxValue: 10, stepValue: 1),
                ],
                gridColumns: .default
            )
        )
        let t404Vp = ViewportMetrics(width: 1024, height: 1366, safeArea: SafeAreaInsets(top: 24, bottom: 20))
        coordinator.apps = [t404Bundle]
        coordinator.selectApp(t404Bundle)
        let s404 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: FloatingPhiOrbController(viewport: t404Vp, enableAutomaticIdleTimers: false)),
            width: 1024,
            height: 1366,
            safeArea: UIEdgeInsets(top: 24, left: 0, bottom: 20, right: 0)
        )
        assertZeroChrome(in: s404, label: "T4-04 tablet 1024pt")
        let t404Frames = assertFramesInsideSafeAreaAndNonOverlapping(
            collectViews(ofType: UISlider.self, in: s404.hostView),
            window: s404.window,
            safeRect: CGRect(x: 0, y: 24, width: 1024, height: 1366 - 44),
            label: "T4-04 4-col tablet"
        )
        XCTAssertEqual(t404Frames.count, 4)
        XCTAssertEqual(t404Frames[0].minY, t404Frames[3].minY, accuracy: 4.0)
        XCTAssertGreaterThan(t404Frames[3].minX, t404Frames[2].maxX)
        s404.teardown()

        let s404Models = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: FloatingPhiOrbController(viewport: t404Vp, enableAutomaticIdleTimers: false), initialSheet: .models),
            width: 1024,
            height: 1366,
            settleSeconds: 0.12
        )
        XCTAssertEqual(coordinator.modelInstaller.states.count, 3)
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s404Models.hostView).pngSize, 4096)
        s404Models.teardown()
    }

    func testT405FocusStageOrbIdleTuckWakeAndTealMorph() throws {
        let env = try makeSandboxClient(label: "t4-05")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        let t402Vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))

        // T4-05: FocusStage (tactile_focus_pacer) + Orb idle/dim/tuck/wake + #14B8A6 morph + session dispatch
        let focusBuilt = try env.client.voiceCommand(transcript: "Build a 25m pomodoro focus timer", activeAppId: nil)
        let focusApp = try XCTUnwrap(focusBuilt.bundle)
        XCTAssertEqual(focusApp.layoutTemplate, .focusStage)
        let focusMorphed = try env.client.voiceCommand(transcript: "Change the accent color to #14B8A6", activeAppId: focusApp.appId)
        let focusV2 = try XCTUnwrap(focusMorphed.bundle)
        XCTAssertEqual(focusV2.accentHex, "#14B8A6")
        let focusDispatch = try env.client.dispatchAction(
            appId: focusApp.appId,
            actionId: "append_entry",
            inputs: ["date": "2026-12-05", "preset": "25m", "minutes": 25, "completed": true]
        )
        XCTAssertTrue(focusDispatch.ok)
        XCTAssertEqual(focusDispatch.renderedState.recordCounts["sessions"], 1)

        let focusOrb = FloatingPhiOrbController(viewport: t402Vp, enableAutomaticIdleTimers: false)
        coordinator.apps = [focusV2]
        coordinator.selectApp(focusV2)
        let s405 = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: focusOrb),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        )
        focusOrb.triggerIdleDim()
        XCTAssertEqual(focusOrb.activityState, .autoDimmed)
        focusOrb.triggerIdleTuck()
        XCTAssertEqual(focusOrb.activityState, .edgeTucked)
        RunLoop.current.run(until: Date().addingTimeInterval(0.06))
        let focusTuckedSnap = renderSrgbRgbaSnapshot(of: s405.hostView)
        focusOrb.wake()
        RunLoop.current.run(until: Date().addingTimeInterval(0.06))
        XCTAssertEqual(focusOrb.activityState, .active)
        XCTAssertEqual(focusOrb.displayedOpacity, 1.0, accuracy: 1e-6)
        let focusWokenSnap = renderSrgbRgbaSnapshot(of: s405.hostView)
        XCTAssertNotEqual(focusTuckedSnap.bytes, focusWokenSnap.bytes)
        s405.teardown()
    }

    func testT406MultiAppEncryptedVaultIsolationAndSwitchApp() throws {
        let env = try makeSandboxClient(label: "t4-06")
        defer { env.client.destroy() }
        let coordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        let t402Vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))

        // T4-06: Multi-app encrypted vault isolation (feed_journal + dashboard_grid) + SearchBar query filtering + Switch App + negative guardrail
        let journalRes = try env.client.voiceCommand(transcript: "Create a private gratitude journal", activeAppId: nil)
        let journalBundle = try XCTUnwrap(journalRes.bundle)
        XCTAssertEqual(journalBundle.layoutTemplate, .feedJournal)
        _ = try env.client.dispatchAction(
            appId: journalBundle.appId,
            actionId: "append_entry",
            inputs: ["date": "2026-12-05", "mood": "calm", "energy": 8, "note": "Morning gratitude walk"]
        )
        let searchHit = try env.client.dispatchAction(
            appId: journalBundle.appId,
            actionId: "compute_summary",
            inputs: [:],
            searchQuery: "gratitude"
        )
        XCTAssertEqual(searchHit.renderedState.collections["entries"]?.count, 1)
        let searchMiss = try env.client.dispatchAction(
            appId: journalBundle.appId,
            actionId: "compute_summary",
            inputs: [:],
            searchQuery: "nonexistent_xyz"
        )
        XCTAssertEqual(searchMiss.renderedState.collections["entries"]?.count, 0)

        let expenseRes = try env.client.voiceCommand(transcript: "Create a private expense log", activeAppId: nil)
        let expenseBundle = try XCTUnwrap(expenseRes.bundle)
        XCTAssertEqual(expenseBundle.layoutTemplate, .dashboardGrid)
        _ = try env.client.dispatchAction(
            appId: expenseBundle.appId,
            actionId: "append_entry",
            inputs: ["date": "2026-12-05", "merchant": "Cafe", "category": "Food", "amount": 8.0]
        )

        XCTAssertThrowsError(
            try env.client.dispatchAction(
                appId: expenseBundle.appId,
                actionId: "append_entry",
                inputs: ["date": "2026-12-05", "merchant": "Invalid", "category": "Test", "amount": -5.0]
            )
        )
        // Editing + rolling back journal leaves expense vault data intact
        _ = try env.client.voiceCommand(transcript: "Switch theme to cobalt", activeAppId: journalBundle.appId)
        let journalRolled = try env.client.rollbackMicroApp(appId: journalBundle.appId)
        XCTAssertEqual(journalRolled.version, 1)
        let listedApps = try env.client.listMicroApps()
        let expenseAfter = try XCTUnwrap(listedApps.first(where: { $0.appId == expenseBundle.appId }))
        XCTAssertEqual(expenseAfter.renderedState?.recordCounts["expenses"], 1)

        coordinator.apps = listedApps
        coordinator.selectApp(journalRolled)
        let s406Switch = hostView(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: FloatingPhiOrbController(viewport: t402Vp, enableAutomaticIdleTimers: false), initialSheet: .switchApp),
            width: 402,
            height: 874,
            settleSeconds: 0.12
        )
        XCTAssertGreaterThan(renderSrgbRgbaSnapshot(of: s406Switch.hostView).pngSize, 4096)
        s406Switch.teardown()

        let ledger = try env.client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
        XCTAssertTrue(ledger.airGapLocked)
    }

    func testT4LessPhiLightDarkTraitsAndHostedPixels() throws {
        let env = try makeSandboxClient(label: "t4-less-phi")
        defer { env.client.destroy() }
        let t402Vp = ViewportMetrics(width: 402, height: 874, safeArea: SafeAreaInsets(top: 59, bottom: 34))

        // Architectural Light + Dark ("Less Phi") UIKit Trait Resolution & Hosted Pixel Verification
        func resolvedHex(_ color: Color, style: UIUserInterfaceStyle) -> String {
            let uiColor = UIColor(color).resolvedColor(with: UITraitCollection(userInterfaceStyle: style))
            var r: CGFloat = 0
            var g: CGFloat = 0
            var b: CGFloat = 0
            var a: CGFloat = 0
            uiColor.getRed(&r, green: &g, blue: &b, alpha: &a)
            return String(format: "#%02X%02X%02X", Int((r * 255).rounded()), Int((g * 255).rounded()), Int((b * 255).rounded()))
        }

        XCTAssertEqual(resolvedHex(SelfwarePalette.canvas, style: .light), "#F8F9FA")
        XCTAssertEqual(resolvedHex(SelfwarePalette.panel, style: .light), "#FFFFFF")
        XCTAssertEqual(resolvedHex(SelfwarePalette.chromeAccent, style: .light), "#3B82F6")
        XCTAssertEqual(resolvedHex(SelfwarePalette.statusVerified, style: .light), "#059669")
        XCTAssertEqual(resolvedHex(Color.fromHexOrCobalt(nil), style: .light), "#3B82F6")

        XCTAssertEqual(resolvedHex(SelfwarePalette.canvas, style: .dark), "#0A0C0F")
        XCTAssertEqual(resolvedHex(SelfwarePalette.panel, style: .dark), "#111418")
        XCTAssertEqual(resolvedHex(SelfwarePalette.hairline, style: .dark), "#232A34")
        XCTAssertEqual(resolvedHex(SelfwarePalette.chromeAccent, style: .dark), "#60A5FA")
        XCTAssertEqual(resolvedHex(SelfwarePalette.statusVerified, style: .dark), "#34D399")
        XCTAssertEqual(resolvedHex(Color.fromHexOrCobalt(nil), style: .dark), "#60A5FA")

        // Hosted SelfwareSubstrateRootView pixel verification at (1, 1) behind safe area in .light (#F8F9FA) vs .dark (#0A0C0F)
        let themeCoordinator = SubstrateAppCoordinator(
            client: env.client,
            modelsDirectory: env.modelsDir,
            vaultDirectory: env.vaultDir
        )
        themeCoordinator.showVoiceMorphCanvas()

        let lightSession = hostView(
            SelfwareSubstrateRootView(coordinator: themeCoordinator, orbController: FloatingPhiOrbController(viewport: t402Vp, enableAutomaticIdleTimers: false)),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0),
            interfaceStyle: .light
        )
        let lightSnap = renderSrgbRgbaSnapshot(of: lightSession.hostView)
        XCTAssertGreaterThan(lightSnap.pngSize, 4096)
        let lightRgb = lightSnap.rgbAt(x: 1, y: 1)
        XCTAssertLessThanOrEqual(abs(lightRgb.r - 0xF8), 2, "Expected Light canvas #F8F9FA at (1,1), got \(lightSnap.hexAt(x: 1, y: 1))")
        XCTAssertLessThanOrEqual(abs(lightRgb.g - 0xF9), 2, "Expected Light canvas #F8F9FA at (1,1), got \(lightSnap.hexAt(x: 1, y: 1))")
        XCTAssertLessThanOrEqual(abs(lightRgb.b - 0xFA), 2, "Expected Light canvas #F8F9FA at (1,1), got \(lightSnap.hexAt(x: 1, y: 1))")
        lightSession.teardown()

        let darkSession = hostView(
            SelfwareSubstrateRootView(coordinator: themeCoordinator, orbController: FloatingPhiOrbController(viewport: t402Vp, enableAutomaticIdleTimers: false)),
            width: 402,
            height: 874,
            safeArea: UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0),
            interfaceStyle: .dark
        )
        let darkSnap = renderSrgbRgbaSnapshot(of: darkSession.hostView)
        XCTAssertGreaterThan(darkSnap.pngSize, 4096)
        let darkRgb = darkSnap.rgbAt(x: 1, y: 1)
        XCTAssertLessThanOrEqual(abs(darkRgb.r - 0x0A), 2, "Expected Dark canvas #0A0C0F at (1,1), got \(darkSnap.hexAt(x: 1, y: 1))")
        XCTAssertLessThanOrEqual(abs(darkRgb.g - 0x0C), 2, "Expected Dark canvas #0A0C0F at (1,1), got \(darkSnap.hexAt(x: 1, y: 1))")
        XCTAssertLessThanOrEqual(abs(darkRgb.b - 0x0F), 2, "Expected Dark canvas #0A0C0F at (1,1), got \(darkSnap.hexAt(x: 1, y: 1))")
        darkSession.teardown()
    }

    // MARK: - Tier 5: White-Box Adversarial Regression Tests (Gaps 1, 2, 11)

    func testTier5_402pt2ColGridSpan1OverflowStressAndTouchTargets() throws {
        // Stress test: 2-column 402pt Grid with every dense widget at span=1, including
        // Form > DatePicker(includeTime: true), 5-option SegmentedControl, 4-col Table,
        // NumberInput with unit, Slider, SearchBar, and non-wrapping 3-metric HStack.
        let stressUi = UiNode(
            id: "tier5_grid",
            kind: .grid,
            spacing: 12,
            children: [
                UiNode(
                    id: "col0_form",
                    kind: .form,
                    title: "Entry",
                    action: "save",
                    children: [
                        UiNode(id: "dup_id", kind: .datePicker, title: "Date & Time", stateKey: "when", includeTime: true),
                        UiNode(id: "dup_id", kind: .segmentedControl, title: "Trigger", stateKey: "trig", options: ["Stress", "Sleep", "Light", "Food", "Weather"], selected: "Stress"),
                        UiNode(id: "dup_num", kind: .numberInput, title: "Dose", value: "50", unit: "mg", stateKey: "dose", minValue: 0, maxValue: 500, stepValue: 10),
                    ]
                ),
                UiNode(id: "col1_slider", kind: .slider, title: "Pain", stateKey: "pain", minValue: 1, maxValue: 10, stepValue: 1),
                UiNode(
                    id: "col0_table",
                    kind: .table,
                    title: "4-Col Log",
                    columns: ["Date", "Trigger", "Dose", "Pain"],
                    rows: [["12-06", "Light", "50mg", "6"]]
                ),
                UiNode(id: "col1_search", kind: .searchBar, placeholder: "Filter...", collection: "logs"),
                UiNode(
                    id: "col0_hstack",
                    kind: .hStack,
                    spacing: 6,
                    children: [
                        UiNode(id: "hm1", kind: .metric, title: "A", value: "10", unit: "ms"),
                        UiNode(id: "hm2", kind: .metric, title: "B", value: "20", unit: "ms"),
                        UiNode(id: "hm3", kind: .metric, title: "C", value: "30", unit: "ms"),
                    ],
                    wrapOnCompact: false
                ),
                UiNode(id: "col1_field", kind: .textInput, title: "Notes", stateKey: "notes"),
            ],
            gridColumns: ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4),
            spans: [
                .fixed(1), .fixed(1), .fixed(1), .fixed(1), .fixed(1), .fixed(1),
            ]
        )

        let vp = ViewportMetrics(width: 402, height: 874)
        let bundle = makeBundle(id: "tier5_overflow_stress", name: "Tier 5 Grid Overflow Stress", template: .dashboardGrid, ui: stressUi)
        let session = hostView(
            SubstrateRendererView(
                bundle: bundle,
                viewportOverride: vp,
                appState: .constant(["logs": "query"]),
                onDispatchAction: { _, _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            ),
            width: 402,
            height: 1200
        )
        defer { session.teardown() }

        assertZeroChrome(in: session, label: "Tier5 402pt 2-col Grid", allowTextFields: true)

        let sliders = collectViews(ofType: UISlider.self, in: session.hostView)
        let textFields = collectViews(ofType: UITextField.self, in: session.hostView)
        let datePickers = collectViews(ofType: UIDatePicker.self, in: session.hostView)
        let segmented = collectViews(ofType: UISegmentedControl.self, in: session.hostView)

        XCTAssertEqual(sliders.count, 1)
        XCTAssertGreaterThanOrEqual(textFields.count, 3)
        XCTAssertEqual(datePickers.count, 2, "Narrow 179pt col Form DatePicker(includeTime: true) must stack into separate Date & Time pickers")
        XCTAssertEqual(segmented.count, 1)

        // Every UIKit control must stay strictly inside [16.0 .. 402.0 - 16.0] (386.0pt).
        let controls: [UIView] = sliders + textFields + datePickers + segmented
        for (idx, ctrl) in controls.enumerated() {
            let rect = ctrl.convert(ctrl.bounds, to: session.window)
            XCTAssertGreaterThanOrEqual(rect.minX, 16.0 - 1.0, "Control[\(idx)] (\(type(of: ctrl))) breached left padding: \(rect)")
            XCTAssertLessThanOrEqual(rect.maxX, 402.0 - 16.0 + 1.0, "Control[\(idx)] (\(type(of: ctrl))) overflowed right padding (402-16=386): \(rect)")
        }

        // Col-0 controls (DatePickers + SegmentedControl) must stay inside col 0 [16 .. 195].
        for dp in datePickers {
            let rect = dp.convert(dp.bounds, to: session.window)
            XCTAssertLessThanOrEqual(rect.maxX, 195.0 + 1.0, "Col-0 DatePicker overflowed col-0 boundary: \(rect)")
        }
        let segRect = segmented[0].convert(segmented[0].bounds, to: session.window)
        XCTAssertLessThanOrEqual(segRect.maxX, 195.0 + 1.0, "Col-0 SegmentedControl overflowed col-0 boundary: \(segRect)")

        // Specifically verify col 1 slider sits in col 1 [207 .. 386] and did NOT get pushed past 402.
        let sliderRect = sliders[0].convert(sliders[0].bounds, to: session.window)
        XCTAssertGreaterThanOrEqual(sliderRect.minX, 200.0, "Col-1 Slider must stay in col 1: \(sliderRect)")
        XCTAssertLessThanOrEqual(sliderRect.maxX, 386.0 + 1.0, "Col-1 Slider overflowed 402pt viewport: \(sliderRect)")
    }

    func testTier5_PhiCompactOrbHintPillVisibilityAndPlacementPhoneAndIpad() throws {
        let env = try makeSandboxClient(label: "t5-hint-pill")
        defer { env.client.destroy() }

        XCTAssertTrue(PhiCompactOrbHintLayout.shouldShowCompactHint(activityState: .active, hasActiveSheet: false, isDragging: false))
        XCTAssertFalse(PhiCompactOrbHintLayout.shouldShowCompactHint(activityState: .ringOpen, hasActiveSheet: false, isDragging: false))
        XCTAssertFalse(PhiCompactOrbHintLayout.shouldShowCompactHint(activityState: .edgeTucked, hasActiveSheet: false, isDragging: false))
        XCTAssertFalse(PhiCompactOrbHintLayout.shouldShowCompactHint(activityState: .autoDimmed, hasActiveSheet: false, isDragging: false))
        XCTAssertFalse(PhiCompactOrbHintLayout.shouldShowCompactHint(activityState: .active, hasActiveSheet: true, isDragging: false))
        XCTAssertFalse(PhiCompactOrbHintLayout.shouldShowCompactHint(activityState: .active, hasActiveSheet: false, isDragging: true))

        let viewports: [(String, CGSize, UIEdgeInsets)] = [
            ("phone_402x874", CGSize(width: 402, height: 874), UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)),
            ("ipad_1024x1366", CGSize(width: 1024, height: 1366), UIEdgeInsets(top: 24, left: 0, bottom: 20, right: 0)),
        ]

        func regionDiffers(_ a: RenderedRgbaSnapshot, _ b: RenderedRgbaSnapshot, rect: CGRect) -> Bool {
            let minX = max(0, Int(floor(rect.minX)))
            let maxX = min(a.width - 1, Int(ceil(rect.maxX)))
            let minY = max(0, Int(floor(rect.minY)))
            let maxY = min(a.height - 1, Int(ceil(rect.maxY)))
            guard minX <= maxX, minY <= maxY else { return false }
            for y in minY...maxY {
                for x in minX...maxX {
                    let pa = a.rgbAt(x: x, y: y)
                    let pb = b.rgbAt(x: x, y: y)
                    if abs(pa.r - pb.r) + abs(pa.g - pb.g) + abs(pa.b - pb.b) > 12 {
                        return true
                    }
                }
            }
            return false
        }

        for (label, size, insets) in viewports {
            let coordinator = SubstrateAppCoordinator(
                client: env.client,
                modelsDirectory: env.modelsDir,
                vaultDirectory: env.vaultDir
            )
            coordinator.debugForceCalmMode = true
            let vp = ViewportMetrics(
                width: Double(size.width),
                height: Double(size.height),
                safeArea: SafeAreaInsets(top: Double(insets.top), bottom: Double(insets.bottom), leading: Double(insets.left), trailing: Double(insets.right))
            )

            // 1. When active (collapsed) on both leading and trailing edges, hint pill renders inside orb-adjacent pillFrame
            //    and disappears cleanly when orb transitions to autoDimmed/edgeTucked/ringOpen.
            for (edgeName, rawPoint) in [("leading", CGPoint(x: 10, y: size.height * 0.72)), ("trailing", CGPoint(x: size.width - 10, y: size.height * 0.72))] {
                let orbCtrl = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
                orbCtrl.endDrag(at: rawPoint)
                XCTAssertEqual(orbCtrl.activityState, .active)

                let session = hostView(
                    SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbCtrl),
                    width: size.width,
                    height: size.height,
                    safeArea: insets,
                    settleSeconds: 0.12
                )

                let orbCenter = orbCtrl.displayedCenter()
                let orbR = CGFloat(orbCtrl.orbDiameter * 0.5)
                let placement = PhiCompactOrbHintLayout.resolvePlacement(
                    viewport: vp,
                    orbCenter: orbCenter,
                    orbDiameter: orbCtrl.orbDiameter,
                    radialTargets: []
                )

                // Must anchor adjacent on inward side of orb, never dead horizontal center.
                XCTAssertGreaterThan(abs(placement.centerX - size.width * 0.5), 10.0, "\(label) \(edgeName) must not sit at dead center")
                let pillHalfW = min(255.0, placement.maxWidth) * 0.5
                let pillHalfH: CGFloat = 16.0
                let pillFrame = CGRect(
                    x: placement.centerX - pillHalfW,
                    y: placement.centerY - pillHalfH,
                    width: pillHalfW * 2.0,
                    height: pillHalfH * 2.0
                )

                XCTAssertGreaterThanOrEqual(pillFrame.minX, insets.left + 8.0)
                XCTAssertLessThanOrEqual(pillFrame.maxX, size.width - insets.right - 8.0)
                XCTAssertGreaterThanOrEqual(pillFrame.minY, insets.top + 8.0)
                XCTAssertLessThanOrEqual(pillFrame.maxY, size.height - insets.bottom - 8.0)

                if edgeName == "leading" {
                    XCTAssertLessThan(placement.centerX, size.width * 0.5)
                    XCTAssertGreaterThanOrEqual(pillFrame.minX - (orbCenter.x + orbR), 6.0 - 0.5)
                } else {
                    XCTAssertGreaterThan(placement.centerX, size.width * 0.5)
                    XCTAssertGreaterThanOrEqual((orbCenter.x - orbR) - pillFrame.maxX, 6.0 - 0.5)
                }

                // Pixel check: active vs autoDimmed must differ inside orb-adjacent pillFrame (pill rendered in .active, hidden in .autoDimmed).
                let activeSnap = renderSrgbRgbaSnapshot(of: session.hostView)
                orbCtrl.triggerIdleDim()
                RunLoop.current.run(until: Date().addingTimeInterval(0.08))
                let dimmedSnap = renderSrgbRgbaSnapshot(of: session.hostView)
                XCTAssertTrue(
                    regionDiffers(activeSnap, dimmedSnap, rect: pillFrame),
                    "Expected rendered hint pill pixel change inside \(pillFrame) between .active and .autoDimmed on \(label) \(edgeName)"
                )

                // On iPad, dead horizontal center at pill Y must remain untouched between .active and .autoDimmed.
                if size.width >= 1000 {
                    let deadCenterRect = CGRect(x: size.width * 0.5 - 40, y: placement.centerY - 12, width: 80, height: 24)
                    XCTAssertFalse(
                        regionDiffers(activeSnap, dimmedSnap, rect: deadCenterRect),
                        "Hint pill must NOT render at dead horizontal center on \(label) \(edgeName)"
                    )
                }

                session.teardown()
            }

            // 2. When ringOpen over a clean Light canvas app, dead horizontal center has no floating white pill.
            let cleanBundle = makeBundle(id: "t5_clean_\(label)", name: "Clean Canvas", template: .focusStage, ui: UiNode(id: "empty_v", kind: .vStack, children: []))
            coordinator.apps = [cleanBundle]
            coordinator.selectApp(cleanBundle)
            let ringOrb = FloatingPhiOrbController(viewport: vp, enableAutomaticIdleTimers: false)
            ringOrb.openRing()
            let ringSession = hostView(
                SelfwareSubstrateRootView(coordinator: coordinator, orbController: ringOrb),
                width: size.width,
                height: size.height,
                safeArea: insets,
                interfaceStyle: .light,
                settleSeconds: 0.1
            )
            let ringSnap = renderSrgbRgbaSnapshot(of: ringSession.hostView)
            // Under the dimmed Light canvas (#F8F9FA at 0.35 opacity over #FFFFFF/#F8F9FA + black 0.14 scrim),
            // pixels at dead screen center below header must be uniform dimmed background, never a bright pill.
            let sampleY = Int(size.height * 0.65)
            let centerSample = ringSnap.rgbAt(x: Int(size.width * 0.5), y: sampleY)
            let leftSample = ringSnap.rgbAt(x: Int(size.width * 0.3), y: sampleY)
            XCTAssertLessThanOrEqual(
                abs(centerSample.r - leftSample.r) + abs(centerSample.g - leftSample.g) + abs(centerSample.b - leftSample.b),
                6,
                "Unexpected non-uniform overlay at dead center during .ringOpen on \(label)"
            )
            ringSession.teardown()
        }
    }
}
#endif
