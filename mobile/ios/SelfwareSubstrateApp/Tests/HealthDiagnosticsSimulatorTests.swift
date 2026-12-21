import CryptoKit
import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
import XCTest

final class HealthDiagnosticsSimulatorTests: XCTestCase {

    private func makeIsolatedSandboxClient() throws -> (client: SelfwareCoreClient, sandboxRoot: URL, vaultDir: URL) {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-sim-health-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.sim-health-tests.\(UUID().uuidString)",
            account: "sim-health-aes256-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        return (client, sandboxRoot, vaultDir)
    }

    private func countEncFiles(in directory: URL) -> Int {
        let fm = FileManager.default
        guard let enumerator = fm.enumerator(at: directory, includingPropertiesForKeys: nil) else {
            return 0
        }
        var count = 0
        for case let fileURL as URL in enumerator
        where fileURL.pathExtension == "enc" && fileURL.lastPathComponent != "vault_manifest.enc" {
            count += 1
        }
        return count
    }

    func testSimulatorHealthCapabilityAndZeroCloudEgress() throws {
        let (client, _, _) = try makeIsolatedSandboxClient()
        defer { client.destroy() }

        let cap = try client.healthCapability()
        XCTAssertTrue(cap.ok)
        XCTAssertEqual(cap.egressCloudBytes, 0)
        XCTAssertFalse(cap.residencyPolicy.isEmpty)
        XCTAssertFalse(cap.haiDefNotice.isEmpty)
        XCTAssertGreaterThan(cap.totalRamMb, 0)

        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
        XCTAssertTrue(ledger.airGapLocked)
    }

    func testSimulatorEphemeralBurnLeavesZeroVaultEntriesAndZeroPlaintext() throws {
        let (client, _, vaultDir) = try makeIsolatedSandboxClient()
        defer { client.destroy() }

        let secretToken = "EPHEMERAL_SECRET_MARKER_88421"
        let req = HealthInteractRequest(
            persistenceMode: .ephemeralBurn,
            calibration: HealthCalibrationProfile(
                skippedAll: false,
                ageGroup: "30-44",
                physiologicalContext: "female",
                primaryGoals: ["new_symptom_check"],
                urgency: "calm_routine",
                baselineContext: ["no_chronic_conditions"]
            ),
            prompt: "Private check regarding \(secretToken)"
        )
        let resp = try client.healthInteract(req)
        XCTAssertTrue(resp.ok)
        XCTAssertEqual(resp.persistenceMode, .ephemeralBurn)
        XCTAssertTrue(resp.burned)
        XCTAssertTrue(resp.kvZeroized)
        XCTAssertNil(resp.recordId)
        XCTAssertEqual(resp.egressCloudBytes, 0)

        let burn = try client.healthBurnEphemeral()
        XCTAssertTrue(burn.burned)
        XCTAssertTrue(burn.kvZeroized)
        XCTAssertEqual(burn.vaultEntriesRemaining, 0)
        XCTAssertEqual(burn.egressCloudBytes, 0)

        let records = try client.healthListRecords()
        XCTAssertTrue(records.records.isEmpty)
        XCTAssertEqual(countEncFiles(in: vaultDir), 0)

        let fm = FileManager.default
        if let enumerator = fm.enumerator(at: vaultDir, includingPropertiesForKeys: nil) {
            for case let fileURL as URL in enumerator {
                if let data = try? Data(contentsOf: fileURL) {
                    XCTAssertNil(data.range(of: Data(secretToken.utf8)))
                }
            }
        }
    }

    func testSimulatorEncryptedTimelineSelectiveDeleteAndDeterministicOverviewRepeatability() throws {
        let (client, _, vaultDir) = try makeIsolatedSandboxClient()
        defer { client.destroy() }

        let r1 = try client.healthInteract(
            HealthInteractRequest(
                persistenceMode: .encryptedLocalTimeline,
                calibration: HealthCalibrationProfile(
                    skippedAll: false,
                    ageGroup: "45-59",
                    physiologicalContext: "male",
                    primaryGoals: ["explain_lab_report"],
                    urgency: "calm_routine",
                    baselineContext: ["cardiovascular_bp"]
                ),
                prompt: "Fasting lipid panel LDL 118 mg/dL SECRET_ENTRY_ONE"
            )
        )
        let id1 = try XCTUnwrap(r1.recordId)

        let r2 = try client.healthInteract(
            HealthInteractRequest(
                persistenceMode: .encryptedLocalTimeline,
                calibration: HealthCalibrationProfile(
                    skippedAll: false,
                    ageGroup: "45-59",
                    physiologicalContext: "male",
                    primaryGoals: ["track_recurring_timeline"],
                    urgency: "worsening_hours_days",
                    baselineContext: ["migraine_neuro"]
                ),
                prompt: "Evening tension headache 5/10"
            )
        )
        let id2 = try XCTUnwrap(r2.recordId)

        XCTAssertGreaterThan(countEncFiles(in: vaultDir), 0)

        let overview1 = try client.healthRegenerateOverview()
        let overview2 = try client.healthRegenerateOverview()
        XCTAssertEqual(overview1.overviewText, overview2.overviewText)
        XCTAssertEqual(overview1.canonicalInputSha256, overview2.canonicalInputSha256)
        XCTAssertEqual(overview1.recordIdsIncluded, [id1, id2])
        XCTAssertEqual(overview1.egressCloudBytes, 0)

        let del = try client.healthDeleteRecord(recordId: id1)
        XCTAssertTrue(del.deleted)
        XCTAssertEqual(del.remainingCount, 1)
        XCTAssertEqual(del.egressCloudBytes, 0)

        let postDeleteA = try client.healthRegenerateOverview()
        let postDeleteB = try client.healthRegenerateOverview()
        XCTAssertEqual(postDeleteA.overviewText, postDeleteB.overviewText)
        XCTAssertEqual(postDeleteA.canonicalInputSha256, postDeleteB.canonicalInputSha256)
        XCTAssertEqual(postDeleteA.recordIdsIncluded, [id2])
        XCTAssertFalse(postDeleteA.overviewText.contains("SECRET_ENTRY_ONE"))
    }

    func testSimulatorUrgentRedFlagEscalationAndEvidenceRegulatoryTiers() throws {
        let (client, _, _) = try makeIsolatedSandboxClient()
        defer { client.destroy() }

        let urgent = try client.healthInteract(
            HealthInteractRequest(
                persistenceMode: .ephemeralBurn,
                calibration: HealthCalibrationProfile(
                    skippedAll: false,
                    ageGroup: "60-74",
                    physiologicalContext: "female",
                    primaryGoals: ["new_symptom_check"],
                    urgency: "urgent_warning_signs",
                    baselineContext: ["cardiovascular_bp"]
                ),
                prompt: ""
            )
        )
        XCTAssertTrue(urgent.urgentEscalation.triggered)
        XCTAssertFalse(urgent.urgentEscalation.banner.isEmpty)
        XCTAssertFalse(urgent.urgentEscalation.guidance.isEmpty)
        XCTAssertFalse(urgent.haiDefDisclaimer.isEmpty)

        let evidenceResp = try client.healthInteract(
            HealthInteractRequest(
                persistenceMode: .ephemeralBurn,
                calibration: .skippedDefault,
                prompt: "Compare FDA-approved GLP-1 semaglutide vs investigational BPC-157 peptide evidence."
            )
        )
        XCTAssertTrue(evidenceResp.ok)
        XCTAssertFalse(evidenceResp.evidenceItems.isEmpty)
        for item in evidenceResp.evidenceItems {
            XCTAssertFalse(item.educationalDiscussionNote.isEmpty)
        }
    }

    func testSimulatorPqRecoveryExportWipeAllKeychainDeleteAndRestore() throws {
        let (client, _, vaultDir) = try makeIsolatedSandboxClient()
        defer { client.destroy() }

        _ = try client.healthInteract(
            HealthInteractRequest(
                persistenceMode: .encryptedLocalTimeline,
                calibration: HealthCalibrationProfile(
                    skippedAll: false,
                    ageGroup: "30-44",
                    physiologicalContext: "female",
                    primaryGoals: ["preventive_wellness"],
                    urgency: "calm_routine",
                    baselineContext: ["no_chronic_conditions"]
                ),
                prompt: "Baseline morning resting heart rate 62 bpm"
            )
        )
        let beforeOverview = try client.healthRegenerateOverview()

        let recoveryKeyHex = String(repeating: "5c", count: 32)
        let exported = try client.healthExportSnapshot(recoveryKeyHex: recoveryKeyHex)
        XCTAssertTrue(exported.ok)
        XCTAssertFalse(exported.cloudEscrow)
        XCTAssertEqual(exported.recordCount, 1)
        XCTAssertTrue(exported.snapshot.hasPrefix("SWPQ1:"))
        XCTAssertEqual(exported.egressCloudBytes, 0)

        let wipe = try client.healthWipeAll()
        XCTAssertTrue(wipe.ok)
        XCTAssertTrue(wipe.keyZeroized)
        XCTAssertTrue(wipe.kvZeroized)
        XCTAssertTrue(wipe.requiresPlatformKeyDelete)
        XCTAssertEqual(wipe.egressCloudBytes, 0)

        let simKeyURL = vaultDir.appendingPathComponent(".selfware-ios-simulator.key")
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: simKeyURL.path),
            "healthWipeAll() must remove .selfware-ios-simulator.key via SelfwareKeychainVaultKey.deleteKey()"
        )
        XCTAssertEqual(countEncFiles(in: vaultDir), 0)
        XCTAssertTrue(try client.healthListRecords().records.isEmpty)

        let restored = try client.healthRestoreSnapshot(
            snapshotJson: exported.snapshot,
            recoveryKeyHex: recoveryKeyHex
        )
        XCTAssertTrue(restored.ok)
        XCTAssertEqual(restored.restoredCount, 1)
        XCTAssertEqual(restored.canonicalInputSha256, beforeOverview.canonicalInputSha256)
        XCTAssertEqual(restored.egressCloudBytes, 0)
        XCTAssertEqual(try client.healthListRecords().records.count, 1)
    }

    #if canImport(UIKit)
    @MainActor
    func testSimulatorHealthDiagnosticsViewHostingAndCoordinatorWipe() async throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-sim-ui-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        let coreClient = try XCTUnwrap(coordinator.healthCoreClient)
        _ = try coreClient.healthInteract(
            HealthInteractRequest(
                persistenceMode: .encryptedLocalTimeline,
                calibration: .skippedDefault,
                prompt: "Coordinator UI test check"
            )
        )
        XCTAssertGreaterThan(countEncFiles(in: vaultDir), 0)

        for style in [UIUserInterfaceStyle.light, UIUserInterfaceStyle.dark] {
            let view = HealthDiagnosticsView(
                client: coreClient,
                airGapHardLock: true,
                onTimelineMutated: { coordinator.refreshFromCore() },
                onClose: { coordinator.showHealthDiagnosticsSheet = false }
            )
            let host = UIHostingController(rootView: view)
            host.overrideUserInterfaceStyle = style
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 393, height: 852))
            window.rootViewController = host
            window.makeKeyAndVisible()
            host.view.frame = window.bounds
            host.view.setNeedsLayout()
            host.view.layoutIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.08))
            XCTAssertGreaterThan(host.view.bounds.width, 0)
            window.isHidden = true
            window.rootViewController = nil
        }

        struct HostingTestBiometricGate: BiometricAuthenticating {
            var availableModality: BiometricModality { .faceID }
            var hardwarePostureIdentifier: String { AppleBiometricGateService.secureEnclavePosture }
            func authenticate(
                nonce: String,
                intentSummary: String,
                localizedReason: String,
                allowPasscodeFallback: Bool
            ) async throws -> BiometricApprovalProofModel {
                _ = (localizedReason, allowPasscodeFallback)
                return try BiometricApprovalProofModel.signWithP256(
                    privateKey: P256.Signing.PrivateKey(),
                    challengeNonce: nonce,
                    intentSummary: intentSummary,
                    hsmPosture: hardwarePostureIdentifier
                )
            }
        }
        let wipe = await coordinator.wipeAllHealthEvidence(
            userConfirmed: true,
            biometricGate: HostingTestBiometricGate()
        )
        XCTAssertEqual(wipe?.ok, true)
        XCTAssertEqual(countEncFiles(in: vaultDir), 0)
        XCTAssertFalse(fm.fileExists(atPath: vaultDir.appendingPathComponent(".selfware-ios-simulator.key").path))
        XCTAssertEqual(try coreClient.privacyLedger().cloudBytesSent, 0)
    }

    @MainActor
    func testSimulatorCoordinatorStartupWipeThenEncryptedTimelineAndViewModelPanicWipe() async throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-sim-postwipe-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        defer { coordinator.healthCoreClient?.destroy() }

        struct SimTestBiometricGate: BiometricAuthenticating {
            var availableModality: BiometricModality { .faceID }
            var hardwarePostureIdentifier: String { AppleBiometricGateService.secureEnclavePosture }
            func authenticate(
                nonce: String,
                intentSummary: String,
                localizedReason: String,
                allowPasscodeFallback: Bool
            ) async throws -> BiometricApprovalProofModel {
                _ = (localizedReason, allowPasscodeFallback)
                return try BiometricApprovalProofModel.signWithP256(
                    privateKey: P256.Signing.PrivateKey(),
                    challengeNonce: nonce,
                    intentSummary: intentSummary,
                    hsmPosture: hardwarePostureIdentifier
                )
            }
        }
        let simGate = SimTestBiometricGate()
        let wipe = await coordinator.wipeAllHealthEvidence(userConfirmed: true, biometricGate: simGate)
        XCTAssertEqual(wipe?.ok, true)
        let simKeyURL = vaultDir.appendingPathComponent(".selfware-ios-simulator.key")
        XCTAssertFalse(fm.fileExists(atPath: simKeyURL.path))

        let vm = HealthDiagnosticsViewModel(client: coordinator.healthCoreClient, biometricGate: simGate)
        vm.refreshCapabilityAndRecords()
        XCTAssertNil(vm.errorMessage)

        vm.selectPersistenceMode(.ephemeralBurn)
        vm.promptText = "Ephemeral after startup wipe"
        vm.runInteraction()
        XCTAssertNil(vm.errorMessage)
        XCTAssertFalse(
            fm.fileExists(atPath: simKeyURL.path),
            "Ephemeral burn after wipe must keep .selfware-ios-simulator.key absent"
        )

        vm.selectPersistenceMode(.encryptedLocalTimeline)
        vm.promptText = "Simulator encrypted timeline after startup wipe"
        vm.runInteraction()
        XCTAssertNil(vm.errorMessage)
        XCTAssertEqual(vm.timelineRecords.count, 1)
        XCTAssertGreaterThan(countEncFiles(in: vaultDir), 0)

        vm.regenerateDeterministicOverview()
        XCTAssertNil(vm.errorMessage)
        XCTAssertEqual(vm.overviewResponse?.recordIdsIncluded.count, 1)

        vm.generateOfflinePqRecoveryKey()
        vm.exportPqSnapshot()
        XCTAssertFalse(vm.pqRecoveryKeyHex.isEmpty)
        XCTAssertFalse(vm.restoreSnapshotInput.isEmpty)

        await vm.cryptographicPanicWipe(userConfirmed: true)
        XCTAssertNil(vm.errorMessage)
        XCTAssertTrue(vm.timelineRecords.isEmpty)
        XCTAssertEqual(vm.restoreSnapshotInput, "")
        XCTAssertEqual(vm.pqRecoveryKeyHex, "")
        XCTAssertFalse(fm.fileExists(atPath: simKeyURL.path))
    }

    func testSimulatorPostWipePqRestorePersistsAcrossColdRestart() throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-sim-pq-cold-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.sim-pq-cold.\(UUID().uuidString)",
            account: "sim-pq-cold-key"
        )
        let client1 = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )

        let saved = try client1.healthInteract(
            HealthInteractRequest(
                persistenceMode: .encryptedLocalTimeline,
                calibration: HealthCalibrationProfile(
                    skippedAll: false,
                    ageGroup: "30-44",
                    physiologicalContext: "female",
                    primaryGoals: ["preventive_wellness"],
                    urgency: "calm_routine",
                    baselineContext: ["no_chronic_conditions"]
                ),
                prompt: "Simulator cold restart resting HR 60 bpm"
            )
        )
        let originalId = try XCTUnwrap(saved.recordId)
        let originalOverview = try client1.healthRegenerateOverview()

        let recoveryKeyHex = String(repeating: "3a", count: 32)
        let exported = try client1.healthExportSnapshot(recoveryKeyHex: recoveryKeyHex)

        _ = try client1.healthWipeAll()
        let simKeyURL = vaultDir.appendingPathComponent(".selfware-ios-simulator.key")
        XCTAssertFalse(fm.fileExists(atPath: simKeyURL.path))
        XCTAssertEqual(countEncFiles(in: vaultDir), 0)

        let restored = try client1.healthRestoreSnapshot(
            snapshotJson: exported.snapshot,
            recoveryKeyHex: recoveryKeyHex
        )
        XCTAssertEqual(restored.restoredCount, 1)
        XCTAssertEqual(restored.canonicalInputSha256, originalOverview.canonicalInputSha256)
        client1.destroy()

        let client2 = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        defer { client2.destroy() }

        let listedAfterRestart = try client2.healthListRecords()
        XCTAssertEqual(listedAfterRestart.records.count, 1)
        XCTAssertEqual(listedAfterRestart.records.first?.recordId, originalId)

        let overviewAfterRestart = try client2.healthRegenerateOverview()
        XCTAssertEqual(overviewAfterRestart.canonicalInputSha256, originalOverview.canonicalInputSha256)
        XCTAssertEqual(overviewAfterRestart.overviewText, originalOverview.overviewText)
    }
    #endif
}
