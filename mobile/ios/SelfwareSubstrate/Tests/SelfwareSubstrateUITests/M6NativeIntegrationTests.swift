import CryptoKit
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

final class M6NativeIntegrationTests: XCTestCase {

    private func makeLiveSandbox(label: String) throws -> (
        client: SelfwareSubstrateClient,
        modelsDir: URL,
        vaultDir: URL,
        rootDir: URL
    ) {
        let fm = FileManager.default
        let rootDir = fm.temporaryDirectory.appendingPathComponent(
            "selfware-m6-\(label)-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = rootDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = rootDir.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.m6-tests.\(UUID().uuidString)",
            account: "m6-aes256-key"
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
            try? fm.removeItem(at: rootDir)
        }
        return (client, modelsDir, vaultDir, rootDir)
    }

    func testM1PerAppGrantTakeKillSwitchAndDevicePromptPreview() throws {
        let (client, _, _, _) = try makeLiveSandbox(label: "m1-toggles")
        let invJson = ApplePeripheralBridge.probeInventoryJson()
        let mapJson = ApplePeripheralBridge.probeDeviceServiceMapJson()
        _ = try client.updatePeripheralInventory(json: invJson)

        let grantJson = """
        {
          "app_id": "clinical_lab_vault",
          "interface": "ble_gatt",
          "scope": {"kind": "foreground_session"},
          "granted_at_ms": \(ApplePeripheralBridge.currentEpochMs()),
          "allowed_ble_services": ["180D"],
          "user_confirmed": true
        }
        """
        _ = try client.authorizePeripheralGrant(json: grantJson)

        let togglesBefore = try client.getInterfaceToggles(appId: "clinical_lab_vault")
        XCTAssertTrue(togglesBefore.ok)
        XCTAssertEqual(togglesBefore.cloudEgressBytes, 0)
        XCTAssertEqual(togglesBefore.interfaces.count, 12)
        let bleBefore = try XCTUnwrap(togglesBefore.interfaces.first { $0.interface == "ble_gatt" })
        XCTAssertTrue(bleBefore.userEnabled)
        XCTAssertTrue(bleBefore.granted)

        let bleScanCmd = #"{"cmd":"ble_scan","service_uuids":["180D"],"timeout_ms":1000}"#
        let allowedJson = try client.authorizePeripheralCommand(
            appId: "clinical_lab_vault",
            commandJson: bleScanCmd,
            isForeground: true
        )
        XCTAssertTrue(allowedJson.contains("\"allowed\":true"))

        let promptBefore = try client.buildDevicePrompt(capabilityMapJson: mapJson, appId: "clinical_lab_vault")
        XCTAssertTrue(promptBefore.ok)
        XCTAssertEqual(promptBefore.cloudEgressBytes, 0)
        XCTAssertFalse(promptBefore.osType.isEmpty)
        XCTAssertFalse(promptBefore.osVersion.isEmpty)
        XCTAssertFalse(promptBefore.deviceModel.isEmpty)
        XCTAssertFalse(promptBefore.computeBackend.isEmpty)
        XCTAssertTrue(promptBefore.prompt.contains("0 B"))

        // Take back / disable ble_gatt specifically for clinical_lab_vault
        let disableRes = try client.setInterfaceEnabled(
            appId: "clinical_lab_vault",
            interfaceId: "ble_gatt",
            enabled: false
        )
        XCTAssertTrue(disableRes.ok)
        XCTAssertFalse(disableRes.enabled)
        XCTAssertTrue(disableRes.disabledInterfaces.contains("ble_gatt"))
        XCTAssertEqual(disableRes.cloudEgressBytes, 0)

        let togglesDisabled = try client.getInterfaceToggles(appId: "clinical_lab_vault")
        let bleDisabled = try XCTUnwrap(togglesDisabled.interfaces.first { $0.interface == "ble_gatt" })
        XCTAssertEqual(bleDisabled.status, "disabled_by_user")
        XCTAssertFalse(bleDisabled.userEnabled)

        let deniedAfterDisable = try client.authorizePeripheralCommand(
            appId: "clinical_lab_vault",
            commandJson: bleScanCmd,
            isForeground: true
        )
        XCTAssertTrue(deniedAfterDisable.contains("\"allowed\":false"), "Expected denial after user disable: \(deniedAfterDisable)")

        let promptDisabled = try client.buildDevicePrompt(capabilityMapJson: mapJson, appId: "clinical_lab_vault")
        XCTAssertGreaterThanOrEqual(promptDisabled.disabledByUserCount, 1)

        // Re-enable, then trigger global instant Revoke All / Kill-Switch
        _ = try client.setInterfaceEnabled(appId: "clinical_lab_vault", interfaceId: "ble_gatt", enabled: true)
        let killRes = try client.revokePeripheralsTyped(appId: nil)
        XCTAssertTrue(killRes.ok)
        XCTAssertTrue(killRes.panicKillSwitch)
        XCTAssertGreaterThanOrEqual(killRes.revokedCount, 1)
        XCTAssertEqual(killRes.remainingGrants, 0)
        XCTAssertEqual(killRes.cloudEgressBytes, 0)

        let deniedAfterKill = try client.authorizePeripheralCommand(
            appId: "clinical_lab_vault",
            commandJson: bleScanCmd,
            isForeground: true
        )
        XCTAssertTrue(deniedAfterKill.contains("\"allowed\":false"))
        XCTAssertTrue(deniedAfterKill.contains("no_active_grant"))
    }

    func testM2WorkspaceFsAndScmFullLifecycle() throws {
        let (client, _, _, _) = try makeLiveSandbox(label: "m2-workspace")

        let wsA = try client.createWorkspace(id: "alpha_clinical", description: "Clinical lab notes")
        XCTAssertTrue(wsA.ok)
        XCTAssertEqual(wsA.workspace.workspaceId, "alpha_clinical")
        XCTAssertEqual(wsA.cloudEgressBytes, 0)

        let wsB = try client.createWorkspace(id: "beta_personal", description: "Personal vault")
        XCTAssertTrue(wsB.ok)
        XCTAssertEqual(wsB.workspace.workspaceId, "beta_personal")

        let listRes = try client.listWorkspaces()
        XCTAssertTrue(listRes.ok)
        XCTAssertEqual(listRes.workspaces.count, 2)

        _ = try client.switchWorkspace(id: "alpha_clinical")
        let writeA = try client.writeWorkspaceFile(
            workspaceId: "alpha_clinical",
            relPath: "labs/a1c.md",
            contentUtf8: "HbA1c 5.4% baseline"
        )
        XCTAssertTrue(writeA.ok)
        XCTAssertEqual(writeA.file.relPath, "labs/a1c.md")

        _ = try client.writeWorkspaceFile(
            workspaceId: "beta_personal",
            relPath: "notes.txt",
            contentUtf8: "groceries"
        )

        let filesA = try client.listWorkspaceFiles(workspaceId: "alpha_clinical")
        XCTAssertEqual(filesA.files.map(\.relPath), ["labs/a1c.md"])
        let filesB = try client.listWorkspaceFiles(workspaceId: "beta_personal")
        XCTAssertEqual(filesB.files.map(\.relPath), ["notes.txt"])

        let readA = try client.readWorkspaceFile(workspaceId: "alpha_clinical", relPath: "labs/a1c.md")
        XCTAssertEqual(readA.contentUtf8, "HbA1c 5.4% baseline")
        XCTAssertEqual(readA.cloudEgressBytes, 0)

        let commit1 = try client.commitWorkspace(workspaceId: "alpha_clinical", message: "v1 baseline")
        XCTAssertTrue(commit1.ok)
        XCTAssertEqual(commit1.fileCount, 1)

        let branchCreate = try client.createWorkspaceBranch(workspaceId: "alpha_clinical", branchName: "followup")
        XCTAssertTrue(branchCreate.workspace.branches.contains("followup"))

        let branchSwitch = try client.switchWorkspaceBranch(workspaceId: "alpha_clinical", branchName: "followup")
        XCTAssertEqual(branchSwitch.branch, "followup")

        _ = try client.writeWorkspaceFile(
            workspaceId: "alpha_clinical",
            relPath: "labs/a1c.md",
            contentUtf8: "HbA1c 5.6% updated"
        )
        let commit2 = try client.commitWorkspace(workspaceId: "alpha_clinical", message: "v2 followup")
        XCTAssertEqual(commit2.parent, commit1.commitHash)

        let logRes = try client.workspaceLog(workspaceId: "alpha_clinical")
        XCTAssertEqual(logRes.commits.count, 2)
        XCTAssertEqual(logRes.commits.first?.commitId, commit2.commitHash)

        let rollbackRes = try client.rollbackWorkspace(
            workspaceId: "alpha_clinical",
            targetCommitOrBranch: commit1.commitHash
        )
        XCTAssertEqual(rollbackRes.headCommit, commit1.commitHash)

        let restoredA = try client.readWorkspaceFile(workspaceId: "alpha_clinical", relPath: "labs/a1c.md")
        XCTAssertEqual(restoredA.contentUtf8, "HbA1c 5.4% baseline")
    }

    func testM3ModelCompatibilityCheckerCatalogAndBoundaries() throws {
        let (client, modelsDir, _, _) = try makeLiveSandbox(label: "m3-compat")

        let storage = ApplePeripheralBridge.probeLocalStorageCapacityMb()
        XCTAssertGreaterThan(storage.totalMb, 0)
        XCTAssertFalse(ApplePeripheralBridge.currentThermalStateLabel().isEmpty)

        // 1. < 8 GB iOS profile
        let lowRam = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios","total_ram_mb":4096,"available_ram_mb":1800,"jetsam_ceiling_mb":1800,"jetsam_available_measured":true,"free_storage_mb":64000,"thermal_state":"nominal","thermal_measured":true}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        XCTAssertEqual(lowRam.models.count, 10)
        let q4Low = try XCTUnwrap(lowRam.models.first { $0.filename == "medgemma-2-E4B-it-UD-Q4_K_XL.gguf" })
        XCTAssertEqual(q4Low.status, .incompatible)

        // 2. 8 GB iOS profile (SingleResidentSwap -> mmproj incompatible)
        let midRam = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios","total_ram_mb":8192,"available_ram_mb":4200,"jetsam_ceiling_mb":4200,"jetsam_available_measured":true,"free_storage_mb":64000,"thermal_state":"nominal","thermal_measured":true}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        let mmprojMid = try XCTUnwrap(midRam.models.first { $0.filename == "mmproj-F16.gguf" })
        XCTAssertEqual(mmprojMid.status, .incompatible)
        let iq2Mid = try XCTUnwrap(midRam.models.first { $0.filename == "medgemma-2-E4B-it-UD-IQ2_M.gguf" })
        XCTAssertNotEqual(iq2Mid.status, .incompatible)

        // 3. 12 GB+ iOS profile: un-provenanced thermal/RAM fails closed; explicit provenance unlocks FullResident & mmproj
        let highRamUnprovenanced = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios","total_ram_mb":16384,"available_ram_mb":10240,"jetsam_ceiling_mb":10240,"free_storage_mb":64000,"thermal_state":"nominal"}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        let q4HighUnprovenanced = try XCTUnwrap(highRamUnprovenanced.models.first { $0.filename == "medgemma-2-E4B-it-UD-Q4_K_XL.gguf" })
        XCTAssertEqual(q4HighUnprovenanced.status, .incompatible)

        // Generic `ram_available_measured: true` without `jetsam_available_measured: true` MUST fail closed on iOS (Wave-35 Finding 1).
        let highRamGenericOnly = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios","total_ram_mb":16384,"available_ram_mb":10240,"jetsam_ceiling_mb":10240,"ram_available_measured":true,"free_storage_mb":64000,"thermal_state":"nominal","thermal_measured":true}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        let q4HighGenericOnly = try XCTUnwrap(highRamGenericOnly.models.first { $0.filename == "medgemma-2-E4B-it-UD-Q4_K_XL.gguf" })
        XCTAssertEqual(q4HighGenericOnly.status, .incompatible)

        let highRam = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios","total_ram_mb":16384,"available_ram_mb":10240,"jetsam_ceiling_mb":10240,"jetsam_available_measured":true,"free_storage_mb":64000,"thermal_state":"nominal","thermal_measured":true}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        let q4High = try XCTUnwrap(highRam.models.first { $0.filename == "medgemma-2-E4B-it-UD-Q4_K_XL.gguf" })
        let mmprojHigh = try XCTUnwrap(highRam.models.first { $0.filename == "mmproj-F16.gguf" })
        XCTAssertEqual(q4High.status, .compatible)
        XCTAssertEqual(mmprojHigh.status, .compatible)

        // 4. ios_simulator fail-closed
        let simReport = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios_simulator","is_simulator":true,"total_ram_mb":65536,"free_storage_mb":128000,"thermal_state":"nominal","thermal_measured":true}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        XCTAssertTrue(simReport.models.allSatisfy { $0.status == .incompatible })

        // 5. Critical thermal
        let criticalReport = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios","total_ram_mb":16384,"available_ram_mb":10240,"jetsam_ceiling_mb":10240,"ram_available_measured":true,"free_storage_mb":64000,"thermal_state":"critical","thermal_measured":true}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        let q4Critical = try XCTUnwrap(criticalReport.models.first { $0.filename == "medgemma-2-E4B-it-UD-Q4_K_XL.gguf" })
        XCTAssertEqual(q4Critical.status, .incompatible)
    }

    func testM4MedicalTemplatesClinicalMathAndTierRouting() throws {
        let (client, _, _, _) = try makeLiveSandbox(label: "m4-medical")

        let templatesRes = try client.listMedicalTemplates()
        XCTAssertTrue(templatesRes.ok)
        XCTAssertEqual(templatesRes.cloudEgressBytes, 0)
        let appIds = Set(templatesRes.templates.map(\.appId))
        XCTAssertEqual(
            appIds,
            [
                "clinical_lab_vault",
                "polypharmacy_slate",
                "pediatric_fever_board",
                "cardiometabolic_vault",
                "elder_eob_scam_shield",
                "burnable_confidant",
            ]
        )

        let elder = try XCTUnwrap(templatesRes.templates.first { $0.appId == "elder_eob_scam_shield" })
        XCTAssertTrue(elder.halFirewall.webviewBlocked)
        XCTAssertTrue(elder.halFirewall.qrUrlLaunchBlocked)
        XCTAssertTrue(elder.halFirewall.smsBlocked)
        XCTAssertTrue(elder.halFirewall.telDialerBlocked)

        let tier4gb = try client.selectClinicalModelTier(
            probeJson: #"{"platform":"ios","total_ram_mb":4096,"available_ram_mb":1800,"jetsam_available_ram_mb":1800,"ram_available_measured":true}"#
        )
        XCTAssertEqual(tier4gb.selectedTier, "4gb_fallback")
        XCTAssertTrue(tier4gb.fallbackTo4gbTier)

        // Omitted thermal_state or un-provenanced `"thermal_state":"nominal"` fails closed; explicit provenance unlocks MedGemma2E4b.
        let tier12gbUnmeasured = try client.selectClinicalModelTier(
            probeJson: #"{"platform":"ios","total_ram_mb":12288,"available_ram_mb":7000,"jetsam_available_ram_mb":7000,"ram_available_measured":true,"requires_multimodal":true}"#
        )
        XCTAssertEqual(tier12gbUnmeasured.selectedTier, "4gb_fallback")
        XCTAssertTrue(tier12gbUnmeasured.fallbackTo4gbTier)

        let tier12gbUnprovenancedNominal = try client.selectClinicalModelTier(
            probeJson: #"{"platform":"ios","total_ram_mb":12288,"available_ram_mb":7000,"jetsam_available_ram_mb":7000,"thermal_state":"nominal","requires_multimodal":true}"#
        )
        XCTAssertEqual(tier12gbUnprovenancedNominal.selectedTier, "4gb_fallback")
        XCTAssertTrue(tier12gbUnprovenancedNominal.fallbackTo4gbTier)

        // Generic `ram_available_measured: true` without `jetsam_available_measured: true` MUST fail closed on iOS (Wave-35 Finding 1).
        let tier12gbGenericRamOnly = try client.selectClinicalModelTier(
            probeJson: #"{"platform":"ios","total_ram_mb":12288,"available_ram_mb":7000,"jetsam_available_ram_mb":7000,"ram_available_measured":true,"thermal_state":"nominal","thermal_measured":true,"requires_multimodal":true}"#
        )
        XCTAssertEqual(tier12gbGenericRamOnly.selectedTier, "4gb_fallback")
        XCTAssertTrue(tier12gbGenericRamOnly.fallbackTo4gbTier)

        let tier12gb = try client.selectClinicalModelTier(
            probeJson: #"{"platform":"ios","total_ram_mb":12288,"available_ram_mb":7000,"jetsam_available_ram_mb":7000,"jetsam_available_measured":true,"thermal_state":"nominal","thermal_measured":true,"requires_multimodal":true}"#
        )
        XCTAssertEqual(tier12gb.selectedTier, "MedGemma2E4b")
        XCTAssertFalse(tier12gb.fallbackTo4gbTier)
        XCTAssertTrue(tier12gb.allowMultimodalEncoders)

        let tierSim = try client.selectClinicalModelTier(
            probeJson: #"{"platform":"ios_simulator","total_ram_mb":65536}"#
        )
        XCTAssertEqual(tierSim.selectedTier, "4gb_fallback")

        // Deterministic pediatric fever math (safe + infant fail-closed)
        let pedOk = try client.clinicalMath(
            requestJson: #"{"op":"pediatric_fever_guidance","weight_kg":14.0,"age_months":36,"medication":"acetaminophen"}"#
        )
        XCTAssertTrue(pedOk.ok)
        XCTAssertTrue(pedOk.deterministicCompiledMath)
        XCTAssertEqual(pedOk.referenceRangeMg?.count, 2)
        XCTAssertEqual(pedOk.cloudEgressBytes, 0)

        let pedInfantErr = try client.clinicalMath(
            requestJson: #"{"op":"pediatric_fever_guidance","weight_kg":5.0,"age_months":2,"medication":"ibuprofen"}"#
        )
        XCTAssertFalse(pedInfantErr.ok)
        XCTAssertEqual(pedInfantErr.errorCode, "clinical_safety_guard")

        // Deterministic polypharmacy lockout (levothyroxine + calcium carbonate < 240 min)
        let nowS = 1_765_000_000
        let polyLock = try client.clinicalMath(
            requestJson: """
            {"op":"polypharmacy_lockout","regimen_events":[{"medication":"levothyroxine","taken_epoch_s":\(nowS - 3600)}],"candidate_med":"calcium_carbonate","now_epoch_s":\(nowS)}
            """
        )
        XCTAssertTrue(polyLock.ok)
        XCTAssertEqual(polyLock.locked, true)
        XCTAssertEqual(polyLock.blockingMed, "levothyroxine")
        XCTAssertGreaterThan(polyLock.lockoutRemainingMin ?? 0, 0)

        // Cardiometabolic unit normalize
        let cardio = try client.clinicalMath(
            requestJson: #"{"op":"cardiometabolic_unit_normalize","analyte":"glucose","value":100.0,"from_unit":"mg/dL","to_unit":"mmol/L"}"#
        )
        XCTAssertTrue(cardio.ok)
        XCTAssertEqual(cardio.normalizedUnit, "mmol/L")
        XCTAssertGreaterThan(cardio.normalizedValue ?? 0.0, 5.0)

        // Elder HAL firewall block
        let elderBlocked = try client.clinicalMath(
            requestJson: #"{"op":"elder_shield_assess","action_or_uri":"tel:5551234"}"#
        )
        XCTAssertFalse(elderBlocked.ok)
        XCTAssertEqual(elderBlocked.errorCode, "hal_firewall_blocked")

        // FFI boundary errors (float age_months for u16, malformed JSON) must NEVER throw decodingFailed
        let boundaryPayloads = [
            #"{"op":"pediatric_fever_guidance","weight_kg":11.0,"age_months":18.5,"medication":"acetaminophen"}"#,
            "{bad",
            #"{"op":"unknown_clinical_op"}"#,
        ]
        for badReq in boundaryPayloads {
            do {
                let resp = try client.clinicalMath(requestJson: badReq)
                XCTAssertFalse(resp.ok)
                XCTAssertFalse((resp.error ?? "").isEmpty)
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertFalse(msg.isEmpty)
            } catch SelfwareCoreError.decodingFailed(let op, let detail) {
                XCTFail("clinicalMath(\(badReq)) threw decodingFailed(\(op)): \(detail)")
            }
        }

        // Direct ClinicalMathResponse decoding of health_json_ffi_boundary envelope must not fail
        let rawBoundaryError = Data(#"{"ok":false,"error":"invalid clinical math request: bad json","egress_cloud_bytes":0}"#.utf8)
        let decodedBoundary = try JSONDecoder().decode(ClinicalMathResponse.self, from: rawBoundaryError)
        XCTAssertFalse(decodedBoundary.ok)
        XCTAssertNil(decodedBoundary.errorCode)
        XCTAssertEqual(decodedBoundary.error, "invalid clinical math request: bad json")
        XCTAssertEqual(decodedBoundary.cloudEgressBytes, 0)
        XCTAssertFalse(decodedBoundary.deterministicCompiledMath)
    }

    @MainActor
    func testM6PediatricInputValidationRejectsInvalidAndFractionalInputsWithoutDefaults() throws {
        let (client, _, _, _) = try makeLiveSandbox(label: "m6-pediatric-validation")
        let vm = HealthDiagnosticsViewModel(client: client)

        // First populate a valid result to verify invalid subsequent inputs clear stale clinicalMathResult
        vm.pediatricWeightKgText = "14.0"
        vm.pediatricAgeMonthsText = "36"
        vm.pediatricMedication = "acetaminophen"
        vm.runPediatricFeverMathCheck()
        XCTAssertNil(vm.errorMessage)
        XCTAssertEqual(vm.clinicalMathResult?.ok, true)

        let invalidCases: [(weight: String, age: String, label: String)] = [
            ("abc", "", "non-numeric weight and empty age"),
            ("   ", "36", "whitespace weight"),
            ("12 kg", "36", "unit suffix in weight"),
            ("0", "36", "zero weight"),
            ("-5.0", "36", "negative weight"),
            ("nan", "36", "NaN weight"),
            ("inf", "36", "Inf weight"),
            ("0x10", "36", "hex float weight"),
            ("11.0", "18.5", "fractional decimal age_months"),
            ("11.0", "2 mo", "unit suffix in age_months"),
            ("11.0", "-3", "negative age_months"),
            ("11.0", "   ", "whitespace age_months"),
            ("11.0", "99999", "overflow UInt16 age_months"),
        ]

        for testCase in invalidCases {
            // Re-seed valid result so each case proves stale result is cleared
            vm.pediatricWeightKgText = "14.0"
            vm.pediatricAgeMonthsText = "36"
            vm.runPediatricFeverMathCheck()
            XCTAssertNotNil(vm.clinicalMathResult)

            vm.pediatricWeightKgText = testCase.weight
            vm.pediatricAgeMonthsText = testCase.age
            vm.runPediatricFeverMathCheck()
            XCTAssertNotNil(vm.errorMessage, "Expected errorMessage for \(testCase.label)")
            XCTAssertNil(vm.clinicalMathResult, "Expected clinicalMathResult == nil for \(testCase.label)")
        }

        // Valid integer infant age ("2") must pass client validation and trigger Rust's clinical_safety_guard
        vm.pediatricWeightKgText = "5.0"
        vm.pediatricAgeMonthsText = "2"
        vm.pediatricMedication = "ibuprofen"
        vm.runPediatricFeverMathCheck()
        XCTAssertNil(vm.errorMessage)
        XCTAssertEqual(vm.clinicalMathResult?.ok, false)
        XCTAssertEqual(vm.clinicalMathResult?.errorCode, "clinical_safety_guard")
    }

    @MainActor
    func testM6BurnableConfidantLifecycleAutoBurn() throws {
        let (client, modelsDir, vaultDir, _) = try makeLiveSandbox(label: "m6-burnable")
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )

        // Build & select burnable_confidant
        let res = try client.voiceCommand(transcript: "burnable_confidant", activeAppId: nil)
        let bundle = try XCTUnwrap(res.bundle)
        XCTAssertEqual(bundle.appId, "burnable_confidant")
        coordinator.apps = [bundle]
        coordinator.selectApp(bundle)
        XCTAssertEqual(coordinator.activeAppId, "burnable_confidant")

        // 1. Memory warning triggers burn and clears Swift in-memory state
        coordinator.handleMemoryWarning()
        XCTAssertNil(coordinator.activeAppId)
        XCTAssertTrue(coordinator.activeAppState.isEmpty)
        XCTAssertNil(coordinator.activeRenderedState)

        let burnVerify = try client.clinicalMath(requestJson: #"{"op":"burn_confidant_session","burn_now":true}"#)
        XCTAssertTrue(burnVerify.ok)
        XCTAssertEqual(burnVerify.burned, true)
        XCTAssertEqual(burnVerify.kvZeroized, true)
        XCTAssertEqual(burnVerify.postBurnKvTokens, 0)

        // 2. Background scenePhase triggers burn and clears Swift in-memory state
        let res2 = try client.voiceCommand(transcript: "burnable_confidant", activeAppId: nil)
        let bundle2 = try XCTUnwrap(res2.bundle)
        coordinator.apps = [bundle2]
        coordinator.selectApp(bundle2)
        XCTAssertEqual(coordinator.activeAppId, "burnable_confidant")

        coordinator.handleScenePhase(.background)
        XCTAssertNil(coordinator.activeAppId)
        XCTAssertTrue(coordinator.activeAppState.isEmpty)
    }

    @MainActor
    func testM6SwiftUiViewsZeroRegressionRenderAndContrast() throws {
        let (client, modelsDir, _, _) = try makeLiveSandbox(label: "m6-render")

        // 1. Non-negotiable invariants
        XCTAssertEqual(
            RadialCommandAction.allCases.map(\.wireId),
            ["voice", "morph_type", "undo", "switch_app", "privacy_peripherals", "models"]
        )
        let installer = LocalModelInstaller(modelsDirectory: modelsDir)
        XCTAssertEqual(installer.states.count, 3)
        XCTAssertEqual(MobileModelCatalogItem.medGemmaCohort.count, 5)

        let compat = try client.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"ios_simulator","is_simulator":true,"total_ram_mb":65536,"free_storage_mb":128000,"thermal_state":"nominal"}"#,
            modelsDir: modelsDir,
            contextLen: 4096
        )
        let toggles = try client.getInterfaceToggles(appId: nil).interfaces
        let promptRes = try client.buildDevicePrompt(
            capabilityMapJson: ApplePeripheralBridge.probeDeviceServiceMapJson(),
            appId: nil
        )
        let ledger = try client.privacyLedger()

        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let privacyView = PrivacyLedgerView(
                ledger: ledger,
                airGapHardLock: .constant(true),
                sovereignLanPairingEnabled: .constant(false),
                peripheralInterfacesCount: 12,
                peripheralAuditSummary: "12 interfaces probed",
                selectedScopeAppId: "clinical_lab_vault",
                availableScopeAppIds: ["clinical_lab_vault", "burnable_confidant"],
                interfaceToggles: toggles,
                devicePromptResult: promptRes,
                onRefresh: {},
                onPrivacyModeChanged: { _ in },
                onClose: {}
            )
            .frame(width: 390, height: 760)
            .environment(\.colorScheme, scheme)
            let pImg = ImageRenderer(content: privacyView)
            pImg.scale = 2.0
            XCTAssertNotNil(pImg.cgImage, "PrivacyLedgerView failed render in \(scheme)")

            let modelView = ModelManagerView(
                installer: installer,
                airGapHardLock: true,
                jetsamTier: .ram8GBPlus,
                compatibilityReport: compat,
                onEvaluateCompatibility: {},
                onReloadModels: {},
                onClose: {}
            )
            .frame(width: 390, height: 760)
            .environment(\.colorScheme, scheme)
            let mImg = ImageRenderer(content: modelView)
            mImg.scale = 2.0
            XCTAssertNotNil(mImg.cgImage, "ModelManagerView failed render in \(scheme)")

            let wsView = WorkspaceScmView(client: client, onClose: {})
                .frame(width: 390, height: 760)
                .environment(\.colorScheme, scheme)
            let wImg = ImageRenderer(content: wsView)
            wImg.scale = 2.0
            XCTAssertNotNil(wImg.cgImage, "WorkspaceScmView failed render in \(scheme)")
        }

        XCTAssertEqual(installer.states.count, 3)
    }

    private struct M6TestBiometricGate: BiometricAuthenticating {
        var availableModality: BiometricModality { .faceID }
        var hardwarePostureIdentifier: String { AppleBiometricGateService.secureEnclavePosture }

        func authenticate(
            nonce: String,
            intentSummary: String,
            localizedReason: String,
            allowPasscodeFallback: Bool
        ) async throws -> BiometricApprovalProofModel {
            _ = localizedReason
            _ = allowPasscodeFallback
            return try BiometricApprovalProofModel.signWithP256(
                privateKey: P256.Signing.PrivateKey(),
                challengeNonce: nonce,
                intentSummary: intentSummary,
                hsmPosture: hardwarePostureIdentifier
            )
        }
    }

    @MainActor
    func testT5CryptographicPanicWipeClearsClinicalMathResultAndUiBuffersAndGlobalKillSwitchDisablesInterfaces() async throws {
        let (client, modelsDir, vaultDir, _) = try makeLiveSandbox(label: "t5-ios-wipe-killswitch")

        // 1. T5-CF-04: HealthDiagnosticsViewModel.cryptographicPanicWipe() clears clinicalMathResult
        let vm = HealthDiagnosticsViewModel(client: client, biometricGate: M6TestBiometricGate())
        vm.pediatricWeightKgText = "14.0"
        vm.pediatricAgeMonthsText = "36"
        vm.pediatricMedication = "acetaminophen"
        vm.runPediatricFeverMathCheck()
        XCTAssertNotNil(vm.clinicalMathResult)
        await vm.cryptographicPanicWipe(userConfirmed: true)
        XCTAssertNil(vm.clinicalMathResult, "cryptographicPanicWipe must clear clinicalMathResult")

        // 2. T5-WB-08: morphPrompt / typedInstruction cleared on lifecycle/burn/wipe & global kill-switch disables interfaces
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        let bcRes = try client.voiceCommand(transcript: "burnable_confidant", activeAppId: nil)
        let bcBundle = try XCTUnwrap(bcRes.bundle)
        coordinator.apps = [bcBundle]
        coordinator.selectApp(bcBundle)
        coordinator.morphPrompt = "SENSITIVE_CONFIDANT_PROMPT"
        coordinator.typedInstruction = "SENSITIVE_TYPED_NOTE"
        coordinator.burnConfidantOnLifecycleEvent()
        XCTAssertEqual(coordinator.morphPrompt, "")
        XCTAssertEqual(coordinator.typedInstruction, "")

        coordinator.morphPrompt = "SENSITIVE_MEMORY_WARNING_PROMPT"
        coordinator.typedInstruction = "SENSITIVE_MEMORY_WARNING_NOTE"
        coordinator.handleMemoryWarning()
        XCTAssertEqual(coordinator.morphPrompt, "")
        XCTAssertEqual(coordinator.typedInstruction, "")

        coordinator.morphPrompt = "SENSITIVE_WIPE_PROMPT"
        coordinator.typedInstruction = "SENSITIVE_WIPE_NOTE"
        _ = await coordinator.wipeAllHealthEvidence(
            userConfirmed: true,
            biometricGate: M6TestBiometricGate()
        )
        XCTAssertEqual(coordinator.morphPrompt, "")
        XCTAssertEqual(coordinator.typedInstruction, "")

        // Global kill-switch also invokes setInterfaceEnabled(nil, "*", false)
        let (freshClient, freshModels, freshVault, _) = try makeLiveSandbox(label: "t5-ios-killswitch")
        let freshCoordinator = SubstrateAppCoordinator(
            client: freshClient,
            modelsDirectory: freshModels,
            vaultDirectory: freshVault
        )
        freshCoordinator.triggerGlobalRevokeAllKillSwitch()
        let toggles = try freshClient.getInterfaceToggles(appId: nil)
        XCTAssertTrue(toggles.disabledInterfaces.contains("haptics"))
        XCTAssertTrue(toggles.disabledInterfaces.contains("ble_gatt"))
    }
}
