import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
import XCTest

@MainActor
final class M6SimulatorIntegrationTests: XCTestCase {

    private func makeSandboxClient(label: String) throws -> (
        client: SelfwareSubstrateClient,
        modelsDir: URL,
        vaultDir: URL
    ) {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent(
            "selfware-m6-sim-\(label)-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.m6-sim.\(UUID().uuidString)",
            account: "m6-sim-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        addTeardownBlock {
            client.destroy()
            try? fm.removeItem(at: root)
        }
        return (client, modelsDir, vaultDir)
    }

    private func collectViews<T: UIView>(ofType _: T.Type, in root: UIView) -> [T] {
        var result: [T] = []
        if let match = root as? T {
            result.append(match)
        }
        for sub in root.subviews {
            result.append(contentsOf: collectViews(ofType: T.self, in: sub))
        }
        return result
    }

    private func hostInWindow<V: View>(
        _ view: V,
        width: CGFloat = 402,
        height: CGFloat = 874
    ) -> (window: UIWindow, hostView: UIView) {
        let controller = UIHostingController(rootView: view)
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: width, height: height))
        window.rootViewController = controller
        window.makeKeyAndVisible()
        controller.view.frame = window.bounds
        controller.view.setNeedsLayout()
        controller.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        return (window, controller.view)
    }

    func testSimulatorCompatibilityOverrideAndJetsamFailClosed() throws {
        let (client, modelsDir, _) = try makeSandboxClient(label: "compat")

        #if targetEnvironment(simulator)
        XCTAssertNil(ApplePeripheralBridge.probeJetsamAvailableMemoryMb())
        let storage = ApplePeripheralBridge.probeLocalStorageCapacityMb()
        XCTAssertGreaterThan(storage.availableMb, 0)

        let overrideJson = ApplePeripheralBridge.probeCompatibilityProbeOverrideJson(verifySha256: false)
        let overrideData = try XCTUnwrap(overrideJson.data(using: .utf8))
        let overrideObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: overrideData) as? [String: Any])
        XCTAssertEqual(overrideObj["platform"] as? String, "ios_simulator")
        XCTAssertEqual(overrideObj["is_simulator"] as? Bool, true)
        XCTAssertNil(overrideObj["jetsam_ceiling_mb"])
        XCTAssertNil(overrideObj["available_ram_mb"])

        let report = try client.evaluateModelCompatibility(
            probeOverrideJson: overrideJson,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        XCTAssertEqual(report.deviceMetrics.platform, "ios_simulator")
        XCTAssertNil(report.deviceMetrics.jetsamCeilingMb)
        XCTAssertEqual(report.models.count, 10)
        XCTAssertTrue(report.models.allSatisfy { $0.status == .incompatible })
        #endif
    }

    func testSimulatorZeroChromeAndUiHostingForPrivacyModelsAndWorkspace() throws {
        let (client, modelsDir, vaultDir) = try makeSandboxClient(label: "chrome")
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        coordinator.refreshPeripheralAudit()
        coordinator.evaluateModelCompatibility(verifySha256: false)

        // 1. PrivacyLedgerView: zero UITabBar, zero UINavigationBar, zero UITextField
        let (pWindow, pView) = hostInWindow(
            PrivacyLedgerView(
                ledger: coordinator.ledger,
                airGapHardLock: .constant(true),
                sovereignLanPairingEnabled: .constant(false),
                peripheralInterfacesCount: coordinator.peripheralInterfacesCount,
                peripheralAuditSummary: coordinator.peripheralAuditSummary,
                selectedScopeAppId: coordinator.selectedPeripheralScopeAppId,
                availableScopeAppIds: ["clinical_lab_vault"],
                interfaceToggles: coordinator.interfaceToggles,
                devicePromptResult: coordinator.devicePromptResult,
                onRefresh: { coordinator.refreshPeripheralAudit() },
                onPrivacyModeChanged: { _ in },
                onClose: {}
            )
        )
        XCTAssertTrue(collectViews(ofType: UITabBar.self, in: pView).isEmpty)
        XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: pView).isEmpty)
        XCTAssertTrue(collectViews(ofType: UITextField.self, in: pView).isEmpty)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: pView).isEmpty)
        pWindow.isHidden = true

        // 2. ModelManagerView: zero UITabBar, zero UINavigationBar, zero UITextField, states.count == 3
        let (mWindow, mView) = hostInWindow(
            ModelManagerView(
                installer: coordinator.modelInstaller,
                airGapHardLock: true,
                compatibilityReport: coordinator.modelCompatibilityReport,
                onEvaluateCompatibility: { coordinator.evaluateModelCompatibility(verifySha256: false) },
                onReloadModels: {},
                onClose: {}
            )
        )
        XCTAssertEqual(coordinator.modelInstaller.states.count, 3)
        XCTAssertTrue(collectViews(ofType: UITabBar.self, in: mView).isEmpty)
        XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: mView).isEmpty)
        XCTAssertTrue(collectViews(ofType: UITextField.self, in: mView).isEmpty)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: mView).isEmpty)
        mWindow.isHidden = true

        // 3. WorkspaceScmView: zero UITabBar, zero UINavigationBar
        let (wWindow, wView) = hostInWindow(
            WorkspaceScmView(client: client, onClose: {})
        )
        XCTAssertTrue(collectViews(ofType: UITabBar.self, in: wView).isEmpty)
        XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: wView).isEmpty)
        XCTAssertFalse(collectViews(ofType: UIScrollView.self, in: wView).isEmpty)
        wWindow.isHidden = true
    }

    func testSimulatorBurnableConfidantBackgroundAndMemoryWarningNotifications() throws {
        let (client, modelsDir, vaultDir) = try makeSandboxClient(label: "lifecycle")
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        let orb = FloatingPhiOrbController(enableAutomaticIdleTimers: false)
        let (window, _) = hostInWindow(
            SelfwareSubstrateRootView(coordinator: coordinator, orbController: orb)
        )
        defer { window.isHidden = true }

        let res1 = try client.voiceCommand(transcript: "burnable_confidant", activeAppId: nil)
        let bundle1 = try XCTUnwrap(res1.bundle)
        coordinator.apps = [bundle1]
        coordinator.selectApp(bundle1)
        XCTAssertEqual(coordinator.activeAppId, "burnable_confidant")

        NotificationCenter.default.post(name: UIApplication.didReceiveMemoryWarningNotification, object: nil)
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        XCTAssertNil(coordinator.activeAppId)
        XCTAssertTrue(coordinator.activeAppState.isEmpty)

        let res2 = try client.voiceCommand(transcript: "burnable_confidant", activeAppId: nil)
        let bundle2 = try XCTUnwrap(res2.bundle)
        coordinator.apps = [bundle2]
        coordinator.selectApp(bundle2)
        XCTAssertEqual(coordinator.activeAppId, "burnable_confidant")

        NotificationCenter.default.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        XCTAssertNil(coordinator.activeAppId)
        XCTAssertTrue(coordinator.activeAppState.isEmpty)
    }
}
