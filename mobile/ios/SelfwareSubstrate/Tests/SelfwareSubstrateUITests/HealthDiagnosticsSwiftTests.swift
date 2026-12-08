import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
import XCTest

final class HealthDiagnosticsSwiftTests: XCTestCase {

    private func makeSandboxClient() throws -> (client: SelfwareCoreClient, sandboxRoot: URL, vaultDir: URL, keychain: SelfwareKeychainVaultKey) {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-swift-health-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.health-swift-tests.\(UUID().uuidString)",
            account: "health-aes256-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        return (client, sandboxRoot, vaultDir, keychain)
    }

    func testHealthCodableSchemasExactDecodeAndRoundTrip() throws {
        XCTAssertEqual(HealthInferenceMode.neuralLive.rawValue, "neural_live")
        XCTAssertEqual(HealthInferenceMode.deterministicFallback.rawValue, "deterministic_fallback")
        XCTAssertThrowsError(
            try JSONDecoder().decode(HealthInferenceMode.self, from: Data("\"offline_deterministic\"".utf8))
        )

        let capJson = """
        {
          "ok": true,
          "medgemma_e4b_supported": false,
          "reason": "Device RAM below 8 GB threshold",
          "residency_policy": "UnsupportedInsufficientRam",
          "total_ram_mb": 4096,
          "available_ram_mb": 2048,
          "inference_mode": "deterministic_fallback",
          "hai_def_notice": "Preliminary educational information only.",
          "egress_cloud_bytes": 0
        }
        """
        let cap = try JSONDecoder().decode(HealthCapabilityReport.self, from: Data(capJson.utf8))
        XCTAssertTrue(cap.ok)
        XCTAssertFalse(cap.medgemmaE4bSupported)
        XCTAssertEqual(cap.residencyPolicy, "UnsupportedInsufficientRam")
        XCTAssertEqual(cap.inferenceMode, .deterministicFallback)
        XCTAssertEqual(cap.egressCloudBytes, 0)

        let calibration = HealthCalibrationProfile(
            skippedAll: false,
            ageGroup: "30-44",
            physiologicalContext: "female",
            primaryGoals: ["new_symptom_check", "explain_lab_report"],
            urgency: "calm_routine",
            baselineContext: ["migraine_neuro"]
        )
        let req = HealthInteractRequest(
            persistenceMode: .encryptedLocalTimeline,
            calibration: calibration,
            prompt: "Mild headache since yesterday",
            hasImage: true,
            imageSoftTokensCount: 280,
            audioSampleRateHz: 16_000,
            audioDurationMs: 5_000,
            enableThinking: false
        )
        let encoded = try JSONEncoder().encode(req)
        let decoded = try JSONDecoder().decode(HealthInteractRequest.self, from: encoded)
        XCTAssertEqual(decoded, req)
        let jsonObject = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        XCTAssertEqual(jsonObject["persistence_mode"] as? String, "encrypted_local_timeline")
        XCTAssertEqual(jsonObject["image_soft_tokens_count"] as? Int, 280)
        XCTAssertEqual(jsonObject["audio_sample_rate_hz"] as? Int, 16_000)

        XCTAssertEqual(
            EvidenceRegulatoryStatus.allCases.map(\.rawValue),
            ["fda_approved", "clinical_trial_phase", "preclinical_only", "unverified"]
        )
    }

    func testKeychainDeleteKeyOverwritesAndRemovesFallbackKeyFile() throws {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent(
            "selfware-delete-key-\(UUID().uuidString)",
            isDirectory: true
        )
        try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: tempDir) }

        let fallbackURL = try XCTUnwrap(SelfwareCoreClient.developmentFallbackKeyURL(in: tempDir))
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.delete-test.\(UUID().uuidString)",
            account: "delete-test-key"
        )
        let loaded = try keychain.loadOrCreateKey32WithDevelopmentFallback(fallbackFileURL: fallbackURL)
        XCTAssertEqual(loaded.key.count, 32)
        if !loaded.fromKeychain {
            XCTAssertTrue(fm.fileExists(atPath: fallbackURL.path))
        }

        try keychain.deleteKey(fallbackFileURL: fallbackURL)
        XCTAssertFalse(fm.fileExists(atPath: fallbackURL.path))
        // Deleting again must succeed idempotently.
        try keychain.deleteKey(fallbackFileURL: fallbackURL)
    }

    func testFullNineHealthFfiCycleEphemeralTimelineDeleteOverviewWipeAndPqRestore() throws {
        let (client, sandboxRoot, vaultDir, _) = try makeSandboxClient()
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: sandboxRoot)
        }

        let capability = try client.healthCapability()
        XCTAssertTrue(capability.ok)
        XCTAssertEqual(capability.egressCloudBytes, 0)
        XCTAssertFalse(capability.haiDefNotice.isEmpty)

        // 1. Ephemeral Burn turn leaves zero timeline records
        let ephemeralReq = HealthInteractRequest(
            persistenceMode: .ephemeralBurn,
            calibration: HealthCalibrationProfile(
                skippedAll: false,
                ageGroup: "30-44",
                physiologicalContext: "female",
                primaryGoals: ["new_symptom_check"],
                urgency: "calm_routine",
                baselineContext: ["no_chronic_conditions"]
            ),
            prompt: "Ephemeral secret headache prompt XYZ987"
        )
        let ephemeralResp = try client.healthInteract(ephemeralReq)
        XCTAssertTrue(ephemeralResp.ok)
        XCTAssertTrue(ephemeralResp.burned)
        XCTAssertTrue(ephemeralResp.kvZeroized)
        XCTAssertNil(ephemeralResp.recordId)
        XCTAssertEqual(ephemeralResp.egressCloudBytes, 0)

        let burnReceipt = try client.healthBurnEphemeral()
        XCTAssertTrue(burnReceipt.burned)
        XCTAssertTrue(burnReceipt.kvZeroized)
        XCTAssertEqual(burnReceipt.vaultEntriesRemaining, 0)
        XCTAssertEqual(try client.healthListRecords().records.count, 0)

        // 2. Encrypted Local Timeline: urgent escalation + regular record
        let urgentReq = HealthInteractRequest(
            persistenceMode: .encryptedLocalTimeline,
            calibration: HealthCalibrationProfile(
                skippedAll: false,
                ageGroup: "60-74",
                physiologicalContext: "male",
                primaryGoals: ["new_symptom_check"],
                urgency: "urgent_warning_signs",
                baselineContext: ["cardiovascular_bp"]
            ),
            prompt: ""
        )
        let urgentResp = try client.healthInteract(urgentReq)
        XCTAssertTrue(urgentResp.urgentEscalation.triggered)
        XCTAssertFalse(urgentResp.urgentEscalation.guidance.isEmpty)
        let firstRecordId = try XCTUnwrap(urgentResp.recordId)

        let secondReq = HealthInteractRequest(
            persistenceMode: .encryptedLocalTimeline,
            calibration: HealthCalibrationProfile(
                skippedAll: false,
                ageGroup: "30-44",
                physiologicalContext: "female",
                primaryGoals: ["medication_interaction_review"],
                urgency: "calm_routine",
                baselineContext: ["metabolic_diabetes"]
            ),
            prompt: "Summarize FDA-approved semaglutide vs investigational peptide evidence."
        )
        let secondResp = try client.healthInteract(secondReq)
        XCTAssertNotNil(secondResp.recordId)

        let listed = try client.healthListRecords()
        XCTAssertEqual(listed.records.count, 2)
        XCTAssertEqual(listed.egressCloudBytes, 0)

        // 3. Deterministic Boring Overview repeatability
        let overviewA = try client.healthRegenerateOverview()
        let overviewB = try client.healthRegenerateOverview()
        XCTAssertEqual(overviewA.overviewText, overviewB.overviewText)
        XCTAssertEqual(overviewA.canonicalInputSha256, overviewB.canonicalInputSha256)
        XCTAssertEqual(overviewA.recordIdsIncluded.count, 2)
        XCTAssertEqual(overviewA.egressCloudBytes, 0)

        // 4. Selective delete excludes destroyed entry
        let deleteResp = try client.healthDeleteRecord(recordId: firstRecordId)
        XCTAssertTrue(deleteResp.deleted)
        XCTAssertEqual(deleteResp.remainingCount, 1)

        let overviewAfterDelete = try client.healthRegenerateOverview()
        XCTAssertFalse(overviewAfterDelete.recordIdsIncluded.contains(firstRecordId))
        XCTAssertNotEqual(overviewAfterDelete.canonicalInputSha256, overviewA.canonicalInputSha256)

        // 5. PQ Recovery export -> Wipe All (including fallback key) -> Restore
        let recoveryKeyHex = String(repeating: "ab", count: 32)
        let exported = try client.healthExportSnapshot(recoveryKeyHex: recoveryKeyHex)
        XCTAssertFalse(exported.cloudEscrow)
        XCTAssertEqual(exported.recordCount, 1)
        XCTAssertTrue(exported.snapshot.hasPrefix("SWPQ1:"))

        let wipe = try client.healthWipeAll()
        XCTAssertTrue(wipe.ok)
        XCTAssertTrue(wipe.keyZeroized)
        XCTAssertTrue(wipe.kvZeroized)
        XCTAssertTrue(wipe.requiresPlatformKeyDelete)
        XCTAssertEqual(wipe.egressCloudBytes, 0)
        if let fallbackURL = SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir) {
            XCTAssertFalse(FileManager.default.fileExists(atPath: fallbackURL.path))
        }
        XCTAssertEqual(try client.healthListRecords().records.count, 0)

        let restored = try client.healthRestoreSnapshot(
            snapshotJson: exported.snapshot,
            recoveryKeyHex: recoveryKeyHex
        )
        XCTAssertEqual(restored.restoredCount, 1)
        XCTAssertEqual(restored.canonicalInputSha256, overviewAfterDelete.canonicalInputSha256)
        XCTAssertEqual(try client.healthListRecords().records.count, 1)

        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
    }

    @MainActor
    func testHealthDiagnosticsViewModelAndViewInstantiation() throws {
        let (client, sandboxRoot, _, _) = try makeSandboxClient()
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: sandboxRoot)
        }

        let vm = HealthDiagnosticsViewModel(client: client)
        vm.refreshCapabilityAndRecords()
        XCTAssertNotNil(vm.capability)
        XCTAssertEqual(vm.totalEgressCloudBytes, 0)

        vm.calibration.urgency = "urgent_warning_signs"
        XCTAssertTrue(vm.isUrgentRedFlagActive)

        vm.skipAllInterview()
        XCTAssertTrue(vm.interviewSkipped)
        XCTAssertTrue(vm.calibration.skippedAll)

        vm.selectPersistenceMode(.encryptedLocalTimeline)
        vm.promptText = "Track mild tension headache"
        vm.runInteraction()
        XCTAssertEqual(vm.timelineRecords.count, 1)

        vm.cryptographicPanicWipe()
        XCTAssertEqual(vm.timelineRecords.count, 0)
        XCTAssertNotNil(vm.lastWipeReceipt)

        let view = HealthDiagnosticsView(client: client, airGapHardLock: true)
        XCTAssertTrue(view.airGapHardLock)
    }

    func testPostWipeSameSessionEncryptedLocalTimelineAndEphemeralStaysKeyless() throws {
        let (client, sandboxRoot, vaultDir, _) = try makeSandboxClient()
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: sandboxRoot)
        }

        _ = try client.healthWipeAll()
        let fallbackURL = SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir)
        if let fallbackURL {
            XCTAssertFalse(FileManager.default.fileExists(atPath: fallbackURL.path))
        }

        // Ephemeral and read-only calls after wipe must keep vault key-less.
        _ = try client.healthCapability()
        XCTAssertEqual(try client.healthListRecords().records.count, 0)
        let eph = try client.healthInteract(
            HealthInteractRequest(
                persistenceMode: .ephemeralBurn,
                calibration: .skippedDefault,
                prompt: "Ephemeral post-wipe check"
            )
        )
        XCTAssertTrue(eph.burned)
        _ = try client.healthBurnEphemeral()
        if let fallbackURL {
            XCTAssertFalse(
                FileManager.default.fileExists(atPath: fallbackURL.path),
                "Ephemeral interaction after wipe must not recreate fallback vault key"
            )
        }

        // Opting into EncryptedLocalTimeline after wipe re-provisions key & saves cleanly.
        let saved = try client.healthInteract(
            HealthInteractRequest(
                persistenceMode: .encryptedLocalTimeline,
                calibration: HealthCalibrationProfile(
                    skippedAll: false,
                    ageGroup: "30-44",
                    physiologicalContext: "female",
                    primaryGoals: ["new_symptom_check"],
                    urgency: "calm_routine",
                    baselineContext: ["no_chronic_conditions"]
                ),
                prompt: "Post-wipe encrypted timeline entry"
            )
        )
        XCTAssertTrue(saved.ok)
        XCTAssertNotNil(saved.recordId)
        XCTAssertEqual(try client.healthListRecords().records.count, 1)

        let overview = try client.healthRegenerateOverview()
        XCTAssertEqual(overview.recordIdsIncluded.count, 1)
        XCTAssertEqual(overview.egressCloudBytes, 0)
    }

    @MainActor
    func testCoordinatorStartupWipeThenViewModelEncryptedTimelineAndPanicWipeClearsPqInputs() throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-swift-coord-wipe-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: sandboxRoot) }

        let coord = SubstrateAppCoordinator(modelsDirectory: modelsDir, vaultDirectory: vaultDir)
        defer { coord.healthCoreClient?.destroy() }

        let wipe = coord.wipeAllHealthEvidence()
        XCTAssertEqual(wipe?.ok, true)

        let vm = HealthDiagnosticsViewModel(client: coord.healthCoreClient)
        vm.refreshCapabilityAndRecords()
        XCTAssertNil(vm.errorMessage)

        vm.selectPersistenceMode(.encryptedLocalTimeline)
        vm.promptText = "Same-session timeline after startup wipe"
        vm.runInteraction()
        XCTAssertNil(vm.errorMessage)
        XCTAssertEqual(vm.timelineRecords.count, 1)

        let overview = try XCTUnwrap(coord.healthCoreClient).healthRegenerateOverview()
        XCTAssertEqual(overview.recordIdsIncluded.count, 1)

        vm.generateOfflinePqRecoveryKey()
        XCTAssertFalse(vm.pqRecoveryKeyHex.isEmpty)
        vm.exportPqSnapshot()
        XCTAssertFalse(vm.restoreSnapshotInput.isEmpty)
        XCTAssertNotNil(vm.exportedSnapshotResponse)

        vm.cryptographicPanicWipe()
        XCTAssertNil(vm.errorMessage)
        XCTAssertTrue(vm.timelineRecords.isEmpty)
        XCTAssertNil(vm.exportedSnapshotResponse)
        XCTAssertNil(vm.lastRestoreResponse)
        XCTAssertEqual(vm.restoreSnapshotInput, "")
        XCTAssertEqual(vm.pqRecoveryKeyHex, "")
    }

    func testPostWipePqSnapshotRestorePersistsAcrossColdRestart() throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-swift-pq-cold-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: sandboxRoot) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.pq-cold.\(UUID().uuidString)",
            account: "pq-cold-key"
        )
        let client1 = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )

        let created = try client1.healthInteract(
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
                prompt: "Cold restart lipid panel LDL 112 mg/dL"
            )
        )
        let originalId = try XCTUnwrap(created.recordId)
        let originalOverview = try client1.healthRegenerateOverview()

        let recoveryKeyHex = String(repeating: "7e", count: 32)
        let exported = try client1.healthExportSnapshot(recoveryKeyHex: recoveryKeyHex)
        XCTAssertEqual(exported.recordCount, 1)

        _ = try client1.healthWipeAll()
        if let fallbackURL = SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir) {
            XCTAssertFalse(fm.fileExists(atPath: fallbackURL.path))
        }

        // Wrong recovery key after wipe must fail without leaving a stray key on disk.
        let wrongKeyHex = String(repeating: "11", count: 32)
        XCTAssertThrowsError(
            try client1.healthRestoreSnapshot(snapshotJson: exported.snapshot, recoveryKeyHex: wrongKeyHex)
        )
        if let fallbackURL = SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir) {
            XCTAssertFalse(fm.fileExists(atPath: fallbackURL.path))
        }

        let restored = try client1.healthRestoreSnapshot(
            snapshotJson: exported.snapshot,
            recoveryKeyHex: recoveryKeyHex
        )
        XCTAssertEqual(restored.restoredCount, 1)
        XCTAssertEqual(restored.canonicalInputSha256, originalOverview.canonicalInputSha256)
        client1.destroy()

        // Cold restart on same vaultDirectory and keychain.
        let client2 = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )
        defer { client2.destroy() }

        let listedAfterRestart = try client2.healthListRecords()
        XCTAssertEqual(listedAfterRestart.records.count, 1)
        XCTAssertEqual(listedAfterRestart.records.first?.recordId, originalId)

        let overviewAfterRestart = try client2.healthRegenerateOverview()
        XCTAssertEqual(overviewAfterRestart.canonicalInputSha256, originalOverview.canonicalInputSha256)
        XCTAssertEqual(overviewAfterRestart.overviewText, originalOverview.overviewText)
    }

    @MainActor
    func testTotalEgressCloudBytesUsesMaxAcrossTelemetryFields() throws {
        let vm = HealthDiagnosticsViewModel(client: nil)
        vm.capability = try JSONDecoder().decode(
            HealthCapabilityReport.self,
            from: Data(
                """
                {
                  "ok": true,
                  "medgemma_e4b_supported": true,
                  "reason": "ok",
                  "residency_policy": "SingleResidentSwap",
                  "total_ram_mb": 8192,
                  "available_ram_mb": 4096,
                  "inference_mode": "deterministic_fallback",
                  "hai_def_notice": "Preliminary notice.",
                  "egress_cloud_bytes": 0
                }
                """.utf8
            )
        )
        XCTAssertEqual(vm.totalEgressCloudBytes, 0)

        vm.lastWipeReceipt = try JSONDecoder().decode(
            HealthWipeResponse.self,
            from: Data(
                """
                {
                  "ok": true,
                  "files_wiped": 1,
                  "key_zeroized": true,
                  "kv_zeroized": true,
                  "requires_platform_key_delete": true,
                  "offline_pq_key_notice": "notice",
                  "egress_cloud_bytes": 42
                }
                """.utf8
            )
        )
        XCTAssertEqual(vm.totalEgressCloudBytes, 42)
    }

    @MainActor
    func testPhotoPickerSelectionToggleSetsHasImageAttachmentWithZeroEgress() throws {
        let vm = HealthDiagnosticsViewModel(client: nil)
        XCTAssertFalse(vm.hasImageAttachment)
        vm.handlePhotoPickerSelectionChanged(hasSelection: true)
        XCTAssertTrue(vm.hasImageAttachment)
        XCTAssertEqual(vm.totalEgressCloudBytes, 0)
        vm.handlePhotoPickerSelectionChanged(hasSelection: false)
        XCTAssertFalse(vm.hasImageAttachment)
        XCTAssertEqual(vm.totalEgressCloudBytes, 0)
    }

    @MainActor
    func testMultimodalUrgentRedFlagFailClosedSurfacesUrgentEscalation() throws {
        let (client, sandboxRoot, _, _) = try makeSandboxClient()
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: sandboxRoot)
        }

        let vm = HealthDiagnosticsViewModel(client: client)
        vm.promptText = "Crushing chest pain with ECG photo"
        vm.handlePhotoPickerSelectionChanged(hasSelection: true)
        vm.imageSoftTokensCount = 280
        vm.runInteraction()

        XCTAssertNotNil(vm.errorMessage)
        XCTAssertTrue(vm.isUrgentRedFlagActive)
        XCTAssertEqual(vm.failedUrgentEscalation?.triggered, true)
        XCTAssertFalse(vm.failedUrgentEscalation?.guidance.isEmpty ?? true)
        XCTAssertEqual(vm.totalEgressCloudBytes, 0)
    }

    @MainActor
    func testInSheetPanicWipeClearsStaleCoordinatorActiveAppState() throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-swift-stale-coord-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: sandboxRoot) }

        let coord = SubstrateAppCoordinator(modelsDirectory: modelsDir, vaultDirectory: vaultDir)
        defer { coord.healthCoreClient?.destroy() }

        let core = try XCTUnwrap(coord.healthCoreClient)
        let bundle = try core.buildOrEditMicroApp(appId: "", voiceInstruction: "Create a hydration tracker") { _ in true }
        coord.refreshFromCore()
        coord.selectApp(bundle)
        XCTAssertEqual(coord.activeAppId, bundle.appId)

        let vm = HealthDiagnosticsViewModel(
            client: core,
            onTimelineMutated: { coord.refreshFromCore() }
        )
        vm.cryptographicPanicWipe()
        XCTAssertNil(vm.errorMessage)
        XCTAssertTrue(coord.apps.isEmpty)
        XCTAssertNil(coord.activeAppId)
        XCTAssertNil(coord.activeRenderedState)
        XCTAssertTrue(coord.activeAppState.isEmpty)
    }
}
